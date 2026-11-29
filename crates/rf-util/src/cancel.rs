//! Cancel tokens: the web's `AbortController` and `AbortSignal` in one type.
//!
//! A [`CancelToken`] is a flag that many pieces of work watch. Cancel it
//! once and every request, task and child token that watches it stops.
//!
//! - `token.cancel()` is `controller.abort()`.
//! - `CancelToken::with_timeout(d)` is `AbortSignal.timeout(ms)`: it cancels
//!   itself with [`CancelReason::Timeout`].
//! - `token.child()` is a token that ends with its parent (a group in a
//!   group). `CancelToken::any(&[a, b])` is `AbortSignal.any([a, b])`.
//! - `token.on_cancel(f)` is `signal.addEventListener("abort", f)`; the
//!   returned [`Listener`] removes it when dropped.
//! - `token.cancelled().await` waits for it, and `token.run(fut).await`
//!   gives the future's output, or the reason when the token ends first.
//!
//! A token is `Clone + Send + Sync`: clones are the same token. Cancelling
//! is cheap and runs the listeners on the thread that cancels. A token
//! that nobody cancels costs one allocation and nothing per frame.
//!
//! Timeouts: on native systems one shared timer thread (started by the
//! first timeout) cancels the token when the time is up. The web has no
//! threads: there the token checks its time when it is asked
//! ([`CancelToken::is_cancelled`]), and the listeners run then.

use crate::time::Instant;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

/// Why a token was cancelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CancelReason {
    /// [`CancelToken::cancel`]: the app or the user stopped it (an
    /// `AbortError` on the web).
    Cancelled,
    /// The time limit of [`CancelToken::with_timeout`] passed (a
    /// `TimeoutError` on the web).
    Timeout,
    /// The owner went away: the UI node or the route the work belonged to
    /// was removed, or the side that should give a result was dropped.
    Gone,
}

impl CancelReason {
    fn code(self) -> u8 {
        match self {
            CancelReason::Cancelled => 1,
            CancelReason::Timeout => 2,
            CancelReason::Gone => 3,
        }
    }

    fn from_code(c: u8) -> Option<CancelReason> {
        match c {
            1 => Some(CancelReason::Cancelled),
            2 => Some(CancelReason::Timeout),
            3 => Some(CancelReason::Gone),
            _ => None,
        }
    }
}

impl std::fmt::Display for CancelReason {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            CancelReason::Cancelled => "cancelled",
            CancelReason::Timeout => "timed out",
            CancelReason::Gone => "its owner went away",
        })
    }
}

impl std::error::Error for CancelReason {}

type Callback = Box<dyn FnOnce(CancelReason) + Send>;

#[derive(Default)]
struct Listeners {
    next: u64,
    list: Vec<(u64, Callback)>,
}

struct Inner {
    /// 0: live; else the code of the reason.
    state: AtomicU8,
    listeners: Mutex<Listeners>,
    /// The tokens this one listens to (children, `any`), with the id of the
    /// listener there: removed when this token goes, so a long-lived parent
    /// does not collect the listeners of dead children.
    parents: Mutex<Vec<(Arc<Inner>, u64)>>,
    deadline: Option<Instant>,
}

