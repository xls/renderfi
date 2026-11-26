//! A small blocking HTTP client.
//!
//! - `http://` uses a built-in HTTP/1.1 client on every platform.
//! - `https://` uses the system stack: libcurl on Linux (see the cargo
//!   features), NSURLConnection on Apple, WinHTTP on Windows. Android has
//!   none yet.
//!
//! Only GET. Redirects are followed. A status that is not 2xx after the
//! redirects is [`Error::Status`].
//!
//! ```no_run
//! let req = rf_http::Request::new("http://example.com/");
//! let resp = rf_http::get(&req)?;
//! println!("{} bytes", resp.body.len());
//! # Ok::<(), rf_http::Error>(())
//! ```

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

mod builtin;
mod system;
mod url;

pub use url::{Url, join, origin, parse_url};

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
    /// Which HTTP stack to use. Default [`Backend::Auto`].
    pub backend: Backend,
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
            backend: Backend::Auto,
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel.is_some_and(|c| c.load(Ordering::Relaxed))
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
        }
    }
}

impl std::error::Error for Error {}

/// Fetches `req.url` with GET. A final status that is not 2xx is
/// [`Error::Status`].
pub fn get(req: &Request) -> Result<Response, Error> {
    let deadline = Instant::now() + req.timeout;
    parse_url(req.url)?;
    let resp = if req.backend == Backend::System {
        system::get(req, req.url, req.max_redirects, deadline)?
    } else {
        builtin::get(req, deadline)?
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
