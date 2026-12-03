//! The shared connection layer: one HTTP exchange through the OS network
//! stack, on connections that are kept and used again.
//!
//! There is one layer for the whole process. [`crate::get`] (renderfi's
//! assets and pictures) and rf-net (`fetch`) both use it, so a picture
//! and an API call to the same host share connections, the DNS answers
//! and the TLS sessions, as in a browser:
//!
//! | system | stack | what is shared |
//! |---|---|---|
//! | Linux, other Unix | libcurl, one multi handle on one thread | the connection pool (6 per host), HTTP/2 streams on one connection, DNS answers, TLS sessions |
//! | macOS, iOS | one `NSURLSession` | Foundation's pool (6 per host), HTTP/2 and HTTP/3 |
//! | Windows | one WinHTTP session | WinHTTP's pool (6 per host), HTTP/2 (HTTP/3 where Windows has it) |
//! | Android | `HttpURLConnection` | Java's keep-alive pool, HTTP/1.1 only |
//!
//! A [`Stack`] does one exchange and nothing more: it follows no redirect
//! and keeps no cookies and no cache (its callers do all three, so they
//! work the same on every system and a check sees every step). It may
//! decode compressed bodies itself ([`Head::decoded`]).
//!
//! [`Stack::exchange`] blocks its thread until the exchange ends. The
//! bytes move on the stack's own thread or queue: the calling thread only
//! waits and hands the pieces to its [`Io`].

use crate::{Error, Headers};
use rf_util::time::Instant;
use std::net::IpAddr;
use std::time::Duration;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_vendor = "apple")]
pub mod apple;
#[cfg(rf_curl)]
mod curl;
#[cfg(windows)]
pub mod winhttp;

/// One HTTP exchange as the stack sends it. The headers are final.
#[derive(Debug)]
pub struct Wire<'a> {
    pub method: &'a str,
    /// An absolute `http://` or `https://` URL.
    pub url: &'a str,
    pub headers: &'a Headers,
    pub body: WireBody<'a>,
    /// When the whole exchange must be done. `None`: no limit.
    pub deadline: Option<Instant>,
    pub connect_timeout: Duration,
    pub accept_invalid_certs: bool,
    /// The stack may ask the server for compressed bodies (gzip, deflate,
    /// and brotli or zstd where it can decode them) and decode them: the
    /// caller set no `Accept-Encoding` of its own.
    pub decode: bool,
    /// The caller wants [`Io::check_addr`] calls (a check is set).
    pub check_addr: bool,
    /// The exchange may take long, or its [`Io`] may block (an event
    /// stream, a download that the app reads piece by piece). The stack
    /// gives it a connection of its own, so it holds up no other request.
    pub long: bool,
}

/// The body of a [`Wire`].
#[derive(Debug)]
pub enum WireBody<'a> {
    None,
    Bytes(&'a [u8]),
    /// Pull it with [`Io::read_body`]. The length, when known.
    Stream(Option<u64>),
}

/// The status line and the headers of a response.
#[derive(Clone, Debug)]
pub struct Head {
    pub status: u16,
    /// The reason phrase, or empty.
    pub status_text: String,
    pub headers: Headers,
    /// The stack decoded the body: the bytes given to [`Io::data`] are the
    /// plain body.
    pub decoded: bool,
    /// The HTTP version the answer came with: 11 for HTTP/1.1, 20 for
    /// HTTP/2, 30 for HTTP/3 (10 for HTTP/1.0). 0 when the stack does not
    /// tell (Foundation).
    pub version: u8,
}

/// The caller's side of one exchange: what the stack reads from and
/// writes to. Every call comes on the thread that called
/// [`Stack::exchange`]. Every method may return an error; the stack then
/// stops and returns that error.
pub trait Io {
    /// The next bytes of a [`WireBody::Stream`]; 0 at its end.
    fn read_body(&mut self, buf: &mut [u8]) -> Result<usize, Error>;
    /// Body bytes sent so far.
    fn sent(&mut self, bytes: u64);
    /// The response head, before any body byte.
    fn head(&mut self, head: Head) -> Result<(), Error>;
    /// Body bytes, in order.
    fn data(&mut self, bytes: &[u8]) -> Result<(), Error>;
    /// True when the caller cancelled; the stack stops as soon as it can.
    fn cancelled(&self) -> bool;
    /// The address a connection goes to, before the request is sent on it
    /// (only when [`Wire::check_addr`]; a stack that cannot tell does not
    /// call it). Asked for every request, also on a connection that is
    /// used again.
    fn check_addr(&mut self, ip: IpAddr) -> Result<(), Error>;
}

/// An HTTP stack with its shared connections.
pub trait Stack: Send + Sync + 'static {
    /// A name for logs and errors, like "libcurl 8.11.0".
    fn name(&self) -> &str;
    /// One HTTP exchange. Blocks this thread until it ends.
    fn exchange(&self, req: &Wire, io: &mut dyn Io) -> Result<(), Error>;
}

/// The OS network stack of this target with its shared connections (made
/// at the first call), or why there is none.
pub fn system() -> Result<&'static dyn Stack, String> {
    #[cfg(rf_curl)]
    return curl::stack();
    #[cfg(target_vendor = "apple")]
    return Ok(apple::stack());
    #[cfg(windows)]
    return Ok(winhttp::stack());
    #[cfg(target_os = "android")]
    return Ok(android::stack());
    #[allow(unreachable_code)]
    Err(if cfg!(target_arch = "wasm32") {
        "the web has no stack: the browser does the work".into()
    } else if cfg!(unix) {
        "https needs libcurl, and this build has none (feature no-curl, or no curl feature)".into()
    } else {
        "this system has no HTTP stack yet".into()
    })
}

/// The time left until `deadline`, or [`Error::Timeout`]. `None`: no limit.
pub fn time_left(deadline: Option<Instant>) -> Result<Option<Duration>, Error> {
    match deadline {
        None => Ok(None),
        Some(d) => match d.checked_duration_since(Instant::now()) {
            Some(left) if !left.is_zero() => Ok(Some(left)),
            _ => Err(Error::Timeout),
        },
    }
}

/// For stacks that cannot say which address they connect to (Foundation,
/// WinHTTP, Java's `HttpURLConnection`): look the host up and check every
/// address it has.
pub fn check_before(url: &str, check: &mut dyn FnMut(IpAddr) -> Result<(), Error>) -> Result<(), Error> {
    use std::net::ToSocketAddrs;
    let u = crate::parse_url(url)?;
    for a in (u.host, u.port).to_socket_addrs().map_err(|e| Error::Io(format!("cannot resolve {}: {e}", u.host)))? {
        check(a.ip())?;
    }
    Ok(())
}

/// How often a thread that waits for its exchange looks at the cancel
/// flag and the deadline.
#[allow(dead_code)] // not every stack uses it
pub(crate) const POLL: Duration = Duration::from_millis(50);
