//! [`MockTransport`]: answers requests from handlers in the test, with no
//! network at all.
//!
//! ```
//! use rf_net::{Client, MockResponse, MockTransport, Request};
//! let mock = MockTransport::new();
//! mock.on("GET", "/users", |_| MockResponse::json(&rf_net::Json::arr([1i64, 2])));
//! let client = Client::with_transport(mock.clone()).base_url("http://api.test/");
//! let r = client.get("users").wait()?;
//! assert_eq!(r.json()?, rf_net::Json::arr([1i64, 2]));
//! assert_eq!(mock.requests()[0].url, "http://api.test/users");
//! # Ok::<(), rf_net::Error>(())
//! ```

use super::{Head, Io, Transport, Wire, WireBody, WsConn, WsFrame, WsWire, time_left};
use crate::{Error, Headers, Json};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A request as the mock saw it.
#[derive(Clone, Debug)]
pub struct MockRequest {
    pub method: String,
    pub url: String,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl MockRequest {
    /// The path of the URL, without the query.
    pub fn path(&self) -> &str {
        path_of(&self.url)
    }

    /// The body as text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// What a mock handler answers.
#[derive(Clone, Debug)]
pub struct MockResponse {
    pub status: u16,
    pub headers: Headers,
    /// Sent in these pieces, `pause` apart.
    pub chunks: Vec<Vec<u8>>,
    /// Wait before the head, and between pieces.
    pub pause: Duration,
    /// Fail the exchange with this instead of answering.
    pub error: Option<Error>,
}

impl MockResponse {
    pub fn new(status: u16) -> MockResponse {
        MockResponse { status, headers: Headers::new(), chunks: Vec::new(), pause: Duration::ZERO, error: None }
    }

    pub fn text(text: &str) -> MockResponse {
        MockResponse::new(200).header("Content-Type", "text/plain; charset=utf-8").body(text.as_bytes())
    }

    pub fn json(value: &Json) -> MockResponse {
        MockResponse::new(200).header("Content-Type", "application/json").body(value.to_string().into_bytes())
    }

    /// A redirect to `location`.
    pub fn redirect(status: u16, location: &str) -> MockResponse {
        MockResponse::new(status).header("Location", location)
    }

    /// The exchange fails with `e` (a connection that breaks).
    pub fn fail(e: Error) -> MockResponse {
        MockResponse { error: Some(e), ..MockResponse::new(0) }
    }

    pub fn status(mut self, status: u16) -> MockResponse {
        self.status = status;
        self
    }

    pub fn header(mut self, name: &str, value: &str) -> MockResponse {
        self.headers.append(name, value);
        self
    }

    /// The whole body, in one piece, with its `Content-Length`.
    pub fn body(mut self, bytes: impl Into<Vec<u8>>) -> MockResponse {
        let bytes = bytes.into();
        self.headers.set("Content-Length", bytes.len().to_string());
        self.chunks = vec![bytes];
        self
    }

    /// The body in pieces, without a `Content-Length`.
    pub fn chunks(mut self, pieces: Vec<Vec<u8>>) -> MockResponse {
        self.headers.remove("content-length");
        self.chunks = pieces;
        self
    }

    pub fn pause(mut self, pause: Duration) -> MockResponse {
        self.pause = pause;
        self
    }
}

type Handler = Arc<dyn Fn(&MockRequest) -> MockResponse + Send + Sync>;
type SocketHandler = Arc<dyn Fn(MockSocket) + Send + Sync>;

/// A transport that answers from handlers. See the module text.
#[derive(Default)]
pub struct MockTransport {
    routes: Mutex<Vec<(String, String, Handler)>>,
    sockets: Mutex<Vec<(String, SocketHandler)>>,
    log: Mutex<Vec<MockRequest>>,
}

/// The path of a URL: what is after the authority, without the query.
fn path_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let path = rest.find('/').map_or("/", |i| &rest[i..]);
    path.split(['?', '#']).next().unwrap_or("/")
}

/// A route pattern matches a full URL, or the path of one.
fn matches(pattern: &str, url: &str) -> bool {
    if pattern.contains("://") { pattern == url.split('#').next().unwrap_or(url) } else { pattern == path_of(url) }
}

impl MockTransport {
    pub fn new() -> Arc<MockTransport> {
        Arc::new(MockTransport::default())
    }

    /// Answer `method` ("*": any) requests to `pattern` (a path like
    /// "/users", or a full URL) with `f`. Later routes win. Requests that
    /// no route takes get a 404.
    pub fn on(&self, method: &str, pattern: &str, f: impl Fn(&MockRequest) -> MockResponse + Send + Sync + 'static) {
        self.routes.lock().unwrap_or_else(|e| e.into_inner()).push((method.to_ascii_uppercase(), pattern.into(), Arc::new(f)));
    }

    /// Accept WebSockets to `pattern`: `f` gets the server's side of each
    /// one, on a thread of its own.
    pub fn on_websocket(&self, pattern: &str, f: impl Fn(MockSocket) + Send + Sync + 'static) {
        self.sockets.lock().unwrap_or_else(|e| e.into_inner()).push((pattern.into(), Arc::new(f)));
    }

