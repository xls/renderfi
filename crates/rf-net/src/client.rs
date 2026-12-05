//! [`Client`]: settings, the cookie jar, and the driver that runs one
//! request (redirects, cookies, decoding) over a [`Transport`].

use crate::fetch::{Shared, StreamHandle};
use crate::request::Body;
use crate::transport::{Head, Io, Transport, Wire, WireBody};
use crate::{Check, CookieJar, Error, EventSource, Fetch, Headers, Hop, Request, Response, WebSocket, WsRequest};
use rf_http::cache::{Cache, Entry, Plan, Query};
use rf_util::pool::Pool;
use rf_util::time::Instant;
use std::io::Read;
use std::net::IpAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Settings of a client; cheap to copy for each request.
#[derive(Clone)]
pub(crate) struct Config {
    pub(crate) base_url: Option<String>,
    pub(crate) headers: Headers,
    pub(crate) timeout: Duration,
    pub(crate) check: Option<Check>,
    /// The HTTP cache, or none.
    pub(crate) cache: Option<Arc<Cache>>,
}

/// What every copy of a client shares.
pub(crate) struct Parts {
    /// `None` until the first request opens the OS stack.
    transport: OnceLock<Result<Arc<dyn Transport>, String>>,
    /// The browser does the work (the web, no transport given).
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) browser: bool,
    pub(crate) jar: CookieJar,
    /// A number for this jar: responses to requests with its cookies are
    /// kept apart in the cache.
    jar_id: u64,
    pool: Pool,
}

/// An HTTP client: settings, a cookie jar and the network stack. Cheap to
/// clone; clones share the jar. Make one per app (or per server) and keep
/// it.
///
/// All clients of a process share the kept connections (keep-alive,
/// HTTP/2 where the OS stack has it) and, unless a client says otherwise,
/// the HTTP cache ([`Client::cache`]).
///
/// ```no_run
/// let client = rf_net::Client::new().base_url("https://example.com/api/");
/// let users = client.get("users").wait()?.error_for_status()?.json()?;
/// # Ok::<(), rf_net::Error>(())
/// ```
#[derive(Clone)]
pub struct Client {
    pub(crate) cfg: Arc<Config>,
    pub(crate) parts: Arc<Parts>,
}

impl Default for Client {
    fn default() -> Client {
        Client::new()
    }
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Client").field("base_url", &self.cfg.base_url).field("headers", &self.cfg.headers).field("timeout", &self.cfg.timeout).finish_non_exhaustive()
    }
}

/// The most requests of one client that run at the same time (streamed
/// ones do not count). Each waits on a worker thread of its own while the
/// OS stack moves the bytes; the threads start when they are needed and
/// end when there is no work. The OS stack limits the connections: 6 to
/// one host, with many HTTP/2 requests on one of them.
const POOL_THREADS: usize = 32;

impl Client {
    /// A client on the OS network stack (opened at the first request).
    pub fn new() -> Client {
        Client::make(OnceLock::new(), cfg!(target_arch = "wasm32"), rf_http::cache::shared().clone())
    }

    /// A client on another stack, for example a [`crate::MockTransport`].
    /// It has an HTTP cache of its own, in memory.
    pub fn with_transport(transport: Arc<dyn Transport>) -> Client {
        Client::make(OnceLock::from(Ok(transport)), false, Arc::new(Cache::new()))
    }

    fn make(transport: OnceLock<Result<Arc<dyn Transport>, String>>, browser: bool, cache: Arc<Cache>) -> Client {
        Client {
            cfg: Arc::new(Config { base_url: None, headers: Headers::new(), timeout: Duration::from_secs(30), check: None, cache: Some(cache) }),
            parts: Arc::new(Parts { transport, browser, jar: CookieJar::new(), jar_id: crate::request::random_u64() | 1, pool: Pool::new("rf-net", POOL_THREADS) }),
        }
    }

