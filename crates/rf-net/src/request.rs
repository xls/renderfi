//! What to send: [`Request`] with its [`Method`], headers and [`Body`].

use crate::fetch::Progress;
use crate::{CacheMode, Check, Error, Headers, Hop, Json};
use rf_util::cancel::CancelToken;
use std::fmt;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

/// An HTTP method.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Method {
    #[default]
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
    /// Any other method, in upper case as it is sent.
    Other(String),
}

impl Method {
    pub fn as_str(&self) -> &str {
        match self {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
            Method::Options => "OPTIONS",
            Method::Other(m) => m,
        }
    }

    /// A method from its name, in any case (`"post"` is [`Method::Post`]).
    pub fn parse(name: &str) -> Method {
        match name.to_ascii_uppercase().as_str() {
            "GET" => Method::Get,
            "HEAD" => Method::Head,
            "POST" => Method::Post,
            "PUT" => Method::Put,
            "PATCH" => Method::Patch,
            "DELETE" => Method::Delete,
            "OPTIONS" => Method::Options,
            other => Method::Other(other.to_string()),
        }
    }
}

/// What a request sends after its headers.
#[derive(Default)]
pub enum Body {
    #[default]
    Empty,
    Bytes(Vec<u8>),
    /// Read while it is sent (upload progress follows it). The length, when
    /// known, goes into `Content-Length`; without it the body is sent
    /// chunked. A stream cannot be sent twice: a 307 or 308 redirect is
    /// then not followed.
    Stream(Box<dyn Read + Send>, Option<u64>),
}

impl Body {
    /// The length when it is known.
    pub fn len(&self) -> Option<u64> {
        match self {
            Body::Empty => Some(0),
            Body::Bytes(b) => Some(b.len() as u64),
            Body::Stream(_, n) => *n,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == Some(0)
    }
}

impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Body::Empty => f.write_str("Empty"),
            Body::Bytes(b) => write!(f, "Bytes({} bytes)", b.len()),
            Body::Stream(_, n) => write!(f, "Stream({n:?})"),
        }
    }
}

/// What to do with a redirect (3xx with a `Location`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redirect {
    /// Follow up to this many (fetch: `redirect: "follow"`, 20).
    Follow(u32),
    /// Give the redirect response to the app (fetch: `"manual"`).
    Manual,
    /// Fail with [`Error::TooManyRedirects`] (fetch: `"error"`).
    Error,
}

/// One HTTP request. Make it with [`Request::get`], [`Request::post`] or
/// [`Request::new`] and the builder methods; give it to
/// [`crate::Client::fetch`].
///
/// ```
/// use rf_net::{Request, Json};
/// let req = Request::post("https://example.com/api/items")
///     .bearer("token")
///     .json(&Json::obj([("name", Json::from("box"))]))
///     .timeout(std::time::Duration::from_secs(10));
/// assert_eq!(req.headers.get("content-type"), Some("application/json"));
/// ```
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Headers,
    pub body: Body,
    /// Limit for the whole request, the body included. `None`: the
    /// client's default (30 s). `Some(Duration::ZERO)`: no limit.
    pub timeout: Option<Duration>,
    /// Limit for each connect. Default 10 s.
    pub connect_timeout: Duration,
    pub redirect: Redirect,
    /// Send and store cookies of the client's jar. Default true (fetch:
    /// `credentials: "include"`).
    pub cookies: bool,
    /// Largest response body. A larger one is [`Error::TooLarge`]. Default
    /// 256 MiB. With [`Request::streaming`] it limits nothing: the app reads
    /// the body piece by piece.
    pub max_bytes: usize,
    /// The response comes as soon as its headers are there, and the body
    /// is read with [`crate::Response::chunk`].
    pub streaming: bool,
    /// Do not check the server's TLS certificate. Only for a test server
    /// with a certificate of its own; never for anything else.
    pub danger_accept_invalid_certs: bool,
    /// Asked about every URL and address; see [`Check`].
    pub check: Option<Check>,
    /// Called on a worker thread whenever bytes were sent or received.
    /// Keep it short (store the numbers, wake the event loop).
    pub on_progress: Option<Arc<dyn Fn(Progress) + Send + Sync>>,
    /// A cancel token (fetch's `signal`): when it ends, the request stops
    /// with [`Error::Cancelled`] ([`Error::Timeout`] for a token that
    /// timed out). One token can stop a whole group of requests.
    pub signal: Option<CancelToken>,
    /// How this request uses the HTTP cache (fetch's `cache` option).
    /// Default: the rules of HTTP. Only a `GET` that is not streamed uses
    /// the cache at all.
    pub cache: CacheMode,
    /// A mistake of the builder methods, reported when the request starts.
    pub(crate) error: Option<Error>,
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &self.headers)
            .field("body", &self.body)
            .field("timeout", &self.timeout)
            .field("redirect", &self.redirect)
            .field("streaming", &self.streaming)
            .finish_non_exhaustive()
    }
}

