# Networking: fetch, WebSockets, event streams, storage

A web app talks to its server with `fetch` (or axios), `WebSocket`, `EventSource` and `localStorage`. **rf-net** gives a native renderfi app the same four things. It is an optional crate: the renderfi core does not use it, and an app that does not need a network does not pay for it.

The bytes go through the **network stack of the OS**:

| System | HTTP and TLS | WebSockets | State |
|---|---|---|---|
| Linux (and other Unix) | libcurl, opened at run time | libcurl's connect-only mode with rf-net's own WebSocket framing | tested against a local server |
| Windows | WinHTTP | WinHTTP's WebSocket API (Windows 8 or newer) | type-checked, not run yet |
| macOS, iOS | NSURLSession | NSURLSessionWebSocketTask (macOS 10.15, iOS 13) | type-checked, not run yet |
| Android | Java's `HttpURLConnection`, through JNI | a Java `Socket` (`SSLSocket` for `wss://`) with rf-net's own WebSocket framing | ran in the emulator before the shared connection layer; not checked since |
| The web | the browser's `fetch` | the browser's `WebSocket` | type-checked, not run yet |
| Tests | `MockTransport`: no network at all | the same | tested |

On Linux without libcurl every request fails with `Error::Unsupported`, and the text says to install libcurl. `rf_net::system_name()` tells which stack is used.

On Android, native code has no TLS library, so Java does the HTTP and the TLS (`com.renderfi.Net`, which `scripts/build_android.sh` puts into every APK). The app needs the `INTERNET` permission. Android refuses plain `http://` through Java unless the manifest allows cleartext traffic; the APKs of `build_android.sh` allow it (`android:usesCleartextTraffic="true"`), as renderfi allows `http://` on the other systems. When your app only talks HTTPS, take that line out of the manifest that `build_android.sh` writes. `HttpURLConnection` sends only GET, HEAD, POST, PUT, DELETE, PATCH, OPTIONS and TRACE: another method fails with `Error::Unsupported`.