    /// The HTTP cache of this client; `None`: no cache. A new client uses
    /// the cache of the process (`rf_http::cache::shared()`, which
    /// renderfi's asset loader uses too): in memory, and on disk once the
    /// app called `rf_http::cache::enable_disk("my-app")`. Only `GET`
    /// requests that are not streamed use it, by the rules of HTTP
    /// (`Cache-Control`, `ETag`, `Last-Modified`, `Vary`); a request can
    /// say more ([`Request::cache`]). Not used on the web (the browser has
    /// its own cache).
    pub fn cache(mut self, cache: Option<Arc<Cache>>) -> Client {
        Arc::make_mut(&mut self.cfg).cache = cache;
        self
    }

    /// The HTTP cache this client uses.
    pub fn http_cache(&self) -> Option<&Arc<Cache>> {
        self.cfg.cache.as_ref()
    }

    /// Forgets the kept answers to requests with this `Authorization`
    /// value (the whole header value, like `"Bearer abc"`). Call it when
    /// the user signs out. `client.http_cache()` has more: `clear()`
    /// forgets everything, `stats()` and `disk_size()` tell what is there.
    pub fn forget_account(&self, authorization: &str) {
        if let Some(cache) = &self.cfg.cache {
            cache.clear_account(rf_http::cache::account_of(authorization));
        }
    }

    /// URLs without a scheme are relative to this one (axios: `baseURL`).
    /// End it with `/` to keep its last part: `https://h/api/` + `users`.
    pub fn base_url(mut self, url: &str) -> Client {
        Arc::make_mut(&mut self.cfg).base_url = Some(url.to_string());
        self
    }

    /// A header for every request (a request's own header wins).
    pub fn default_header(mut self, name: &str, value: &str) -> Client {
        Arc::make_mut(&mut self.cfg).headers.set(name, value);
        self
    }

    /// The time limit of requests that set none. Default 30 s;
    /// `Duration::ZERO`: none.
    pub fn timeout(mut self, limit: Duration) -> Client {
        Arc::make_mut(&mut self.cfg).timeout = limit;
        self
    }

    /// A check for every request and WebSocket of this client, on top of
    /// the request's own (both must pass). See [`Check`].
    pub fn check(mut self, check: impl Fn(Hop) -> Result<(), String> + Send + Sync + 'static) -> Client {
        Arc::make_mut(&mut self.cfg).check = Some(Arc::new(check));
        self
    }

    /// The same as [`Client::check`] with a check that exists already (for
    /// example a sandboxed document's, from `Ui::document_fetch_check`).
    pub fn with_check(mut self, check: Check) -> Client {
        Arc::make_mut(&mut self.cfg).check = Some(check);
        self
    }

    /// The cookies of this client. Not used on the web (the browser keeps
    /// them).
    pub fn cookies(&self) -> &CookieJar {
        &self.parts.jar
    }

    /// The name of the network stack, or why it cannot be used.
    pub fn transport_name(&self) -> Result<String, String> {
        #[cfg(target_arch = "wasm32")]
        if self.parts.browser {
            return Ok("the browser".into());
        }
        self.transport().map(|t| t.name())
    }

    pub(crate) fn transport(&self) -> Result<Arc<dyn Transport>, String> {
        self.parts.transport.get_or_init(crate::transport::system).clone()
    }

