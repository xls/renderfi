//! [`WebSocket`]: the browser's `WebSocket` for native apps.
//!
//! A socket connects in the background. A reader thread takes the
//! messages from the OS stack and queues them as [`WsEvent`]s; a writer
//! thread sends what the app gives, so `send_*` never blocks the UI thread.
//! Pings are answered by the socket; a close from the server is answered
//! too.

use crate::transport::{WsConn, WsFrame, WsWire};
use crate::{Check, Client, Error, Headers, Hop};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

/// How to open a WebSocket.
#[derive(Clone)]
pub struct WsRequest {
    /// `ws://` or `wss://` (relative URLs use the client's base URL).
    pub url: String,
    /// Subprotocols to offer (`new WebSocket(url, protocols)`).
    pub protocols: Vec<String>,
    /// More headers for the opening request (not on the web: browsers do
    /// not allow them).
    pub headers: Headers,
    /// Limit for connecting and the handshake. Default 30 s.
    pub timeout: Duration,
    /// Only for a test server with a certificate of its own.
    pub danger_accept_invalid_certs: bool,
    /// Send the client's cookies for the URL. Default true.
    pub cookies: bool,
    pub check: Option<Check>,
}

impl std::fmt::Debug for WsRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("WsRequest").field("url", &self.url).field("protocols", &self.protocols).field("headers", &self.headers).finish_non_exhaustive()
    }
}

impl WsRequest {
    pub fn new(url: impl Into<String>) -> WsRequest {
        WsRequest { url: url.into(), protocols: Vec::new(), headers: Headers::new(), timeout: Duration::from_secs(30), danger_accept_invalid_certs: false, cookies: true, check: None }
    }

    pub fn protocol(mut self, name: &str) -> WsRequest {
        self.protocols.push(name.to_string());
        self
    }

    pub fn header(mut self, name: &str, value: &str) -> WsRequest {
        self.headers.set(name, value);
        self
    }

    pub fn bearer(self, token: &str) -> WsRequest {
        self.header("Authorization", &format!("Bearer {token}"))
    }

    pub fn timeout(mut self, limit: Duration) -> WsRequest {
        self.timeout = limit;
        self
    }

    pub fn check(mut self, check: impl Fn(Hop) -> Result<(), String> + Send + Sync + 'static) -> WsRequest {
        self.check = Some(Arc::new(check));
        self
    }
}

impl From<&str> for WsRequest {
    fn from(url: &str) -> WsRequest {
        WsRequest::new(url)
    }
}

impl From<String> for WsRequest {
    fn from(url: String) -> WsRequest {
        WsRequest::new(url)
    }
}

/// Where a socket is (`readyState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WsState {
    Connecting,
    Open,
    Closing,
    Closed,
}

/// What a socket says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WsEvent {
    /// Connected; `protocol` is the subprotocol the server picked (or
    /// empty).
    Open { protocol: String },
    Text(String),
    Binary(Vec<u8>),
    /// The answer to [`WebSocket::ping`] (not on the web).
    Pong(Vec<u8>),
    /// The last event. `clean`: both sides sent a close frame. Code 1006:
    /// the connection broke (or never opened).
    Close { code: u16, reason: String, clean: bool },
    /// Something went wrong; a `Close` follows.
    Error(Error),
}

/// How sent messages leave.
enum Out {
    /// To the writer thread.
    Channel(std::sync::mpsc::Sender<WsFrame>),
    /// To the browser's socket with this number.
    #[cfg(target_arch = "wasm32")]
    Web(u32),
    None,
}

pub(crate) struct State {
    pub(crate) ready: WsState,
    events: VecDeque<WsEvent>,
    waker: Option<Waker>,
    pub(crate) protocol: String,
    out: Out,
    /// We sent a close frame.
    close_sent: bool,
    notify: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The connection, to shut it down at once.
    conn: Option<Arc<dyn WsConn>>,
}

pub(crate) struct Shared {
    state: Mutex<State>,
}

