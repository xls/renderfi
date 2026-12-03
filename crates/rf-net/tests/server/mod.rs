//! A tiny HTTP/1.1 and WebSocket server on 127.0.0.1 for the tests and for
//! examples/net_demo. One thread per connection; no TLS. It never talks
//! to anything but its own clients.
//!
//! Routes:
//! - `GET /api/items`, `GET /api/items/<id>`, `POST /api/items` (JSON or a
//!   form), `DELETE /api/items/<id>`: a small REST API in memory.
//! - `/echo`: the request as JSON (method, path, headers, body).
//! - `/status/<n>`, `/redirect/<n>` (n redirects, then /echo), `/to?url=`,
//!   `/see-other` (303 to /echo), `/temp` (307 to /echo).
//! - `/gzip`, `/deflate`: a body that is encoded only when the request
//!   accepts it.
//! - `/cookies/set?name=value`, `/cookies`: set and show cookies.
//! - `/auth`: 200 for `Basic dXNlcjpwYXNz` (user:pass) or `Bearer token`,
//!   else 401.
//! - `/chunks?n=5&ms=20`: n chunked pieces, ms apart. `/stall`: nothing
//!   for 10 s. `/big?n=`: n bytes. `/upload`: counts the body.
//! - `/sse?n=3`: an event stream of n events, then the end; it uses
//!   Last-Event-ID to go on where it stopped.
//! - `/ws`: a WebSocket that says "welcome", echoes text and binary, and
//!   answers "close" with a close frame (4000, "bye"). `/ws/feed`: a
//!   message every 200 ms.
//! - `/cache/fresh` (`max-age=60`), `/cache/etag` (`no-cache` with an
//!   ETag; 304 when it matches), `/cache/modified` (a `Last-Modified`
//!   from long ago; 304 for `If-Modified-Since`), `/cache/vary` (`Vary:
//!   X-Lang`), `/cache/no-store`, `/cache/private`: for the HTTP cache.
//!   Each body holds how often the server gave the full answer.
//!   `/cache/api` and `/cache/picture` have the headers of a real API
//!   behind a CDN (`max-age=0, s-maxage=3600`, a weak ETag, `Vary:
//!   Origin`) and of a picture on a CDN (`max-age=31536000, immutable`);
//!   `/cache/moved` is a 301 to `/cache/fresh` that may be kept.
//! - `/small?ms=`: a few bytes, after ms.
//!
//! [`Server::connections`] counts the TCP connections the server took,
//! [`Server::hits`] the requests for a path.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// A running server. It stops when the process ends.
pub struct Server {
    pub port: u16,
    items: Arc<Mutex<BTreeMap<u64, (String, String)>>>,
    stats: Arc<Stats>,
}

/// What the server counts.
#[derive(Default)]
struct Stats {
    connections: AtomicUsize,
    /// Requests per path (304 answers too).
    hits: Mutex<BTreeMap<String, usize>>,
    /// 304 answers.
    not_modified: AtomicUsize,
    /// What a new connection waits before its first answer, in ms: the
    /// cost of a TCP and TLS handshake on a real network.
    connect_ms: AtomicUsize,
}

impl Stats {
    /// Counts a request for `path`: how many there were, this one included.
    fn hit(&self, path: &str) -> usize {
        let mut hits = self.hits.lock().unwrap();
        let n = hits.entry(path.to_string()).or_insert(0);
        *n += 1;
        *n
    }
}

impl Server {
    /// Starts a server on a free port of 127.0.0.1.
    pub fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1");
        let port = listener.local_addr().unwrap().port();
        let mut items = BTreeMap::new();
        for (i, (name, text)) in [("Apples", "Red and round."), ("Bread", "Fresh from the oven."), ("Coffee", "Dark roast.")].into_iter().enumerate() {
            items.insert(i as u64 + 1, (name.to_string(), text.to_string()));
        }
        let items = Arc::new(Mutex::new(items));
        let shared = items.clone();
        let stats = Arc::new(Stats::default());
        let counted = stats.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                counted.connections.fetch_add(1, Ordering::Relaxed);
                let items = shared.clone();
                let stats = counted.clone();
                thread::spawn(move || {
                    let _ = stream.set_nodelay(true);
                    thread::sleep(Duration::from_millis(stats.connect_ms.load(Ordering::Relaxed) as u64));
                    let _ = serve(stream, port, &items, &stats);
                });
            }
        });
        Server { port, items, stats }
    }

    /// Every new connection waits `ms` before it is served, as if it had
    /// the TCP and TLS handshakes of a real network (a phone network needs
    /// 100 to 300 ms for them).
    pub fn slow_connect(&self, ms: usize) {
        self.stats.connect_ms.store(ms, Ordering::Relaxed);
    }

    /// How many TCP connections the server took so far.
    pub fn connections(&self) -> usize {
        self.stats.connections.load(Ordering::Relaxed)
    }

    /// How many requests came for `path` (without the query).
    pub fn hits(&self, path: &str) -> usize {
        self.stats.hits.lock().unwrap().get(path).copied().unwrap_or(0)
    }

    /// How many 304 answers the server gave.
    pub fn not_modified(&self) -> usize {
        self.stats.not_modified.load(Ordering::Relaxed)
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub fn ws_url(&self, path: &str) -> String {
        format!("ws://127.0.0.1:{}{path}", self.port)
    }
}

