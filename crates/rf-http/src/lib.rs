//! A small blocking HTTP client.
//!
//! - `http://` uses a built-in HTTP/1.1 client on every platform.
//! - `https://` uses the system stack: libcurl on Linux (see the cargo
//!   features), NSURLConnection on Apple, WinHTTP on Windows, Java's
//!   `HttpURLConnection` on Android (through JNI, see [`android_sys`]).
//!
//! - The web (WebAssembly): no sockets and no waiting. [`web::fetch`] asks
//!   the page's `fetch` and gives the answer later; [`get`] fails.
//!
//! Only GET. Redirects are followed. A status that is not 2xx after the
//! redirects is [`Error::Status`].
//!
//! A caller that fetches for untrusted content sets [`Request::check`]: it
//! sees every URL (the first one and each redirect) and every address a
//! connection goes to, and can refuse them ([`Error::Blocked`]). See
//! [`is_private_address`] and [`is_private_host`].
//!
//! ```no_run
//! let req = rf_http::Request::new("http://example.com/");
//! let resp = rf_http::get(&req)?;
//! println!("{} bytes", resp.body.len());
//! # Ok::<(), rf_http::Error>(())
//! ```

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use rf_util::cancel::{CancelReason, CancelToken};
use rf_util::time::Instant;
use std::time::Duration;

/// Java's HTTP and TLS through JNI (also used by rf-net).
#[cfg(target_os = "android")]
pub mod android_sys;
mod builtin;
/// libcurl's table and constants (also used by rf-net).
#[cfg(all(unix, not(target_vendor = "apple"), not(target_os = "android")))]
pub mod curl_sys;
mod net;
mod system;
mod url;
#[cfg(target_arch = "wasm32")]
pub mod web;
/// WinHTTP's functions and constants (also used by rf-net).
#[cfg(windows)]
pub mod winhttp_sys;

pub use net::{is_private_address, is_private_host};
pub use url::{Url, join, origin, parse_url};

/// One step of a request that [`Request::check`] may refuse.
#[derive(Clone, Copy, Debug)]
pub enum Hop<'a> {
    /// A URL about to be requested: the first one, then every redirect.
    Url(&'a str),
    /// An address about to be connected to (after the name lookup).
    Addr(std::net::IpAddr),
}

/// The caller's rule for where a request may go: `Err(why)` stops the
/// request with [`Error::Blocked`].
#[derive(Clone, Copy)]
pub struct Check<'a>(pub &'a (dyn Fn(Hop) -> Result<(), String> + Sync));

impl fmt::Debug for Check<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Check(..)")
    }
}

/// What to fetch and the limits for it.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub url: &'a str,
    /// Limit for the whole request, redirects included. Default 30 s.
    pub timeout: Duration,
    /// Limit for each TCP connect. Default 10 s.
    pub connect_timeout: Duration,
    /// Largest body. A larger body is [`Error::TooLarge`]. Default 64 MiB.
    pub max_bytes: usize,
    /// Most redirects to follow. Default 5.
    pub max_redirects: u32,
    /// Checked between reads. When true, the request stops with
    /// [`Error::Cancelled`].
    pub cancel: Option<&'a AtomicBool>,
    /// A cancel token (an `AbortSignal`), checked like `cancel`. One token
    /// can stop many requests; a token that timed out makes the request
    /// end with [`Error::Timeout`].
    pub signal: Option<&'a CancelToken>,
    /// Which HTTP stack to use. Default [`Backend::Auto`].
    pub backend: Backend,
    /// Asked before every URL is requested and before every connect.
    /// Default none: everything is allowed.
    ///
    /// The built-in client and libcurl (7.80 or newer) check the address
    /// they really connect to. WinHTTP, Foundation and Java (Android)
    /// cannot tell it: there the name is looked up and checked before the
    /// request, WinHTTP follows no redirect, and Foundation's redirects
    /// are checked only after the fact (the final URL). On Android every
    /// redirect is checked before it is followed.
    pub check: Option<Check<'a>>,
}

impl<'a> Request<'a> {
    /// A request with the default limits.
    pub fn new(url: &'a str) -> Self {
        Request {
            url,
            timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(10),
            max_bytes: 64 << 20,
            max_redirects: 5,
            cancel: None,
            signal: None,
            backend: Backend::Auto,
            check: None,
        }
    }

