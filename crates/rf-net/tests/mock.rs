//! Everything of the client against the mock transport: no network.

use rf_net::transport::WsFrame;
use rf_net::{
    Client, Error, EventSource, Json, MockResponse, MockTransport, Multipart, Redirect, Request, SseEvent, Storage, UiExecutor, WsEvent, WsRequest, block_on,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use rf_util::time::Instant;

fn setup() -> (Arc<MockTransport>, Client) {
    let mock = MockTransport::new();
    let client = Client::with_transport(mock.clone()).base_url("http://api.test/v1/");
    (mock, client)
}

// region: mock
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
// endregion

#[test]
fn bodies_and_methods() {
    let (mock, client) = setup();
    mock.on("*", "/v1/x", |r| MockResponse::text(&format!("{} {}", r.method, r.text())));
    let send = |req: Request| client.fetch(req).wait().unwrap().text();
    assert_eq!(send(Request::post("x").json(&Json::obj([("a", Json::from(1i64))]))), "POST {\"a\":1}");
    assert_eq!(send(Request::put("x").text("plain")), "PUT plain");
    assert_eq!(send(Request::patch("x").form(&[("k", "a b"), ("é", "&")])), "PATCH k=a+b&%C3%A9=%26");
    assert_eq!(send(Request::delete("x")), "DELETE ");
    assert_eq!(send(Request::new(rf_net::Method::parse("purge"), "x").body(vec![1u8, 2])), "PURGE \u{1}\u{2}");
    assert_eq!(send(Request::get("x").query(&[("q", "a&b")])), "GET ");
    let reqs = mock.requests();
    assert_eq!(reqs[0].headers.get("content-type"), Some("application/json"));
    assert_eq!(reqs[1].headers.get("content-type"), Some("text/plain; charset=utf-8"));
    assert_eq!(reqs[2].headers.get("content-type"), Some("application/x-www-form-urlencoded"));
    assert_eq!(reqs[3].headers.get("content-type"), None);
    assert!(reqs[5].url.ends_with("/v1/x?q=a%26b"));

    let form = Multipart::new().text("title", "Hi").file("f", "a.bin", "", vec![0u8, 255]);
    client.fetch(Request::post("x").multipart(form)).wait().unwrap();
    let r = mock.requests().pop().unwrap();
    let ct = r.headers.get("content-type").unwrap().to_string();
    assert!(ct.starts_with("multipart/form-data; boundary="), "{ct}");
    assert!(r.body.windows(2).any(|w| w == [0, 255]));
    assert!(r.text().contains("filename=\"a.bin\"\r\nContent-Type: application/octet-stream"));
}

#[test]
fn redirects() {
    let (mock, client) = setup();
    mock.on("*", "/v1/a", |_| MockResponse::redirect(302, "b"));
    mock.on("*", "/v1/b", |_| MockResponse::redirect(301, "/v1/end"));
    mock.on("*", "/v1/end", |r| MockResponse::text(&format!("{} {} {}", r.method, r.text(), r.headers.get("authorization").unwrap_or("-"))));
    mock.on("*", "/v1/post303", |_| MockResponse::redirect(303, "end"));
    mock.on("*", "/v1/post307", |_| MockResponse::redirect(307, "end"));
    mock.on("*", "/v1/loop", |_| MockResponse::redirect(302, "loop"));
    mock.on("*", "/v1/away", |_| MockResponse::redirect(302, "http://other.test/end"));
    mock.on("*", "http://other.test/end", |r| MockResponse::text(r.headers.get("authorization").unwrap_or("none")));

    let r = client.fetch(Request::get("a").bearer("t")).wait().unwrap();
    assert_eq!(r.text(), "GET  Bearer t");
    assert!(r.redirected);
    assert_eq!(r.url, "http://api.test/v1/end");
    // a POST after 303 (and 301/302) is a GET without a body; 307 keeps both
    assert_eq!(client.fetch(Request::post("post303").text("data")).wait().unwrap().text(), "GET  -");
    assert_eq!(mock.requests().last().unwrap().headers.get("content-type"), None);
    assert_eq!(client.fetch(Request::post("post307").text("data")).wait().unwrap().text(), "POST data -");
    assert_eq!(client.get("loop").wait().unwrap_err(), Error::TooManyRedirects);
    assert_eq!(client.fetch(Request::get("a").redirect(Redirect::Follow(1))).wait().unwrap_err(), Error::TooManyRedirects);
    let manual = client.fetch(Request::get("a").redirect(Redirect::Manual)).wait().unwrap();
    assert_eq!((manual.status, manual.header("location")), (302, Some("b")));
    assert_eq!(client.fetch(Request::get("a").redirect(Redirect::Error)).wait().unwrap_err(), Error::TooManyRedirects);
    // the app's Authorization does not go to another origin
    assert_eq!(client.fetch(Request::get("away").bearer("secret")).wait().unwrap().text(), "none");
    // a stream cannot be sent again: the 307 comes to the app
    let r = client.fetch(Request::post("post307").stream(std::io::Cursor::new(b"abc".to_vec()), Some(3))).wait().unwrap();
    assert_eq!(r.status, 307);
}

#[test]
fn cookies_are_kept_per_client() {
    let (mock, client) = setup();
    mock.on("GET", "/v1/login", |_| MockResponse::text("ok").header("Set-Cookie", "session=abc; Path=/; HttpOnly").header("Set-Cookie", "lang=en"));
    mock.on("GET", "/v1/me", |r| MockResponse::text(r.headers.get("cookie").unwrap_or("")));
    client.get("login").wait().unwrap();
    // longer paths first: lang has the path /v1, session the path /
    assert_eq!(client.get("me").wait().unwrap().text(), "lang=en; session=abc");
    assert_eq!(client.fetch(Request::get("me").no_cookies()).wait().unwrap().text(), "");
    assert_eq!(client.cookies().cookies().len(), 2);
    // another client has its own jar
    let other = Client::with_transport(mock.clone()).base_url("http://api.test/v1/");
    assert_eq!(other.get("me").wait().unwrap().text(), "");
}

#[test]
fn auth_headers() {
    let (mock, client) = setup();
    mock.on("GET", "/v1/auth", |r| MockResponse::text(r.headers.get("authorization").unwrap_or("")));
    assert_eq!(client.fetch(Request::get("auth").basic_auth("user", "pass")).wait().unwrap().text(), "Basic dXNlcjpwYXNz");
    assert_eq!(client.fetch(Request::get("auth").bearer("tok")).wait().unwrap().text(), "Bearer tok");
    // secrets never show in Debug output
    let shown = format!("{:?} {:?}", Request::get("auth").bearer("tok123"), mock.requests());
    assert!(!shown.contains("tok123") && !shown.contains("dXNlcjpwYXNz"), "{shown}");
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 255];
    out.extend_from_slice(b"name.txt\0");
    out.extend(rf_image::deflate::compress(data));
    out.extend_from_slice(&[0; 8]);
    out
}