impl Inner {
    fn new(deadline: Option<Instant>) -> Arc<Inner> {
        Arc::new(Inner { state: AtomicU8::new(0), listeners: Mutex::new(Listeners::default()), parents: Mutex::new(Vec::new()), deadline })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Listeners> {
        self.listeners.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn reason(&self) -> Option<CancelReason> {
        CancelReason::from_code(self.state.load(Ordering::Acquire))
    }

    fn cancel(&self, reason: CancelReason) -> bool {
        if self.state.compare_exchange(0, reason.code(), Ordering::AcqRel, Ordering::Acquire).is_err() {
            return false;
        }
        let list = std::mem::take(&mut self.lock().list);
        for (_, f) in list {
            f(reason);
        }
        // the parents need not call us any more
        let parents = std::mem::take(&mut *self.parents.lock().unwrap_or_else(|e| e.into_inner()));
        for (p, id) in parents {
            p.remove(id);
        }
        true
    }

    fn remove(&self, id: u64) {
        self.lock().list.retain(|(i, _)| *i != id);
    }

    /// Add a listener; None when the token ended already.
    fn listen(&self, f: Callback) -> Result<u64, (Callback, CancelReason)> {
        let mut l = self.lock();
        // checked under the lock: `cancel` takes the list under it too
        if let Some(r) = self.reason() {
            return Err((f, r));
        }
        l.next += 1;
        let id = l.next;
        l.list.push((id, f));
        Ok(id)
    }

    /// The deadline passed: cancel now (the web, and a late timer thread).
    fn check_deadline(&self) {
        if let Some(d) = self.deadline
            && self.state.load(Ordering::Acquire) == 0
            && Instant::now() >= d
        {
            self.cancel(CancelReason::Timeout);
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        let parents = std::mem::take(self.parents.get_mut().unwrap_or_else(|e| e.into_inner()));
        for (p, id) in parents {
            p.remove(id);
        }
    }
}

/// A flag that work watches to know when to stop. See the module docs.
#[derive(Clone)]
pub struct CancelToken(Arc<Inner>);

impl Default for CancelToken {
    fn default() -> Self {
        CancelToken::new()
    }
}

impl std::fmt::Debug for CancelToken {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("CancelToken").field("reason", &self.0.reason()).finish()
    }
}

impl PartialEq for CancelToken {
    /// Clones of one token are equal.
    fn eq(&self, other: &CancelToken) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl CancelToken {
    /// A live token.
    pub fn new() -> CancelToken {
        CancelToken(Inner::new(None))
    }

    /// A token that cancels itself with [`CancelReason::Timeout`] after
    /// `limit` (`AbortSignal.timeout`).
    pub fn with_timeout(limit: Duration) -> CancelToken {
        let t = CancelToken(Inner::new(Instant::now().checked_add(limit)));
        timer::add(&t.0);
        t
    }

    /// A token that ends when this one ends (with the same reason), and can
    /// also be cancelled alone. Use it for a part of a bigger job: a route
    /// inside the app, a request inside a route.
    pub fn child(&self) -> CancelToken {
        CancelToken::any(std::slice::from_ref(self))
    }

    /// A child with its own time limit as well.
    pub fn child_with_timeout(&self, limit: Duration) -> CancelToken {
        let t = CancelToken::with_timeout(limit);
        t.follow(self);
        t
    }

    /// A token that ends as soon as one of `tokens` ends
    /// (`AbortSignal.any`).
    pub fn any(tokens: &[CancelToken]) -> CancelToken {
        let t = CancelToken::new();
        for p in tokens {
            t.follow(p);
        }
        t
    }

    /// End this token when `parent` ends.
    fn follow(&self, parent: &CancelToken) {
        let weak: Weak<Inner> = Arc::downgrade(&self.0);
        let f: Callback = Box::new(move |r| {
            if let Some(me) = weak.upgrade() {
                me.cancel(r);
            }
        });
        match parent.0.listen(f) {
            Ok(id) => self.0.parents.lock().unwrap_or_else(|e| e.into_inner()).push((parent.0.clone(), id)),
            Err((_, r)) => {
                self.0.cancel(r);
            }
        }
    }

    /// Cancel with [`CancelReason::Cancelled`]. False when it had ended.
    pub fn cancel(&self) -> bool {
        self.0.cancel(CancelReason::Cancelled)
    }

    /// Cancel with this reason. The first reason stays.
    pub fn cancel_with(&self, reason: CancelReason) -> bool {
        self.0.cancel(reason)
    }

    /// True once the token ended (`signal.aborted`).
    pub fn is_cancelled(&self) -> bool {
        self.reason().is_some()
    }

    /// Why it ended (`signal.reason`), or None while it is live.
    pub fn reason(&self) -> Option<CancelReason> {
        if let Some(r) = self.0.reason() {
            return Some(r);
        }
        self.0.check_deadline();
        self.0.reason()
    }

    /// Err with the reason when the token ended (`signal.throwIfAborted()`).
    pub fn check(&self) -> Result<(), CancelReason> {
        match self.reason() {
            Some(r) => Err(r),
            None => Ok(()),
        }
    }

    /// Run `f` once when the token ends, on the thread that cancels it; at
    /// once when it ended already. Dropping the [`Listener`] removes `f`.
    #[must_use = "dropping the Listener removes the callback"]
    pub fn on_cancel(&self, f: impl FnOnce(CancelReason) + Send + 'static) -> Listener {
        self.0.check_deadline();
        match self.0.listen(Box::new(f)) {
            Ok(id) => Listener { token: Arc::downgrade(&self.0), id },
            Err((f, r)) => {
                f(r);
                Listener { token: Weak::new(), id: 0 }
            }
        }
    }

    /// A future that is ready when the token ends; it gives the reason.
    pub fn cancelled(&self) -> Cancelled {
        Cancelled { token: self.clone(), waker: Arc::new(Mutex::new(None)), listener: None }
    }

    /// Run `fut` until it ends or the token ends, whichever is first: Err
    /// with the reason when the token was first. The future is dropped
    /// then (a request it waits for is cancelled with it).
    pub fn run<F: Future>(&self, fut: F) -> Abortable<F> {
        Abortable { fut, cancelled: self.cancelled() }
    }
}

/// A callback of [`CancelToken::on_cancel`]; dropping it removes the
/// callback. [`Listener::keep`] keeps it for as long as the token lives.
pub struct Listener {
    token: Weak<Inner>,
    id: u64,
}

impl Listener {
    /// Keep the callback until the token ends or goes.
    pub fn keep(mut self) {
        self.token = Weak::new();
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(t) = self.token.upgrade() {
            t.remove(self.id);
        }
    }
}

impl std::fmt::Debug for Listener {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Listener")
    }
}

/// The future of [`CancelToken::cancelled`].
pub struct Cancelled {
    token: CancelToken,
    waker: Arc<Mutex<Option<Waker>>>,
    listener: Option<Listener>,
}

impl Future for Cancelled {
    type Output = CancelReason;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<CancelReason> {
        if let Some(r) = self.token.reason() {
            return Poll::Ready(r);
        }
        *self.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(cx.waker().clone());
        if self.listener.is_none() {
            let w = self.waker.clone();
            let l = self.token.on_cancel(move |_| {
                if let Some(w) = w.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    w.wake();
                }
            });
            self.listener = Some(l);
        }
        // it may have ended between the check and the listener
        match self.token.reason() {
            Some(r) => Poll::Ready(r),
            None => Poll::Pending,
        }
    }
}

impl Unpin for Cancelled {}

/// The future of [`CancelToken::run`].
pub struct Abortable<F> {
    fut: F,
    cancelled: Cancelled,
}

impl<F: Future> Future for Abortable<F> {
    type Output = Result<F::Output, CancelReason>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context) -> Poll<Self::Output> {
        // SAFETY: `fut` is structurally pinned: it is never moved out of
        // `self`; `cancelled` is Unpin.
        let this = unsafe { self.get_unchecked_mut() };
        if let Poll::Ready(r) = Pin::new(&mut this.cancelled).poll(cx) {
            return Poll::Ready(Err(r));
        }
        let fut = unsafe { Pin::new_unchecked(&mut this.fut) };
        fut.poll(cx).map(Ok)
    }
}