impl Request {
    pub fn new(method: Method, url: impl Into<String>) -> Request {
        Request {
            method,
            url: url.into(),
            headers: Headers::new(),
            body: Body::Empty,
            timeout: None,
            connect_timeout: Duration::from_secs(10),
            redirect: Redirect::Follow(20),
            cookies: true,
            max_bytes: 256 << 20,
            streaming: false,
            danger_accept_invalid_certs: false,
            check: None,
            on_progress: None,
            signal: None,
            cache: CacheMode::Default,
            error: None,
        }
    }

    pub fn get(url: impl Into<String>) -> Request {
        Request::new(Method::Get, url)
    }
    pub fn head(url: impl Into<String>) -> Request {
        Request::new(Method::Head, url)
    }
    pub fn post(url: impl Into<String>) -> Request {
        Request::new(Method::Post, url)
    }
    pub fn put(url: impl Into<String>) -> Request {
        Request::new(Method::Put, url)
    }
    pub fn patch(url: impl Into<String>) -> Request {
        Request::new(Method::Patch, url)
    }
    pub fn delete(url: impl Into<String>) -> Request {
        Request::new(Method::Delete, url)
    }

    /// Sets a header (replacing its values).
    pub fn header(mut self, name: &str, value: &str) -> Request {
        self.headers.set(name, value);
        self
    }

    /// Adds query parameters to the URL, encoded (axios: `params`).
    pub fn query<K: AsRef<str>, V: AsRef<str>>(mut self, pairs: &[(K, V)]) -> Request {
        if pairs.is_empty() {
            return self;
        }
        let (base, fragment) = match self.url.split_once('#') {
            Some((b, f)) => (b.to_string(), Some(f.to_string())),
            None => (self.url.clone(), None),
        };
        let sep = if !base.contains('?') {
            "?"
        } else if base.ends_with('?') || base.ends_with('&') {
            ""
        } else {
            "&"
        };
        self.url = format!("{base}{sep}{}", encode_form(pairs));
        if let Some(f) = fragment {
            self.url.push('#');
            self.url.push_str(&f);
        }
        self
    }

    /// `Authorization: Bearer <token>`.
    pub fn bearer(self, token: &str) -> Request {
        self.header("Authorization", &format!("Bearer {token}"))
    }

    /// `Authorization: Basic ...` from a user name and a password.
    pub fn basic_auth(self, user: &str, password: &str) -> Request {
        let token = rf_util::json::base64(format!("{user}:{password}").as_bytes());
        self.header("Authorization", &format!("Basic {token}"))
    }

    /// The body as bytes. Sets no content type.
    pub fn body(mut self, bytes: impl Into<Vec<u8>>) -> Request {
        self.body = Body::Bytes(bytes.into());
        self
    }

    /// A text body, `text/plain; charset=utf-8` unless a type is set.
    pub fn text(mut self, text: impl Into<String>) -> Request {
        self.body = Body::Bytes(text.into().into_bytes());
        self.default_type("text/plain; charset=utf-8")
    }

    /// A JSON body, `application/json` unless a type is set.
    pub fn json(mut self, value: &Json) -> Request {
        self.body = Body::Bytes(value.to_string().into_bytes());
        self.default_type("application/json")
    }

    /// An HTML form body (`application/x-www-form-urlencoded`).
    pub fn form<K: AsRef<str>, V: AsRef<str>>(mut self, pairs: &[(K, V)]) -> Request {
        self.body = Body::Bytes(encode_form(pairs).into_bytes());
        self.default_type("application/x-www-form-urlencoded")
    }

