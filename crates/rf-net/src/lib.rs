//! rf-net: the network layer for apps ported from the web.
//!
//! What a web app gets from the browser, for a native renderfi app:
//!
//! - [`Client::fetch`]: HTTP like `fetch` and axios. All methods, headers,
//!   bodies (bytes, text, JSON, forms, multipart, streams), the response's
//!   status, headers and body (bytes, text, JSON), streaming download and
//!   upload with progress, timeouts, cancel ([`AbortHandle`]), redirects,
//!   compressed bodies, a cookie jar per client, basic and bearer auth.
//!   As in a browser, connections are kept and used again (HTTP/2 where
//!   the OS stack has it), many requests run at the same time, and an
//!   HTTP cache keeps what the server allows ([`Client::cache`],
//!   [`Request::cache`]).
//! - [`Client::websocket`]: WebSockets (text, binary, ping and pong,
//!   close codes).
//! - [`Client::event_source`]: Server-Sent Events, with reconnects.
//! - [`Storage`]: a small `localStorage`: keys and values in a file per app.
//!
//! The bytes go through the OS network stack, never through code of this
//! crate that parses TLS: libcurl on Linux (opened at run time; without it
//! every request fails with a clear [`Error::Unsupported`]), WinHTTP on
//! Windows, NSURLSession on macOS and iOS, Java's `HttpURLConnection` and
//! `SSLSocket` on Android (through JNI), and the browser's `fetch`,
//! `WebSocket` and `EventSource` on the web. [`MockTransport`] answers
//! requests in tests, with no network at all.
//!
//! # Connections and the cache
//!
//! All HTTP goes through rf-http's shared connection layer
//! (`rf_http::stack`). There is one for the process: every [`Client`], and
//! renderfi's loader for pictures and other assets, use the same kept
//! connections, DNS answers and TLS sessions. At most 6 connections go to
//! one host; to an HTTP/2 host many requests are streams of one
//! connection (libcurl, NSURLSession, WinHTTP; Android speaks HTTP/1.1).
//! [`Response::http_version`] tells what an answer came with.
//!
//! The HTTP cache (`rf_http::cache`) is shared in the same way. It works
//! by the rules of HTTP for `GET`: `Cache-Control`, `Expires`, `ETag` and
//! `Last-Modified` with `304` answers, `Vary`. It is in memory; call
//! `rf_http::cache::enable_disk("my-app")` once to add a disk store.
//! [`Response::from_cache`] tells where an answer came from.
//!
//! # Async without a runtime
//!
//! A request returns a [`Fetch`] at once. The OS stack moves the bytes on
//! its own thread or queue, and a worker thread waits for the answer (up
//! to 32 at a time for a client; they end when there is no work). A `Fetch` is a `Future`, so it
//! works with any executor, and it has blocking and polling methods too.
//! [`UiExecutor`] is a tiny executor for the UI thread: it wakes the app's
//! event loop (through the wake callback it is given, for example
//! `rf_platform::Waker::wake`) when a task can go on, and the loop runs the
//! ready tasks once per turn and gets their results:
//!
//! ```no_run
//! use rf_net::{Client, Request, UiExecutor};
//! enum Msg { Users(Result<rf_util::Json, rf_net::Error>) }
//! let client = Client::new();
//! let exec: UiExecutor<Msg> = UiExecutor::new(|| { /* waker.wake() */ });
//! let fetch = client.fetch(Request::get("https://example.com/api/users"));
//! exec.spawn(async move { Msg::Users(async { fetch.await?.json() }.await) });
//! // in the event loop, once per turn:
//! for msg in exec.run() {
//!     match msg { Msg::Users(users) => { /* show them */ let _ = users; } }
//! }
//! ```
//!
//! # Security
//!
//! TLS certificates are checked unless a request turns it off
//! ([`Request::danger_accept_invalid_certs`]). A [`Check`] (the same as
//! renderfi's `FetchCheck`, see `Ui::document_fetch_check`) sees every URL
//! and, where the OS stack tells it, every address; a sandboxed document's
//! `OriginPolicy` is kept that way. Secret headers (`Authorization`,
//! `Cookie`, `Set-Cookie`, `Proxy-Authorization`) are never printed:
//! [`Headers`] hides them in `Debug`, and errors never hold them. A
//! redirect to another origin drops `Authorization` and `Cookie` headers
//! the app set.

mod client;
mod cookie;
mod exec;
mod fetch;
mod request;
mod response;
mod sse;
mod storage;
pub mod transport;
mod ws;
mod ws_frame;

