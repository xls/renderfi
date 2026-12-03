//! The OS network stacks behind [`crate::Client`], and the [`Transport`]
//! trait for other ones (a mock for tests, an app's own stack).
//!
//! A transport does one HTTP exchange at a time and nothing more: it
//! follows no redirect and keeps no cookies and no cache (the client does
//! all three, so they work the same everywhere and the [`crate::Check`]
//! sees every step). It may decode compressed bodies itself
//! ([`Head::decoded`]).
//!
//! A transport call blocks its thread: the client runs it on a worker
//! thread. On the web there are no transports: the browser does the work.
//!
//! The transports of this crate do their HTTP through rf-http's shared
//! connection layer (`rf_http::stack`): one for the process, so every
//! client, and renderfi's asset loader, use the same kept connections.
//! The WebSocket code of each system is here.

use crate::{Error, Headers};
use rf_util::time::Instant;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

pub mod mock;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(all(unix, not(target_vendor = "apple"), not(target_os = "android")))]
mod curl;
#[cfg(windows)]
mod winhttp;

pub use rf_http::stack::{Head, Wire, WireBody};

/// The client's side of one exchange: what the transport reads from and
/// writes to. Every method may return an error; the transport then stops
/// and returns that error.
pub trait Io {
    /// The next bytes of a [`WireBody::Stream`]; 0 at its end.
    fn read_body(&mut self, buf: &mut [u8]) -> Result<usize, Error>;
    /// Body bytes sent so far.
    fn sent(&mut self, bytes: u64);
    /// The response head, before any body byte.
    fn head(&mut self, head: Head) -> Result<(), Error>;
    /// Body bytes, in order.
    fn data(&mut self, bytes: &[u8]) -> Result<(), Error>;
    /// True when the app cancelled; stop as soon as you can.
    fn cancelled(&self) -> bool;
    /// The address a connection goes to, before the request is sent on it
    /// (only when [`Wire::check_addr`]; a stack that cannot tell does not
    /// call it).
    fn check_addr(&mut self, ip: IpAddr) -> Result<(), Error>;
}

/// The client's [`Io`] as the one of rf-http's stack. The two differ in
/// the error type: an error of the client is kept here and given back
/// when the stack has stopped.
struct Bridge<'a> {
    io: &'a mut dyn Io,
    error: Option<Error>,
}

impl Bridge<'_> {
    fn keep<T>(&mut self, r: Result<T, Error>) -> Result<T, rf_http::Error> {
        r.map_err(|e| {
            self.error.get_or_insert(e);
            rf_http::Error::Cancelled
        })
    }
}

impl rf_http::stack::Io for Bridge<'_> {
    fn read_body(&mut self, buf: &mut [u8]) -> Result<usize, rf_http::Error> {
        let r = self.io.read_body(buf);
        self.keep(r)
    }
    fn sent(&mut self, bytes: u64) {
        self.io.sent(bytes);
    }
    fn head(&mut self, head: Head) -> Result<(), rf_http::Error> {
        let r = self.io.head(head);
        self.keep(r)
    }
    fn data(&mut self, bytes: &[u8]) -> Result<(), rf_http::Error> {
        let r = self.io.data(bytes);
        self.keep(r)
    }
    fn cancelled(&self) -> bool {
        self.io.cancelled()
    }
    fn check_addr(&mut self, ip: IpAddr) -> Result<(), rf_http::Error> {
        let r = self.io.check_addr(ip);
        self.keep(r)
    }
}

/// One HTTP exchange on rf-http's shared stack.
#[allow(dead_code)] // not on targets without a stack
pub(crate) fn exchange(stack: &dyn rf_http::stack::Stack, req: &Wire, io: &mut dyn Io) -> Result<(), Error> {
    let mut bridge = Bridge { io, error: None };
    let r = stack.exchange(req, &mut bridge);
    match (bridge.error, r) {
        (Some(e), _) => Err(e),
        (None, r) => r.map_err(Error::from),
    }
}

/// A WebSocket connection to open.
pub struct WsWire<'a> {
    /// `ws://` or `wss://`.
    pub url: &'a str,
    pub headers: &'a Headers,
    pub protocols: &'a [String],
    pub deadline: Option<Instant>,
    pub connect_timeout: Duration,
    pub accept_invalid_certs: bool,
    pub check_addr: Option<&'a (dyn Fn(IpAddr) -> Result<(), Error> + Sync)>,
}

