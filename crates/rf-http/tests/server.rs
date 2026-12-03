//! Requests against a local test server, through the built-in client and,
//! when libcurl loads, through the system backend. No real internet.

use rf_http::{Backend, Error, Request, get, system_backend};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;
use rf_util::time::Instant;

/// The port of a server that lives for the whole test run.
fn port() -> u16 {
    static PORT: OnceLock<u16> = OnceLock::new();
    *PORT.get_or_init(|| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                thread::spawn(move || {
                    let _ = serve(stream, port);
                });
            }
        });
        port
    })
}

fn url(path: &str) -> String {
    format!("http://127.0.0.1:{}{path}", port())
}

fn serve(mut s: TcpStream, port: u16) -> std::io::Result<()> {
    let mut reader = BufReader::new(s.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let path = line.split(' ').nth(1).unwrap_or("/").to_string();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h == "\r\n" {
            break;
        }
    }
    let pause = |ms| thread::sleep(Duration::from_millis(ms));
    match path.as_str() {
        "/plain" => s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\n\r\nhello")?,
        "/chunked" => {
            s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")?;
            for part in ["abc", "defgh", "ij"] {
                write!(s, "{:x};ext=1\r\n{part}\r\n", part.len())?;
                s.flush()?;
                pause(30);
            }
            s.write_all(b"0\r\nX-Trailer: yes\r\n\r\n")?;
        }
        "/close" => s.write_all(b"HTTP/1.1 200 OK\r\n\r\nuntil close")?,
        "/redirect-rel" => s.write_all(b"HTTP/1.1 302 Found\r\nLocation: plain\r\nContent-Length: 0\r\n\r\n")?,
        "/redirect-abs" => write!(
            s,
            "HTTP/1.1 301 Moved\r\nLocation: http://127.0.0.1:{port}/redirect-rel\r\nContent-Length: 0\r\n\r\n"
        )?,
        "/loop" => s.write_all(b"HTTP/1.1 307 Again\r\nLocation: /loop\r\nContent-Length: 0\r\n\r\n")?,
        "/big" => {
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4000\r\n\r\n")?;
            s.write_all(&[b'x'; 4000])?;
        }
        "/big-close" => {
            s.write_all(b"HTTP/1.1 200 OK\r\n\r\n")?;
            s.write_all(&[b'x'; 4000])?;
        }
        "/stall" => pause(3000),
        "/slow" => {
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n")?;
            for _ in 0..1000 {
                s.write_all(&[b'y'; 100])?;
                pause(10);
            }
        }
        _ => s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\n\r\nnot found")?,
    }
    s.flush()
}

fn fetch(backend: Backend, path: &str) -> Result<rf_http::Response, Error> {
    let u = url(path);
    let mut req = Request::new(&u);
    req.backend = backend;
    req.timeout = Duration::from_secs(5);
    get(&req)
}

fn plain(b: Backend) {
    let r = fetch(b, "/plain").unwrap();
    assert_eq!((r.status, &r.body[..]), (200, &b"hello"[..]));
    assert_eq!(r.content_type.as_deref(), Some("text/plain"));
    assert_eq!(r.url, url("/plain"));
}

fn chunked(b: Backend) {
    let r = fetch(b, "/chunked").unwrap();
    assert_eq!(r.body, b"abcdefghij");
}

fn read_to_close(b: Backend) {
    assert_eq!(fetch(b, "/close").unwrap().body, b"until close");
}

fn redirects(b: Backend) {
    // 301 absolute -> 302 relative -> 200.
    let r = fetch(b, "/redirect-abs").unwrap();
    assert_eq!(r.body, b"hello");
    assert_eq!(r.url, url("/plain"));
}

fn redirect_limit(b: Backend) {
    let u = url("/redirect-abs");
    let mut req = Request::new(&u);
    req.backend = b;
    req.max_redirects = 1;
    assert_eq!(get(&req).unwrap_err(), Error::TooManyRedirects);
    assert_eq!(fetch(b, "/loop").unwrap_err(), Error::TooManyRedirects);
}

fn not_found(b: Backend) {
    assert_eq!(fetch(b, "/missing").unwrap_err(), Error::Status(404));
}

fn too_large(b: Backend) {
    for path in ["/big", "/big-close"] {
        let u = url(path);
        let mut req = Request::new(&u);
        req.backend = b;
        req.max_bytes = 1000;
        assert_eq!(get(&req).unwrap_err(), Error::TooLarge, "{path}");
        req.max_bytes = 4000;
        assert_eq!(get(&req).unwrap().body.len(), 4000, "{path}");
    }
}

fn timeout(b: Backend) {
    let u = url("/stall");
    let mut req = Request::new(&u);
    req.backend = b;
    req.timeout = Duration::from_millis(300);
    let start = Instant::now();
    assert_eq!(get(&req).unwrap_err(), Error::Timeout);
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
}

