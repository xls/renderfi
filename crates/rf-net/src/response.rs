//! What came back: [`Response`].

use crate::fetch::StreamHandle;
use crate::{Error, Headers, Json};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

/// An HTTP response. As with `fetch`, a 404 or a 500 is a response, not an
/// error: check [`Response::ok`], or turn it into one with
/// [`Response::error_for_status`].
pub struct Response {
    pub status: u16,
    /// The reason phrase ("Not Found"), or the standard one when the
    /// server or the OS stack gave none.
    pub status_text: String,
    /// The final URL, after redirects.
    pub url: String,
    /// True when one or more redirects were followed.
    pub redirected: bool,
    pub headers: Headers,
    /// The whole body. Empty for a streamed response
    /// ([`crate::Request::streaming`]): read it with [`Response::chunk`].
    pub body: Vec<u8>,
    /// True when the response came from the HTTP cache: nothing was sent,
    /// or the server said that the kept response is still good (a `304`).
    pub from_cache: bool,
    /// The HTTP version the answer came with: 11 for HTTP/1.1, 20 for
    /// HTTP/2, 30 for HTTP/3. 0 when it is not known (Foundation, the web,
    /// a response from the cache).
    pub http_version: u8,
    pub(crate) stream: Option<StreamHandle>,
}

impl Response {
    pub(crate) fn new(status: u16, status_text: String, url: String, headers: Headers) -> Response {
        let status_text = if status_text.is_empty() { reason(status).to_string() } else { status_text };
        Response { status, status_text, url, redirected: false, headers, body: Vec::new(), from_cache: false, http_version: 0, stream: None }
    }

    /// True for a status from 200 to 299.
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The response, or [`Error::Status`] when the status is not 2xx
    /// (what axios does).
    pub fn error_for_status(self) -> Result<Response, Error> {
        if self.ok() { Ok(self) } else { Err(Error::Status(self.status)) }
    }

    /// The first value of a header.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)
    }

    /// The `Content-Type` without its parameters, lower case
    /// (`application/json`).
    pub fn content_type(&self) -> Option<String> {
        self.header("content-type").map(|t| t.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
    }

    /// The body as text. Bytes that are not UTF-8 become U+FFFD (as
    /// `response.text()` does).
    pub fn text(&self) -> String {
        let b = self.body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&self.body);
        String::from_utf8_lossy(b).into_owned()
    }

    /// The body as JSON (`response.json()`).
    pub fn json(&self) -> Result<Json, Error> {
        Json::parse(&self.text()).map_err(Error::Json)
    }

    /// The next piece of the body (`reader.read()`): `Ok(None)` at the end.
    /// For a response that is not streamed, the first call gives the whole
    /// body (it moves out of [`Response::body`]).
    pub fn chunk(&mut self) -> Chunk<'_> {
        Chunk(self)
    }

    /// The next piece of a streamed body if one is there, without waiting:
    /// `None` when nothing is there yet; `Some(Ok(None))` at the end.
    pub fn try_chunk(&mut self) -> Option<Result<Option<Vec<u8>>, Error>> {
        let waker = std::task::Waker::noop();
        match Pin::new(&mut self.chunk()).poll(&mut Context::from_waker(waker)) {
            Poll::Ready(r) => Some(r),
            Poll::Pending => None,
        }
    }

    /// True for a response whose body comes in pieces.
    pub fn is_streaming(&self) -> bool {
        self.stream.is_some()
    }
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Response")
            .field("status", &self.status)
            .field("status_text", &self.status_text)
            .field("url", &self.url)
            .field("redirected", &self.redirected)
            .field("headers", &self.headers)
            .field("body", &format_args!("{} bytes", self.body.len()))
            .field("streaming", &self.stream.is_some())
            .finish()
    }
}

/// The future of [`Response::chunk`].
pub struct Chunk<'a>(&'a mut Response);

impl Future for Chunk<'_> {
    type Output = Result<Option<Vec<u8>>, Error>;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<Self::Output> {
        let r = &mut *self.0;
        match &r.stream {
            Some(s) => s.0.poll_chunk(cx),
            None if r.body.is_empty() => Poll::Ready(Ok(None)),
            None => Poll::Ready(Ok(Some(std::mem::take(&mut r.body)))),
        }
    }
}

/// The standard reason phrase of a status.
pub(crate) fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}