/// The timer thread of [`CancelToken::with_timeout`] (native only).
mod timer {
    use super::Inner;
    use std::sync::Arc;

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn add(token: &Arc<Inner>) {
        use crate::time::Instant;
        use std::sync::{Condvar, Mutex, OnceLock, Weak};
        type Waiting = Mutex<Vec<(Instant, Weak<Inner>)>>;
        static TIMER: OnceLock<Arc<(Waiting, Condvar)>> = OnceLock::new();
        let Some(deadline) = token.deadline else { return };
        let t = TIMER.get_or_init(|| {
            let t: Arc<(Waiting, Condvar)> = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
            let t2 = t.clone();
            let started = std::thread::Builder::new().name("rf-cancel-timer".into()).spawn(move || {
                let (list, cond) = &*t2;
                let mut l = list.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    let now = Instant::now();
                    let mut due = Vec::new();
                    l.retain(|(d, w)| {
                        if w.strong_count() == 0 {
                            return false;
                        }
                        if *d <= now {
                            due.push(w.clone());
                            return false;
                        }
                        true
                    });
                    if !due.is_empty() {
                        drop(l);
                        for w in due {
                            if let Some(i) = w.upgrade() {
                                i.check_deadline();
                            }
                        }
                        l = list.lock().unwrap_or_else(|e| e.into_inner());
                        continue;
                    }
                    l = match l.iter().map(|(d, _)| *d).min() {
                        Some(next) => cond.wait_timeout(l, next.saturating_duration_since(now)).unwrap_or_else(|e| e.into_inner()).0,
                        None => cond.wait(l).unwrap_or_else(|e| e.into_inner()),
                    };
                }
            });
            // without a thread the deadline is still checked when asked
            drop(started);
            t
        });
        t.0.lock().unwrap_or_else(|e| e.into_inner()).push((deadline, Arc::downgrade(token)));
        t.1.notify_one();
    }

    /// The web has no threads: the token checks its time when asked.
    #[cfg(target_arch = "wasm32")]
    pub(super) fn add(_token: &Arc<Inner>) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn noop_poll<F: Future + Unpin>(f: &mut F) -> Poll<F::Output> {
        Pin::new(f).poll(&mut Context::from_waker(Waker::noop()))
    }

    #[test]
    fn cancel_runs_listeners_once_and_keeps_the_first_reason() {
        let t = CancelToken::new();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        t.on_cancel(move |r| {
            assert_eq!(r, CancelReason::Cancelled);
            h.fetch_add(1, Ordering::Relaxed);
        })
        .keep();
        let removed = t.on_cancel(|_| panic!("a dropped listener must not run"));
        drop(removed);
        assert!(!t.is_cancelled() && t.check().is_ok());
        assert!(t.clone().cancel());
        assert!(!t.cancel_with(CancelReason::Timeout));
        assert_eq!(t.reason(), Some(CancelReason::Cancelled));
        assert_eq!(hits.load(Ordering::Relaxed), 1);
        // a listener added late runs at once
        let h = hits.clone();
        let _l = t.on_cancel(move |_| {
            h.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(hits.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn children_end_with_their_parent_but_not_the_other_way() {
        let parent = CancelToken::new();
        let a = parent.child();
        let b = parent.child();
        let grandchild = a.child();
        a.cancel();
        assert!(grandchild.is_cancelled() && !parent.is_cancelled() && !b.is_cancelled());
        parent.cancel_with(CancelReason::Gone);
        assert_eq!(b.reason(), Some(CancelReason::Gone));
        // a child of an ended token starts ended
        assert_eq!(parent.child().reason(), Some(CancelReason::Gone));
    }

    #[test]
    fn dead_children_leave_no_listener_behind() {
        let parent = CancelToken::new();
        for _ in 0..100 {
            let c = parent.child();
            drop(c);
        }
        assert_eq!(parent.0.lock().list.len(), 0);
        let x = CancelToken::new();
        let any = CancelToken::any(&[parent.clone(), x.clone()]);
        assert_eq!(parent.0.lock().list.len(), 1);
        x.cancel();
        assert!(any.is_cancelled());
        // the ended token took its listener out of the other parent
        assert_eq!(parent.0.lock().list.len(), 0);
    }

    #[test]
    fn a_timeout_cancels_by_itself() {
        let t = CancelToken::with_timeout(Duration::from_millis(20));
        let child = t.child();
        assert!(!t.is_cancelled());
        let start = Instant::now();
        // the timer thread ends it without anyone asking
        while child.0.reason().is_none() {
            assert!(start.elapsed() < Duration::from_secs(5), "the timer did not fire");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(t.reason(), Some(CancelReason::Timeout));
        assert_eq!(child.reason(), Some(CancelReason::Timeout));
        // a child's own time limit
        let p = CancelToken::new();
        let c = p.child_with_timeout(Duration::ZERO);
        assert_eq!(c.reason(), Some(CancelReason::Timeout));
        assert!(!p.is_cancelled());
    }

    #[test]
    fn futures_wait_for_the_token() {
        let t = CancelToken::new();
        let mut waiting = t.cancelled();
        assert!(noop_poll(&mut waiting).is_pending());
        let mut forever = Box::pin(t.run(std::future::pending::<u32>()));
        assert!(forever.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending());
        let mut quick = Box::pin(t.run(async { 5 }));
        assert_eq!(quick.as_mut().poll(&mut Context::from_waker(Waker::noop())), Poll::Ready(Ok(5)));
        t.cancel();
        assert_eq!(noop_poll(&mut waiting), Poll::Ready(CancelReason::Cancelled));
        assert_eq!(forever.as_mut().poll(&mut Context::from_waker(Waker::noop())), Poll::Ready(Err(CancelReason::Cancelled)));
    }
}
