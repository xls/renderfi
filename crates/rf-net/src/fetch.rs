//! The handle of a running request ([`Fetch`]) and the state it shares
//! with the worker that runs it.

use crate::{Error, Response};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

/// How far a request is. Totals are `None` while they are not known (no
/// `Content-Length`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// Body bytes sent.
    pub sent: u64,
    pub send_total: Option<u64>,
    /// Body bytes received (after decoding, when the OS stack decodes).
    pub received: u64,
    pub receive_total: Option<u64>,
}

/// Bytes of a streamed body that wait for the app. Past this the worker
/// waits until the app read some.
#[cfg(not(target_arch = "wasm32"))]
const MAX_QUEUED: usize = 4 << 20;

/// The state of one request, shared by its handle, its response (when
/// streamed) and the worker.
pub(crate) struct Shared {
    state: Mutex<State>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    cond: Condvar,
    cancel: AtomicBool,
}

#[derive(Default)]
pub(crate) struct State {
    /// What the `Fetch` future gives, when it is there.
    response: Option<Result<Response, Error>>,
    /// The future gave its answer.
    taken: bool,
    /// Pieces of a streamed body.
    chunks: VecDeque<Vec<u8>>,
    queued: usize,
    /// The end of a streamed body, or why it broke.
    end: Option<Result<(), Error>>,
    progress: Progress,
    on_progress: Option<Arc<dyn Fn(Progress) + Send + Sync>>,
    fetch_waker: Option<Waker>,
    chunk_waker: Option<Waker>,
    /// Stops the work in an OS stack that runs on its own (the web).
    on_cancel: Option<Box<dyn FnOnce() + Send>>,
    /// The request's cancel token and its listener there (removed with the
    /// request). The token is kept: a child token lives as long as the
    /// requests that use it.
    signal: Option<(rf_util::cancel::CancelToken, rf_util::cancel::Listener)>,
}

