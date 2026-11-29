//! Running futures without a runtime: [`UiExecutor`] on the UI thread and
//! [`block_on`] for tools and tests.

use rf_util::cancel::CancelToken;
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};

/// A task; None: it was stopped by its cancel token and gives no message.
type Task<M> = Pin<Box<dyn Future<Output = Option<M>>>>;

/// The tasks that can go on, and how to wake the event loop for them.
struct Ready {
    ids: Mutex<Vec<u64>>,
    notify: Box<dyn Fn() + Send + Sync>,
}

/// The waker of one task: it puts the task on the ready list and wakes the
/// loop. Any thread may call it.
struct TaskWaker {
    id: u64,
    ready: Arc<Ready>,
}

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        let first = {
            let mut ids = self.ready.ids.lock().unwrap_or_else(|e| e.into_inner());
            let first = ids.is_empty();
            if !ids.contains(&self.id) {
                ids.push(self.id);
            }
            first
        };
        // one wake per batch: the loop runs every ready task anyway
        if first {
            (self.ready.notify)();
        }
    }
}

/// The number of a task of a [`UiExecutor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TaskId(u64);

/// A tiny executor for the UI thread. Tasks are futures that may hold
/// things that are not `Send` (they never leave this thread); each one ends
/// with a message `M` for the app.
///
/// When a task can go on (a request it waits for finished), the wake
/// callback runs, on whatever thread that happened. Give it the event
/// loop's waker (`rf_platform::Waker::wake`; on the web the same). The
/// loop then calls [`UiExecutor::run`] once per turn and handles the
/// messages of the tasks that ended, with full access to the UI.
///
/// No work runs here that could block: requests run on worker threads or
/// in the OS stack, and the futures only wait for them.
pub struct UiExecutor<M: 'static = ()> {
    tasks: RefCell<HashMap<u64, Task<M>>>,
    next: std::cell::Cell<u64>,
    ready: Arc<Ready>,
}

impl<M: 'static> UiExecutor<M> {
    /// `wake` is called from any thread when a task can go on.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> UiExecutor<M> {
        UiExecutor { tasks: RefCell::new(HashMap::new()), next: std::cell::Cell::new(1), ready: Arc::new(Ready { ids: Mutex::new(Vec::new()), notify: Box::new(wake) }) }
    }

    /// Start a task. It first runs at the next [`UiExecutor::run`].
    pub fn spawn(&self, task: impl Future<Output = M> + 'static) -> TaskId {
        self.start(Box::pin(async move { Some(task.await) }))
    }

    /// Start a task that stops when `signal` ends: it is dropped (with the
    /// requests it waits for, which are cancelled) and gives no message.
    /// Give it the token of the screen or the node the work is for
    /// (`ui.scope(node)`, a route's token), and leaving the screen stops it.
    pub fn spawn_in(&self, signal: &CancelToken, task: impl Future<Output = M> + 'static) -> TaskId {
        let run = signal.run(task);
        self.start(Box::pin(async move { run.await.ok() }))
    }

    fn start(&self, task: Task<M>) -> TaskId {
        let id = self.next.get();
        self.next.set(id + 1);
        self.tasks.borrow_mut().insert(id, task);
        Arc::new(TaskWaker { id, ready: self.ready.clone() }).wake();
        TaskId(id)
    }

    /// Drop a task. Requests it waits for are cancelled (their handles are
    /// dropped with it).
    pub fn cancel(&self, task: TaskId) -> bool {
        let gone = self.tasks.borrow_mut().remove(&task.0);
        gone.is_some()
    }

    /// Run every task that can go on; returns the messages of the tasks
    /// that ended. Call it once per turn of the event loop. A task that
    /// wakes itself while it runs goes on at the next call, so this never
    /// spins.
    pub fn run(&self) -> Vec<M> {
        let ids = std::mem::take(&mut *self.ready.ids.lock().unwrap_or_else(|e| e.into_inner()));
        let mut done = Vec::new();
        for id in ids {
            // out of the map while it runs: a task may spawn or cancel others
            let Some(mut task) = self.tasks.borrow_mut().remove(&id) else { continue };
            let waker = Waker::from(Arc::new(TaskWaker { id, ready: self.ready.clone() }));
            match task.as_mut().poll(&mut Context::from_waker(&waker)) {
                Poll::Ready(m) => done.extend(m),
                Poll::Pending => {
                    self.tasks.borrow_mut().insert(id, task);
                }
            }
        }
        done
    }

    /// How many tasks have not ended.
    pub fn len(&self) -> usize {
        self.tasks.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.tasks.borrow().is_empty()
    }

    /// True when a task waits to run ([`UiExecutor::run`] has work).
    pub fn has_ready(&self) -> bool {
        !self.ready.ids.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
    }
}