struct Req {
    method: String,
    path: String,
    query: BTreeMap<String, String>,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Req {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn q(&self, name: &str, default: u64) -> u64 {
        self.query.get(name).and_then(|v| v.parse().ok()).unwrap_or(default)
    }
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'?'));
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_form(s: &str) -> BTreeMap<String, String> {
    s.split('&').filter(|p| !p.is_empty()).map(|p| p.split_once('=').map_or((unescape(p), String::new()), |(k, v)| (unescape(k), unescape(v)))).collect()
}

fn read_req(r: &mut BufReader<TcpStream>) -> std::io::Result<Option<Req>> {
    let mut line = String::new();
    if r.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let (path, query) = target.split_once('?').map_or((target.clone(), String::new()), |(p, q)| (p.to_string(), q.to_string()));
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        if let Some((n, v)) = h.split_once(':') {
            headers.push((n.trim().to_string(), v.trim().to_string()));
        }
    }
    let mut req = Req { method, path, query: parse_form(&query), headers, body: Vec::new() };
    if let Some(n) = req.header("content-length").and_then(|v| v.parse::<usize>().ok()) {
        req.body = vec![0; n];
        r.read_exact(&mut req.body)?;
    } else if req.header("transfer-encoding").is_some_and(|v| v.contains("chunked")) {
        loop {
            let mut size = String::new();
            r.read_line(&mut size)?;
            let n = usize::from_str_radix(size.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
            if n == 0 {
                let mut end = String::new();
                r.read_line(&mut end)?;
                break;
            }
            let mut chunk = vec![0; n + 2];
            r.read_exact(&mut chunk)?;
            req.body.extend_from_slice(&chunk[..n]);
        }
    }
    Ok(Some(req))
}

fn json_str(s: &str) -> String {
    rf_util::Json::from(s).to_string()
}

fn respond(s: &mut TcpStream, status: u16, headers: &[(&str, String)], body: &[u8]) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {status} {}\r\nContent-Length: {}\r\n", reason(status), body.len());
    for (n, v) in headers {
        head.push_str(&format!("{n}: {v}\r\n"));
    }
    head.push_str("\r\n");
    // one write: two small ones on a kept connection wait for each other
    // (Nagle's algorithm and the delayed ACK), 40 ms per answer
    let mut all = head.into_bytes();
    all.extend_from_slice(body);
    s.write_all(&all)?;
    s.flush()
}

