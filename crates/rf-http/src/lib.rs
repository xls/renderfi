//! HTTP through the OS network stacks, for renderfi and rf-net.
//!
//! - [`stack`]: the shared connection layer. One for the process:
//!   connections are kept and used again (keep-alive, HTTP/2 where the OS
//!   stack has it), by [`get`] and by rf-net's `fetch`.
//! - [`cache`]: the HTTP cache (`Cache-Control`, `ETag`, `Last-Modified`,
//!   `Vary`), in memory and, when the app turns it on, on disk. Shared in
//!   the same way.
//! - [`get`]: a small blocking GET for assets and pictures, on top of
//!   both.
//!
//! Which stack [`get`] uses:
//! - `https://` uses the system stack: libcurl on Linux (see the cargo
//!   features), NSURLSession on Apple, WinHTTP on Windows, Java's
//!   `HttpURLConnection` on Android (through JNI, see [`android_sys`]).
//! - `http://` uses a built-in HTTP/1.1 client on every platform (one
//!   connection per request), or the system stack with
//!   [`Backend::System`].
//! - The web (WebAssembly): no sockets and no waiting. [`web::fetch`] asks
//!   the page's `fetch` and gives the answer later; [`get`] fails.
//!
//! Only GET. Redirects are followed. A status that is not 2xx after the
//! redirects is [`Error::Status`]. The system stack is asked for
//! compressed bodies (gzip, and brotli where the stack decodes it).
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

use rf_util::cancel::{CancelReason, CancelToken};
use rf_util::time::Instant;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Java's HTTP and TLS through JNI (also used by rf-net).
#[cfg(target_os = "android")]
pub mod android_sys;
mod builtin;
pub mod cache;
/// libcurl's table and constants (also used by rf-net).
#[cfg(all(unix, not(target_vendor = "apple"), not(target_os = "android")))]
pub mod curl_sys;
pub mod headers;
mod net;
pub mod stack;
mod url;
#[cfg(target_arch = "wasm32")]
pub mod web;
/// WinHTTP's functions and constants (also used by rf-net).
#[cfg(windows)]
pub mod winhttp_sys;

pub use cache::parse_http_date;
pub use headers::{Headers, is_secret_header};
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
    /// they really connect to, for every request (also on a connection
    /// that is used again). WinHTTP, Foundation and Java (Android) cannot
    /// tell it: there the name is looked up and checked before each
    /// request. Every redirect is checked before it is followed, on every
    /// stack.
    ///
    /// A request with a check gets from the cache only what a request
    /// with a check stored (see [`cache`]).
    pub check: Option<Check<'a>>,
    /// How to use the HTTP cache ([`cache::shared`]). Default: the rules
    /// of HTTP.
    pub cache: cache::Mode,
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
            cache: cache::Mode::Default,
        }
    }

    /// Ask `check` about a step.
    fn allow(&self, hop: Hop) -> Result<(), Error> {
        match self.check {
            Some(Check(f)) => f(hop).map_err(Error::Blocked),
            None => Ok(()),
        }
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
    /// The request cannot be made as it is, for example a header with a
    /// zero byte.
    InvalidRequest(String),
    Io(String),
    /// TLS failed, for example a certificate that is not valid.
    Tls(String),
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
            Error::InvalidRequest(e) => write!(f, "invalid request: {e}"),
            Error::Io(e) => write!(f, "I/O error: {e}"),
            Error::Tls(e) => write!(f, "TLS error: {e}"),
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
    let resp = match follow(req, deadline) {
        Err(Error::Cancelled) if req.signal.and_then(|s| s.reason()) == Some(CancelReason::Timeout) => return Err(Error::Timeout),
        r => r?,
    };
    if (200..300).contains(&resp.status) { Ok(resp) } else { Err(Error::Status(resp.status)) }
}

/// One response as a stack gave it.
struct Reply {
    status: u16,
    status_text: String,
    headers: Headers,
    body: Vec<u8>,
}

