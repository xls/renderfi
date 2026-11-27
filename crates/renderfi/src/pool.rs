//! A few worker threads that share one queue of jobs. Image decodes and
//! asset requests (network sources) each use one. The threads start with
//! the first job and end when the pool is dropped.

use std::sync::{Arc, Mutex, mpsc};

type Task = Box<dyn FnOnce() + Send>;

pub struct Pool {
    name: &'static str,
    threads: usize,
    jobs: Mutex<Option<mpsc::Sender<Task>>>,
}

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

/// Run `f` on a thread of its own (on the web, which has no threads: now,
/// on the calling thread).
pub fn detached(f: impl FnOnce() + Send + 'static) {
    if cfg!(target_arch = "wasm32") {
        f();
    } else {
        std::thread::spawn(f);
    }
}
