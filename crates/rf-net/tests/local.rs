//! The OS network stack (libcurl on Linux) against a server of this test
//! on 127.0.0.1. Skipped, with a message, when the stack is missing. No
//! other host is ever contacted.

mod server;

use rf_net::{Client, Error, Json, Multipart, Request, SseEvent, WsEvent, WsRequest, block_on};
use server::Server;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use rf_util::time::Instant;

/// The server and a client on the system stack, or None (skip).
fn setup() -> Option<(&'static Server, Client)> {
    static SERVER: OnceLock<Server> = OnceLock::new();
    if let Err(e) = rf_net::system_name() {
        eprintln!("skipped: no system network stack ({e})");
        return None;
    }
    let server = SERVER.get_or_init(Server::start);
    let client = Client::new().base_url(&server.url("/"));
    Some((server, client))
}

fn echo(client: &Client, req: Request) -> Json {
    let r = client.fetch(req).wait().unwrap();
    assert_eq!(r.status, 200, "{}", r.text());
    r.json().unwrap()
}

fn header(echoed: &Json, name: &str) -> Option<String> {
    echoed.get("headers").items().iter().find(|h| h.items()[0].as_str() == Some(name)).and_then(|h| h.items()[1].as_str().map(str::to_string))
}

#[test]
fn rest_api() {
    let Some((_, client)) = setup() else { return };
    let list = client.get("api/items").wait().unwrap().error_for_status().unwrap().json().unwrap();
    assert!(list.items().len() >= 3);
    let created = client.fetch(Request::post("api/items").json(&Json::obj([("name", Json::from("Tea")), ("text", Json::from("Green."))]))).wait().unwrap();
    assert_eq!(created.status, 201);
    let id = created.json().unwrap().get("id").as_i64().unwrap();
    assert_eq!(created.header("location"), Some(format!("/api/items/{id}").as_str()));
    let one = client.get(&format!("api/items/{id}")).wait().unwrap().json().unwrap();
    assert_eq!(one.get("name").as_str(), Some("Tea"));
    let form = client.fetch(Request::post("api/items").form(&[("name", "Jam & Toast"), ("text", "Sweet")])).wait().unwrap();
    assert_eq!(form.json().unwrap().get("name").as_str(), Some("Jam & Toast"));
    let gone = client.fetch(Request::delete(format!("api/items/{id}"))).wait().unwrap();
    assert_eq!(gone.status, 204);
    let missing = client.get(&format!("api/items/{id}")).wait().unwrap();
    assert_eq!((missing.status, missing.ok()), (404, false));
    let bad = client.fetch(Request::post("api/items").json(&Json::obj([("text", Json::from("no name"))]))).wait().unwrap();
    assert_eq!(bad.status, 400);
}

#[test]
fn methods_headers_and_bodies() {
    let Some((_, client)) = setup() else { return };
    for (m, req) in [("PUT", Request::put("echo").text("put body")), ("PATCH", Request::patch("echo").text("patch body")), ("DELETE", Request::delete("echo")), ("OPTIONS", Request::new(rf_net::Method::Options, "echo"))] {
        let e = echo(&client, req.header("X-Thing", "1"));
        assert_eq!(e.get("method").as_str(), Some(m));
        assert_eq!(header(&e, "x-thing").as_deref(), Some("1"));
    }
    let e = echo(&client, Request::put("echo").text("put body"));
    assert_eq!(e.get("body").as_str(), Some("put body"));
    let e = echo(&client, Request::get("echo").query(&[("q", "a b"), ("x", "é")]));
    assert_eq!(e.get("query").get("q").as_str(), Some("a b"));
    assert_eq!(e.get("query").get("x").as_str(), Some("é"));
    // no made-up content type, no Expect
    let e = echo(&client, Request::post("echo").body(b"raw".to_vec()));
    assert_eq!(header(&e, "content-type"), None);
    assert_eq!(header(&e, "expect"), None);
    assert_eq!(header(&e, "user-agent").as_deref(), Some("renderfi"));
    // multipart
    let e = echo(&client, Request::post("echo").multipart(Multipart::new().text("a", "1").file("f", "x.txt", "text/plain", b"file data".to_vec())));
    let body = e.get("body").as_str().unwrap().to_string();
    assert!(body.contains("name=\"a\"\r\n\r\n1\r\n") && body.contains("file data"), "{body}");
    // HEAD has no body
    let r = client.fetch(Request::head("api/items")).wait().unwrap();
    assert_eq!((r.status, r.body.len()), (200, 0));
    assert_eq!(client.get("status/418").wait().unwrap().status_text, "I'm a teapot");
}

