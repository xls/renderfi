//! Background work on a test's clock.
//!
//! An app gives slow work to worker threads: rf-net's requests,
//! [`crate::promise::spawn_blocking`], renderfi's loads over HTTP (all
//! through [`crate::pool::Pool`]) and rf-store's saves. In a test that is a
//! race: the test reads a value before the fetch came, or a file before
//! the save thread wrote it, and the test passes on a fast machine and
//! fails under load.
//!
//! A [`Hold`] takes the threads out of it. While a `Hold` lives on a
//! thread, every job that this thread gives to a pool waits in the hold,
//! with the time it is due on the test's clock. The test moves the clock
//! ([`Hold::set_now`]) and runs the jobs that are due ([`Hold::run_due`])
//! on its own thread, in the order they were given. So a fetch comes at
//! a known time, on every machine, and a test never sleeps.
//!
//! ```
//! use rf_util::background::Hold;
//! use rf_util::promise::spawn_blocking;
//! use rf_util::CancelToken;
//! use std::time::Duration;
//!
//! let hold = Hold::new();
//! hold.set_latency(Duration::from_millis(300)); // each job takes 300 ms
//! let mut answer = spawn_blocking(&CancelToken::new(), |_| 42);
//! assert_eq!(hold.pending(), 1);
//! hold.set_now(Duration::from_millis(299));
//! hold.run_due();
//! assert!(answer.try_take().is_none()); // not yet
//! hold.set_now(Duration::from_millis(300));
//! hold.run_due();
//! assert_eq!(answer.try_take(), Some(Ok(42)));
//! ```
//!
//! rf-app's test driver (`rf_app::testing`) makes a hold and moves it with
//! its clock. Work that an app starts on a thread of its own
//! (`std::thread::spawn`) is not held: give it to a pool or to
//! `spawn_blocking` instead, and tests get it on their clock.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// A job of a pool.
pub type Job = Box<dyn FnOnce() + Send>;

struct Waiting {
    due: Duration,
    job: Job,
}

#[derive(Default)]
struct State {
    /// The test's clock.
    now: Duration,
    /// How long after it was given a job is due.
    latency: Duration,
    /// Oldest first; `due` never goes down along the queue for jobs of
    /// one latency (a job is put after every job due at its time or before).
    jobs: Vec<Waiting>,
    ran: u64,
}

thread_local! {
    static HOLD: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
}

/// Holds the background work of this thread for the test (see the module
/// text). One per thread at a time; dropping it lets the work go to the
/// threads again. Jobs that still wait when it is dropped never run.
pub struct Hold {
    state: Rc<RefCell<State>>,
}

impl Hold {
    /// Holds this thread's background work from now on. Panics when the
    /// thread has a hold already.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Hold {
        let state = Rc::new(RefCell::new(State::default()));
        HOLD.with(|h| {
            let mut h = h.borrow_mut();
            assert!(h.is_none(), "this thread holds its background work already (one rf_util::background::Hold per thread)");
            *h = Some(state.clone());
        });
        Hold { state }
    }

    /// The test's clock: jobs due at or before `now` run at the next
    /// [`Hold::run_due`].
    pub fn set_now(&self, now: Duration) {
        self.state.borrow_mut().now = now;
    }

    pub fn now(&self) -> Duration {
        self.state.borrow().now
    }

    /// Each job given from now on is due this long after it was given: the
    /// time a request or a save takes. 0 at first: a job is due at once
    /// (it runs at the next [`Hold::run_due`]).
    pub fn set_latency(&self, latency: Duration) {
        self.state.borrow_mut().latency = latency;
    }

    pub fn latency(&self) -> Duration {
        self.state.borrow().latency
    }

    /// Jobs that wait.
    pub fn pending(&self) -> usize {
        self.state.borrow().jobs.len()
    }

    /// When the next job is due, on the test's clock.
    pub fn next_due(&self) -> Option<Duration> {
        self.state.borrow().jobs.iter().map(|w| w.due).min()
    }

    /// Jobs run so far.
    pub fn ran(&self) -> u64 {
        self.state.borrow().ran
    }

    /// Runs the jobs that are due, on this thread, oldest first. A job that
    /// gives more work (a redirect, a save after a load) adds it to the
    /// hold; it runs in this call when it is due now too. Returns how many
    /// ran.
    pub fn run_due(&self) -> usize {
        self.run(false)
    }

    /// Runs every job, due or not, and the work they give, until none
    /// waits. Returns how many ran.
    pub fn run_all(&self) -> usize {
        self.run(true)
    }

    fn run(&self, all: bool) -> usize {
        let mut n = 0;
        loop {
            let job = {
                let mut s = self.state.borrow_mut();
                let now = s.now;
                // the first one in the queue that is due
                let Some(i) = s.jobs.iter().position(|w| all || w.due <= now) else { break };
                s.ran += 1;
                s.jobs.remove(i).job
            };
            // (not borrowed while it runs: it may give more work)
            job();
            n += 1;
        }
        n
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        HOLD.with(|h| {
            let mut h = h.borrow_mut();
            if h.as_ref().is_some_and(|s| Rc::ptr_eq(s, &self.state)) {
                *h = None;
            }
        });
    }
}