impl Shared {
    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queue an event for the app and wake it.
    pub(crate) fn push(&self, e: WsEvent) {
        let (waker, notify) = {
            let mut s = self.lock();
            match &e {
                WsEvent::Open { protocol } => {
                    if s.ready == WsState::Connecting {
                        s.ready = WsState::Open;
                    }
                    s.protocol = protocol.clone();
                }
                WsEvent::Close { .. } => {
                    if s.ready == WsState::Closed {
                        return; // only one close
                    }
                    s.ready = WsState::Closed;
                    s.out = Out::None;
                }
                _ => {}
            }
            s.events.push_back(e);
            (s.waker.take(), s.notify.clone())
        };
        if let Some(w) = waker {
            w.wake();
        }
        if let Some(n) = notify {
            n();
        }
    }

    pub(crate) fn new() -> Arc<Shared> {
        Arc::new(Shared {
            state: Mutex::new(State { ready: WsState::Connecting, events: VecDeque::new(), waker: None, protocol: String::new(), out: Out::None, close_sent: false, notify: None, conn: None }),
        })
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn set_web(&self, id: u32) {
        self.lock().out = Out::Web(id);
    }
}

/// A WebSocket. Make it with [`Client::websocket`]. Read its events with
/// [`WebSocket::next_event`] (a future) or [`WebSocket::try_next`] (once per
/// frame). Dropping it closes the connection (code 1001, going away).
pub struct WebSocket {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for WebSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("WebSocket").field("state", &self.state()).finish()
    }
}

/// The future of [`WebSocket::next_event`].
pub struct NextEvent<'a>(&'a WebSocket);

impl Future for NextEvent<'_> {
    type Output = Option<WsEvent>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context) -> Poll<Option<WsEvent>> {
        let mut s = self.0.shared.lock();
        if let Some(e) = s.events.pop_front() {
            return Poll::Ready(Some(e));
        }
        if s.ready == WsState::Closed {
            return Poll::Ready(None);
        }
        s.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl WebSocket {
    pub(crate) fn from_shared(shared: Arc<Shared>) -> WebSocket {
        WebSocket { shared }
    }

    /// A socket that failed before it started.
    pub(crate) fn failed(e: Error) -> WebSocket {
        let ws = WebSocket { shared: Shared::new() };
        ws.shared.push(WsEvent::Error(e));
        ws.shared.push(WsEvent::Close { code: 1006, reason: String::new(), clean: false });
        ws
    }

    pub fn state(&self) -> WsState {
        self.shared.lock().ready
    }

    /// The subprotocol the server picked (empty before `Open`).
    pub fn protocol(&self) -> String {
        self.shared.lock().protocol.clone()
    }

    /// The next event; `None` after `Close` was given.
    pub fn next_event(&mut self) -> NextEvent<'_> {
        NextEvent(self)
    }

    /// The next event if one is there, without waiting.
    pub fn try_next(&mut self) -> Option<WsEvent> {
        self.shared.lock().events.pop_front()
    }

    /// Called on any thread when an event was queued: wake the event loop
    /// here when the socket is read with [`WebSocket::try_next`].
    pub fn set_notify(&self, f: impl Fn() + Send + Sync + 'static) {
        self.shared.lock().notify = Some(Arc::new(f));
    }

    fn send(&self, frame: WsFrame) -> Result<(), Error> {
        let s = self.shared.lock();
        if s.close_sent || matches!(s.ready, WsState::Closing | WsState::Closed) {
            return Err(Error::Closed);
        }
        match &s.out {
            Out::Channel(tx) => tx.send(frame).map_err(|_| Error::Closed),
            #[cfg(target_arch = "wasm32")]
            Out::Web(id) => crate::web::ws_send(*id, &frame),
            Out::None => Err(Error::Closed),
        }
    }

    /// Send a text message. Messages sent while it connects wait.
    pub fn send_text(&self, text: &str) -> Result<(), Error> {
        self.send(WsFrame::Text(text.to_string()))
    }

    pub fn send_binary(&self, data: &[u8]) -> Result<(), Error> {
        self.send(WsFrame::Binary(data.to_vec()))
    }

    /// Send a ping (at most 125 bytes); the server's pong comes as
    /// [`WsEvent::Pong`]. Not on the web (browsers have no such call).
    pub fn ping(&self, data: &[u8]) -> Result<(), Error> {
        if data.len() > 125 {
            return Err(Error::InvalidRequest("a ping holds at most 125 bytes".into()));
        }
        self.send(WsFrame::Ping(data.to_vec()))
    }

    /// Start the closing handshake. `code`: 1000, or 3000 to 4999 for the
    /// app's own codes (the rules of `WebSocket.close`); `reason` at most
    /// 123 bytes. The `Close` event follows when the server answered.
    pub fn close(&self, code: u16, reason: &str) -> Result<(), Error> {
        if code != 1000 && !(3000..=4999).contains(&code) {
            return Err(Error::InvalidRequest(format!("close code {code}: use 1000 or 3000 to 4999")));
        }
        if reason.len() > 123 {
            return Err(Error::InvalidRequest("the close reason is longer than 123 bytes".into()));
        }
        self.close_with(code, reason);
        Ok(())
    }

    fn close_with(&self, code: u16, reason: &str) {
        let mut s = self.shared.lock();
        if s.close_sent || s.ready == WsState::Closed {
            return;
        }
        s.close_sent = true;
        match std::mem::replace(&mut s.out, Out::None) {
            Out::Channel(tx) => {
                s.ready = WsState::Closing;
                let _ = tx.send(WsFrame::Close(code, reason.to_string()));
                // the writer sends it, waits a little for the answer, then
                // shuts the connection down
            }
            #[cfg(target_arch = "wasm32")]
            Out::Web(id) => {
                s.ready = WsState::Closing;
                crate::web::ws_close(id, code, reason);
            }
            Out::None => {
                // still connecting: stop it
                let conn = s.conn.take();
                drop(s);
                if let Some(c) = conn {
                    c.shutdown();
                }
                self.shared.push(WsEvent::Close { code: 1006, reason: String::new(), clean: false });
            }
        }
    }
}

