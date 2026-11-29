//! A few worker threads that share one queue of jobs, first in first
//! out. The threads start with the first job and end when the pool is
//! dropped. Used for blocking network requests (renderfi's asset loader,
//! rf-net).

use std::sync::{Arc, Mutex, mpsc};

type Task = Box<dyn FnOnce() + Send>;

// (the web has no threads: there a job runs at once)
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