    /// A URL of a request: made absolute with the base URL.
    pub(crate) fn resolve(&self, url: &str) -> Result<String, Error> {
        let has_scheme = url.split_once(':').is_some_and(|(s, _)| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')));
        match &self.cfg.base_url {
            Some(base) if !has_scheme => rf_http::join(base, url).map_err(Error::from),
            _ => Ok(url.to_string()),
        }
    }

    /// The client's check and the request's own, as one.
    pub(crate) fn merged_check(&self, own: Option<Check>) -> Option<Check> {
        match (self.cfg.check.clone(), own) {
            (Some(a), Some(b)) => Some(Arc::new(move |hop| {
                a(hop)?;
                b(hop)
            })),
            (a, b) => a.or(b),
        }
    }

    /// The deadline for a time limit (`None`: the client's; zero: none).
    pub(crate) fn deadline(&self, limit: Option<Duration>) -> Option<Instant> {
        let limit = limit.unwrap_or(self.cfg.timeout);
        (!limit.is_zero()).then(|| Instant::now() + limit)
    }

    /// Start a request. The answer comes through the returned [`Fetch`].
    pub fn fetch(&self, mut req: Request) -> Fetch {
        if let Some(e) = req.error.take() {
            return Fetch::failed(e);
        }
        let url = match self.resolve(&req.url) {
            Ok(u) => u,
            Err(e) => return Fetch::failed(e),
        };
        req.url = url;
        let shared = Shared::new(req.on_progress.clone());
        if let Some(token) = req.signal.take() {
            shared.follow(&token);
        }
        #[cfg(target_arch = "wasm32")]
        if self.parts.browser {
            crate::web::fetch(self, req, shared.clone());
            return Fetch::new(shared);
        }
        let transport = match self.transport() {
            Ok(t) => t,
            Err(e) => return Fetch::failed(Error::Unsupported(e)),
        };
        let long = req.streaming || matches!(req.body, Body::Stream(..));
        let client = self.clone();
        let s = shared.clone();
        let job = move || {
            if let Err(e) = drive(&client, &*transport, req, &s) {
                s.finish(Err(e.clone()));
                s.end(Err(e));
            }
        };
        // a long request gets its own thread, so it never holds up the pool
        if long {
            if std::thread::Builder::new().name("rf-net-stream".into()).spawn(job).is_err() {
                shared.finish(Err(Error::Io("cannot start a thread".into())));
            }
        } else {
            self.parts.pool.run(job);
        }
        Fetch::new(shared)
    }

    /// GET a URL.
    pub fn get(&self, url: &str) -> Fetch {
        self.fetch(Request::get(url))
    }

    /// Open a WebSocket. It connects in the background; events come from
    /// [`WebSocket::next_event`]. Messages sent before it is open wait.
    pub fn websocket(&self, req: impl Into<WsRequest>) -> WebSocket {
        crate::ws::open(self, req.into())
    }

    /// Open a Server-Sent Events stream (`new EventSource(url)`). It
    /// reconnects after an error, as browsers do.
    pub fn event_source(&self, req: Request) -> EventSource {
        crate::sse::open(self, req)
    }
}

/// The cache partition of a request: 0 without credentials, else a
/// number for the `Authorization` value and for whose cookies were sent.
/// And the account: the number of the `Authorization` value, or 0.
fn partition(headers: &Headers, jar_cookie: bool, jar_id: u64) -> (u64, u64) {
    use std::hash::{Hash, Hasher};
    let auth = headers.get("authorization");
    let cookie = headers.get("cookie");
    if auth.is_none() && cookie.is_none() {
        return (0, 0);
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    auth.hash(&mut h);
    match cookie {
        // the jar's cookies change (a new session id): the jar counts
        Some(_) if jar_cookie => jar_id.hash(&mut h),
        own => own.hash(&mut h),
    }
    (h.finish() | 1, auth.map_or(0, rf_http::cache::account_of))
}

/// A kept response as the answer to a request.
fn from_cache(entry: &Entry, url: &str, redirects: u32, req: &Request, shared: &Shared) -> Result<Response, Error> {
    if entry.body.len() > req.max_bytes {
        return Err(Error::TooLarge);
    }
    let n = entry.body.len() as u64;
    shared.set_progress(|p| (p.received, p.receive_total) = (n, Some(n)));
    let mut resp = Response::new(entry.status, entry.status_text.clone(), url.to_string(), entry.headers.clone());
    resp.redirected = redirects > 0;
    resp.from_cache = true;
    resp.body = entry.body.to_vec();
    Ok(resp)
}

/// Runs one request to its end: redirects, cookies, the cache, decoding.
/// The answer goes into `shared`; an `Err` is given there by the caller.
fn drive(client: &Client, transport: &dyn Transport, mut req: Request, shared: &Arc<Shared>) -> Result<(), Error> {
    if let Some(bad) = req.headers.invalid().or_else(|| client.cfg.headers.invalid()) {
        return Err(Error::InvalidRequest(bad));
    }
    if req.method.as_str().is_empty() || !rf_http::headers::valid_name(req.method.as_str()) {
        return Err(Error::InvalidRequest(format!("bad method {:?}", req.method.as_str())));
    }
    let check = client.merged_check(req.check.take());
    let deadline = client.deadline(req.timeout);
    let mut headers = client.cfg.headers.clone();
    for (n, v) in req.headers.iter() {
        headers.set(n, v);
    }
    let mut method = req.method.as_str().to_string();
    let mut body = std::mem::take(&mut req.body);
    let mut url = req.url.clone();
    let first_origin = rf_http::origin(&url);
    let mut redirects = 0u32;
    let mut cross_origin = false;
    loop {
        rf_http::parse_url(&url)?;
        if let Some(c) = &check {
            c(Hop::Url(&url)).map_err(Error::Blocked)?;
        }
        let mut wire_headers = headers.clone();
        if cross_origin {
            // the app's secrets were for the first origin
            for h in ["authorization", "proxy-authorization", "cookie"] {
                wire_headers.remove(h);
            }
        }
        let mut jar_cookie = false;
        if req.cookies
            && !wire_headers.contains("cookie")
            && let Some(c) = client.parts.jar.header(&url)
        {
            wire_headers.set("Cookie", c);
            jar_cookie = true;
        }
        if !wire_headers.contains("user-agent") {
            wire_headers.set("User-Agent", "renderfi");
        }
        if !wire_headers.contains("accept") {
            wire_headers.set("Accept", "*/*");
        }
        let decode = !wire_headers.contains("accept-encoding");
        // the cache: only for a GET whose answer comes in one piece
        let cache = client.cfg.cache.as_ref().filter(|_| method == "GET" && !req.streaming && matches!(body, Body::Empty));
        let (partition, account) = partition(&wire_headers, jar_cookie, client.parts.jar_id);
        let query = Query { url: &url, headers: &wire_headers, mode: req.cache, checked: check.is_some(), partition, account };
        // `Some`: the answer goes to the cache, with the entry it checks
        let mut validated = None;
        match cache.map(|c| c.plan(&query)) {
            Some(Plan::Hit(entry)) => {
                // a kept redirect (301, 308) is followed as one from the server
                let location = entry.headers.get("location").filter(|_| matches!(entry.status, 301 | 308));
                if let (Some(location), crate::Redirect::Follow(max)) = (location, req.redirect) {
                    if redirects >= max {
                        return Err(Error::TooManyRedirects);
                    }
                    let next = rf_http::join(&url, location)?;
                    redirects += 1;
                    cross_origin |= rf_http::origin(&next) != first_origin;
                    url = next;
                    continue;
                }
                if location.is_some() && req.redirect == crate::Redirect::Error {
                    return Err(Error::TooManyRedirects);
                }
                shared.finish(Ok(from_cache(&entry, &url, redirects, &req, shared)?));
                return Ok(());
            }
            Some(Plan::Missing) => {
                // what a browser answers when only the cache may be used
                let mut resp = Response::new(504, String::new(), url, Headers::new());
                resp.redirected = redirects > 0;
                shared.finish(Ok(resp));
                return Ok(());
            }
            Some(Plan::Fetch(entry)) => validated = Some(entry),
            Some(Plan::Bypass) | None => {}
        }
        let conditional;
        let send_headers = match &validated {
            Some(Some(entry)) => {
                let mut h = wire_headers.clone();
                Cache::conditions(entry, &mut h);
                conditional = h;
                &conditional
            }
            _ => &wire_headers,
        };
        let resendable = !matches!(body, Body::Stream(..));
        let (wire_body, reader): (WireBody, Option<&mut (dyn Read + Send)>) = match &mut body {
            Body::Empty => (WireBody::None, None),
            Body::Bytes(b) => (WireBody::Bytes(b), None),
            Body::Stream(r, n) => (WireBody::Stream(*n), Some(&mut **r)),
        };
        let send_total = match &wire_body {
            WireBody::None => None,
            WireBody::Bytes(b) => Some(b.len() as u64),
            WireBody::Stream(n) => *n,
        };
        shared.set_progress(|p| *p = crate::Progress { send_total, ..Default::default() });
        let wire = Wire {
            method: &method,
            url: &url,
            headers: send_headers,
            body: wire_body,
            deadline,
            connect_timeout: req.connect_timeout,
            accept_invalid_certs: req.danger_accept_invalid_certs,
            decode,
            check_addr: check.is_some(),
            long: req.streaming || !resendable,
        };
        let mut io = Exchange {
            client,
            req: &req,
            url: &url,
            shared,
            reader,
            check: check.as_ref(),
            redirects,
            resendable,
            head: None,
            follow: None,
            body: Vec::new(),
        };
        transport.exchange(&wire, &mut io)?;
        if shared.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let Exchange { head, follow, body: data, .. } = io;
        let head = head.ok_or_else(|| Error::Protocol("the server sent no response".into()))?;
        if let Some(next) = follow {
            // a redirect for good may be kept
            if let (Some(cache), Some(validated), 301 | 308) = (cache, &validated, head.status) {
                cache.store(&query, validated.as_ref(), head.status, &head.status_text, &head.headers, &[]);
            }
            redirects += 1;
            // 303, and 301/302 after a POST, go on as GET without a body
            // (what browsers do); 307 and 308 keep both
            if head.status == 303 && method != "HEAD" || matches!(head.status, 301 | 302) && method == "POST" {
                method = "GET".into();
                body = Body::Empty;
                headers.remove("content-type");
                headers.remove("content-length");
            }
            cross_origin |= rf_http::origin(&next) != first_origin;
            url = next;
            continue;
        }
        if req.streaming {
            shared.end(Ok(()));
            return Ok(());
        }
        let body = decode_body(&head, data, req.max_bytes)?;
        if let (Some(cache), Some(validated)) = (cache, &validated) {
            // a 304 to our conditions: the kept response is the answer
            if let Some(entry) = cache.store(&query, validated.as_ref(), head.status, &head.status_text, &head.headers, &body) {
                shared.finish(Ok(from_cache(&entry, &url, redirects, &req, shared)?));
                return Ok(());
            }
        } else if let Some(cache) = &client.cfg.cache
            && !matches!(method.as_str(), "GET" | "HEAD")
            && head.status < 400
        {
            // the request changed what the URL names
            cache.invalidate(&url);
        }
        let mut resp = Response::new(head.status, head.status_text, url, head.headers);
        resp.redirected = redirects > 0;
        resp.http_version = head.version;
        resp.body = body;
        shared.finish(Ok(resp));
        return Ok(());
    }
}

/// gzip and deflate bodies the transport did not decode, with our own
/// inflate code. Other encodings stay as they are.
fn decode_body(head: &Head, body: Vec<u8>, max: usize) -> Result<Vec<u8>, Error> {
    if head.decoded || body.is_empty() {
        return Ok(body);
    }
    let enc = head.headers.get("content-encoding").unwrap_or("").trim().to_ascii_lowercase();
    let bad = |e: rf_image::Error| Error::Protocol(format!("cannot decode the {enc} body: {e}"));
    let hint = (body.len() * 4).min(max);
    match enc.as_str() {
        "gzip" | "x-gzip" => rf_image::inflate::gzip(&body, hint, max.saturating_add(1)).map_err(bad).and_then(|b| too_large(b, max)),
        // "deflate" is zlib, but some servers send raw deflate
        "deflate" => rf_image::inflate::zlib(&body, hint, max.saturating_add(1)).or_else(|_| rf_image::inflate::deflate(&body, hint, max.saturating_add(1))).map_err(bad).and_then(|b| too_large(b, max)),
        _ => Ok(body),
    }
}

fn too_large(b: Vec<u8>, max: usize) -> Result<Vec<u8>, Error> {
    if b.len() > max { Err(Error::TooLarge) } else { Ok(b) }
}

/// The client's side of one exchange (see [`Io`]).
struct Exchange<'a> {
    client: &'a Client,
    req: &'a Request,
    url: &'a str,
    shared: &'a Arc<Shared>,
    reader: Option<&'a mut (dyn Read + Send)>,
    check: Option<&'a Check>,
    redirects: u32,
    resendable: bool,
    head: Option<Head>,
    /// The redirect to follow; the body of this response is dropped.
    follow: Option<String>,
    body: Vec<u8>,
}

impl Io for Exchange<'_> {
    fn read_body(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if self.shared.is_cancelled() {
            return Err(Error::Cancelled);
        }
        match &mut self.reader {
            Some(r) => {
                let n = r.read(buf).map_err(|e| Error::Io(format!("cannot read the request body: {e}")))?;
                // the body bytes themselves (a stack may count chunk framing)
                self.shared.set_progress(|p| p.sent += n as u64);
                Ok(n)
            }
            None => Ok(0),
        }
    }