/// One WebSocket message or control frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WsFrame {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    /// A close frame: the code (1005 when the frame had none) and reason.
    Close(u16, String),
}

/// An open WebSocket. `recv` runs on one reader thread while `send` is
/// called from others: both must work at the same time.
pub trait WsConn: Send + Sync {
    /// The subprotocol the server picked, or empty.
    fn protocol(&self) -> String;
    /// Send a frame. Pings and pongs may be answered by the stack itself.
    fn send(&self, frame: WsFrame) -> Result<(), Error>;
    /// The next message or control frame; blocks. `Err(Error::Closed)`
    /// once the connection is gone.
    fn recv(&self) -> Result<WsFrame, Error>;
    /// Close the connection at once: a blocked `recv` returns.
    fn shutdown(&self);
}

/// An HTTP stack.
pub trait Transport: Send + Sync + 'static {
    /// A name for logs and errors, like "libcurl 8.11.0".
    fn name(&self) -> String;
    /// One HTTP exchange; see the module text. Blocks this thread.
    fn exchange(&self, req: &Wire, io: &mut dyn Io) -> Result<(), Error>;
    /// Open a WebSocket: connect, handshake, and return the connection.
    /// Blocks this thread.
    fn websocket(&self, req: &WsWire) -> Result<Box<dyn WsConn>, Error>;
}

/// The OS network stack of this target, or why there is none.
pub fn system() -> Result<Arc<dyn Transport>, String> {
    #[cfg(all(unix, not(target_vendor = "apple"), not(target_os = "android")))]
    return curl::Curl::open().map(|t| Arc::new(t) as Arc<dyn Transport>);
    #[cfg(target_vendor = "apple")]
    return Ok(Arc::new(apple::Foundation::new()));
    #[cfg(windows)]
    return Ok(Arc::new(winhttp::WinHttp::new()));
    #[cfg(target_os = "android")]
    return Ok(Arc::new(android::Java::new()));
    #[allow(unreachable_code)]
    Err(if cfg!(target_arch = "wasm32") { "the web has no transport: the browser does the work".into() } else { "this system has no HTTP stack for rf-net yet".into() })
}

/// `Sec-WebSocket-Accept` for a client's `Sec-WebSocket-Key` (RFC 6455):
/// for servers and tests.
pub fn websocket_accept(key: &str) -> String {
    crate::ws_frame::accept_key(key)
}

/// The time left until `deadline`, or [`Error::Timeout`]. `None`: no limit.
#[allow(dead_code)] // not every stack uses it
pub(crate) fn time_left(deadline: Option<Instant>) -> Result<Option<Duration>, Error> {
    Ok(rf_http::stack::time_left(deadline)?)
}

/// For stacks that cannot say which address they connect to (Foundation,
/// WinHTTP): look the host up and check every address.
#[allow(dead_code)] // not every stack uses it
pub(crate) fn check_before(url: &str, check: &mut dyn FnMut(IpAddr) -> Result<(), Error>) -> Result<(), Error> {
    use std::net::ToSocketAddrs;
    let u = rf_http::parse_url(url)?;
    for a in (u.host, u.port).to_socket_addrs().map_err(|e| Error::Io(format!("cannot resolve {}: {e}", u.host)))? {
        check(a.ip())?;
    }
    Ok(())
}

/// The URL of the HTTP request that opens a WebSocket: `ws` -> `http`,
/// `wss` -> `https`.
#[allow(dead_code)] // not every stack uses it
pub(crate) fn ws_http_url(url: &str) -> Result<String, Error> {
    let (scheme, rest) = url.split_once("://").ok_or_else(|| Error::InvalidUrl(url.into()))?;
    let scheme = match scheme.to_ascii_lowercase().as_str() {
        "ws" | "http" => "http",
        "wss" | "https" => "https",
        _ => return Err(Error::InvalidUrl(format!("not a ws:// or wss:// URL: {url}"))),
    };
    Ok(format!("{scheme}://{rest}"))
}
