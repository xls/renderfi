//! [`EventSource`]: Server-Sent Events (the browser's `EventSource`).
//!
//! Natively it is a streamed GET read on a thread of its own, parsed as
//! `text/event-stream`. When the stream ends or breaks it connects again
//! after the server's `retry` time (3 s at first) with `Last-Event-ID`, as
//! browsers do. A status that is not 200, or another content type, ends it
//! for good. On the web the same code runs on the browser's `fetch` (not
//! its `EventSource`, which hides events with a name nobody listens to).

use crate::{Client, Error, Request};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

/// What an event source says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SseEvent {
    /// Connected (again).
    Open,
    /// An event. `event` is "message" when the server named none.
    Message { event: String, data: String, id: String },
    /// The stream broke; it connects again unless it was closed
    /// ([`EventSource::is_closed`] says).
    Error(Error),
}

/// Reads `text/event-stream` bytes as they come.
#[derive(Default)]
pub(crate) struct Parser {
    line: Vec<u8>,
    /// The last byte was a CR (a CR LF may be split between pieces).
    after_cr: bool,
    data: String,
    has_data: bool,
    event: String,
    pub(crate) last_id: String,
    pub(crate) retry: Option<u64>,
}

impl Parser {
    /// Feeds bytes; returns the events they finished.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        let mut out = Vec::new();
        for &b in bytes {
            if self.after_cr {
                self.after_cr = false;
                if b == b'\n' {
                    continue;
                }
            }
            match b {
                b'\r' | b'\n' => {
                    self.after_cr = b == b'\r';
                    let line = std::mem::take(&mut self.line);
                    self.line_done(&String::from_utf8_lossy(&line), &mut out);
                }
                _ => self.line.push(b),
            }
        }
        out
    }

    fn line_done(&mut self, line: &str, out: &mut Vec<SseEvent>) {
        if line.is_empty() {
            // dispatch
            if self.has_data {
                let event = if self.event.is_empty() { "message".to_string() } else { std::mem::take(&mut self.event) };
                out.push(SseEvent::Message { event, data: std::mem::take(&mut self.data), id: self.last_id.clone() });
            }
            self.data.clear();
            self.has_data = false;
            self.event.clear();
            return;
        }
        if line.starts_with(':') {
            return; // a comment
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "data" => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.has_data = true;
            }
            "event" => self.event = value.to_string(),
            "id" if !value.contains('\0') => self.last_id = value.to_string(),
            "retry" => {
                if let Ok(ms) = value.parse::<u64>() {
                    self.retry = Some(ms);
                }
            }
            _ => {}
        }
    }
}

/// Parses a whole `text/event-stream` text: the events in it.
pub fn parse_sse(text: &str) -> Vec<SseEvent> {
    Parser::default().feed(text.as_bytes())
}

struct State {
    events: VecDeque<SseEvent>,
    waker: Option<Waker>,
    closed: bool,
    open: bool,
    notify: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Stops the running request at once.
    abort: Option<crate::AbortHandle>,
}

pub(crate) struct Shared {
    state: Mutex<State>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    wake: std::sync::Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn push(&self, e: SseEvent) {
        let (w, n) = {
            let mut s = self.lock();
            if s.closed {
                return;
            }
            if e == SseEvent::Open {
                s.open = true;
            } else if matches!(e, SseEvent::Error(_)) {
                s.open = false;
            }
            s.events.push_back(e);
            (s.waker.take(), s.notify.clone())
        };
        if let Some(w) = w {
            w.wake();
        }
        if let Some(n) = n {
            n();
        }
    }

    /// Ends the stream for good (no reconnect).
    pub(crate) fn end(&self) {
        let (w, n, abort) = {
            let mut s = self.lock();
            s.closed = true;
            s.open = false;
            (s.waker.take(), s.notify.clone(), s.abort.take())
        };
        self.wake.notify_all();
        if let Some(a) = abort {
            a.abort();
        }
        if let Some(w) = w {
            w.wake();
        }
        if let Some(n) = n {
            n();
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.lock().closed
    }
}

/// A Server-Sent Events stream. Make it with [`Client::event_source`].
/// Dropping it closes it.
pub struct EventSource {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for EventSource {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("EventSource").field("open", &self.is_open()).field("closed", &self.is_closed()).finish()
    }
}

/// The future of [`EventSource::next_event`].
pub struct NextSse<'a>(&'a EventSource);