#[test]
fn gzip_and_deflate_are_decoded() {
    let (mock, client) = setup();
    let text = "compress me ".repeat(100);
    let (t1, t2, t3) = (text.clone(), text.clone(), text.clone());
    mock.on("GET", "/v1/gz", move |_| MockResponse::new(200).header("Content-Encoding", "gzip").body(gzip(t1.as_bytes())));
    mock.on("GET", "/v1/zlib", move |_| MockResponse::new(200).header("Content-Encoding", "deflate").body(rf_image::deflate::zlib(t2.as_bytes(), 32)));
    mock.on("GET", "/v1/raw", move |_| MockResponse::new(200).header("Content-Encoding", "deflate").body(rf_image::deflate::compress(t3.as_bytes())));
    mock.on("GET", "/v1/bad", |_| MockResponse::new(200).header("Content-Encoding", "gzip").body(&b"not gzip"[..]));
    for p in ["gz", "zlib", "raw"] {
        assert_eq!(client.get(p).wait().unwrap().text(), text, "{p}");
    }
    assert!(matches!(client.get("bad").wait().unwrap_err(), Error::Protocol(_)));
    // a decoded body larger than the limit (a zip bomb) is stopped
    assert_eq!(client.fetch(Request::get("gz").max_bytes(100)).wait().unwrap_err(), Error::TooLarge);
}