impl<M> std::fmt::Debug for UiExecutor<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("UiExecutor").field("tasks", &self.tasks.borrow().len()).finish()
    }
}

/// Runs a future to its end on this thread, sleeping while it waits. For
/// tools, tests and worker threads; never on the UI thread, and not on the
/// web (a browser never lets a program wait).
#[cfg(not(target_arch = "wasm32"))]
pub fn block_on<F: Future>(fut: F) -> F::Output {
    struct Unpark(std::thread::Thread, std::sync::atomic::AtomicBool);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.wake_by_ref();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.1.store(true, std::sync::atomic::Ordering::Release);
            self.0.unpark();
        }
    }
    let unpark = Arc::new(Unpark(std::thread::current(), std::sync::atomic::AtomicBool::new(false)));
    let waker = Waker::from(unpark.clone());
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(fut);
    loop {
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return v;
        }
        while !unpark.1.swap(false, std::sync::atomic::Ordering::Acquire) {
            std::thread::park();
        }
    }
}

/// On the web there is no blocking: this polls once and panics when the
/// future is not ready (mock transports answer at once, so tests work).
#[cfg(target_arch = "wasm32")]
pub fn block_on<F: Future>(fut: F) -> F::Output {
    let mut fut = std::pin::pin!(fut);
    match fut.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("rf_net::block_on: a browser cannot wait; use UiExecutor"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A future that is ready after `n` polls and wakes itself in between.
    struct Steps(u32);
    impl Future for Steps {
        type Output = u32;
        fn poll(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<u32> {
            if self.0 == 0 {
                return Poll::Ready(7);
            }
            self.0 -= 1;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }

    #[test]
    fn tasks_run_when_woken_and_the_loop_is_told() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        let exec: UiExecutor<u32> = UiExecutor::new(move || {
            w.fetch_add(1, Ordering::Relaxed);
        });
        exec.spawn(Steps(2));
        let b = exec.spawn(async { 1 });
        assert!(wakes.load(Ordering::Relaxed) >= 1);
        let mut out = exec.run();
        assert_eq!(out, [1]);
        assert!(!exec.cancel(b));
        out.extend(exec.run());
        out.extend(exec.run());
        assert_eq!(out, [1, 7]);
        assert!(exec.is_empty() && !exec.has_ready());
    }

    // region: spawn-in
    #[test]
    fn a_cancelled_token_drops_its_tasks_without_a_message() {
        let exec: UiExecutor<u32> = UiExecutor::new(|| {});
        let screen = CancelToken::new();
        let shared = crate::fetch::Shared::new(None);
        let fetch = crate::Fetch::new(shared.clone());
        exec.spawn_in(&screen, async move { fetch.await.map(|_| 1).unwrap_or(2) });
        exec.spawn_in(&screen.child(), std::future::pending::<u32>());
        exec.spawn(async { 3 });
        assert_eq!(exec.run(), [3]);
        assert_eq!(exec.len(), 2);
        // leaving the screen: both tasks go, and the request with them
        screen.cancel();
        assert!(exec.has_ready());
        assert!(exec.run().is_empty());
        assert!(exec.is_empty());
        assert!(shared.is_cancelled());
    }
    // endregion

    #[test]
    fn block_on_waits_for_other_threads() {
        let (tx, rx) = std::sync::mpsc::channel::<u32>();
        let shared = crate::fetch::Shared::new(None);
        let s2 = shared.clone();
        std::thread::spawn(move || {
            let v = rx.recv().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
            s2.finish(Err(crate::Error::Protocol(v.to_string())));
        });
        tx.send(5).unwrap();
        let r = block_on(crate::Fetch::new(shared));
        assert_eq!(r.unwrap_err(), crate::Error::Protocol("5".into()));
    }
}