    fn sent(&mut self, bytes: u64) {
        // a stream's progress is counted as it is read
        if self.reader.is_none() {
            self.shared.set_progress(|p| p.sent = bytes);
        }
    }

    fn head(&mut self, head: Head) -> Result<(), Error> {
        if self.req.cookies {
            for c in head.headers.get_all("set-cookie") {
                self.client.parts.jar.set(self.url, c);
            }
        }
        let location = head.headers.get("location").filter(|_| matches!(head.status, 301 | 302 | 303 | 307 | 308));
        if let Some(location) = location {
            match self.req.redirect {
                crate::Redirect::Manual => {}
                crate::Redirect::Error => return Err(Error::TooManyRedirects),
                crate::Redirect::Follow(max) => {
                    // a stream cannot be sent again: give the 307/308 to the app
                    if self.resendable || !matches!(head.status, 307 | 308) {
                        if self.redirects >= max {
                            return Err(Error::TooManyRedirects);
                        }
                        self.follow = Some(rf_http::join(self.url, location)?);
                        self.head = Some(head);
                        return Ok(());
                    }
                }
            }
        }
        let plain = head.decoded || !head.headers.contains("content-encoding");
        let total = head.headers.get("content-length").and_then(|v| v.trim().parse::<u64>().ok()).filter(|_| plain);
        self.shared.set_progress(|p| p.receive_total = total);
        if !self.req.streaming && total.is_some_and(|n| n > self.req.max_bytes as u64) {
            return Err(Error::TooLarge);
        }
        if self.req.streaming {
            let mut resp = Response::new(head.status, head.status_text.clone(), self.url.to_string(), head.headers.clone());
            resp.redirected = self.redirects > 0;
            resp.http_version = head.version;
            resp.stream = Some(StreamHandle(self.shared.clone()));
            self.shared.finish(Ok(resp));
        }
        self.head = Some(head);
        Ok(())
    }

    fn data(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.shared.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if self.follow.is_some() || bytes.is_empty() {
            return Ok(());
        }
        let n = bytes.len() as u64;
        if self.req.streaming {
            self.shared.push_chunk(bytes.to_vec())?;
        } else {
            if self.body.len() + bytes.len() > self.req.max_bytes {
                return Err(Error::TooLarge);
            }
            self.body.extend_from_slice(bytes);
        }
        self.shared.set_progress(|p| p.received += n);
        Ok(())
    }

    fn cancelled(&self) -> bool {
        self.shared.is_cancelled()
    }

    fn check_addr(&mut self, ip: IpAddr) -> Result<(), Error> {
        match self.check {
            Some(c) => c(Hop::Addr(ip)).map_err(Error::Blocked),
            None => Ok(()),
        }
    }
}