impl Shared {
    pub(crate) fn new(on_progress: Option<Arc<dyn Fn(Progress) + Send + Sync>>) -> Arc<Shared> {
        Arc::new(Shared { state: Mutex::new(State { on_progress, ..State::default() }), cond: Condvar::new(), cancel: AtomicBool::new(false) })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// The answer of the `Fetch` future (the first one counts).
    pub(crate) fn finish(&self, r: Result<Response, Error>) {
        let waker = {
            let mut s = self.lock();
            if s.response.is_some() || s.taken {
                return;
            }
            s.response = Some(r);
            s.fetch_waker.take()
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    /// A piece of a streamed body. Waits while the app is far behind.
    pub(crate) fn push_chunk(&self, data: Vec<u8>) -> Result<(), Error> {
        let mut s = self.lock();
        #[cfg(not(target_arch = "wasm32"))]
        while s.queued > MAX_QUEUED && !self.is_cancelled() {
            s = self.cond.wait(s).unwrap_or_else(|e| e.into_inner());
        }
        if self.is_cancelled() {
            return Err(Error::Cancelled);
        }
        s.queued += data.len();
        s.chunks.push_back(data);
        let w = s.chunk_waker.take();
        drop(s);
        if let Some(w) = w {
            w.wake();
        }
        Ok(())
    }

    /// The end of a streamed body (the first one counts).
    pub(crate) fn end(&self, r: Result<(), Error>) {
        let w = {
            let mut s = self.lock();
            if s.end.is_some() {
                return;
            }
            s.end = Some(r);
            s.chunk_waker.take()
        };
        if let Some(w) = w {
            w.wake();
        }
    }

    pub(crate) fn set_progress(&self, f: impl FnOnce(&mut Progress)) {
        let (p, cb) = {
            let mut s = self.lock();
            f(&mut s.progress);
            (s.progress, s.on_progress.clone())
        };
        if let Some(cb) = cb {
            cb(p);
        }
    }

    pub(crate) fn progress(&self) -> Progress {
        self.lock().progress
    }

    /// Run `f` when the request is cancelled (at once when it was).
    #[allow(dead_code)] // used by the web
    pub(crate) fn on_cancel(&self, f: impl FnOnce() + Send + 'static) {
        if self.is_cancelled() {
            return f();
        }
        self.lock().on_cancel = Some(Box::new(f));
    }

    pub(crate) fn cancel(&self) {
        self.cancel_with(Error::Cancelled);
    }

    /// Stop the request; it ends with `e` (Cancelled, or Timeout for a
    /// token that timed out).
    pub(crate) fn cancel_with(&self, e: Error) {
        if self.cancel.swap(true, Ordering::Relaxed) {
            return;
        }
        let stop = self.lock().on_cancel.take();
        if let Some(stop) = stop {
            stop();
        }
        self.finish(Err(e.clone()));
        self.end(Err(e));
        self.cond.notify_all();
    }

    /// Stop the request when `token` ends.
    pub(crate) fn follow(self: &Arc<Shared>, token: &rf_util::cancel::CancelToken) {
        let weak = Arc::downgrade(self);
        let l = token.on_cancel(move |r| {
            if let Some(s) = weak.upgrade() {
                s.cancel_with(if r == rf_util::cancel::CancelReason::Timeout { Error::Timeout } else { Error::Cancelled });
            }
        });
        self.lock().signal = Some((token.clone(), l));
    }

    fn poll_response(&self, cx: &mut Context) -> Poll<Result<Response, Error>> {
        let mut s = self.lock();
        if let Some(r) = s.response.take() {
            s.taken = true;
            return Poll::Ready(r);
        }
        if s.taken {
            return Poll::Ready(Err(Error::InvalidRequest("the response was taken already".into())));
        }
        s.fetch_waker = Some(cx.waker().clone());
        Poll::Pending
    }

    /// The next piece of a streamed body: `Ok(None)` at the end.
    pub(crate) fn poll_chunk(&self, cx: &mut Context) -> Poll<Result<Option<Vec<u8>>, Error>> {
        let mut s = self.lock();
        if let Some(c) = s.chunks.pop_front() {
            s.queued -= c.len();
            drop(s);
            self.cond.notify_all();
            return Poll::Ready(Ok(Some(c)));
        }
        match &s.end {
            Some(Ok(())) => Poll::Ready(Ok(None)),
            Some(Err(e)) => Poll::Ready(Err(e.clone())),
            None => {
                s.chunk_waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }

    /// True when a streamed body ended (or broke) and every piece was read.
    pub(crate) fn drained(&self) -> bool {
        let s = self.lock();
        s.end.is_some() && s.chunks.is_empty()
    }
}

/// A running request. It is a `Future` of its [`Response`]: `.await` it in
/// any executor (or [`crate::UiExecutor`]), poll it with
/// [`Fetch::try_take`] once per frame, or block with [`Fetch::wait`].
///
/// Dropping it before the answer came cancels the request (call
/// [`Fetch::detach`] to let it run to its end unseen). An HTTP error status
/// is not an error here, as in `fetch`: see [`Response::ok`] and
/// [`Response::error_for_status`].
#[must_use = "a Fetch that is dropped cancels its request"]
pub struct Fetch {
    pub(crate) shared: Arc<Shared>,
    detached: bool,
}

impl Fetch {
    pub(crate) fn new(shared: Arc<Shared>) -> Fetch {
        Fetch { shared, detached: false }
    }

    /// A request that failed before it started.
    pub(crate) fn failed(e: Error) -> Fetch {
        let shared = Shared::new(None);
        shared.finish(Err(e));
        Fetch::new(shared)
    }

    /// A handle that cancels this request from anywhere (another thread, a
    /// Cancel button), like fetch's `AbortController`.
    pub fn abort_handle(&self) -> AbortHandle {
        AbortHandle(self.shared.clone())
    }

    /// Cancel the request: it ends with [`Error::Cancelled`].
    pub fn abort(&self) {
        self.shared.cancel();
    }

    pub fn progress(&self) -> Progress {
        self.shared.progress()
    }

    /// True when the answer is there ([`Fetch::try_take`] gives it).
    pub fn is_ready(&self) -> bool {
        let s = self.shared.lock();
        s.response.is_some() || s.taken
    }

    /// The answer if it is there, without waiting. `None`: not yet.
    pub fn try_take(&mut self) -> Option<Result<Response, Error>> {
        let mut s = self.shared.lock();
        let r = s.response.take()?;
        s.taken = true;
        Some(r)
    }

    /// Blocks this thread until the answer is there. Not on the web (a
    /// browser never lets a program wait) and not on the UI thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait(self) -> Result<Response, Error> {
        crate::block_on(self)
    }

    /// Let the request run to its end without a handle: dropping this does
    /// not cancel it.
    pub fn detach(mut self) {
        self.detached = true;
    }
}

impl Future for Fetch {
    type Output = Result<Response, Error>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context) -> Poll<Self::Output> {
        self.shared.poll_response(cx)
    }
}

impl Drop for Fetch {
    fn drop(&mut self) {
        if !self.detached && !self.shared.lock().taken {
            self.shared.cancel();
        }
    }
}

impl std::fmt::Debug for Fetch {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Fetch").field("ready", &self.is_ready()).field("progress", &self.progress()).finish()
    }
}

/// Cancels a request ([`Fetch::abort_handle`]). Clone it and send it to any
/// thread.
#[derive(Clone)]
pub struct AbortHandle(Arc<Shared>);

impl AbortHandle {
    /// Cancel the request. A finished request stays as it was; a streamed
    /// body that is being read stops with [`Error::Cancelled`].
    pub fn abort(&self) {
        self.0.cancel();
    }

    pub fn is_aborted(&self) -> bool {
        self.0.is_cancelled()
    }
}

impl std::fmt::Debug for AbortHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("AbortHandle").field("aborted", &self.is_aborted()).finish()
    }
}

/// The streamed body of a response: cancels the request when the app drops
/// the response before the end.
pub(crate) struct StreamHandle(pub(crate) Arc<Shared>);

impl Drop for StreamHandle {
    fn drop(&mut self) {
        if !self.0.drained() {
            self.0.cancel();
        }
    }
}