    /// Every request so far, in order.
    pub fn requests(&self) -> Vec<MockRequest> {
        self.log.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The address the mock "connects" to: the host when it is an IP
    /// address, else 127.0.0.1 for "localhost" and 203.0.113.1 (a
    /// documentation address) for other names.
    fn addr_of(url: &str) -> Option<IpAddr> {
        let u = rf_http::parse_url(url).ok()?;
        Some(u.host.parse().unwrap_or_else(|_| if u.host == "localhost" { [127, 0, 0, 1].into() } else { [203, 0, 113, 1].into() }))
    }
}

/// Sleep for `d` in small steps, and stop early for a cancel or the
/// deadline.
fn pause(d: Duration, io: &dyn Io, deadline: Option<rf_util::time::Instant>) -> Result<(), Error> {
    let end = rf_util::time::Instant::now() + d;
    loop {
        if io.cancelled() {
            return Err(Error::Cancelled);
        }
        time_left(deadline)?;
        let Some(left) = end.checked_duration_since(rf_util::time::Instant::now()).filter(|l| !l.is_zero()) else { return Ok(()) };
        std::thread::sleep(left.min(Duration::from_millis(5)));
    }
}

impl Transport for MockTransport {
    fn name(&self) -> String {
        "mock".into()
    }

    fn exchange(&self, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
        if req.check_addr
            && let Some(ip) = MockTransport::addr_of(req.url)
        {
            io.check_addr(ip)?;
        }
        let body = match req.body {
            WireBody::None => Vec::new(),
            WireBody::Bytes(b) => {
                io.sent(b.len() as u64);
                b.to_vec()
            }
            WireBody::Stream(_) => {
                let mut all = Vec::new();
                let mut buf = [0u8; 8192];
                loop {
                    let n = io.read_body(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    all.extend_from_slice(&buf[..n]);
                    io.sent(all.len() as u64);
                }
                all
            }
        };
        let seen = MockRequest { method: req.method.into(), url: req.url.into(), headers: req.headers.clone(), body };
        self.log.lock().unwrap_or_else(|e| e.into_inner()).push(seen.clone());
        let handler = {
            let routes = self.routes.lock().unwrap_or_else(|e| e.into_inner());
            routes.iter().rev().find(|(m, p, _)| (m == "*" || m == req.method) && matches(p, req.url)).map(|(_, _, h)| h.clone())
        };
        let resp = match handler {
            Some(h) => h(&seen),
            None => MockResponse::new(404).body(&b"not found"[..]),
        };
        pause(resp.pause, io, req.deadline)?;
        if let Some(e) = resp.error {
            return Err(e);
        }
        io.head(Head { status: resp.status, status_text: String::new(), headers: resp.headers, decoded: false, version: 0 })?;
        for (i, c) in resp.chunks.iter().enumerate() {
            if i > 0 {
                pause(resp.pause, io, req.deadline)?;
            }
            io.data(c)?;
        }
        Ok(())
    }

    fn websocket(&self, req: &WsWire) -> Result<Box<dyn WsConn>, Error> {
        let http = super::ws_http_url(req.url)?;
        if let Some(check) = req.check_addr
            && let Some(ip) = MockTransport::addr_of(&http)
        {
            check(ip)?;
        }
        let handler = {
            let sockets = self.sockets.lock().unwrap_or_else(|e| e.into_inner());
            sockets.iter().rev().find(|(p, _)| matches(p, &http) || matches(p, req.url)).map(|(_, h)| h.clone())
        };
        let Some(handler) = handler else { return Err(Error::Protocol(format!("the server refused the WebSocket (status 404) at {}", req.url))) };
        let (to_client, from_server) = channel();
        let (to_server, from_client) = channel();
        let protocol = req.protocols.first().cloned().unwrap_or_default();
        let server = MockSocket { url: req.url.into(), headers: req.headers.clone(), protocols: req.protocols.to_vec(), tx: to_client, rx: from_client };
        std::thread::Builder::new().name("rf-net-mock-ws".into()).spawn(move || handler(server)).map_err(|e| Error::Io(e.to_string()))?;
        Ok(Box::new(MockConn { protocol, tx: Mutex::new(Some(to_server)), rx: Mutex::new(from_server), down: AtomicBool::new(false) }))
    }
}

/// The server's side of a mock WebSocket. Dropping it closes the
/// connection without a close frame (code 1006 for the client).
pub struct MockSocket {
    pub url: String,
    pub headers: Headers,
    pub protocols: Vec<String>,
    tx: Sender<WsFrame>,
    rx: Receiver<WsFrame>,
}

impl MockSocket {
    /// Send a frame to the client. False when the client is gone.
    pub fn send(&self, frame: WsFrame) -> bool {
        self.tx.send(frame).is_ok()
    }

    /// The next frame from the client, `None` when it is gone or after
    /// `timeout`.
    pub fn recv(&self, timeout: Duration) -> Option<WsFrame> {
        self.rx.recv_timeout(timeout).ok()
    }
}

/// The client's side of a mock WebSocket.
struct MockConn {
    protocol: String,
    tx: Mutex<Option<Sender<WsFrame>>>,
    rx: Mutex<Receiver<WsFrame>>,
    down: AtomicBool,
}

impl WsConn for MockConn {
    fn protocol(&self) -> String {
        self.protocol.clone()
    }

    fn send(&self, frame: WsFrame) -> Result<(), Error> {
        let tx = self.tx.lock().unwrap_or_else(|e| e.into_inner());
        match &*tx {
            Some(tx) if !self.down.load(Ordering::Relaxed) => tx.send(frame).map_err(|_| Error::Closed),
            _ => Err(Error::Closed),
        }
    }

    fn recv(&self) -> Result<WsFrame, Error> {
        let rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.down.load(Ordering::Relaxed) {
                return Err(Error::Closed);
            }
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(f) => return Ok(f),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Closed),
            }
        }
    }

    fn shutdown(&self) {
        self.down.store(true, Ordering::Relaxed);
        self.tx.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}