Contents: [setup](#setup), [the event loop](#requests-in-the-event-loop), [porting fetch and axios](#porting-fetch-and-axios), [connections and the cache](#connections-and-the-cache), [streams, progress, cancel](#streams-progress-and-cancel), [WebSockets](#websockets), [event streams](#server-sent-events), [storage](#storage), [security](#security), [tests](#tests), [the C API](#the-c-api), [what to test on each system](#what-to-test-on-each-system), [limits](#limits).

## Setup

```toml
[dependencies]
rf-net = { path = "path/to/renderfi/crates/rf-net" }
```

rf-net has no dependencies outside the repository. The features `curl-static` and `no-curl` are the same as rf-http's (link libcurl statically, or leave it out).

The example `examples/net_demo` is a small REST client: a list from a JSON API, a detail view, a form that posts, and a live WebSocket feed. It starts its own server on 127.0.0.1:

```text
cargo run --release -p net-demo
```

## Requests in the event loop

A request returns a `Fetch` at once. The OS stack moves the bytes on its own thread or queue, and a worker thread waits for the answer; the UI thread never waits. A `Fetch` is a `Future`, so it works with any executor. rf-net brings a tiny one for the UI thread, `UiExecutor<M>`: its tasks end with a message `M` for your app, and it wakes your event loop when a task can go on.

Make the executor with the loop's waker, and give your async work a message type:

```rust
// from: examples/net_demo/src/lib.rs#new
    pub fn new(api: &str, ws: &str, wake: impl Fn() + Send + Sync + 'static) -> Demo {
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(wake);
        let w = wake.clone();
        let client = Client::new().base_url(api).timeout(Duration::from_secs(10));
        Demo { client, exec: UiExecutor::new(move || w()), ws_url: ws.into(), feed: None, lines: VecDeque::new(), status: String::new(), items: Vec::new(), wake }
    }
```

Start requests as tasks. `?` works inside the `async` block, as `await` with `try` in JavaScript:

```rust
// from: examples/net_demo/src/lib.rs#fetch
    fn load_items(&mut self, ui: &mut Ui) {
        self.set_status(ui, "Loading the list...");
        let fetch = self.client.get("api/items");
        self.exec.spawn(async move { Msg::Items(async { fetch.await?.error_for_status()?.json() }.await) });
    }

    fn open(&mut self, ui: &mut Ui, id: i64) {
        self.set_status(ui, format!("Loading item {id}..."));
        let fetch = self.client.get(&format!("api/items/{id}"));
        self.exec.spawn(async move { Msg::Detail(async { fetch.await?.error_for_status()?.json() }.await) });
    }

    fn post(&mut self, ui: &mut Ui) {
        let text_of = |ui: &Ui, id: &str| ui.find(id).and_then(|n| ui.get(n, "text").ok()).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let (name, text) = (text_of(ui, "name"), text_of(ui, "text"));
        if name.trim().is_empty() {
            self.set_status(ui, "The name is missing.");
            return;
        }
        self.set_status(ui, "Posting...");
        // an HTML form post, as a web page's <form> sends it
        let fetch = self.client.fetch(Request::post("api/items").form(&[("name", name.as_str()), ("text", text.as_str())]));
        self.exec.spawn(async move { Msg::Posted(async { fetch.await?.error_for_status()?.json() }.await) });
    }
```

Once per turn of the event loop, run the ready tasks and handle their messages. This is the only place where results touch the UI, so they need no locks:

```rust
// from: examples/net_demo/src/lib.rs#poll
    /// Once per turn of the event loop: the results of finished requests
    /// and the feed's messages go into the UI.
    pub fn poll(&mut self, ui: &mut Ui) {
        for msg in self.exec.run() {
            self.handle(ui, msg);
        }
        let mut changed = false;
        if let Some(ws) = &mut self.feed {
            while let Some(e) = ws.try_next() {
                let line = match e {
                    WsEvent::Open { .. } => "connected".to_string(),
                    WsEvent::Text(t) => t,
                    WsEvent::Binary(b) => format!("{} bytes", b.len()),
                    WsEvent::Pong(_) => continue,
                    WsEvent::Close { code, .. } => format!("closed ({code})"),
                    WsEvent::Error(e) => format!("error: {e}"),
                };
                self.lines.push_front(line);
                self.lines.truncate(FEED_LINES);
                changed = true;
            }
        }
        if changed {
            let rows = self.lines.iter().enumerate().map(|(i, l)| renderfi::Row::new(i.to_string()).with("line", l.clone())).collect();
            ui.set_list("feed", rows);
        }
    }
```

Without an executor:

- `fetch.try_take()` gives the answer when it is there (poll it once per frame).
- `fetch.wait()` blocks the thread (tools and worker threads, never the UI thread, never the web).
- `Request::on_progress` is called on the worker thread; wake your loop there.

Dropping a `Fetch` before the answer came cancels the request (`fetch.detach()` lets it run unseen).

## Porting fetch and axios

| JavaScript | rf-net |
|---|---|
| `fetch(url)` | `client.get(url)` or `client.fetch(Request::get(url))` |
| `fetch(url, { method: "POST", body: JSON.stringify(v), headers: { "Content-Type": "application/json" } })` | `client.fetch(Request::post(url).json(&v))` |
| `body: new URLSearchParams({ a: "1" })` | `Request::post(url).form(&[("a", "1")])` |
| `body: formData` (a `FormData` with files) | `Request::post(url).multipart(Multipart::new().text("a", "1").file("f", "a.png", "image/png", bytes))` |
| `headers: { "X-Key": "1" }` | `.header("X-Key", "1")` |
| `Authorization: Bearer ...` | `.bearer(token)`; basic auth: `.basic_auth(user, password)` |
| `res.ok`, `res.status`, `res.statusText`, `res.headers.get(n)` | `res.ok()`, `res.status`, `res.status_text`, `res.header(n)` |
| `await res.json()`, `res.text()`, `res.arrayBuffer()` | `res.json()?` (an `rf_util::Json`), `res.text()`, `res.body` |
| `res.url`, `res.redirected` | the same names |
| `redirect: "manual"` / `"error"` | `.redirect(Redirect::Manual)` / `Redirect::Error` |
| `credentials: "omit"` | `.no_cookies()` |
| `cache: "no-store"`, `"reload"`, `"no-cache"`, `"force-cache"`, `"only-if-cached"` | `.cache(CacheMode::NoStore)` and the others: [the cache](#connections-and-the-cache) |
| `AbortController` | `fetch.abort_handle()`, then `.abort()` from anywhere; for many requests a `CancelToken` and `.signal(&token)` ([async work](async.md)) |
| `AbortSignal.timeout(5000)` | `.timeout(Duration::from_secs(5))`, or `.signal(&CancelToken::with_timeout(..))` |
| axios `baseURL`, default `headers`, `timeout` | `Client::new().base_url(..).default_header(..).timeout(..)` |
| axios `params` | `.query(&[("page", "2")])` |
| axios rejects a 4xx or 5xx | `res.error_for_status()?` |
| `encodeURIComponent` | `rf_net::encode_component` |

As with `fetch`, a 404 or a 500 is a response, not an error. Errors are for requests that could not be made: `Error::Io` (no connection), `Error::Tls`, `Error::Timeout`, `Error::Cancelled`, `Error::TooLarge`, `Error::TooManyRedirects`, `Error::Blocked` and a few more; each one says why in its text.

A web app that calls `fetch` through React Query (`useQuery`, `useMutation`) keeps that layer too: [rf-query](howto-query.md) is the same cache, and `rf_query::fetch_json` sends its requests with rf-net.

What the client does for you, as a browser does:

- **Redirects**: followed (20 at most). A `POST` after 301, 302 or 303 goes on as a `GET` without a body; 307 and 308 keep the method and the body. A redirect to another origin drops the `Authorization` and `Cookie` headers you set.
- **Cookies**: one jar per `Client` (clones share it). `Set-Cookie` is stored with its domain, path, expiry and `Secure`; the matching cookies go with each request. `client.cookies()` shows and clears them.
- **Compression**: the OS stack asks for compressed bodies and decodes them: gzip and deflate everywhere (Android: gzip), and brotli where the stack can decode it (NSURLSession; libcurl when it was built with brotli, which also adds zstd on new builds; WinHTTP has no brotli). When you set `Accept-Encoding` yourself, rf-net decodes gzip and deflate with renderfi's own inflate code and gives other encodings to you as they are; a body that decodes larger than `max_bytes` is stopped.
- **Kept connections, HTTP/2 and an HTTP cache**: see the next section.

## Connections and the cache

rf-net loads like a browser does: connections are kept, many requests run at the same time, and what the server allows is kept in an HTTP cache.

**Connections are kept and used again.** A new connection costs a TCP handshake and a TLS handshake: 100 to 300 ms on a phone network. rf-net pays that once per host, not once per request. There is one connection layer for the whole process (`rf_http::stack`): every `Client`, and renderfi's own loader for pictures, fonts and CSS (`HttpAssets`), share its connections, its DNS answers and its TLS sessions.

| System | Kept connections | Per host | HTTP/2 | HTTP/3 |
|---|---|---|---|---|
| Linux (libcurl) | one multi handle for the process, driven by one thread | 6 | yes, when libcurl has nghttp2 (the usual build): many requests are streams of one connection | no |
| macOS, iOS (NSURLSession) | one session for the process | 6 | yes | yes, where the server offers it |
| Windows (WinHTTP) | one session for the process, one connection handle per host | 6 | yes (Windows 10 1607 and newer) | where Windows has it (Windows 11, Server 2022) |
| Android (`HttpURLConnection`) | Java's keep-alive pool (5 idle connections per host, 5 minutes) | no limit | no: HTTP/1.1 only | no |
| The web | the browser's | the browser's | the browser's | the browser's |

`res.http_version` tells what an answer came with (11, 20, 30; 0 when the stack does not tell).

**Many requests run at the same time.** Up to 32 requests of a client are under way at once; more wait in a queue. The OS stack moves the bytes for all of them on its own thread or queue (libcurl's multi handle, NSURLSession's queue); each request only parks a worker thread that waits for its answer, and the threads end when there is no work. To an HTTP/1.1 host at most 6 connections are open, as in browsers, and the other requests wait for a free one. To an HTTP/2 host all of them go over one connection. A streamed request (`Request::streaming()`, an event stream, an upload from a stream) gets a thread and a connection of its own (on Linux and Windows; on Apple it is one more task of the session), so it never takes a place from the others.

**The HTTP cache** works by the rules of HTTP, for `GET` requests that are not streamed:

- A response with `Cache-Control: max-age=N` (or `Expires`) is fresh for that long: the next request for it gets the kept response with no network at all. `s-maxage` is for shared caches (a CDN) and is ignored; `Age` and `Date` count. With only a `Last-Modified`, a response is fresh for a tenth of the time since that date, as in Chrome.
- A response that is not fresh any more, or that says `no-cache`, is checked with the server: rf-net sends `If-None-Match` (its `ETag`) and `If-Modified-Since`. The server answers `304 Not Modified` without a body, and you get the kept body as a `200`.
- What is kept: answers with the status 200, 203, 204, 301, 308, 404 and 410. A kept 301 or 308 is followed without a request. Partial answers (206) are not kept.
- `Cache-Control: no-store` and `Vary: *` are never kept. `Vary: Origin` (or any other header) keeps one response for each value of that request header. `private` is fine: this is the cache of one user. A stale response is never used without a check, so `must-revalidate` always holds, and `immutable` needs nothing more.
- An app has no reload button. A file from a development server that sends only `Last-Modified` can stay for a while after you change it (the guess above): load it with `CacheMode::NoCache`, or start the app with `RF_HTTP_CACHE=0`.
- `Set-Cookie` headers are not kept: a response from the cache sets no cookie again.
- A `POST`, `PUT`, `PATCH` or `DELETE` that the server accepts forgets what is kept for its URL.
- `res.from_cache` is true for a response that came from the cache (also after a `304`).

```rust
// from: crates/rf-net/tests/cache.rs#cache
#[test]
fn a_fresh_response_needs_no_request() {
    let mock = MockTransport::new();
    let served = Arc::new(AtomicUsize::new(0));
    let count = served.clone();
    mock.on("GET", "/logo.png", move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        MockResponse::text("the picture").header("Cache-Control", "max-age=3600")
    });
    let client = Client::with_transport(mock.clone());

    let first = client.get("http://cdn.test/logo.png").wait().unwrap();
    assert!(!first.from_cache);
    // the second answer comes from the cache: the server is not asked
    let second = client.get("http://cdn.test/logo.png").wait().unwrap();
    assert!(second.from_cache);
    assert_eq!(second.text(), "the picture");
    assert_eq!(served.load(Ordering::SeqCst), 1);

    // a request can go around the cache, as fetch's `cache` option
    let again = client.fetch(Request::get("http://cdn.test/logo.png").cache(CacheMode::Reload)).wait().unwrap();
    assert!(!again.from_cache);
    assert_eq!(served.load(Ordering::SeqCst), 2);
}
```

A request can say more, as the `cache` option of `fetch`:

| JavaScript | rf-net | |
|---|---|---|
| `cache: "default"` | `CacheMode::Default` | the rules above |
| `cache: "no-store"` | `.cache(CacheMode::NoStore)` | neither read nor write the cache |
| `cache: "reload"` | `.cache(CacheMode::Reload)` | always load from the server, and keep the answer |
| `cache: "no-cache"` | `.cache(CacheMode::NoCache)` | always check with the server (a `304` uses the kept body) |
| `cache: "force-cache"` | `.cache(CacheMode::ForceCache)` | use what is kept, also when it is old |
| `cache: "only-if-cached"` | `.cache(CacheMode::OnlyIfCached)` | only the cache; a `504` response when nothing is kept |

A `Cache-Control` header you set on the request (`no-cache`, `no-store`, `max-age=0`, `only-if-cached`) does the same. A request with `Range`, or with a condition of its own (`If-None-Match`, `If-Modified-Since`), goes around the cache.

Where the cache is:

- **In memory**, always: 32 MiB (`cache.set_memory_limit`), the least recently used responses go first. A response larger than an eighth of the limit is not kept in memory.
- **On disk**, when the app turns it on: `rf_http::cache::enable_disk("my-app")?` once at the start. The folder is `http-cache` in the app's cache folder (`~/.cache/my-app/` on Linux, `%LOCALAPPDATA%\my-app\cache\` on Windows, `~/Library/Caches/my-app/` on macOS and iOS), one file per response. On Android, give `Context.getCacheDir()` to `rf_http::cache::shared().set_disk(Some(dir), rf_http::cache::default_disk_limit(dir))`. With the disk store, a picture with a long `max-age` is loaded once, also over restarts of the app.

The disk store cannot fill the disk:

| Rule | Default | Set it with |
|---|---|---|
| A limit in bytes. Over it, the files that were not used for the longest time are deleted, until a tenth of the room is free. | a tenth of the free disk space, but 100 MiB to 1 GiB on a desktop and 50 to 250 MiB on iOS and Android. Where the free space is not known (macOS, iOS): 250 MiB, and 100 MiB on iOS | the second argument of `set_disk` |
| One response is at most an eighth of the limit. | | |
| A response that nobody used for a time is deleted, fresh or not. | 30 days | `cache.set_unused_days(n)` |
| A response that is stale and has no `ETag` and no `Last-Modified` (so the server cannot be asked about it) is deleted. | | |
| What a write that did not end left is deleted (a file is written under another name and then renamed, so a crash leaves no half response). | after 10 minutes | |

The last three run in a sweep on a thread of its own: when the store is set, and then at most once an hour while the cache is in use (`cache.sweep()` runs it at a time you choose, on a worker thread). There is no index file that could go wrong: the folder is read when the store is first used. iOS and Android may empty a cache folder when the device is short of room; a file that is gone is a miss, never an error.

`cache.disk_size()` and `cache.stats()` (hits, `304` checks, misses, stored, `bytes_saved`, `evicted`, the bytes in memory and on disk) tell what the cache does; `cache.clear()` empties it. `client.http_cache()` gives the cache of a client.

- All clients use the cache of the process (`rf_http::cache::shared()`), and so does `HttpAssets`: a picture that `fetch` loaded is there for an `<img>`. `Client::cache(Some(Arc::new(Cache::new())))` gives a client a cache of its own, `Client::cache(None)` none. A client on a `MockTransport` has its own cache in memory.
- On the web the browser's cache does this work.

Who gets what from a shared cache:

- **Credentials.** A request with an `Authorization` header, or with cookies, is cached as in a browser, but it gets only responses that a request with the same `Authorization` value and the same cookie jar stored: one user's token never gets another user's response. These responses are kept in memory only, never on disk. When the user signs out, `client.forget_account("Bearer <token>")` forgets the responses of that token (`cache.clear()` forgets everything).
- **Sandboxed documents.** A request with a check (see [security](#security)) gets only responses that a request with a check stored: each of them passed the address check when it was loaded. A response that the app loaded from the local network is never given to a remote document.

## Streams, progress and cancel

- **Download in pieces**: `Request::streaming()`. The `Fetch` gives the response as soon as its headers are there; read the body with `res.chunk().await` (`Ok(None)` at the end), like `res.body.getReader()`. A slow reader holds the server back, not your memory.
- **Upload from a stream**: `Request::post(url).stream(reader, Some(len))` (without a length it is sent chunked). On WinHTTP and Foundation a stream of unknown length is read into memory first. On Android it is sent in pieces, also without a length.
- **Progress**: `fetch.progress()` (bytes sent and received, with the totals when known), or a callback with `Request::on_progress`.
- **Cancel**: `fetch.abort()`, an `AbortHandle`, or drop the `Fetch`. To stop a group (a screen, a route) with one call, give the requests a cancel token: `Request::signal(&token)`; see [async work](async.md).
- **Time limits**: `Request::timeout` for the whole request (default 30 s, from the client), `connect_timeout` for each connect. `no_timeout()` for long streams. The time a request waits for a free connection (the seventh request to an HTTP/1.1 host) counts, as it does for a `timeout` in a browser.

## WebSockets

`client.websocket(url)` opens a WebSocket in the background, like `new WebSocket(url, protocols)`:

```rust
// from: examples/net_demo/src/lib.rs#start
    /// Load the list and open the feed.
    pub fn start(&mut self, ui: &mut Ui) {
        self.load_items(ui);
        let ws = self.client.websocket(self.ws_url.as_str());
        let wake = self.wake.clone();
        ws.set_notify(move || wake());
        self.feed = Some(ws);
    }
```

- Events: `WsEvent::Open { protocol }`, `Text`, `Binary`, `Pong`, `Error`, and last `Close { code, reason, clean }`. Read them with `ws.next_event().await` or, once per frame, `ws.try_next()`. `set_notify` wakes your loop when one comes.
- `send_text`, `send_binary` never block: a worker thread sends. Messages sent while it connects wait (the browser would throw).
- `close(code, reason)` with 1000 or 3000 to 4999, as in the browser. Dropping the socket closes it with 1001 (going away).
- `ping(bytes)` gets a `Pong`. Pings from the server are answered for you. WinHTTP and the browser cannot send pings.
- `WsRequest::new(url).protocol("chat").bearer(token)` sets subprotocols and headers (browsers do not allow headers).

## Server-Sent Events

`client.event_source(Request::get(url))` is `new EventSource(url)`: events come as `SseEvent::Message { event, data, id }` (`event` is "message" when the server gave no name). After an error it connects again, after the server's `retry` time (3 s at first), with `Last-Event-ID`. An answer that is not 200 or not `text/event-stream` ends it for good. `close()` stops it.

Named events need no listener: every event comes, with its name. (On the web rf-net reads the stream with `fetch` for that reason, not with the browser's `EventSource`.)

## Storage

`Storage` is a small `localStorage`: text keys and values that stay when the app ends.

| JavaScript | rf-net |
|---|---|
| `localStorage.getItem(k)` | `s.get_item(k)` |
| `localStorage.setItem(k, v)` | `s.set_item(k, v)?` |
| `removeItem`, `clear`, `key(i)`, `length` | `remove_item`, `clear`, `key(i)`, `len()` |

`Storage::open("my-app")` keeps them in `local-storage.json` in the app's settings folder (`~/.config/my-app/` on Linux, `%APPDATA%\my-app\` on Windows, `~/Library/Application Support/my-app/` on macOS); on the web it is the page's `localStorage`. Each change writes the file at once (a new file, then a rename). At most 5 MiB, as in browsers. A bigger store that the UI can react to is planned as its own crate (rf-store).

## Security

- **TLS** is checked always, unless a request says `danger_accept_invalid_certs()` (for a test server with its own certificate; never for anything else).
- **A check** (`rf_net::Check`, the same type as renderfi's `FetchCheck`) sees every URL, each redirect, and every address a connection goes to. Set it per request (`Request::check`) or per client (`Client::check`, `Client::with_check`). libcurl and the mock tell the real address; WinHTTP, Foundation and Java's `HttpURLConnection` (Android) do not, so there the host is looked up and every address is checked before the request. Android's WebSockets check the real address.
- **Sandboxed documents**: code that makes requests for a node of a document (a script host, a plugin) takes the document's rules with `ui.network_check(node)`. It holds the document's `OriginPolicy`: the allowed schemes and origins, and no hosts on this computer or the local network unless the policy allows them. The C API does this when `RfFetchInfo.node` is set. See [security](../security.md).
- **No secrets in logs**: `Headers` hides `Authorization`, `Proxy-Authorization`, `Cookie` and `Set-Cookie` in `Debug` output, and no error text holds a header.
- **Limits**: `max_bytes` (256 MiB) for a body, also after decoding; 64 MiB for a WebSocket message; 4 KiB per cookie and 3000 cookies per jar; header names and values with line breaks are refused (no header injection).

## Tests

`MockTransport` answers requests from handlers in the test: no network, no threads of a server. Routes are paths or full URLs; `on_websocket` gives the server's side of a socket. Every request is recorded:

```rust
// from: crates/rf-net/tests/mock.rs#mock
#[test]
fn get_json_with_base_url_and_default_headers() {
    let (mock, client) = setup();
    mock.on("GET", "/v1/users", |r| {
        assert_eq!(r.headers.get("x-app"), Some("demo"));
        MockResponse::json(&Json::arr([Json::obj([("name", Json::from("Ann"))])]))
    });
    let client = client.default_header("X-App", "demo");
    let r = client.get("users?page=2").wait().unwrap();
    assert!(r.ok());
    assert_eq!((r.status, r.status_text.as_str()), (200, "OK"));
    assert_eq!(r.json().unwrap().items()[0].get("name").as_str(), Some("Ann"));
    assert_eq!(r.content_type().as_deref(), Some("application/json"));
    let seen = &mock.requests()[0];
    assert_eq!(seen.url, "http://api.test/v1/users?page=2");
    assert_eq!(seen.headers.get("user-agent"), Some("renderfi"));
    assert_eq!(seen.headers.get("accept"), Some("*/*"));
    // a 404 is a response, not an error
    let r = client.get("/nothing").wait().unwrap();
    assert_eq!(r.status, 404);
    assert_eq!(r.error_for_status().unwrap_err(), Error::Status(404));
}
```

`crates/rf-net/tests/local.rs` runs the same kinds of requests through libcurl against a tiny HTTP and WebSocket server of the test on 127.0.0.1 (`crates/rf-net/tests/server/mod.rs`; the example uses it too). `tests/reuse.rs` counts the connections that server takes (1 for 50 requests in a row, 6 for 50 at once) and prints times; `tests/cache.rs` tests the cache with the mock and with the server. No test of the default run ever contacts another host. One test needs the internet and is marked `#[ignore]`: it checks TLS and HTTP/2 against a public server.

```text
cargo test --release -p rf-net --test reuse -- --nocapture
cargo test --release -p rf-net --test reuse -- --ignored --nocapture   # needs the internet
```

## The C API

The C API has the same layer, behind the Cargo feature `net` of rf-capi (in the default build; `RF_FEATURE_NET_BIT`):

- Requests of the C API use the kept connections and the HTTP cache too. There is no cache field in `RfFetchInfo`: set the request header `Cache-Control: no-store` (or `no-cache`) to go around the cache.
- `rfFetch(ctx, &info, callback, userData, freeData, &fetch)` with an `RfFetchInfo` (URL, method, headers, a body as bytes, text, JSON, a form or multipart, auth, time limit, flags). Events come on the owner thread in `rfUpdate`: to the callback (`RfFetchEvent`: progress, head, data, done), and as `RF_ACTION_NET` actions when `actionName` is set. Read the result with `rfFetchGetState`, `rfFetchGetHeader`, `rfFetchGetBody`; stop it with `rfFetchCancel`, or a group of requests with `RfFetchInfo.cancelGroup` and `rfCancel` ([async work](async.md)); free it with `rfFetchRelease`. The bindings also have an awaitable form: `fetch_async` (Python), `rf::fetchAsync` (C++), `fetchAsync` (Swift).
- `rfSocketOpen` with an `RfSocketInfo` opens a WebSocket (`RF_SOCKET_WEBSOCKET`) or an event stream (`RF_SOCKET_EVENT_SOURCE`); `rfSocketSend`, `rfSocketPing`, `rfSocketClose`, `rfSocketNextEvent` (without a callback), `rfSocketRelease`.
- `rfStorageOpen`, `rfStorageGetItem`, `rfStorageSetItem`, `rfStorageRemoveItem`, `rfStorageClear`, `rfStorageGetKey`, `rfStorageGetCount`.

rf-gen makes the C++, Python, Swift and AngelScript bindings from the same spec. `rfRun` wakes up for network events by itself (the context's wake callback); with your own loop, call `rfUpdate` when your loop wakes.

## What to test on each system

Only Linux runs in the tests (`crates/rf-net/tests/reuse.rs`, `cache.rs`, `local.rs`). The code for macOS, iOS and Windows is type-checked and never ran. Android's ran in the emulator before the shared connection layer; it was not type-checked or run since. Run this list once on each system, with an app that uses `rf_net::Client` (for example `net-demo`, or a few lines in `main`):

1. **The stack**: `rf_net::system_name()` gives the name of the table at the top of this page.
2. **Kept connections**: 20 `GET` requests in a row to one HTTPS URL. The first takes the time of the handshakes, the others are much faster. In a packet tool (Wireshark; `nettop` on macOS; Resource Monitor on Windows; `adb shell ss -t` on Android) there is one connection, not 20.
3. **HTTP/2**: against a server that speaks it, `res.http_version` is 20 (Linux, Windows) or 0 on Apple, where the packet tool or the server's log shows one connection for 30 requests that were started at once. On Android it is 11, with one connection per request under way.
4. **Six per host**: 30 requests at once to an HTTP/1.1 server open at most 6 connections (not on Android).
5. **A stream does not block**: while 6 event streams to one HTTP/1.1 host are open, a normal `GET` to that host still answers (Linux, Windows). On Apple it waits: note it.
6. **The cache**: the second `GET` of a URL with `Cache-Control: max-age=60` has `res.from_cache == true` and the server's log shows one request. A URL with only an `ETag` shows a second request that is answered with `304`.
7. **The disk store**: call `rf_http::cache::enable_disk("test-app")`, load a `max-age` URL, start the app again without a network: the response is there. Look at the folder: one file per response.
8. **Compression**: a `GET` of a text file from a server with brotli has the plain text in `res.text()`. `res.header("content-encoding")` is `br` on Linux (a libcurl with brotli) and `gzip` on Windows and Android; Apple hides the header.
9. **Certificates**: `https://expired.badssl.com/` and `https://wrong.host.badssl.com/` fail with `Error::Tls`. With `danger_accept_invalid_certs()` they answer; after that, a normal request to the same host still fails (the two kinds share no connection).
10. **Cookies and redirects**: a login that sets a cookie and redirects works as before (rf-net keeps the cookies; the OS stack must not add its own: no `Cookie` header twice in the server's log).
11. **Cancel and time limits**: `fetch.abort()` on a slow download returns within a tenth of a second; a `timeout` of 1 s on a server that never answers gives `Error::Timeout` after 1 s. The next request to the same host works.
12. **A check**: a client with a check that refuses private addresses cannot load `http://127.0.0.1:.../`, also when a client without a check loaded the same URL just before.
13. **Pictures**: an `<img>` of an HTTPS URL (`HttpAssets`) and a `fetch` of the same host use one connection; the picture comes from the cache when the node is made a second time.
14. **Idle**: after the requests, with the app idle, the process uses no CPU (on Linux the thread `rf-http-curl` sleeps, and the `rf-net-N` threads end after 10 s).

## Limits

- WinHTTP, Foundation and the browser are type-checked but have not run. Java (Android) ran in the emulator before the shared connection layer and is not checked since.
- HTTP/1.1, HTTP/2 and HTTP/3 are what the OS stack speaks (see [the table](#connections-and-the-cache)); there is no switch to force a version. Android speaks HTTP/1.1 only.
- Each request under way parks one worker thread (at most 32 per client) while the OS stack moves the bytes; it is not one thread for all requests.
- Two requests for the same URL that start at the same time both go to the server; the cache does not join them.
- The cache keeps answers to `GET` only, and no partial content (`Range`, 206). Responses to requests with credentials do not live longer than the app (they are not written to disk).
- `rf_http::get` uses the built-in client for plain `http://` (one connection per request); only HTTPS, and rf-net, use the kept connections.
- There is no proxy setting of rf-net's own: the OS stacks use the system's proxy (libcurl reads the usual `http_proxy` variables).
- A cookie jar lives in memory; it is not saved when the app ends.