#[test]
fn redirects_cookies_and_auth() {
    let Some((server, client)) = setup() else { return };
    let r = client.get("redirect/3").wait().unwrap();
    assert!(r.redirected);
    assert_eq!(r.url, server.url("/echo"));
    assert_eq!(client.fetch(Request::get("redirect/30")).wait().unwrap_err(), Error::TooManyRedirects);
    let e = client.fetch(Request::post("see-other").text("x")).wait().unwrap().json().unwrap();
    assert_eq!(e.get("method").as_str(), Some("GET"));
    let e = client.fetch(Request::post("temp").text("kept")).wait().unwrap().json().unwrap();
    assert_eq!((e.get("method").as_str(), e.get("body").as_str()), (Some("POST"), Some("kept")));

    client.get("cookies/set?a=1&b=two").wait().unwrap();
    assert_eq!(client.get("cookies").wait().unwrap().text(), "a=1; b=two");

    assert_eq!(client.get("auth").wait().unwrap().status, 401);
    assert_eq!(client.fetch(Request::get("auth").basic_auth("user", "pass")).wait().unwrap().text(), "welcome");
    assert_eq!(client.fetch(Request::get("auth").bearer("token")).wait().unwrap().text(), "welcome");
}

#[test]
fn compressed_bodies() {
    let Some((_, client)) = setup() else { return };
    let want = "hello compressed world ".repeat(50);
    for path in ["gzip", "deflate"] {
        // the OS stack asks for and decodes what it can
        assert_eq!(client.get(path).wait().unwrap().text(), want, "{path}");
        // the app asks itself: our own inflate decodes it
        let r = client.fetch(Request::get(path).header("Accept-Encoding", path)).wait().unwrap();
        assert_eq!(r.header("content-encoding"), Some(path));
        assert_eq!(r.text(), want, "{path} by hand");
    }
}

#[test]
fn streaming_progress_and_limits() {
    let Some((_, client)) = setup() else { return };
    let mut r = client.fetch(Request::get("chunks?n=4&ms=30").streaming()).wait().unwrap();
    let mut text = String::new();
    let mut pieces = 0;
    while let Some(c) = block_on(r.chunk()).unwrap() {
        text.push_str(&String::from_utf8(c).unwrap());
        pieces += 1;
    }
    assert_eq!(text, "piece 0;piece 1;piece 2;piece 3;");
    assert!(pieces >= 2, "the body came in {pieces} pieces");

    // an upload of unknown length goes chunked
    let sent = Arc::new(Mutex::new(0));
    let s = sent.clone();
    let r = client.fetch(Request::post("upload").stream(std::io::Cursor::new(vec![1u8; 300_000]), None).on_progress(move |p| *s.lock().unwrap() = p.sent)).wait().unwrap();
    assert_eq!(r.text(), "300000 bytes");
    assert_eq!(*sent.lock().unwrap(), 300_000);
    let r = client.fetch(Request::put("upload").stream(std::io::Cursor::new(vec![1u8; 1000]), Some(1000))).wait().unwrap();
    assert_eq!(r.text(), "1000 bytes");

    let p = Arc::new(Mutex::new(rf_net::Progress::default()));
    let p2 = p.clone();
    let r = client.fetch(Request::get("big?n=200000").on_progress(move |x| *p2.lock().unwrap() = x)).wait().unwrap();
    assert_eq!(r.body.len(), 200_000);
    assert_eq!(*p.lock().unwrap(), rf_net::Progress { sent: 0, send_total: None, received: 200_000, receive_total: Some(200_000) });
    assert_eq!(client.fetch(Request::get("big?n=200000").max_bytes(1000)).wait().unwrap_err(), Error::TooLarge);
}