    /// A `multipart/form-data` body (fetch: a `FormData`).
    pub fn multipart(mut self, form: Multipart) -> Request {
        let (content_type, bytes) = form.encode();
        self.body = Body::Bytes(bytes);
        self.headers.set("Content-Type", content_type);
        self
    }

    /// A body read from `reader` while it is sent. `len`: its length when
    /// known.
    pub fn stream(mut self, reader: impl Read + Send + 'static, len: Option<u64>) -> Request {
        self.body = Body::Stream(Box::new(reader), len);
        self
    }

    pub fn timeout(mut self, limit: Duration) -> Request {
        self.timeout = Some(limit);
        self
    }

    /// Stop the request when `token` ends, as `fetch(url, { signal })`.
    /// Use one token for a group: a screen, a route, a search box whose
    /// old requests must stop when a new one starts.
    pub fn signal(mut self, token: &CancelToken) -> Request {
        self.signal = Some(token.clone());
        self
    }

    /// No time limit (event streams, long downloads).
    pub fn no_timeout(mut self) -> Request {
        self.timeout = Some(Duration::ZERO);
        self
    }

    pub fn redirect(mut self, policy: Redirect) -> Request {
        self.redirect = policy;
        self
    }

    /// Neither send nor store cookies (fetch: `credentials: "omit"`).
    pub fn no_cookies(mut self) -> Request {
        self.cookies = false;
        self
    }

    pub fn max_bytes(mut self, limit: usize) -> Request {
        self.max_bytes = limit;
        self
    }

    /// See [`Request::streaming`].
    pub fn streaming(mut self) -> Request {
        self.streaming = true;
        self
    }

    /// See the field of the same name. Only for test servers.
    pub fn danger_accept_invalid_certs(mut self) -> Request {
        self.danger_accept_invalid_certs = true;
        self
    }

    /// How this request uses the HTTP cache, as `fetch(url, { cache })`:
    /// [`CacheMode::NoStore`] to go around it, [`CacheMode::Reload`] for a
    /// new copy, [`CacheMode::NoCache`] to check with the server first.
    pub fn cache(mut self, mode: CacheMode) -> Request {
        self.cache = mode;
        self
    }

    /// Ask `check` about every URL and address (see [`Check`]).
    pub fn check(mut self, check: impl Fn(Hop) -> Result<(), String> + Send + Sync + 'static) -> Request {
        self.check = Some(Arc::new(check));
        self
    }

    /// See the field of the same name.
    pub fn on_progress(mut self, f: impl Fn(Progress) + Send + Sync + 'static) -> Request {
        self.on_progress = Some(Arc::new(f));
        self
    }

    /// Sets `Content-Type` when the app set none.
    fn default_type(mut self, content_type: &str) -> Request {
        if !self.headers.contains("content-type") {
            self.headers.set("Content-Type", content_type);
        }
        self
    }

    /// Keeps the first mistake found while the request was built; the
    /// request then fails with it when it starts.
    #[allow(dead_code)] // used by the web build and the C API
    pub(crate) fn fail(mut self, e: Error) -> Request {
        self.error.get_or_insert(e);
        self
    }
}

/// A `multipart/form-data` body: text fields and files.
#[derive(Clone, Debug, Default)]
pub struct Multipart {
    parts: Vec<Part>,
}

#[derive(Clone, Debug)]
struct Part {
    name: String,
    file_name: Option<String>,
    content_type: Option<String>,
    data: Vec<u8>,
}

impl Multipart {
    pub fn new() -> Multipart {
        Multipart::default()
    }

    /// A text field.
    pub fn text(mut self, name: &str, value: &str) -> Multipart {
        self.parts.push(Part { name: name.into(), file_name: None, content_type: None, data: value.as_bytes().to_vec() });
        self
    }

    /// A file field. `content_type`: like `image/png`; empty is
    /// `application/octet-stream`.
    pub fn file(mut self, name: &str, file_name: &str, content_type: &str, data: impl Into<Vec<u8>>) -> Multipart {
        let content_type = if content_type.is_empty() { "application/octet-stream" } else { content_type };
        self.parts.push(Part { name: name.into(), file_name: Some(file_name.into()), content_type: Some(content_type.into()), data: data.into() });
        self
    }