fn cancel(b: Backend) {
    let u = url("/slow");
    let flag = AtomicBool::new(false);
    let mut req = Request::new(&u);
    req.backend = b;
    req.cancel = Some(&flag);
    let start = Instant::now();
    let result = thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(150));
            flag.store(true, Ordering::Relaxed);
        });
        get(&req)
    });
    assert_eq!(result.unwrap_err(), Error::Cancelled);
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
}

/// A cancel token (an AbortSignal) stops the request; one that timed out
/// makes it a timeout.
fn signal(b: Backend) {
    let u = url("/slow");
    let token = rf_util::cancel::CancelToken::new();
    let mut req = Request::new(&u);
    req.backend = b;
    req.signal = Some(&token);
    let start = Instant::now();
    let result = thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(150));
            token.cancel();
        });
        get(&req)
    });
    assert_eq!(result.unwrap_err(), Error::Cancelled);
    let limit = rf_util::cancel::CancelToken::with_timeout(Duration::from_millis(150));
    req.signal = Some(&limit);
    assert_eq!(get(&req).unwrap_err(), Error::Timeout);
    assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
}

/// Runs every case as a test, once per backend.
macro_rules! suite {
    ($($case:ident),*) => {
        mod builtin {
            $(#[test] fn $case() { super::$case(rf_http::Backend::Builtin) })*
        }
        mod system {
            $(#[test] fn $case() {
                match rf_http::system_backend() {
                    Ok(_) => super::$case(rf_http::Backend::System),
                    Err(e) => eprintln!("skipped, no system backend: {e}"),
                }
            })*
        }
    };
}

/// `Request::check` sees the first URL, every redirect and every address.
fn check_sees_every_step(b: Backend) {
    use rf_http::{Check, Hop};
    use std::sync::Mutex;
    let seen: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let log = |hop: Hop| -> Result<(), String> {
        seen.lock().unwrap().push(match hop {
            Hop::Url(u) => u.to_string(),
            Hop::Addr(a) => a.to_string(),
        });
        Ok(())
    };
    let u = url("/redirect-abs");
    let mut req = Request::new(&u);
    req.backend = b;
    req.check = Some(Check(&log));
    assert_eq!(get(&req).unwrap().body, b"hello");
    let seen = seen.into_inner().unwrap();
    for step in [url("/redirect-abs"), url("/redirect-rel"), url("/plain")] {
        assert!(seen.contains(&step), "the check saw {step}: {seen:?}");
    }
    // One address for each request, at the least. This server closes a
    // connection after one answer without saying so: a stack that keeps
    // connections tries the old one first (its address is checked), then
    // makes a new one (checked again).
    let addresses = seen.iter().filter(|s| *s == "127.0.0.1").count();
    assert!((3..=6).contains(&addresses), "an address for each request: {seen:?}");
    assert_eq!(seen.len(), 3 + addresses, "nothing else was asked: {seen:?}");
}

/// A check that refuses the redirect target, or the address, stops the request.
fn check_blocks(b: Backend) {
    use rf_http::{Check, Hop};
    let no_plain = |hop: Hop| match hop {
        Hop::Url(u) if u.ends_with("/plain") => Err("not there".to_string()),
        _ => Ok(()),
    };
    let u = url("/redirect-rel");
    let mut req = Request::new(&u);
    req.backend = b;
    req.check = Some(Check(&no_plain));
    assert_eq!(get(&req).unwrap_err(), Error::Blocked("not there".into()));

    // the address the name leads to: this is how a public name that points
    // to a private address is caught
    let no_private = |hop: Hop| match hop {
        Hop::Addr(a) if rf_http::is_private_address(a) => Err(format!("{a} is a private address")),
        _ => Ok(()),
    };
    let u = url("/plain");
    let mut req = Request::new(&u);
    req.backend = b;
    req.check = Some(Check(&no_private));
    assert_eq!(get(&req).unwrap_err(), Error::Blocked("127.0.0.1 is a private address".into()));
}

suite!(plain, chunked, read_to_close, redirects, redirect_limit, not_found, too_large, timeout, cancel, signal, check_sees_every_step, check_blocks);

#[test]
fn auto_uses_builtin_for_http() {
    assert_eq!(fetch(Backend::Auto, "/plain").unwrap().body, b"hello");
}

#[test]
fn builtin_refuses_https() {
    let mut req = Request::new("https://127.0.0.1:1/");
    req.backend = Backend::Builtin;
    assert!(matches!(get(&req), Err(Error::Unsupported(_))));
}

#[test]
fn bad_urls() {
    assert!(matches!(get(&Request::new("ftp://x/")), Err(Error::InvalidUrl(_))));
    assert!(matches!(get(&Request::new("nonsense")), Err(Error::InvalidUrl(_))));
}

#[test]
fn reports_system_backend() {
    match system_backend() {
        Ok(name) => assert!(!name.is_empty()),
        Err(e) => assert!(!e.is_empty()),
    }
    eprintln!("system backend: {:?}", system_backend());
}