impl Drop for WebSocket {
    fn drop(&mut self) {
        self.close_with(1001, "");
    }
}

/// How long a socket waits for the server's answer to a close.
const CLOSE_WAIT: Duration = Duration::from_secs(5);

/// [`Client::websocket`].
pub(crate) fn open(client: &Client, mut req: WsRequest) -> WebSocket {
    req.url = match client.resolve(&req.url) {
        Ok(u) => u,
        Err(e) => return WebSocket::failed(e),
    };
    if let Some(bad) = req.headers.invalid() {
        return WebSocket::failed(Error::InvalidRequest(bad));
    }
    let lower = req.url.to_ascii_lowercase();
    if !lower.starts_with("ws://") && !lower.starts_with("wss://") {
        return WebSocket::failed(Error::InvalidUrl(format!("not a ws:// or wss:// URL: {}", req.url)));
    }
    let check = client.merged_check(req.check.take());
    if let Some(c) = &check
        && let Err(why) = c(Hop::Url(&req.url))
    {
        return WebSocket::failed(Error::Blocked(why));
    }
    let shared = Shared::new();
    #[cfg(target_arch = "wasm32")]
    if client.parts.browser {
        crate::web::websocket(&req, shared.clone());
        return WebSocket::from_shared(shared);
    }
    let transport = match client.transport() {
        Ok(t) => t,
        Err(e) => return WebSocket::failed(Error::Unsupported(e)),
    };
    let (tx, rx) = std::sync::mpsc::channel::<WsFrame>();
    shared.lock().out = Out::Channel(tx);
    let s = shared.clone();
    let mut headers = client.cfg.headers.clone();
    for (n, v) in req.headers.iter() {
        headers.set(n, v);
    }
    if req.cookies
        && let Some(c) = client.parts.jar.header(&crate::transport::ws_http_url(&req.url).unwrap_or_default())
    {
        headers.set("Cookie", c);
    }
    let started = std::thread::Builder::new().name("rf-net-ws".into()).spawn(move || {
        let check_addr = |ip| match &check {
            Some(c) => c(Hop::Addr(ip)).map_err(Error::Blocked),
            None => Ok(()),
        };
        let wire = WsWire {
            url: &req.url,
            headers: &headers,
            protocols: &req.protocols,
            deadline: Some(rf_util::time::Instant::now() + req.timeout),
            connect_timeout: req.timeout,
            accept_invalid_certs: req.danger_accept_invalid_certs,
            check_addr: check.as_ref().map(|_| &check_addr as &(dyn Fn(std::net::IpAddr) -> Result<(), Error> + Sync)),
        };
        let conn: Arc<dyn WsConn> = match transport.websocket(&wire) {
            Ok(c) => Arc::from(c),
            Err(e) => {
                s.push(WsEvent::Error(e));
                s.push(WsEvent::Close { code: 1006, reason: String::new(), clean: false });
                return;
            }
        };
        {
            let mut st = s.lock();
            if st.ready == WsState::Closed {
                conn.shutdown(); // the app closed it while it connected
                return;
            }
            st.conn = Some(conn.clone());
        }
        s.push(WsEvent::Open { protocol: conn.protocol() });
        let writer = conn.clone();
        let ws = s.clone();
        let _ = std::thread::Builder::new().name("rf-net-ws-send".into()).spawn(move || write_loop(&*writer, rx, &ws));
        read_loop(&*conn, &s);
    });
    if started.is_err() {
        return WebSocket::failed(Error::Io("cannot start a thread".into()));
    }
    WebSocket::from_shared(shared)
}