#[test]
fn timeout_and_abort() {
    let Some((_, client)) = setup() else { return };
    let t = Instant::now();
    assert_eq!(client.fetch(Request::get("stall").timeout(Duration::from_millis(300))).wait().unwrap_err(), Error::Timeout);
    assert!(t.elapsed() < Duration::from_secs(3));
    let fetch = client.fetch(Request::get("chunks?n=100&ms=50").no_timeout());
    let abort = fetch.abort_handle();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        abort.abort();
    });
    let t = Instant::now();
    assert_eq!(fetch.wait().unwrap_err(), Error::Cancelled);
    assert!(t.elapsed() < Duration::from_secs(3));
    // nothing listens on this port of 127.0.0.1
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    assert!(matches!(client.get(&format!("http://127.0.0.1:{port}/")).wait().unwrap_err(), Error::Io(_)));
}

#[test]
fn checks_see_the_real_address() {
    let Some((_, client)) = setup() else { return };
    let client = client.check(|hop| match hop {
        rf_net::Hop::Addr(a) if rf_net::is_private_address(a) => Err(format!("{a} is on this computer")),
        _ => Ok(()),
    });
    assert_eq!(client.get("echo").wait().unwrap_err(), Error::Blocked("127.0.0.1 is on this computer".into()));
    let mut ws = client.websocket("/ws");
    assert!(matches!(next(&mut ws), WsEvent::Error(Error::InvalidUrl(_)) | WsEvent::Error(Error::Blocked(_))));
}

fn next(ws: &mut rf_net::WebSocket) -> WsEvent {
    block_on(ws.next_event()).expect("an event")
}

#[test]
fn websocket() {
    let Some((server, client)) = setup() else { return };
    let mut ws = client.websocket(WsRequest::new(server.ws_url("/ws")).protocol("chat").protocol("other"));
    ws.send_text("queued").unwrap();
    assert_eq!(next(&mut ws), WsEvent::Open { protocol: "chat".into() });
    assert_eq!(next(&mut ws), WsEvent::Text("welcome".into()));
    assert_eq!(next(&mut ws), WsEvent::Text("echo queued".into()));
    let big = "x".repeat(70_000);
    ws.send_text(&big).unwrap();
    assert_eq!(next(&mut ws), WsEvent::Text(format!("echo {big}")));
    ws.send_binary(&[0, 1, 2, 255]).unwrap();
    assert_eq!(next(&mut ws), WsEvent::Binary(vec![0, 1, 2, 255]));
    ws.ping(b"hi").unwrap();
    assert_eq!(next(&mut ws), WsEvent::Pong(b"hi".to_vec()));
    ws.close(1000, "").unwrap();
    assert_eq!(next(&mut ws), WsEvent::Close { code: 1000, reason: String::new(), clean: true });

    // the server closes with its own code
    let mut ws = client.websocket(server.ws_url("/ws"));
    assert_eq!(next(&mut ws), WsEvent::Open { protocol: String::new() });
    next(&mut ws);
    ws.send_text("close").unwrap();
    assert_eq!(next(&mut ws), WsEvent::Close { code: 4000, reason: "bye".into(), clean: true });

    // the server drops the connection
    let mut ws = client.websocket(server.ws_url("/ws"));
    next(&mut ws);
    next(&mut ws);
    ws.send_text("drop").unwrap();
    assert!(matches!(next(&mut ws), WsEvent::Close { code: 1006, clean: false, .. }));

    // not a WebSocket
    let mut ws = client.websocket(server.ws_url("/echo"));
    assert!(matches!(next(&mut ws), WsEvent::Error(Error::Protocol(_))));
}

#[test]
fn event_source() {
    let Some((_, client)) = setup() else { return };
    let mut es = client.event_source(Request::get("sse?n=2"));
    let mut ids = Vec::new();
    let mut errors = 0;
    while ids.len() < 4 {
        match block_on(es.next_event()).unwrap() {
            SseEvent::Message { event, data, id } => {
                assert_eq!(event, "tick");
                assert_eq!(Json::parse(&data).unwrap().get("n").as_str(), None);
                ids.push(id);
            }
            SseEvent::Error(_) => errors += 1,
            SseEvent::Open => {}
        }
    }
    es.close();
    // after the end of the first stream it went on from the last id
    assert_eq!(ids, ["0", "1", "2", "3"]);
    assert!(errors >= 1);
}
