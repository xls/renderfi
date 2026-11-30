//! Bug hunt: the built-in HTTP client against a hostile local server
//! (127.0.0.1 only), and the URL functions against hostile text.

use rf_http::{Backend, Error, Request, get, join, origin, parse_url};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use rf_util::time::Instant;

/// A server that answers request `/N` with the bytes of script N, then closes.
struct Server {
    port: u16,
    scripts: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Server {
    fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let scripts: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
        let s2 = scripts.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let scripts = s2.clone();
                thread::spawn(move || {
                    let _ = serve(stream, &scripts);
                });
            }
        });
        Server { port, scripts }
    }

    /// The URL that gets `bytes` as the raw answer.
    fn url(&self, bytes: &[u8]) -> String {
        let mut s = self.scripts.lock().unwrap();
        s.push(bytes.to_vec());
        format!("http://127.0.0.1:{}/{}", self.port, s.len() - 1)
    }
}

fn serve(mut s: TcpStream, scripts: &Mutex<Vec<Vec<u8>>>) -> std::io::Result<()> {
    let mut reader = BufReader::new(s.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let n: usize = line.split(' ').nth(1).unwrap_or("/").trim_start_matches('/').parse().unwrap_or(0);
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h == "\r\n" {
            break;
        }
    }
    let bytes = scripts.lock().unwrap().get(n).cloned().unwrap_or_default();
    s.write_all(&bytes)?;
    s.flush()
}

fn fetch(url: &str) -> Result<rf_http::Response, Error> {
    let mut req = Request::new(url);
    req.backend = Backend::Builtin;
    req.timeout = Duration::from_secs(3);
    req.max_bytes = 64 * 1024;
    get(&req)
}

