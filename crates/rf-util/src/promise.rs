//! A value that comes later: [`Promise`] (the web's `Promise`, a Rust
//! `Future`) and the [`Resolver`] that gives it.
//!
//! - `let (promise, resolver) = Promise::new();` then `resolver.resolve(v)`
//!   from any thread. A resolver dropped without a value ends the promise
//!   with [`CancelReason::Gone`].
//! - `promise.await` in any executor (renderfi's `UiExecutor` runs it on the
//!   UI thread), `promise.try_take()` once per frame, or `promise.wait()`
//!   on a worker thread.
//! - [`spawn_blocking`] runs slow work (a file, a parse, a computation) on
//!   a worker thread and gives its result as a promise. The work gets a
//!   [`CancelToken`] to check; when the token ends first, the promise ends
//!   at once with the reason.

use crate::cancel::{CancelReason, CancelToken, Listener};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Waker};

struct Slot<T> {
    state: Mutex<SlotState<T>>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    cond: Condvar,
}

struct SlotState<T> {
    value: Option<Result<T, CancelReason>>,
    /// The promise gave its value.
    taken: bool,
    waker: Option<Waker>,
}

impl<T> Slot<T> {
    fn lock(&self) -> std::sync::MutexGuard<'_, SlotState<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The first value counts.
    fn settle(&self, v: Result<T, CancelReason>) -> bool {
        let w = {
            let mut s = self.lock();
            if s.value.is_some() || s.taken {
                return false;
            }
            s.value = Some(v);
            s.waker.take()
        };
        self.cond.notify_all();
        if let Some(w) = w {
            w.wake();
        }
        true
    }
}

/// A value that comes later. See the module docs.
#[must_use = "a promise does nothing unless it is awaited or polled"]
pub struct Promise<T> {
    slot: Arc<Slot<T>>,
    /// Ends the promise when its token ends ([`Promise::with_signal`]); the
    /// token is kept alive with it.
    _listener: Option<(CancelToken, Listener)>,
}

/// The side that gives a [`Promise`] its value. `Send` when `T` is.
pub struct Resolver<T> {
    slot: Arc<Slot<T>>,
}

impl<T> Promise<T> {
    /// A promise and its resolver.
    pub fn new() -> (Promise<T>, Resolver<T>) {
        let slot = Arc::new(Slot { state: Mutex::new(SlotState { value: None, taken: false, waker: None }), cond: Condvar::new() });
        (Promise { slot: slot.clone(), _listener: None }, Resolver { slot })
    }

    /// A promise that has its value already.
    pub fn ready(v: T) -> Promise<T> {
        let (p, r) = Promise::new();
        r.resolve(v);
        p
    }

    /// True when [`Promise::try_take`] has an answer.
    pub fn is_ready(&self) -> bool {
        let s = self.slot.lock();
        s.value.is_some() || s.taken
    }

    /// The answer if it is there, without waiting.
    pub fn try_take(&mut self) -> Option<Result<T, CancelReason>> {
        let mut s = self.slot.lock();
        let v = s.value.take()?;
        s.taken = true;
        Some(v)
    }

    /// Block this thread until the answer is there. Not on the UI thread
    /// and not on the web (a browser cannot wait).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait(self) -> Result<T, CancelReason> {
        let mut s = self.slot.lock();
        loop {
            if let Some(v) = s.value.take() {
                s.taken = true;
                return v;
            }
            s = self.slot.cond.wait(s).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl<T: Send + 'static> Promise<T> {
    /// The promise ends with the token's reason when the token ends first.
    pub fn with_signal(mut self, signal: &CancelToken) -> Promise<T> {
        let slot = self.slot.clone();
        let l = signal.on_cancel(move |r| {
            slot.settle(Err(r));
        });
        self._listener = Some((signal.clone(), l));
        self
    }
}

impl<T> Resolver<T> {
    /// Give the value. False when the promise ended already (a token
    /// cancelled it).
    pub fn resolve(self, v: T) -> bool {
        self.slot.settle(Ok(v))
    }

    /// End the promise with a reason instead of a value.
    pub fn reject(self, reason: CancelReason) -> bool {
        self.slot.settle(Err(reason))
    }

    /// True when the promise ended already (a token cancelled it): the
    /// work can stop.
    pub fn is_settled(&self) -> bool {
        let s = self.slot.lock();
        s.value.is_some() || s.taken
    }
}

impl<T> Drop for Resolver<T> {
    fn drop(&mut self) {
        // a resolver that never gave a value: the promise ends
        self.slot.settle(Err(CancelReason::Gone));
    }
}

impl<T> Future for Promise<T> {
    type Output = Result<T, CancelReason>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context) -> Poll<Self::Output> {
        let mut s = self.slot.lock();
        if let Some(v) = s.value.take() {
            s.taken = true;
            return Poll::Ready(v);
        }
        if s.taken {
            return Poll::Ready(Err(CancelReason::Gone));
        }
        s.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl<T> Unpin for Promise<T> {}

impl<T> std::fmt::Debug for Promise<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Promise").field("ready", &self.is_ready()).finish()
    }
}

/// Run `work` on a worker thread; its result comes as a promise. `work`
/// gets `signal` to check now and then (`signal.check()?`). When `signal`
/// ends before the work, the promise ends at once with the reason, and the
/// work's result is dropped. The web has no threads: there `work` runs now.
pub fn spawn_blocking<T: Send + 'static>(signal: &CancelToken, work: impl FnOnce(&CancelToken) -> T + Send + 'static) -> Promise<T> {
    let (p, r) = Promise::new();
    let p = p.with_signal(signal);
    let token = signal.clone();
    let job = move || {
        if token.is_cancelled() {
            return;
        }
        let v = work(&token);
        r.resolve(v);
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        static WORKERS: crate::pool::Pool = crate::pool::Pool::new("rf-blocking", 4);
        WORKERS.run(job);
    }
    #[cfg(target_arch = "wasm32")]
    job();
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_resolved_promise_gives_its_value_once() {
        let (mut p, r) = Promise::<u32>::new();
        assert!(p.try_take().is_none() && !p.is_ready());
        std::thread::spawn(move || r.resolve(7)).join().unwrap();
        assert!(p.is_ready());
        assert_eq!(p.try_take(), Some(Ok(7)));
        assert_eq!(p.try_take(), None);
    }

    #[test]
    fn a_dropped_resolver_ends_the_promise() {
        let (p, r) = Promise::<u32>::new();
        drop(r);
        assert_eq!(p.wait(), Err(CancelReason::Gone));
    }

    #[test]
    fn blocking_work_runs_on_a_worker_and_a_token_stops_it() {
        let main = std::thread::current().id();
        let p = spawn_blocking(&CancelToken::new(), move |_| std::thread::current().id() != main);
        assert_eq!(p.wait(), Ok(true));
        // cancelled while it runs: the promise ends at once
        let token = CancelToken::new();
        let (tx, rx) = std::sync::mpsc::channel();
        let p = spawn_blocking(&token, move |t| {
            tx.send(()).unwrap();
            while !t.is_cancelled() {
                std::thread::sleep(Duration::from_millis(1));
            }
            1
        });
        rx.recv().unwrap();
        token.cancel();
        assert_eq!(p.wait(), Err(CancelReason::Cancelled));
        // with a time limit
        let p = spawn_blocking(&CancelToken::with_timeout(Duration::from_millis(10)), |t| {
            while t.check().is_ok() {
                std::thread::sleep(Duration::from_millis(1));
            }
            2
        });
        assert_eq!(p.wait(), Err(CancelReason::Timeout));
    }
}