#[test]
fn streaming_download_and_progress() {
    let (mock, client) = setup();
    mock.on("GET", "/v1/stream", |_| MockResponse::new(200).chunks(vec![b"one ".to_vec(), b"two ".to_vec(), b"three".to_vec()]).pause(Duration::from_millis(20)));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let fetch = client.fetch(Request::get("stream").streaming().on_progress(move |p| s.lock().unwrap().push(p.received)));
    let mut resp = fetch.wait().unwrap();
    assert!(resp.is_streaming() && resp.body.is_empty());
    let mut got = Vec::new();
    while let Some(piece) = block_on(resp.chunk()).unwrap() {
        got.push(String::from_utf8(piece).unwrap());
    }
    assert_eq!(got, ["one ", "two ", "three"]);
    assert_eq!(*seen.lock().unwrap().last().unwrap(), 13);
}

#[test]
fn streaming_upload_with_progress() {
    let (mock, client) = setup();
    mock.on("PUT", "/v1/up", |r| MockResponse::text(&r.body.len().to_string()));
    let data = vec![7u8; 100_000];
    let last = Arc::new(Mutex::new(rf_net::Progress::default()));
    let l = last.clone();
    let r = client.fetch(Request::put("up").stream(std::io::Cursor::new(data), Some(100_000)).on_progress(move |p| *l.lock().unwrap() = p)).wait().unwrap();
    assert_eq!(r.text(), "100000");
    let p = *last.lock().unwrap();
    assert_eq!((p.sent, p.send_total), (100_000, Some(100_000)));
}

#[test]
fn timeout_abort_and_drop() {
    let (mock, client) = setup();
    mock.on("GET", "/v1/slow", |_| MockResponse::text("late").pause(Duration::from_secs(5)));
    let t = Instant::now();
    assert_eq!(client.fetch(Request::get("slow").timeout(Duration::from_millis(100))).wait().unwrap_err(), Error::Timeout);
    assert!(t.elapsed() < Duration::from_secs(2));
    let client = client.timeout(Duration::from_millis(80));
    assert_eq!(client.get("slow").wait().unwrap_err(), Error::Timeout);

    let fetch = client.fetch(Request::get("slow").no_timeout());
    let abort = fetch.abort_handle();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        abort.abort();
    });
    let t = Instant::now();
    assert_eq!(fetch.wait().unwrap_err(), Error::Cancelled);
    assert!(t.elapsed() < Duration::from_secs(2));
}

// region: signal
#[test]
fn a_cancel_token_stops_a_group_of_requests() {
    let (mock, client) = setup();
    mock.on("GET", "/v1/slow", |_| MockResponse::text("late").pause(Duration::from_secs(5)));
    mock.on("GET", "/v1/fast", |_| MockResponse::text("now"));
    // one token for a screen: every request of the screen stops with it
    let screen = rf_net::CancelToken::new();
    let a = client.fetch(Request::get("slow").signal(&screen));
    let b = client.fetch(Request::get("slow").signal(&screen.child()));
    let done = client.fetch(Request::get("fast").signal(&screen)).wait().unwrap();
    let t = Instant::now();
    screen.cancel();
    assert_eq!(a.wait().unwrap_err(), Error::Cancelled);
    assert_eq!(b.wait().unwrap_err(), Error::Cancelled);
    assert!(t.elapsed() < Duration::from_secs(2));
    // a request that ended before the cancel keeps its answer
    assert_eq!(done.text(), "now");
    // a token that ended before the request: it never starts
    assert_eq!(client.fetch(Request::get("fast").signal(&screen)).wait().unwrap_err(), Error::Cancelled);
    assert_eq!(mock.requests().iter().filter(|r| r.url.ends_with("/fast")).count(), 1);
    // AbortSignal.timeout: a timed out token is Error::Timeout
    let limit = rf_net::CancelToken::with_timeout(Duration::from_millis(50));
    assert_eq!(client.fetch(Request::get("slow").signal(&limit)).wait().unwrap_err(), Error::Timeout);
}
// endregion