fn reason(status: u16) -> &'static str {
    match status {
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        401 => "Unauthorized",
        404 => "Not Found",
        418 => "I'm a teapot",
        _ => "Other",
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    out.extend(rf_image::deflate::compress(data));
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

fn item_json(id: u64, name: &str, text: &str) -> String {
    format!("{{\"id\":{id},\"name\":{},\"text\":{}}}", json_str(name), json_str(text))
}

fn serve(stream: TcpStream, _port: u16, items: &Mutex<BTreeMap<u64, (String, String)>>, stats: &Stats) -> std::io::Result<()> {
    let mut r = BufReader::new(stream.try_clone()?);
    let mut s = stream;
    // keep-alive: libcurl may send several requests on one connection
    while let Some(req) = read_req(&mut r)? {
        let p = req.path.clone();
        let ct_json = [("Content-Type", "application/json".to_string())];
        let hit = stats.hit(&p);
        match (req.method.as_str(), p.as_str()) {
            // a head without the body it announces
            ("HEAD", _) => s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 10\r\n\r\n")?,
            (_, "/echo") => {
                let headers: Vec<String> = req.headers.iter().map(|(n, v)| format!("[{},{}]", json_str(&n.to_ascii_lowercase()), json_str(v))).collect();
                let q: Vec<String> = req.query.iter().map(|(k, v)| format!("{}:{}", json_str(k), json_str(v))).collect();
                let body = format!(
                    "{{\"method\":{},\"path\":{},\"query\":{{{}}},\"headers\":[{}],\"body\":{}}}",
                    json_str(&req.method),
                    json_str(&req.path),
                    q.join(","),
                    headers.join(","),
                    json_str(&String::from_utf8_lossy(&req.body))
                );
                respond(&mut s, 200, &ct_json, body.as_bytes())?;
            }
            ("GET", "/api/items") => {
                let list: Vec<String> = items.lock().unwrap().iter().map(|(id, (n, t))| item_json(*id, n, t)).collect();
                respond(&mut s, 200, &ct_json, format!("[{}]", list.join(",")).as_bytes())?;
            }
            ("POST", "/api/items") => {
                let ct = req.header("content-type").unwrap_or("").to_string();
                let (name, text) = if ct.starts_with("application/json") {
                    let j = rf_util::Json::parse(&String::from_utf8_lossy(&req.body)).unwrap_or_default();
                    (j.get("name").as_str().unwrap_or("").to_string(), j.get("text").as_str().unwrap_or("").to_string())
                } else {
                    let f = parse_form(&String::from_utf8_lossy(&req.body));
                    (f.get("name").cloned().unwrap_or_default(), f.get("text").cloned().unwrap_or_default())
                };
                if name.is_empty() {
                    respond(&mut s, 400, &ct_json, b"{\"error\":\"name is missing\"}")?;
                } else {
                    let mut items = items.lock().unwrap();
                    let id = items.keys().max().copied().unwrap_or(0) + 1;
                    items.insert(id, (name.clone(), text.clone()));
                    respond(&mut s, 201, &[("Content-Type", "application/json".into()), ("Location", format!("/api/items/{id}"))], item_json(id, &name, &text).as_bytes())?;
                }
            }
            (m, p) if p.starts_with("/api/items/") => {
                let id: u64 = p["/api/items/".len()..].parse().unwrap_or(0);
                let mut items = items.lock().unwrap();
                match (m, items.get(&id).cloned()) {
                    ("GET", Some((n, t))) => respond(&mut s, 200, &ct_json, item_json(id, &n, &t).as_bytes())?,
                    ("DELETE", Some(_)) => {
                        items.remove(&id);
                        respond(&mut s, 204, &[], b"")?;
                    }
                    _ => respond(&mut s, 404, &ct_json, b"{\"error\":\"no such item\"}")?,
                }
            }
            (_, p) if p.starts_with("/status/") => {
                let n: u16 = p["/status/".len()..].parse().unwrap_or(500);
                respond(&mut s, n, &[], format!("status {n}").as_bytes())?;
            }
            (_, p) if p.starts_with("/redirect/") => {
                let n: u32 = p["/redirect/".len()..].parse().unwrap_or(0);
                let to = if n <= 1 { "/echo".to_string() } else { format!("/redirect/{}", n - 1) };
                respond(&mut s, 302, &[("Location", to)], b"")?;
            }
            (_, "/to") => respond(&mut s, 302, &[("Location", req.query.get("url").cloned().unwrap_or_default())], b"")?,
            (_, "/see-other") => respond(&mut s, 303, &[("Location", "/echo".into())], b"")?,
            (_, "/temp") => respond(&mut s, 307, &[("Location", "/echo".into())], b"")?,
            (_, "/gzip" | "/deflate") => {
                let text = "hello compressed world ".repeat(50);
                let accept = req.header("accept-encoding").unwrap_or("").to_string();
                let want = &p[1..];
                if accept.split(',').any(|e| e.trim() == want) {
                    let body = if want == "gzip" { gzip(text.as_bytes()) } else { rf_image::deflate::zlib(text.as_bytes(), 32) };
                    respond(&mut s, 200, &[("Content-Encoding", want.to_string()), ("Content-Type", "text/plain".into())], &body)?;
                } else {
                    respond(&mut s, 200, &[("Content-Type", "text/plain".into())], text.as_bytes())?;
                }
            }
            (_, "/cookies/set") => {
                let headers: Vec<(&str, String)> = req.query.iter().map(|(k, v)| ("Set-Cookie", format!("{k}={v}; Path=/"))).collect();
                respond(&mut s, 200, &headers, b"set")?;
            }
            (_, "/cookies") => respond(&mut s, 200, &[], req.header("cookie").unwrap_or("").as_bytes())?,
            (_, "/auth") => {
                let ok = matches!(req.header("authorization"), Some("Basic dXNlcjpwYXNz") | Some("Bearer token"));
                if ok {
                    respond(&mut s, 200, &[], b"welcome")?;
                } else {
                    respond(&mut s, 401, &[("WWW-Authenticate", "Basic realm=\"test\"".into())], b"who are you?")?;
                }
            }
            (_, "/chunks") => {
                let (n, ms) = (req.q("n", 5), req.q("ms", 20));
                s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/plain\r\n\r\n")?;
                for i in 0..n {
                    let piece = format!("piece {i};");
                    write!(s, "{:x}\r\n{piece}\r\n", piece.len())?;
                    s.flush()?;
                    thread::sleep(Duration::from_millis(ms));
                }
                s.write_all(b"0\r\n\r\n")?;
            }
            (_, "/stall") => {
                thread::sleep(Duration::from_secs(10));
                return Ok(());
            }
            (_, "/big") => {
                let n = req.q("n", 100_000) as usize;
                respond(&mut s, 200, &[], &vec![b'x'; n])?;
            }
            (_, "/small") => {
                thread::sleep(Duration::from_millis(req.q("ms", 0)));
                respond(&mut s, 200, &[], b"ok")?;
            }
            ("GET", "/cache/fresh") => respond(&mut s, 200, &[("Cache-Control", "max-age=60".into())], format!("fresh {hit}").as_bytes())?,
            ("GET", "/cache/private") => respond(&mut s, 200, &[("Cache-Control", "private, max-age=60".into())], format!("private {hit}").as_bytes())?,
            ("GET", "/cache/no-store") => respond(&mut s, 200, &[("Cache-Control", "no-store, max-age=60".into())], format!("no-store {hit}").as_bytes())?,
            ("GET", "/cache/vary") => {
                let lang = req.header("x-lang").unwrap_or("none").to_string();
                respond(&mut s, 200, &[("Cache-Control", "max-age=60".into()), ("Vary", "X-Lang".into())], format!("{lang} {hit}").as_bytes())?
            }
            ("GET", "/cache/etag") => {
                if req.header("if-none-match") == Some("\"v1\"") {
                    stats.not_modified.fetch_add(1, Ordering::Relaxed);
                    respond(&mut s, 304, &[("ETag", "\"v1\"".into()), ("X-Fresh", format!("{hit}"))], b"")?
                } else {
                    respond(&mut s, 200, &[("Cache-Control", "no-cache".into()), ("ETag", "\"v1\"".into()), ("X-Fresh", format!("{hit}"))], format!("etag {hit}").as_bytes())?
                }
            }
            ("GET", "/cache/api") => {
                let h = |extra: (&'static str, String)| vec![("Cache-Control", "public, max-age=0, s-maxage=3600".to_string()), ("ETag", "W/\"a1\"".to_string()), ("Vary", "Origin".to_string()), extra];
                if req.header("if-none-match") == Some("W/\"a1\"") {
                    stats.not_modified.fetch_add(1, Ordering::Relaxed);
                    respond(&mut s, 304, &h(("X-Fresh", format!("{hit}"))), b"")?
                } else {
                    respond(&mut s, 200, &h(("Content-Type", "application/json".into())), format!("{{\"n\":{hit}}}").as_bytes())?
                }
            }
            ("GET", "/cache/picture") => respond(
                &mut s,
                200,
                &[("Cache-Control", "public, max-age=31536000, immutable".into()), ("ETag", "\"p1\"".into()), ("Last-Modified", "Wed, 21 Oct 2015 07:28:00 GMT".into()), ("Vary", "Origin".into()), ("Content-Type", "image/png".into())],
                format!("picture {hit}").as_bytes(),
            )?,
            ("GET", "/cache/moved") => respond(&mut s, 301, &[("Location", "/cache/fresh".into()), ("Cache-Control", "max-age=60".into())], b"")?,
            ("GET", "/cache/modified") => {
                const WHEN: &str = "Wed, 21 Oct 2015 07:28:00 GMT";
                if req.header("if-modified-since") == Some(WHEN) {
                    stats.not_modified.fetch_add(1, Ordering::Relaxed);
                    respond(&mut s, 304, &[], b"")?
                } else {
                    respond(&mut s, 200, &[("Cache-Control", "max-age=0".into()), ("Last-Modified", WHEN.into())], format!("modified {hit}").as_bytes())?
                }
            }
            (_, "/upload") => respond(&mut s, 200, &[], format!("{} bytes", req.body.len()).as_bytes())?,
            (_, "/sse") => {
                let n = req.q("n", 3);
                let start: u64 = req.header("last-event-id").and_then(|v| v.parse().ok()).map_or(0, |v: u64| v + 1);
                s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\nretry: 100\n\n")?;
                for i in start..start + n {
                    write!(s, "id: {i}\nevent: tick\ndata: {{\"n\":{i}}}\n\n")?;
                    s.flush()?;
                    thread::sleep(Duration::from_millis(30));
                }
                return Ok(());
            }
            ("GET", "/ws" | "/ws/feed") => return websocket(s, r, &req, p == "/ws/feed"),
            _ => respond(&mut s, 404, &[], b"not found")?,
        }
        if req.header("connection").is_some_and(|c| c.eq_ignore_ascii_case("close")) {
            return Ok(());
        }
    }
    Ok(())
}

/// The server's side of a WebSocket: frames without a mask.
fn frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x80 | opcode];
    match payload.len() {
        n if n < 126 => out.push(n as u8),
        n if n <= 0xFFFF => {
            out.push(126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(payload);
    out
}

/// Reads one client frame (masked): (opcode, payload). Fragments are not
/// joined (our client does not send any).
fn read_frame(r: &mut impl Read) -> std::io::Result<(u8, Vec<u8>)> {
    let mut h = [0u8; 2];
    r.read_exact(&mut h)?;
    let mut len = (h[1] & 0x7f) as u64;
    if len == 126 {
        let mut b = [0u8; 2];
        r.read_exact(&mut b)?;
        len = u16::from_be_bytes(b) as u64;
    } else if len == 127 {
        let mut b = [0u8; 8];
        r.read_exact(&mut b)?;
        len = u64::from_be_bytes(b);
    }
    let mut mask = [0u8; 4];
    if h[1] & 0x80 != 0 {
        r.read_exact(&mut mask)?;
    }
    let mut p = vec![0u8; len as usize];
    r.read_exact(&mut p)?;
    for (i, b) in p.iter_mut().enumerate() {
        *b ^= mask[i % 4];
    }
    Ok((h[0] & 0x0f, p))
}

fn websocket(mut s: TcpStream, mut r: BufReader<TcpStream>, req: &Req, feed: bool) -> std::io::Result<()> {
    let key = req.header("sec-websocket-key").unwrap_or("").to_string();
    let mut head = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n", rf_net::transport::websocket_accept(&key));
    if let Some(p) = req.header("sec-websocket-protocol").and_then(|p| p.split(',').map(str::trim).find(|p| *p == "chat")) {
        head.push_str(&format!("Sec-WebSocket-Protocol: {p}\r\n"));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes())?;
    s.write_all(&frame(1, b"welcome"))?;
    if feed {
        let mut w = s.try_clone()?;
        thread::spawn(move || {
            for i in 1.. {
                thread::sleep(Duration::from_millis(200));
                let msg = format!("{{\"tick\":{i},\"price\":{}}}", 100 + (i * 37) % 23);
                if w.write_all(&frame(1, msg.as_bytes())).is_err() {
                    break;
                }
            }
        });
    }
    loop {
        let (op, payload) = read_frame(&mut r)?;
        match op {
            1 if payload == b"close" => {
                let mut p = 4000u16.to_be_bytes().to_vec();
                p.extend_from_slice(b"bye");
                s.write_all(&frame(8, &p))?;
                // wait for the client's answer, then end
                let _ = read_frame(&mut r);
                return Ok(());
            }
            1 if payload == b"drop" => return Ok(()), // no close frame
            1 => s.write_all(&frame(1, &[b"echo ".as_slice(), &payload].concat()))?,
            2 => s.write_all(&frame(2, &payload))?,
            8 => {
                // echo the close and end
                s.write_all(&frame(8, &payload[..payload.len().min(2)]))?;
                return Ok(());
            }
            9 => s.write_all(&frame(10, &payload))?,
            _ => {}
        }
    }
}
