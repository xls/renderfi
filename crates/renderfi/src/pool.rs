//! Worker threads. [`Pool`]: a few threads that share one queue of jobs,
//! first in first out (asset requests of network sources). [`Queue`]:
//! jobs with a priority that can change while they wait, and that can be
//! dropped before they start (image decodes). The threads start with the
//! first job and end when the pool or queue is dropped.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};

type Task = Box<dyn FnOnce() + Send>;

// (the web uses it only for HTTP, which it does not have)
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub struct Pool {
    name: &'static str,
    threads: usize,
    jobs: Mutex<Option<mpsc::Sender<Task>>>,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
impl Pool {
    /// `threads`: how many workers at most (at least 1).
    pub const fn new(name: &'static str, threads: usize) -> Pool {
        Pool { name, threads, jobs: Mutex::new(None) }
    }

    /// Run `f` on a worker thread. The web has no threads: there `f` runs
    /// now, on the calling thread.
    pub fn run(&self, f: impl FnOnce() + Send + 'static) {
        if cfg!(target_arch = "wasm32") {
            return f();
        }
        let Ok(mut jobs) = self.jobs.lock() else { return };
        let tx = jobs.get_or_insert_with(|| spawn(self.name, self.threads.max(1)));
        // Workers live as long as the sender, so this cannot fail.
        let _ = tx.send(Box::new(f));
    }
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn spawn(name: &str, n: usize) -> mpsc::Sender<Task> {
    let (tx, rx) = mpsc::channel::<Task>();
    let rx = Arc::new(Mutex::new(rx));
    for i in 0..n {
        let rx = rx.clone();
        let spawned = std::thread::Builder::new().name(format!("{name}-{i}")).spawn(move || {
            loop {
                let task = match rx.lock() {
                    Ok(guard) => guard.recv(),
                    Err(_) => return,
                };
                let Ok(task) = task else { return };
                task();
            }
        });
        if spawned.is_err() {
            break;
        }
    }
    tx
}

/// The priority and the cancel flag of one job of a [`Queue`], shared by
/// the job and the code that asked for it. Lower priorities run first.
#[derive(Debug, Default)]
pub struct Ticket {
    priority: AtomicU32,
    cancel: rf_image::CancelToken,
}

impl Ticket {
    pub fn new(priority: u32) -> Arc<Ticket> {
        Arc::new(Ticket { priority: AtomicU32::new(priority), cancel: rf_image::CancelToken::new() })
    }

    pub fn priority(&self) -> u32 {
        self.priority.load(Ordering::Relaxed)
    }

    /// Move the job in the queue (a job that runs already goes on).
    pub fn set_priority(&self, priority: u32) {
        self.priority.store(priority, Ordering::Relaxed);
    }

    /// Drop the job if it has not started; a running decode stops at its
    /// next check.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// The flag decoders look at.
    pub fn token(&self) -> &rf_image::CancelToken {
        &self.cancel
    }
}

/// Jobs at this priority or above wait while the queue's fill is at its
/// limit ([`Queue::set_fill`], [`Queue::landed`])
/// (image decodes far from the screen while the cache is half full).
pub const HELD: u32 = 2 << 28;

struct Job {
    ticket: Arc<Ticket>,
    seq: u64,
    run: Task,
}

#[derive(Default)]
struct Jobs {
    waiting: Vec<Job>,
    seq: u64,
    stop: bool,
    /// Workers that run a job now.
    running: usize,
}

impl Jobs {
    /// Take the job to run next: the lowest priority, the oldest of
    /// those. Cancelled jobs are dropped on the way (counted in `dropped`).
    fn take(&mut self, hold: bool, dropped: &AtomicUsize) -> Option<Job> {
        let before = self.waiting.len();
        self.waiting.retain(|j| !j.ticket.is_cancelled());
        dropped.fetch_add(before - self.waiting.len(), Ordering::Relaxed);
        let best = self
            .waiting
            .iter()
            .enumerate()
            .filter(|(_, j)| !hold || j.ticket.priority() < HELD)
            .min_by_key(|(_, j)| (j.ticket.priority(), j.seq))
            .map(|(i, _)| i)?;
        Some(self.waiting.swap_remove(best))
    }
}

struct Shared {
    jobs: Mutex<Jobs>,
    wake: Condvar,
    /// Bytes the owner holds (`set_fill`), bytes that finished jobs made
    /// and the owner has not taken yet (`landed`), and the limit for both
    /// together above which `HELD` jobs wait.
    fill: AtomicUsize,
    landed: Arc<AtomicUsize>,
    limit: AtomicUsize,
    /// Jobs dropped because they were cancelled before they started.
    dropped: AtomicUsize,
}

/// Jobs with priorities, run by up to `threads` workers. With 0 threads
/// (and always on the web, which has no threads) nothing runs by itself:
/// the owner calls [`Queue::run_for`] from its own loop, which runs jobs
/// in priority order for a slice of time.
pub struct Queue {
    name: &'static str,
    threads: usize,
    spawned: AtomicUsize,
    shared: Arc<Shared>,
}

impl Queue {
    pub fn new(name: &'static str, threads: usize) -> Queue {
        let threads = if cfg!(target_arch = "wasm32") { 0 } else { threads };
        let shared = Shared {
            jobs: Mutex::default(),
            wake: Condvar::new(),
            fill: AtomicUsize::new(0),
            landed: Arc::default(),
            limit: AtomicUsize::new(usize::MAX),
            dropped: AtomicUsize::new(0),
        };
        Queue { name, threads, spawned: AtomicUsize::new(0), shared: Arc::new(shared) }
    }

    /// The worker count (0: jobs run in `run_for`).
    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Add a job. It runs when no job with a lower priority waits.
    pub fn push(&self, ticket: Arc<Ticket>, f: impl FnOnce() + Send + 'static) {
        let Ok(mut jobs) = self.shared.jobs.lock() else { return };
        jobs.seq += 1;
        let seq = jobs.seq;
        jobs.waiting.push(Job { ticket, seq, run: Box::new(f) });
        drop(jobs);
        self.start_workers();
        self.shared.wake.notify_one();
    }

    /// The bytes the owner holds, and the limit: while they and the bytes
    /// of finished jobs not taken yet ([`Queue::landed`]) reach it, jobs
    /// at [`HELD`] priority or above stay queued.
    pub fn set_fill(&self, bytes: usize, limit: usize) {
        let was = self.shared.held();
        self.shared.fill.store(bytes, Ordering::Relaxed);
        self.shared.limit.store(limit, Ordering::Relaxed);
        if was && !self.shared.held() {
            self.shared.wake.notify_all();
        }
    }

    /// The counter jobs add their result's bytes to when they finish; the
    /// owner takes them off when it takes the results.
    pub fn landed(&self) -> Arc<AtomicUsize> {
        self.shared.landed.clone()
    }

    /// Tell sleeping workers to look again (priorities changed).
    pub fn poke(&self) {
        self.shared.wake.notify_all();
    }

    /// Jobs that run now.
    pub fn running(&self) -> usize {
        self.shared.jobs.lock().map_or(0, |j| j.running)
    }

    /// Jobs dropped since the last call because they were cancelled before
    /// they started.
    pub fn take_dropped(&self) -> usize {
        self.shared.dropped.swap(0, Ordering::Relaxed)
    }

    /// Run waiting jobs on this thread, best first, until `budget` is spent
    /// (one job at least, when there is one). For queues without threads.
    /// Returns true when jobs are left that could run.
    pub fn run_for(&self, budget: std::time::Duration) -> bool {
        let start = rf_util::time::Instant::now();
        loop {
            let hold = self.shared.held();
            let job = match self.shared.jobs.lock() {
                Ok(mut j) => j.take(hold, &self.shared.dropped),
                Err(_) => return false,
            };
            let Some(job) = job else { return false };
            (job.run)();
            if start.elapsed() >= budget {
                let hold = self.shared.held();
                return self.shared.jobs.lock().is_ok_and(|j| j.waiting.iter().any(|w| !w.ticket.is_cancelled() && (!hold || w.ticket.priority() < HELD)));
            }
        }
    }

    fn start_workers(&self) {
        while self.spawned.load(Ordering::Relaxed) < self.threads {
            let i = self.spawned.fetch_add(1, Ordering::Relaxed);
            let shared = self.shared.clone();
            let spawned = std::thread::Builder::new().name(format!("{}-{i}", self.name)).spawn(move || work(&shared));
            if spawned.is_err() {
                break;
            }
        }
    }
}

impl Shared {
    fn held(&self) -> bool {
        self.fill.load(Ordering::Relaxed).saturating_add(self.landed.load(Ordering::Relaxed)) >= self.limit.load(Ordering::Relaxed)
    }
}

fn work(shared: &Shared) {
    let Ok(mut jobs) = shared.jobs.lock() else { return };
    loop {
        if jobs.stop {
            return;
        }
        let hold = shared.held();
        match jobs.take(hold, &shared.dropped) {
            Some(job) => {
                jobs.running += 1;
                drop(jobs);
                (job.run)();
                jobs = match shared.jobs.lock() {
                    Ok(j) => j,
                    Err(_) => return,
                };
                jobs.running -= 1;
            }
            None => {
                // (a timeout: priorities and the hold change without a push)
                jobs = match shared.wake.wait_timeout(jobs, std::time::Duration::from_millis(50)) {
                    Ok((j, _)) => j,
                    Err(_) => return,
                };
            }
        }
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        if let Ok(mut j) = self.shared.jobs.lock() {
            j.stop = true;
            for job in &j.waiting {
                job.ticket.cancel();
            }
            j.waiting.clear();
        }
        self.shared.wake.notify_all();
    }
}

/// Run `f` on a thread of its own (on the web, which has no threads: now,
/// on the calling thread).
pub fn detached(f: impl FnOnce() + Send + 'static) {
    if cfg!(target_arch = "wasm32") {
        f();
    } else {
        std::thread::spawn(f);
    }
}