#[test]
fn limits_and_bad_requests() {
    let (mock, client) = setup();
    mock.on("GET", "/v1/big", |_| MockResponse::new(200).body(vec![0u8; 5000]));
    mock.on("GET", "/v1/big-chunks", |_| MockResponse::new(200).chunks(vec![vec![0u8; 3000], vec![0u8; 3000]]));
    assert_eq!(client.fetch(Request::get("big").max_bytes(4000)).wait().unwrap_err(), Error::TooLarge);
    assert_eq!(client.fetch(Request::get("big-chunks").max_bytes(4000)).wait().unwrap_err(), Error::TooLarge);
    assert!(matches!(client.fetch(Request::get("big").header("X-Bad", "a\r\nInjected: 1")).wait().unwrap_err(), Error::InvalidRequest(_)));
    assert!(matches!(client.get("ftp://h/file").wait().unwrap_err(), Error::InvalidUrl(_)));
    // a connection that breaks
    mock.on("GET", "/v1/broken", |_| MockResponse::fail(Error::Io("reset".into())));
    assert_eq!(client.get("broken").wait().unwrap_err(), Error::Io("reset".into()));
}

#[test]
fn checks_see_urls_and_addresses() {
    let (mock, client) = setup();
    mock.on("GET", "/v1/go", |_| MockResponse::redirect(302, "http://10.0.0.1/admin"));
    mock.on("GET", "http://10.0.0.1/admin", |_| MockResponse::text("secret router page"));
    let steps = Arc::new(Mutex::new(Vec::new()));
    let s = steps.clone();
    let client = client.check(move |hop| {
        let text = match hop {
            rf_net::Hop::Url(u) => u.to_string(),
            rf_net::Hop::Addr(a) => a.to_string(),
        };
        s.lock().unwrap().push(text);
        match hop {
            rf_net::Hop::Addr(a) if rf_net::is_private_address(a) => Err(format!("{a} is private")),
            _ => Ok(()),
        }
    });
    assert_eq!(client.get("go").wait().unwrap_err(), Error::Blocked("10.0.0.1 is private".into()));
    assert_eq!(*steps.lock().unwrap(), ["http://api.test/v1/go", "203.0.113.1", "http://10.0.0.1/admin", "10.0.0.1"]);
    // a request's own check comes on top
    let r = client.fetch(Request::get("go").check(|hop| if matches!(hop, rf_net::Hop::Url(u) if u.contains("go")) { Err("no".into()) } else { Ok(()) })).wait();
    assert_eq!(r.unwrap_err(), Error::Blocked("no".into()));
}

#[test]
fn the_ui_executor_wakes_the_loop_and_gives_results() {
    let (mock, client) = setup();
    mock.on("GET", "/v1/item", |_| MockResponse::json(&Json::obj([("id", Json::from(1i64))])).pause(Duration::from_millis(30)));
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    let exec: UiExecutor<Result<Json, Error>> = UiExecutor::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    });
    let fetch = client.get("item");
    exec.spawn(async move { fetch.await?.json() });
    // the "event loop": run when woken
    let mut out = Vec::new();
    let t = Instant::now();
    while out.is_empty() && t.elapsed() < Duration::from_secs(5) {
        out.extend(exec.run());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].as_ref().unwrap().get("id").as_i64(), Some(1));
    assert!(wakes.load(Ordering::SeqCst) >= 2, "spawn and the answer both woke the loop");
    // polling without an executor
    let mut f = client.get("item");
    assert!(f.try_take().is_none());
    while !f.is_ready() {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(f.try_take().unwrap().is_ok());
}

/// The server's side of the mock socket: an echo with a few commands.
fn echo_server(mock: &MockTransport) {
    mock.on_websocket("/v1/ws", |sock| {
        sock.send(WsFrame::Text("welcome".into()));
        while let Some(f) = sock.recv(Duration::from_secs(5)) {
            match f {
                WsFrame::Text(t) if t == "close" => {
                    sock.send(WsFrame::Close(4000, "bye".into()));
                }
                WsFrame::Text(t) => {
                    sock.send(WsFrame::Text(format!("echo {t}")));
                }
                WsFrame::Binary(b) => {
                    sock.send(WsFrame::Binary(b));
                }
                WsFrame::Ping(p) => {
                    sock.send(WsFrame::Pong(p));
                }
                WsFrame::Close(code, _) => {
                    sock.send(WsFrame::Close(code, String::new()));
                    return;
                }
                WsFrame::Pong(_) => {}
            }
        }
    });
}

fn next(ws: &mut rf_net::WebSocket) -> WsEvent {
    block_on(ws.next_event()).expect("an event")
}