    /// Ask `check` about a step.
    fn allow(&self, hop: Hop) -> Result<(), Error> {
        match self.check {
            Some(Check(f)) => f(hop).map_err(Error::Blocked),
            None => Ok(()),
        }
    }

    /// For stacks that do not tell which address they connect to: check
    /// the URL, then look the host up and check every address it has.
    #[allow(dead_code)] // used by the WinHTTP, Foundation and Java stacks
    fn allow_before(&self, url: &str) -> Result<(), Error> {
        use std::net::ToSocketAddrs;
        if self.check.is_none() {
            return Ok(());
        }
        self.allow(Hop::Url(url))?;
        let u = parse_url(url)?;
        let addrs = (u.host, u.port).to_socket_addrs().map_err(|e| Error::Io(format!("cannot resolve {}: {e}", u.host)))?;
        for a in addrs {
            self.allow(Hop::Addr(a.ip()))?;
        }
        Ok(())
    }

    fn cancelled(&self) -> bool {
        self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) || self.signal.is_some_and(|s| s.is_cancelled())
    }
}

/// Which HTTP stack to use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Backend {
    /// Built-in for `http://`, the system stack for `https://`.
    #[default]
    Auto,
    /// Built-in only. `https://` fails with [`Error::Unsupported`].
    Builtin,
    /// The system stack for both `http://` and `https://`.
    System,
}

/// A finished response.
#[derive(Clone, Debug)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    /// The final URL, after redirects.
    pub url: String,
    pub content_type: Option<String>,
}

/// Why a request failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidUrl(String),
    Io(String),
    Timeout,
    TooLarge,
    TooManyRedirects,
    /// The final status was not 2xx.
    Status(u16),
    Cancelled,
    /// No stack can do this here, for example https without libcurl.
    Unsupported(String),
    /// The server broke the HTTP rules.
    Protocol(String),
    /// [`Request::check`] refused a URL or an address; the text says why.
    Blocked(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::InvalidUrl(u) => write!(f, "invalid URL: {u}"),
            Error::Io(e) => write!(f, "I/O error: {e}"),
            Error::Timeout => f.write_str("request timed out"),
            Error::TooLarge => f.write_str("response body too large"),
            Error::TooManyRedirects => f.write_str("too many redirects"),
            Error::Status(s) => write!(f, "HTTP status {s}"),
            Error::Cancelled => f.write_str("request cancelled"),
            Error::Unsupported(e) => write!(f, "unsupported: {e}"),
            Error::Protocol(e) => write!(f, "HTTP protocol error: {e}"),
            Error::Blocked(e) => write!(f, "blocked: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// Fetches `req.url` with GET. A final status that is not 2xx is
/// [`Error::Status`].
pub fn get(req: &Request) -> Result<Response, Error> {
    let deadline = Instant::now() + req.timeout;
    parse_url(req.url)?;
    let resp = if req.backend == Backend::System { system::get(req, req.url, req.max_redirects, deadline) } else { builtin::get(req, deadline) };
    let resp = match resp {
        Err(Error::Cancelled) if req.signal.and_then(|s| s.reason()) == Some(CancelReason::Timeout) => return Err(Error::Timeout),
        r => r?,
    };
    if (200..300).contains(&resp.status) { Ok(resp) } else { Err(Error::Status(resp.status)) }
}

/// The name of the https stack, like "libcurl 8.11.0", or why there is
/// none.
pub fn system_backend() -> Result<&'static str, String> {
    system::name()
}

/// Time left until `deadline`, or [`Error::Timeout`] when none is left.
fn remaining(deadline: Instant) -> Result<Duration, Error> {
    match deadline.checked_duration_since(Instant::now()) {
        Some(d) if !d.is_zero() => Ok(d),
        _ => Err(Error::Timeout),
    }
}

/// Appends `data` to `body` with the checks every backend shares: the
/// cancel flag and the body limit.
fn push_body(req: &Request, body: &mut Vec<u8>, data: &[u8]) -> Result<(), Error> {
    if req.cancelled() {
        return Err(Error::Cancelled);
    }
    if body.len() + data.len() > req.max_bytes {
        return Err(Error::TooLarge);
    }
    body.extend_from_slice(data);
    Ok(())
}