/// True while this thread holds its background work ([`Hold`]).
pub fn is_held() -> bool {
    HOLD.with(|h| h.borrow().is_some())
}

/// A pool's way in: the job waits in this thread's hold when there is one
/// (`Ok`); else it comes back (`Err`) and the pool runs it on a thread.
pub fn offer(job: Job) -> Result<(), Job> {
    HOLD.with(|h| {
        let h = h.borrow();
        let Some(state) = h.as_ref() else { return Err(job) };
        let mut s = state.borrow_mut();
        let due = s.now + s.latency;
        let at = s.jobs.partition_point(|w| w.due <= due);
        s.jobs.insert(at, Waiting { due, job });
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    #[test]
    fn held_jobs_run_on_the_test_clock_in_order() {
        let hold = Hold::new();
        let log = Arc::new(Mutex::new(Vec::new()));
        let pool = crate::pool::Pool::new("test-held", 4);
        for i in 0..3 {
            let log = log.clone();
            pool.run(move || log.lock().unwrap().push((i, std::thread::current().name().map(str::to_string))));
        }
        hold.set_latency(Duration::from_millis(50));
        let late = log.clone();
        pool.run(move || late.lock().unwrap().push((9, None)));
        assert_eq!(hold.pending(), 4);
        assert!(log.lock().unwrap().is_empty(), "nothing runs before the test says so");
        assert_eq!(hold.run_due(), 3);
        // on the test's own thread, in the order they were given
        let me = std::thread::current().name().map(str::to_string);
        assert_eq!(*log.lock().unwrap(), vec![(0, me.clone()), (1, me.clone()), (2, me)]);
        assert_eq!(hold.next_due(), Some(Duration::from_millis(50)));
        hold.set_now(Duration::from_millis(50));
        assert_eq!(hold.run_due(), 1);
        assert_eq!(hold.pending(), 0);
    }

    #[test]
    fn work_given_by_a_job_runs_in_the_same_call() {
        let hold = Hold::new();
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let pool = Arc::new(crate::pool::Pool::new("test-held", 2));
        let p = pool.clone();
        pool.run(move || {
            c.fetch_add(1, Ordering::SeqCst);
            let c = c.clone();
            p.run(move || {
                c.fetch_add(10, Ordering::SeqCst);
            });
        });
        assert_eq!(hold.run_due(), 2);
        assert_eq!(count.load(Ordering::SeqCst), 11);
    }

    #[test]
    fn without_a_hold_the_threads_run_it() {
        assert!(!is_held());
        let (tx, rx) = std::sync::mpsc::channel();
        crate::pool::Pool::new("test-free", 1).run(move || tx.send(7).unwrap());
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(7));
        let hold = Hold::new();
        assert!(is_held());
        drop(hold);
        assert!(!is_held());
    }
}