impl Future for NextSse<'_> {
    type Output = Option<SseEvent>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context) -> Poll<Option<SseEvent>> {
        let mut s = self.0.shared.lock();
        if let Some(e) = s.events.pop_front() {
            return Poll::Ready(Some(e));
        }
        if s.closed {
            return Poll::Ready(None);
        }
        s.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl EventSource {
    pub(crate) fn new_shared() -> Arc<Shared> {
        Arc::new(Shared { state: Mutex::new(State { events: VecDeque::new(), waker: None, closed: false, open: false, notify: None, abort: None }), wake: std::sync::Condvar::new() })
    }

    /// The next event; `None` once it is closed and every event was read.
    pub fn next_event(&mut self) -> NextSse<'_> {
        NextSse(self)
    }

    pub fn try_next(&mut self) -> Option<SseEvent> {
        self.shared.lock().events.pop_front()
    }

    /// Connected now.
    pub fn is_open(&self) -> bool {
        self.shared.lock().open
    }

    /// Closed for good: by [`EventSource::close`], or after an answer that
    /// was not an event stream.
    pub fn is_closed(&self) -> bool {
        self.shared.is_closed()
    }

    /// Called on any thread when an event was queued (see
    /// [`crate::WebSocket::set_notify`]).
    pub fn set_notify(&self, f: impl Fn() + Send + Sync + 'static) {
        self.shared.lock().notify = Some(Arc::new(f));
    }

    /// Close it: no more events, no reconnects.
    pub fn close(&self) {
        self.shared.end();
    }
}

impl Drop for EventSource {
    fn drop(&mut self) {
        self.close();
    }
}

/// [`Client::event_source`].
pub(crate) fn open(client: &Client, req: Request) -> EventSource {
    let shared = EventSource::new_shared();
    let task = run(client.clone(), req, shared.clone());
    // the web: no threads; the task goes on when a request or a timer wakes it
    #[cfg(target_arch = "wasm32")]
    crate::web::spawn(task);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let started = std::thread::Builder::new().name("rf-net-sse".into()).spawn(move || crate::block_on(task));
        if started.is_err() {
            shared.push(SseEvent::Error(Error::Io("cannot start a thread".into())));
            shared.end();
        }
    }
    EventSource { shared }
}

/// Connects, reads, and connects again until closed. The same code
/// natively (on a thread of its own) and on the web (woken by the browser).
async fn run(client: Client, req: Request, s: Arc<Shared>) {
    let mut parser = Parser::default();
    let mut retry_ms = 3000;
    loop {
        if s.is_closed() {
            return;
        }
        let mut r = Request::new(req.method.clone(), req.url.clone()).streaming().no_timeout().header("Accept", "text/event-stream").header("Cache-Control", "no-cache");
        for (n, v) in req.headers.iter() {
            r.headers.set(n, v);
        }
        if !parser.last_id.is_empty() {
            r.headers.set("Last-Event-ID", parser.last_id.clone());
        }
        r.check = req.check.clone();
        r.danger_accept_invalid_certs = req.danger_accept_invalid_certs;
        r.cookies = req.cookies;
        let fetch = client.fetch(r);
        s.lock().abort = Some(fetch.abort_handle());
        if s.is_closed() {
            return;
        }
        let failure = match fetch.await {
            Ok(mut resp) => {
                let is_stream = resp.content_type().as_deref() == Some("text/event-stream");
                if resp.status != 200 || !is_stream {
                    let why = if resp.status != 200 { format!("the server answered {}", resp.status) } else { format!("the content type is {:?}, not text/event-stream", resp.content_type().unwrap_or_default()) };
                    s.push(SseEvent::Error(Error::Protocol(why)));
                    s.end();
                    return;
                }
                s.push(SseEvent::Open);
                loop {
                    match resp.chunk().await {
                        Ok(Some(bytes)) => {
                            for e in parser.feed(&bytes) {
                                s.push(e);
                            }
                            if let Some(ms) = parser.retry.take() {
                                retry_ms = ms;
                            }
                        }
                        Ok(None) => break Error::Closed,
                        Err(e) => break e,
                    }
                }
            }
            Err(e) => e,
        };
        if s.is_closed() {
            return;
        }
        // the half-read event is dropped, as browsers do
        parser = Parser { last_id: std::mem::take(&mut parser.last_id), ..Parser::default() };
        s.push(SseEvent::Error(failure));
        // wait, but go on at once for a close
        #[cfg(target_arch = "wasm32")]
        crate::web::sleep(retry_ms).await;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let st = s.lock();
            let _ = s.wake.wait_timeout_while(st, std::time::Duration::from_millis(retry_ms), |st| !st.closed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_spec_examples() {
        let got = parse_sse("data: first\ndata:second\n\n: comment\nevent: add\nid: 7\ndata: {\"a\":1}\n\nretry: 10\ndata\n\nid\ndata: x\r\n\r\n");
        let m = |event: &str, data: &str, id: &str| SseEvent::Message { event: event.into(), data: data.into(), id: id.into() };
        assert_eq!(got, [m("message", "first\nsecond", ""), m("add", "{\"a\":1}", "7"), m("message", "", "7"), m("message", "x", "")]);
    }

    #[test]
    fn pieces_may_split_anywhere() {
        let text = b"event: tick\r\ndata: 1\r\n\r\ndata: 2\r\n\r\n";
        for cut in 0..text.len() {
            let mut p = Parser::default();
            let mut got = p.feed(&text[..cut]);
            got.extend(p.feed(&text[cut..]));
            assert_eq!(got.len(), 2, "cut at {cut}");
        }
        let mut p = Parser::default();
        p.feed(b"retry: 250\n");
        assert_eq!(p.retry, Some(250));
    }
}