/// BUG: the chunk size check adds the chunk size to the body length with a
/// plain `+` (builtin.rs, `body.len() as u64 + size`). A second chunk that
/// claims FFFFFFFFFFFFFFFF bytes overflows the sum. A debug build panics
/// ("attempt to add with overflow") in the thread that loads the file. A
/// release build wraps; the limit check passes there, and only the check in
/// `push_body` stops the body later.
#[test]
#[ignore = "bug: chunk size overflow in the built-in HTTP client"]
fn a_huge_second_chunk_is_an_error_not_a_panic() {
    let server = Server::start();
    let url = server.url(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\nFFFFFFFFFFFFFFFF\r\nbbbb");
    let r = catch_unwind(AssertUnwindSafe(|| fetch(&url)));
    match r {
        Ok(r) => assert!(matches!(r, Err(Error::TooLarge)), "expected TooLarge, got {r:?}"),
        Err(p) => panic!("the client panicked: {:?}", p.downcast_ref::<&str>().map(|s| s.to_string()).or(p.downcast_ref::<String>().cloned())),
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const RESPONSES: &[&[u8]] = &[
    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\n\r\nhello",
    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3;ext=1\r\nabc\r\n5\r\ndefgh\r\n0\r\nX-Trailer: yes\r\n\r\n",
    b"HTTP/1.1 200 OK\r\n\r\nuntil close",
    b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    b"HTTP/1.1 302 Found\r\nLocation: 0\r\nContent-Length: 0\r\n\r\n",
    b"HTTP/1.1 204 No Content\r\n\r\n",
    b"HTTP/1.0 200 OK\r\nTransfer-Encoding: gzip, chunked\r\nContent-Length: 3\r\n\r\n2\r\nhi\r\n0\r\n\r\n",
];

const TOKENS: &[&[u8]] = &[
    b"FFFFFFFFFFFFFFFF", b"-1", b"+1", b"0", b"18446744073709551615", b"18446744073709551616", b"99999999999999999999", b"7FFFFFFFFFFFFFFF", b"8000000000000000", b"\r\n", b"\n", b"\r", b":", b" ", b"\0", b"\xFF", b"Content-Length: 4294967296\r\n", b"Transfer-Encoding: chunked\r\n", b"Location: //127.0.0.1:1/\r\n", b"Location: http://[::1]:1/\r\n", b"Location: \r\n", b"HTTP/1.1 100 Continue\r\n\r\n", b"HTTP/1.1 101 X\r\n\r\n", b"HTTP/1.1 +20 X\r\n", b"1\r\na\r\n",
];

fn mutate(rng: &mut Rng, src: &[u8]) -> Vec<u8> {
    let mut v = src.to_vec();
    for _ in 0..1 + rng.below(3) {
        if v.is_empty() {
            break;
        }
        match rng.below(6) {
            0 => v.truncate(rng.below(v.len())),
            1 => {
                let at = rng.below(v.len());
                let t = TOKENS[rng.below(TOKENS.len())];
                v.splice(at..at, t.iter().copied());
            }
            2 => {
                // a run of digits becomes a token
                let digits: Vec<usize> = (0..v.len()).filter(|&i| v[i].is_ascii_hexdigit()).collect();
                if !digits.is_empty() {
                    let at = digits[rng.below(digits.len())];
                    let t = TOKENS[rng.below(12)];
                    v.splice(at..at + 1, t.iter().copied());
                }
            }
            3 => {
                let a = rng.below(v.len());
                let n = rng.below(40).min(v.len() - a);
                let at = rng.below(v.len());
                let piece = v[a..a + n].to_vec();
                v.splice(at..at, piece);
            }
            4 => {
                let a = rng.below(v.len());
                let n = rng.below(8).min(v.len() - a);
                v.drain(a..a + n);
            }
            _ => {
                let i = rng.below(v.len());
                v[i] = rng.next() as u8;
            }
        }
    }
    v
}

/// The fuzzer for answers. A panic or an answer that takes much longer
/// than the timeout is a failure.
#[test]
#[ignore = "bug: chunk size overflow in the built-in HTTP client (slow hunt, run by hand)"]
fn hunt_http_answers() {
    let env = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u64>().ok());
    let iters = env("BH_ITERS").unwrap_or(2000);
    let mut rng = Rng(env("BH_SEED").unwrap_or(0xB06_0004) | 1);
    let server = Server::start();
    let mut failures = Vec::new();
    for i in 0..iters {
        let bytes = mutate(&mut rng, RESPONSES[(i % RESPONSES.len() as u64) as usize]);
        let url = server.url(&bytes);
        let t = Instant::now();
        let r = catch_unwind(AssertUnwindSafe(|| fetch(&url)));
        let secs = t.elapsed().as_secs_f64();
        match r {
            Err(_) => failures.push(format!("panic for {:?}", String::from_utf8_lossy(&bytes))),
            Ok(Ok(resp)) if resp.body.len() > 64 * 1024 => failures.push(format!("body of {} bytes over the limit", resp.body.len())),
            _ => {}
        }
        if secs > 5.0 {
            failures.push(format!("{secs:.1} s for {:?}", String::from_utf8_lossy(&bytes)));
        }
    }
    failures.sort();
    failures.dedup();
    for f in failures.iter().take(20) {
        eprintln!("FOUND {f}");
    }
    assert!(failures.is_empty(), "{} failures", failures.len());
}

/// The URL functions never panic, and what `join` gives for an http base
/// parses to the same origin that a second look gives.
#[test]
#[ignore = "hunt: slow mutation fuzzer, run by hand"]
fn hunt_urls() {
    let env = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u64>().ok());
    let iters = env("BH_ITERS").unwrap_or(200_000);
    let mut rng = Rng(env("BH_SEED").unwrap_or(0xB06_0005) | 1);
    let parts = ["http", "https", "HTTP", "file", "data", ":", "/", "//", "///", "\\", "@", "#", "?", "[", "]", "..", ".", "%2e", "%2F", "%00", "\0", " ", "\t", "\n", "a.example", "b.example", "127.0.0.1", "::1", "localhost", "0x7f.1", ":80", ":443", ":0", ":65536", ":+80", "x", "é", "\u{ff0e}", "\u{3002}", ";", "&", "=", "user", "a/b/c", "../", "./", "..%2f"];
    let mut failures = Vec::new();
    for _ in 0..iters {
        let make = |rng: &mut Rng| {
            let mut s = String::new();
            for _ in 0..rng.below(9) {
                s.push_str(parts[rng.below(parts.len())]);
            }
            s
        };
        let a = make(&mut rng);
        let b = make(&mut rng);
        let base = if rng.below(2) == 0 { format!("https://a.example/{a}") } else { a.clone() };
        let r = catch_unwind(AssertUnwindSafe(|| {
            let _ = parse_url(&a);
            let _ = origin(&a);
            let j = join(&base, &b);
            if let Ok(j) = &j {
                let _ = parse_url(j);
                // joining again with nothing must not change the origin
                if let (Some(o1), Ok(j2)) = (origin(j), join(j, "")) {
                    assert_eq!(Some(o1), origin(&j2), "origin changed by an empty join: {j:?} -> {j2:?}");
                }
            }
            if let Ok(u) = parse_url(&a) {
                assert!(!u.host.contains(['@', '/', '?', '#', ' ', '\n', '\r', '\0']), "odd host {:?} from {a:?}", u.host);
                assert!(!u.path_and_query.contains(['\r', '\n', ' ', '\0']), "odd path from {a:?}");
            }
        }));
        if let Err(p) = r {
            let msg = p.downcast_ref::<String>().cloned().or(p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            failures.push(format!("{msg} (a = {a:?}, b = {b:?})"));
        }
    }
    failures.sort();
    failures.dedup();
    for f in failures.iter().take(20) {
        eprintln!("FOUND {f}");
    }
    assert!(failures.is_empty(), "{} failures", failures.len());
}