/// Sends what the app gives until the socket closes. After a close frame
/// it waits for the server's answer, then shuts the connection down.
fn write_loop(conn: &dyn WsConn, rx: std::sync::mpsc::Receiver<WsFrame>, s: &Shared) {
    while let Ok(frame) = rx.recv() {
        let closing = matches!(frame, WsFrame::Close(..));
        if let Err(e) = conn.send(frame) {
            if s.lock().ready != WsState::Closed {
                s.push(WsEvent::Error(e));
            }
            conn.shutdown();
            return;
        }
        if closing {
            let end = rf_util::time::Instant::now() + CLOSE_WAIT;
            while s.lock().ready != WsState::Closed && rf_util::time::Instant::now() < end {
                std::thread::sleep(Duration::from_millis(10));
            }
            conn.shutdown();
            return;
        }
    }
}

/// Takes frames until the connection ends; the last event is a `Close`.
fn read_loop(conn: &dyn WsConn, s: &Shared) {
    loop {
        match conn.recv() {
            Ok(WsFrame::Text(t)) => s.push(WsEvent::Text(t)),
            Ok(WsFrame::Binary(b)) => s.push(WsEvent::Binary(b)),
            Ok(WsFrame::Ping(p)) => {
                let _ = conn.send(WsFrame::Pong(p));
            }
            Ok(WsFrame::Pong(p)) => s.push(WsEvent::Pong(p)),
            Ok(WsFrame::Close(code, reason)) => {
                let answered = s.lock().close_sent;
                if !answered {
                    // echo the code (1005, no code, is answered with none)
                    s.lock().close_sent = true;
                    let _ = conn.send(WsFrame::Close(code, String::new()));
                }
                s.push(WsEvent::Close { code, reason, clean: true });
                conn.shutdown();
                return;
            }
            Err(e) => {
                let closing = s.lock().close_sent;
                if !closing && e != Error::Closed {
                    s.push(WsEvent::Error(e));
                }
                s.push(WsEvent::Close { code: 1006, reason: String::new(), clean: false });
                conn.shutdown();
                return;
            }
        }
    }
}
