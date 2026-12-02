# Networking: fetch, WebSockets, event streams, storage

A web app talks to its server with `fetch` (or axios), `WebSocket`, `EventSource` and `localStorage`. **rf-net** gives a native renderfi app the same four things. It is an optional crate: the renderfi core does not use it, and an app that does not need a network does not pay for it.

The bytes go through the **network stack of the OS**:

| System | HTTP and TLS | WebSockets | State |
|---|---|---|---|
| Linux (and other Unix) | libcurl, opened at run time | libcurl's connect-only mode with rf-net's own WebSocket framing | tested against a local server |
| Windows | WinHTTP | WinHTTP's WebSocket API (Windows 8 or newer) | type-checked, not run yet |
| macOS, iOS | NSURLSession | NSURLSessionWebSocketTask (macOS 10.15, iOS 13) | type-checked, not run yet |
| Android | Java's `HttpURLConnection`, through JNI | a Java `Socket` (`SSLSocket` for `wss://`) with rf-net's own WebSocket framing | type-checked, built into an APK, not run yet |
| The web | the browser's `fetch` | the browser's `WebSocket` | type-checked, not run yet |
| Tests | `MockTransport`: no network at all | the same | tested |

On Linux without libcurl every request fails with `Error::Unsupported`, and the text says to install libcurl. `rf_net::system_name()` tells which stack is used.

On Android, native code has no TLS library, so Java does the HTTP and the TLS (`com.renderfi.Net`, which `scripts/build_android.sh` puts into every APK). The app needs the `INTERNET` permission. Android refuses plain `http://` through Java unless the manifest allows cleartext traffic; the APKs of `build_android.sh` allow it (`android:usesCleartextTraffic="true"`), as renderfi allows `http://` on the other systems. When your app only talks HTTPS, take that line out of the manifest that `build_android.sh` writes. `HttpURLConnection` sends only GET, HEAD, POST, PUT, DELETE, PATCH, OPTIONS and TRACE: another method fails with `Error::Unsupported`.

Contents: [setup](#setup), [the event loop](#requests-in-the-event-loop), [porting fetch and axios](#porting-fetch-and-axios), [streams, progress, cancel](#streams-progress-and-cancel), [WebSockets](#websockets), [event streams](#server-sent-events), [storage](#storage), [security](#security), [tests](#tests), [the C API](#the-c-api), [limits](#limits).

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

A request returns a `Fetch` at once. The work runs on a few worker threads (or in the OS stack's own queue); the UI thread never waits. A `Fetch` is a `Future`, so it works with any executor. rf-net brings a tiny one for the UI thread, `UiExecutor<M>`: its tasks end with a message `M` for your app, and it wakes your event loop when a task can go on.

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
| `AbortController` | `fetch.abort_handle()`, then `.abort()` from anywhere; for many requests a `CancelToken` and `.signal(&token)` ([async work](async.md)) |
| `AbortSignal.timeout(5000)` | `.timeout(Duration::from_secs(5))`, or `.signal(&CancelToken::with_timeout(..))` |
| axios `baseURL`, default `headers`, `timeout` | `Client::new().base_url(..).default_header(..).timeout(..)` |
| axios `params` | `.query(&[("page", "2")])` |
| axios rejects a 4xx or 5xx | `res.error_for_status()?` |
| `encodeURIComponent` | `rf_net::encode_component` |

As with `fetch`, a 404 or a 500 is a response, not an error. Errors are for requests that could not be made: `Error::Io` (no connection), `Error::Tls`, `Error::Timeout`, `Error::Cancelled`, `Error::TooLarge`, `Error::TooManyRedirects`, `Error::Blocked` and a few more; each one says why in its text.

What the client does for you, as a browser does:

- **Redirects**: followed (20 at most). A `POST` after 301, 302 or 303 goes on as a `GET` without a body; 307 and 308 keep the method and the body. A redirect to another origin drops the `Authorization` and `Cookie` headers you set.
- **Cookies**: one jar per `Client` (clones share it). `Set-Cookie` is stored with its domain, path, expiry and `Secure`; the matching cookies go with each request. `client.cookies()` shows and clears them.
- **Compression**: gzip and deflate. The OS stack asks for them and decodes them. When you set `Accept-Encoding` yourself, rf-net decodes gzip and deflate with renderfi's own inflate code; a body that decodes larger than `max_bytes` is stopped.

## Streams, progress and cancel

- **Download in pieces**: `Request::streaming()`. The `Fetch` gives the response as soon as its headers are there; read the body with `res.chunk().await` (`Ok(None)` at the end), like `res.body.getReader()`. A slow reader holds the server back, not your memory.
- **Upload from a stream**: `Request::post(url).stream(reader, Some(len))` (without a length it is sent chunked). On WinHTTP and Foundation a stream of unknown length is read into memory first. On Android it is sent in pieces, also without a length.
- **Progress**: `fetch.progress()` (bytes sent and received, with the totals when known), or a callback with `Request::on_progress`.
- **Cancel**: `fetch.abort()`, an `AbortHandle`, or drop the `Fetch`. To stop a group (a screen, a route) with one call, give the requests a cancel token: `Request::signal(&token)`; see [async work](async.md).
- **Time limits**: `Request::timeout` for the whole request (default 30 s, from the client), `connect_timeout` for each connect. `no_timeout()` for long streams.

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

`crates/rf-net/tests/local.rs` runs the same kinds of requests through libcurl against a tiny HTTP and WebSocket server of the test on 127.0.0.1 (`crates/rf-net/tests/server/mod.rs`; the example uses it too). No test ever contacts another host.

## The C API

The C API has the same layer, behind the Cargo feature `net` of rf-capi (in the default build; `RF_FEATURE_NET_BIT`):

- `rfFetch(ctx, &info, callback, userData, freeData, &fetch)` with an `RfFetchInfo` (URL, method, headers, a body as bytes, text, JSON, a form or multipart, auth, time limit, flags). Events come on the owner thread in `rfUpdate`: to the callback (`RfFetchEvent`: progress, head, data, done), and as `RF_ACTION_NET` actions when `actionName` is set. Read the result with `rfFetchGetState`, `rfFetchGetHeader`, `rfFetchGetBody`; stop it with `rfFetchCancel`, or a group of requests with `RfFetchInfo.cancelGroup` and `rfCancel` ([async work](async.md)); free it with `rfFetchRelease`. The bindings also have an awaitable form: `fetch_async` (Python), `rf::fetchAsync` (C++), `fetchAsync` (Swift).
- `rfSocketOpen` with an `RfSocketInfo` opens a WebSocket (`RF_SOCKET_WEBSOCKET`) or an event stream (`RF_SOCKET_EVENT_SOURCE`); `rfSocketSend`, `rfSocketPing`, `rfSocketClose`, `rfSocketNextEvent` (without a callback), `rfSocketRelease`.
- `rfStorageOpen`, `rfStorageGetItem`, `rfStorageSetItem`, `rfStorageRemoveItem`, `rfStorageClear`, `rfStorageGetKey`, `rfStorageGetCount`.

rf-gen makes the C++, Python, Swift and AngelScript bindings from the same spec. `rfRun` wakes up for network events by itself (the context's wake callback); with your own loop, call `rfUpdate` when your loop wakes.

## Limits

- WinHTTP, Foundation, Java (Android) and the browser are type-checked but have not run.
- HTTP/1.1 and HTTP/2 are what the OS stack speaks; there is no HTTP/3 switch.
- There is no proxy setting of rf-net's own: the OS stacks use the system's proxy (libcurl reads the usual `http_proxy` variables).
- A cookie jar lives in memory; it is not saved when the app ends.