/// Follows redirects from `req.url` and uses the cache. Returns the final
/// response, whatever its status.
fn follow(req: &Request, deadline: Instant) -> Result<Response, Error> {
    let cache = cache::shared();
    let headers: Headers = [("User-Agent", "renderfi"), ("Accept", "*/*")].into_iter().collect();
    let mut current = req.url.to_string();
    let mut redirects = 0;
    loop {
        let url = parse_url(&current)?;
        req.allow(Hop::Url(&current))?;
        if req.cancelled() {
            return Err(Error::Cancelled);
        }
        let system = url.scheme == "https" || req.backend == Backend::System;
        if system && req.backend == Backend::Builtin {
            return Err(Error::Unsupported("https with Backend::Builtin (it is http only)".into()));
        }
        let query = cache::Query { url: &current, headers: &headers, mode: req.cache, checked: req.check.is_some(), partition: 0, account: 0 };
        let plan = cache.plan(&query);
        // the answer: a kept one, or the server's
        let answer = match &plan {
            cache::Plan::Hit(e) => Ok(e.clone()),
            // what a browser answers when only the cache may be used
            cache::Plan::Missing => return Err(Error::Status(504)),
            cache::Plan::Fetch(_) | cache::Plan::Bypass => {
                let validated = match &plan {
                    cache::Plan::Fetch(e) => e.as_ref(),
                    _ => None,
                };
                let mut send = headers.clone();
                if let Some(e) = validated {
                    cache::Cache::conditions(e, &mut send);
                }
                let reply = if system { system_once(req, &current, &send, deadline)? } else { builtin::once(req, &url, &send, deadline)? };
                let kept = if matches!(plan, cache::Plan::Fetch(_)) { cache.store(&query, validated, reply.status, &reply.status_text, &reply.headers, &reply.body) } else { None };
                kept.ok_or(reply)
            }
        };
        let (status, answer_headers) = match &answer {
            Ok(e) => (e.status, &e.headers),
            Err(reply) => (reply.status, &reply.headers),
        };
        if matches!(status, 301 | 302 | 303 | 307 | 308)
            && let Some(location) = answer_headers.get("location")
        {
            if redirects >= req.max_redirects {
                return Err(Error::TooManyRedirects);
            }
            redirects += 1;
            current = join(&current, location)?;
            continue;
        }
        let content_type = answer_headers.get("content-type").map(str::to_string);
        let body = match answer {
            Ok(e) if e.body.len() > req.max_bytes => return Err(Error::TooLarge),
            Ok(e) => e.body.to_vec(),
            Err(reply) => reply.body,
        };
        return Ok(Response { status, body, url: current, content_type });
    }
}

/// The caller's side of one exchange on the system stack: the body is
/// collected under the limits of the request.
struct Collect<'r> {
    req: &'r Request<'r>,
    head: Option<stack::Head>,
    body: Vec<u8>,
}

impl stack::Io for Collect<'_> {
    fn read_body(&mut self, _: &mut [u8]) -> Result<usize, Error> {
        Ok(0)
    }
    fn sent(&mut self, _: u64) {}
    fn head(&mut self, head: stack::Head) -> Result<(), Error> {
        let plain = head.decoded || !head.headers.contains("content-encoding");
        let length = head.headers.get("content-length").and_then(|v| v.trim().parse::<u64>().ok());
        if plain && length.is_some_and(|n| n > self.req.max_bytes as u64) {
            return Err(Error::TooLarge);
        }
        self.head = Some(head);
        Ok(())
    }
    fn data(&mut self, bytes: &[u8]) -> Result<(), Error> {
        push_body(self.req, &mut self.body, bytes)
    }
    fn cancelled(&self) -> bool {
        self.req.cancelled()
    }
    fn check_addr(&mut self, ip: std::net::IpAddr) -> Result<(), Error> {
        self.req.allow(Hop::Addr(ip))
    }
}

/// One GET of `url` on the system stack. It follows no redirect.
fn system_once(req: &Request, url: &str, headers: &Headers, deadline: Instant) -> Result<Reply, Error> {
    let stack = stack::system().map_err(Error::Unsupported)?;
    remaining(deadline)?;
    let wire = stack::Wire {
        method: "GET",
        url,
        headers,
        body: stack::WireBody::None,
        deadline: Some(deadline),
        connect_timeout: req.connect_timeout,
        accept_invalid_certs: false,
        decode: true,
        check_addr: req.check.is_some(),
        long: false,
    };
    let mut io = Collect { req, head: None, body: Vec::new() };
    stack.exchange(&wire, &mut io)?;
    if req.cancelled() {
        return Err(Error::Cancelled);
    }
    let head = io.head.ok_or_else(|| Error::Protocol("the server sent no response".into()))?;
    // a stack that was told to decode either decodes or asks for no
    // encoding; a server that encodes all the same broke the rules
    let encoding = head.headers.get("content-encoding").unwrap_or("").trim().to_ascii_lowercase();
    if !head.decoded && !io.body.is_empty() && !matches!(encoding.as_str(), "" | "identity") {
        return Err(Error::Protocol(format!("the body is encoded with {encoding}, which was not asked for")));
    }
    Ok(Reply { status: head.status, status_text: head.status_text, headers: head.headers, body: io.body })
}

/// The name of the https stack, like "libcurl 8.11.0", or why there is
/// none.
pub fn system_backend() -> Result<&'static str, String> {
    stack::system().map(|s| s.name())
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