    /// The `Content-Type` (with the boundary) and the body.
    pub fn encode(&self) -> (String, Vec<u8>) {
        // a boundary that is in none of the parts
        let mut boundary;
        loop {
            boundary = format!("----renderfi{:016x}{:016x}", random_u64(), random_u64());
            let b = boundary.as_bytes();
            if !self.parts.iter().any(|p| p.data.windows(b.len()).any(|w| w == b)) {
                break;
            }
        }
        // names in quotes: a quote and a line break are escaped as browsers do
        let quote = |s: &str| s.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
        let mut out = Vec::new();
        for p in &self.parts {
            out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"", quote(&p.name)).as_bytes());
            if let Some(f) = &p.file_name {
                out.extend_from_slice(format!("; filename=\"{}\"", quote(f)).as_bytes());
            }
            out.extend_from_slice(b"\r\n");
            if let Some(t) = &p.content_type {
                out.extend_from_slice(format!("Content-Type: {}\r\n", quote(t)).as_bytes());
            }
            out.extend_from_slice(b"\r\n");
            out.extend_from_slice(&p.data);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        (format!("multipart/form-data; boundary={boundary}"), out)
    }
}

/// Percent-encodes `s` for a URL path segment or query value
/// (`encodeURIComponent`): everything but `A-Z a-z 0-9 - _ . ! ~ * ' ( )`.
pub fn encode_component(s: &str) -> String {
    encode(s, false)
}

/// `a=1&b=x+y`: pairs as `application/x-www-form-urlencoded` (spaces are
/// `+`), for form bodies and query strings.
pub fn encode_form<K: AsRef<str>, V: AsRef<str>>(pairs: &[(K, V)]) -> String {
    let mut out = String::new();
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        out.push_str(&encode(k.as_ref(), true));
        out.push('=');
        out.push_str(&encode(v.as_ref(), true));
    }
    out
}

fn encode(s: &str, form: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => out.push(b as char),
            b'!' | b'~' | b'\'' | b'(' | b')' if !form => out.push(b as char),
            b' ' if form => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 64 bits that are hard to guess: the standard library's random hash
/// keys (seeded from the OS's random source), a counter and the clock.
/// For multipart boundaries and WebSocket keys and masks; not for secrets.
pub(crate) fn random_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(COUNT.fetch_add(1, Ordering::Relaxed));
    h.write_u128(rf_util::time::unix_time().as_nanos());
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings() {
        assert_eq!(encode_component("a b/ä?&=~'"), "a%20b%2F%C3%A4%3F%26%3D~'");
        assert_eq!(encode_form(&[("q", "a b&c"), ("n", "1")]), "q=a+b%26c&n=1");
    }

    #[test]
    fn query_goes_before_the_fragment() {
        let r = Request::get("http://h/p#top").query(&[("a", "1 2")]);
        assert_eq!(r.url, "http://h/p?a=1+2#top");
        let r = Request::get("http://h/p?x=1").query(&[("a", "b")]);
        assert_eq!(r.url, "http://h/p?x=1&a=b");
    }

    #[test]
    fn auth_and_types() {
        let r = Request::get("http://h/").basic_auth("Aladdin", "open sesame");
        assert_eq!(r.headers.get("authorization"), Some("Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=="));
        let r = Request::post("http://h/").header("Content-Type", "text/x").text("hi");
        assert_eq!(r.headers.get("content-type"), Some("text/x"));
        let r = Request::post("http://h/").form(&[("a", "b")]);
        assert_eq!(r.headers.get("content-type"), Some("application/x-www-form-urlencoded"));
        assert!(matches!(r.body, Body::Bytes(ref b) if b == b"a=b"));
        assert!(!format!("{:?}", Request::get("http://h/").bearer("s3cret")).contains("s3cret"));
    }

    #[test]
    fn multipart_body() {
        let (ct, body) = Multipart::new().text("title", "Hello").file("file", "a\".txt", "text/plain", b"data".to_vec()).encode();
        let boundary = ct.strip_prefix("multipart/form-data; boundary=").unwrap();
        let text = String::from_utf8(body).unwrap();
        let want = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHello\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a%22.txt\"\r\nContent-Type: text/plain\r\n\r\ndata\r\n\
             --{boundary}--\r\n"
        );
        assert_eq!(text, want);
    }

    #[test]
    fn methods() {
        assert_eq!(Method::parse("patch"), Method::Patch);
        assert_eq!(Method::parse("purge").as_str(), "PURGE");
    }
}