#[cfg(target_arch = "wasm32")]
mod web;

pub use client::Client;
pub use cookie::{Cookie, CookieJar};
pub use exec::{TaskId, UiExecutor, block_on};
pub use fetch::{AbortHandle, Fetch, Progress};
pub use request::{Body, Method, Multipart, Redirect, Request, encode_component, encode_form};
pub use response::{Chunk, Response};
pub use sse::{EventSource, SseEvent, parse_sse};
pub use storage::Storage;
pub use transport::Transport;
pub use transport::mock::{MockRequest, MockResponse, MockSocket, MockTransport};
pub use ws::{WebSocket, WsEvent, WsRequest, WsState};

pub use rf_http::cache::{Cache, Mode as CacheMode};
pub use rf_http::{Headers, Hop, is_private_address, is_private_host, is_secret_header};
pub use rf_util::Json;
pub use rf_util::cancel::{CancelReason, CancelToken};
pub use rf_util::promise::{Promise, spawn_blocking};

use std::fmt;
use std::sync::Arc;

/// The caller's rule for where a request may go: it sees every URL (the
/// first one and each redirect) and every address a connection goes to,
/// where the OS stack tells it. `Err(why)` stops the request with
/// [`Error::Blocked`]. The same type as renderfi's `FetchCheck`.
pub type Check = Arc<dyn Fn(Hop) -> Result<(), String> + Send + Sync>;

/// Why a request, a WebSocket or a store call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The URL does not parse, or its scheme is not http(s) / ws(s).
    InvalidUrl(String),
    /// The request cannot be made as it is: a header with a line break, a
    /// body that cannot be sent again.
    InvalidRequest(String),
    /// The connection failed: no such host, refused, reset.
    Io(String),
    /// TLS failed, for example a certificate that is not valid.
    Tls(String),
    Timeout,
    /// [`AbortHandle::abort`], or the handle was dropped.
    Cancelled,
    /// The body is larger than [`Request::max_bytes`].
    TooLarge,
    TooManyRedirects,
    /// The server broke the HTTP or WebSocket rules.
    Protocol(String),
    /// A [`Check`] refused a URL or an address; the text says why.
    Blocked(String),
    /// No stack can do this here, for example https on Linux without
    /// libcurl.
    Unsupported(String),
    /// [`Response::error_for_status`]: the status was not 2xx.
    Status(u16),
    /// The body is not valid JSON; the text says where.
    Json(String),
    /// The WebSocket or event source is closed.
    Closed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::InvalidUrl(u) => write!(f, "invalid URL: {u}"),
            Error::InvalidRequest(e) => write!(f, "invalid request: {e}"),
            Error::Io(e) => write!(f, "network error: {e}"),
            Error::Tls(e) => write!(f, "TLS error: {e}"),
            Error::Timeout => f.write_str("request timed out"),
            Error::Cancelled => f.write_str("request cancelled"),
            Error::TooLarge => f.write_str("response body too large"),
            Error::TooManyRedirects => f.write_str("too many redirects"),
            Error::Protocol(e) => write!(f, "protocol error: {e}"),
            Error::Blocked(e) => write!(f, "blocked: {e}"),
            Error::Unsupported(e) => write!(f, "unsupported: {e}"),
            Error::Status(s) => write!(f, "HTTP status {s}"),
            Error::Json(e) => write!(f, "bad JSON: {e}"),
            Error::Closed => f.write_str("connection closed"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rf_http::Error> for Error {
    fn from(e: rf_http::Error) -> Error {
        match e {
            rf_http::Error::InvalidUrl(u) => Error::InvalidUrl(u),
            rf_http::Error::InvalidRequest(e) => Error::InvalidRequest(e),
            rf_http::Error::Io(e) => Error::Io(e),
            rf_http::Error::Tls(e) => Error::Tls(e),
            rf_http::Error::Timeout => Error::Timeout,
            rf_http::Error::TooLarge => Error::TooLarge,
            rf_http::Error::TooManyRedirects => Error::TooManyRedirects,
            rf_http::Error::Status(s) => Error::Status(s),
            rf_http::Error::Cancelled => Error::Cancelled,
            rf_http::Error::Unsupported(e) => Error::Unsupported(e),
            rf_http::Error::Protocol(e) => Error::Protocol(e),
            rf_http::Error::Blocked(e) => Error::Blocked(e),
        }
    }
}

/// The name of the OS network stack this build uses, like "libcurl 8.11.0",
/// or why there is none.
pub fn system_name() -> Result<String, String> {
    transport::system().map(|t| t.name())
}
