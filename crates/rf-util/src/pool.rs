//! Worker threads that share one queue of jobs, first in first out. A
//! thread starts when a job comes and no thread is free, up to the limit
//! of the pool. A thread with no work for a while ends, and all end when
//! the pool is dropped: an idle app has no worker threads. Used for
//! blocking network requests (renderfi's asset loader, rf-net).
//!
//! A test can hold the jobs of its thread and run them on its own clock
//! ([`crate::background::Hold`]).

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

type Task = Box<dyn FnOnce() + Send>;

/// How long a worker waits for a job before it ends.
const IDLE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct State {
    jobs: VecDeque<Task>,
    /// Worker threads that live.
    threads: usize,
    /// Worker threads that wait for a job.
    idle: usize,
    /// The pool is gone: workers end when the queue is empty.
    closed: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

// (the web has no threads: there a job runs at once)
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub struct Pool {
    name: &'static str,
    threads: usize,
    shared: Mutex<Option<Arc<Shared>>>,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
impl Pool {
    /// `threads`: how many workers at most (at least 1).
    pub const fn new(name: &'static str, threads: usize) -> Pool {
        Pool { name, threads, shared: Mutex::new(None) }
    }

    /// Run `f` on a worker thread. The web has no threads: there `f` runs
    /// now, on the calling thread. While the calling thread holds its
    /// background work ([`crate::background::Hold`], in a test), `f` waits
    /// there and runs when the test says so.
    pub fn run(&self, f: impl FnOnce() + Send + 'static) {
        if cfg!(target_arch = "wasm32") {
            return f();
        }
        let f = match crate::background::offer(Box::new(f)) {
            Ok(()) => return,
            Err(f) => f,
        };
        let shared = {
            let Ok(mut slot) = self.shared.lock() else { return };
            slot.get_or_insert_with(Arc::default).clone()
        };
        let Ok(mut s) = shared.state.lock() else { return };
        s.jobs.push_back(f);
        // every waiting worker has a job already: one more thread
        let start = s.jobs.len() > s.idle && s.threads < self.threads.max(1);
        if start {
            s.threads += 1;
        }
        let number = s.threads;
        drop(s);
        shared.wake.notify_one();
        if start {
            let worker = shared.clone();
            if std::thread::Builder::new().name(format!("{}-{number}", self.name)).spawn(move || work(&worker)).is_err()
                && let Ok(mut s) = shared.state.lock()
            {
                // the job stays in the queue for the workers that live
                s.threads -= 1;
            }
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        if let Ok(slot) = self.shared.lock()
            && let Some(shared) = slot.as_ref()
        {
            if let Ok(mut s) = shared.state.lock() {
                s.closed = true;
            }
            shared.wake.notify_all();
        }
    }
}

/// One worker: jobs from the queue until there was none for [`IDLE`], or
/// the pool is gone and the queue is empty.
fn work(shared: &Shared) {
    let Ok(mut s) = shared.state.lock() else { return };
    loop {
        if let Some(task) = s.jobs.pop_front() {
            drop(s);
            // a job that panics must not take the count of threads with it
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task));
            let Ok(again) = shared.state.lock() else { return };
            s = again;
            continue;
        }
        if s.closed {
            break;
        }
        s.idle += 1;
        let Ok((again, timeout)) = shared.wake.wait_timeout(s, IDLE) else { return };
        s = again;
        s.idle -= 1;
        if timeout.timed_out() && s.jobs.is_empty() {
            break;
        }
    }
    s.threads -= 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    #[test]
    fn jobs_run_and_threads_stay_under_the_limit() {
        let pool = Pool::new("test-pool", 3);
        let (tx, rx) = mpsc::channel();
        let running = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        for i in 0..20 {
            let (tx, running, most) = (tx.clone(), running.clone(), most.clone());
            pool.run(move || {
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(5));
                running.fetch_sub(1, Ordering::SeqCst);
                let _ = tx.send(i);
            });
        }
        let mut got: Vec<i32> = (0..20).map(|_| rx.recv_timeout(Duration::from_secs(10)).unwrap()).collect();
        got.sort();
        assert_eq!(got, (0..20).collect::<Vec<_>>());
        let most = most.load(Ordering::SeqCst);
        assert!((2..=3).contains(&most), "{most} jobs ran at the same time");
    }

    #[test]
    fn one_job_starts_one_thread() {
        let pool = Pool::new("test-pool", 8);
        let (tx, rx) = mpsc::channel();
        for _ in 0..4 {
            let tx = tx.clone();
            pool.run(move || {
                let _ = tx.send(std::thread::current().name().map(str::to_string));
            });
            // the job is done before the next one comes: the same thread
            let name = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(name.as_deref(), Some("test-pool-1"));
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