#[test]
fn websocket_messages_ping_and_close() {
    let (mock, client) = setup();
    echo_server(&mock);
    let mut ws = client.websocket(WsRequest::new("ws://api.test/v1/ws").protocol("chat"));
    // sent before it is open: waits
    ws.send_text("early").unwrap();
    assert_eq!(next(&mut ws), WsEvent::Open { protocol: "chat".into() });
    assert_eq!(ws.state(), rf_net::WsState::Open);
    assert_eq!(next(&mut ws), WsEvent::Text("welcome".into()));
    assert_eq!(next(&mut ws), WsEvent::Text("echo early".into()));
    ws.send_binary(&[1, 2, 3]).unwrap();
    assert_eq!(next(&mut ws), WsEvent::Binary(vec![1, 2, 3]));
    ws.ping(b"p").unwrap();
    assert_eq!(next(&mut ws), WsEvent::Pong(b"p".to_vec()));
    assert!(ws.close(999, "").is_err());
    ws.close(1000, "done").unwrap();
    assert_eq!(next(&mut ws), WsEvent::Close { code: 1000, reason: String::new(), clean: true });
    assert_eq!(block_on(ws.next_event()), None);
    assert_eq!(ws.send_text("late"), Err(Error::Closed));

    // the server closes
    let mut ws = client.websocket("ws://api.test/v1/ws");
    assert!(matches!(next(&mut ws), WsEvent::Open { .. }));
    next(&mut ws);
    ws.send_text("close").unwrap();
    assert_eq!(next(&mut ws), WsEvent::Close { code: 4000, reason: "bye".into(), clean: true });

    // no such socket
    let mut ws = client.websocket("ws://api.test/v1/none");
    assert!(matches!(next(&mut ws), WsEvent::Error(Error::Protocol(_))));
    assert!(matches!(next(&mut ws), WsEvent::Close { code: 1006, clean: false, .. }));
    // not a WebSocket URL
    let mut ws = client.websocket("http://api.test/v1/ws");
    assert!(matches!(next(&mut ws), WsEvent::Error(Error::InvalidUrl(_))));
}

#[test]
fn dropping_a_websocket_says_going_away() {
    let (mock, client) = setup();
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    mock.on_websocket("/v1/ws", move |sock| {
        while let Some(f) = sock.recv(Duration::from_secs(5)) {
            if let WsFrame::Close(code, _) = f {
                tx.lock().unwrap().send(code).unwrap();
                return;
            }
        }
    });
    let mut ws = client.websocket("ws://api.test/v1/ws");
    assert!(matches!(next(&mut ws), WsEvent::Open { .. }));
    drop(ws);
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1001);
}

#[test]
fn event_source_reconnects_with_the_last_id() {
    let (mock, client) = setup();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let c = calls.clone();
    mock.on("GET", "/v1/events", move |r| {
        c.lock().unwrap().push(r.headers.get("last-event-id").unwrap_or("").to_string());
        let n = c.lock().unwrap().len();
        MockResponse::new(200).header("Content-Type", "text/event-stream").chunks(vec![format!("retry: 20\nid: {n}\nevent: tick\nda").into_bytes(), format!("ta: {n}\n\n").into_bytes()])
    });
    mock.on("GET", "/v1/not-events", |_| MockResponse::text("hello"));
    let mut es: EventSource = client.event_source(Request::get("events"));
    let mut messages = Vec::new();
    while messages.len() < 2 {
        match block_on(es.next_event()).unwrap() {
            SseEvent::Message { event, data, id } => messages.push((event, data, id)),
            SseEvent::Open | SseEvent::Error(_) => {}
        }
    }
    es.close();
    assert_eq!(messages, [("tick".into(), "1".into(), "1".into()), ("tick".into(), "2".into(), "2".into())]);
    assert_eq!(calls.lock().unwrap()[..2], ["", "1"]);
    assert!(es.is_closed());

    let mut es = client.event_source(Request::get("not-events"));
    assert!(matches!(block_on(es.next_event()), Some(SseEvent::Error(Error::Protocol(_)))));
    assert_eq!(block_on(es.next_event()), None);
    assert!(es.is_closed());
}

#[test]
fn storage_in_memory() {
    let mut s = Storage::in_memory();
    s.set_item("k", "v").unwrap();
    assert_eq!(s.get_item("k").as_deref(), Some("v"));
    assert_eq!(s.keys(), ["k"]);
}
