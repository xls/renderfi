//! Connections are used again: the count of TCP connections the local
//! server takes, and the time for many small requests. Skipped, with a
//! message, when the OS stack is missing. No other host is contacted.
//!
//! The numbers are printed (`cargo test -p rf-net --test reuse --release
//! -- --nocapture`).

mod server;

use rf_net::{Client, Request};
use rf_util::time::Instant;
use server::Server;

/// A server of its own (so its counts are this test's) and a client on
/// the system stack, or None (skip).
fn setup() -> Option<(Server, Client)> {
    if let Err(e) = rf_net::system_name() {
        eprintln!("skipped: no system network stack ({e})");
        return None;
    }
    let server = Server::start();
    let client = Client::new().base_url(&server.url("/"));
    Some((server, client))
}

#[test]
fn sequential_requests_share_one_connection() {
    let Some((server, client)) = setup() else { return };
    let t = Instant::now();
    for i in 0..50 {
        let r = client.fetch(Request::get(format!("small?i={i}"))).wait().unwrap();
        assert_eq!(r.text(), "ok");
    }
    let n = server.connections();
    eprintln!("50 sequential requests: {n} connections, {:?}", t.elapsed());
    assert!(n <= 2, "50 requests in a row used {n} connections");
}

#[test]
fn parallel_requests_use_six_connections() {
    let Some((server, client)) = setup() else { return };
    let t = Instant::now();
    let all: Vec<_> = (0..50).map(|i| client.fetch(Request::get(format!("small?ms=20&i={i}")))).collect();
    for f in all {
        assert_eq!(f.wait().unwrap().text(), "ok");
    }
    let n = server.connections();
    eprintln!("50 parallel requests: {n} connections, {:?}", t.elapsed());
    assert!(n <= 6, "50 requests at once used {n} connections (a browser uses 6 per host)");
}

/// With the handshake of a real network (here 50 ms for each new
/// connection), kept connections are what makes many requests fast.
#[test]
fn kept_connections_save_the_handshakes() {
    let Some((server, client)) = setup() else { return };
    server.slow_connect(50);
    let t = Instant::now();
    for i in 0..20 {
        assert_eq!(client.fetch(Request::get(format!("small?i={i}"))).wait().unwrap().text(), "ok");
    }
    let row = t.elapsed();
    let all: Vec<_> = (0..100).map(|i| client.fetch(Request::get(format!("small?p={i}")))).collect();
    for f in all {
        assert_eq!(f.wait().unwrap().status, 200);
    }
    let n = server.connections();
    eprintln!("a 50 ms handshake: 20 requests in a row {row:?}, then 100 at once {:?}; {n} connections", t.elapsed() - row);
    // 20 handshakes would be a second
    assert!(row.as_millis() < 600, "20 requests in a row took {row:?}");
    assert!(n <= 6, "{n} connections");
}

#[test]
fn a_hundred_small_requests() {
    let Some((server, client)) = setup() else { return };
    let t = Instant::now();
    let all: Vec<_> = (0..100).map(|i| client.fetch(Request::get(format!("small?i={i}")))).collect();
    for f in all {
        assert_eq!(f.wait().unwrap().status, 200);
    }
    eprintln!("100 parallel small requests: {} connections, {:?}", server.connections(), t.elapsed());
    assert_eq!(server.hits("/small"), 100);
}

/// TLS and HTTP/2 through the OS stack, against a public server. It needs
/// the internet, so it never runs by default:
/// `cargo test -p rf-net --test reuse --release -- --ignored --nocapture`.
/// Set `RF_NET_TEST_URL` to try another https URL of an HTTP/2 server.
#[test]
#[ignore = "needs the internet"]
fn http2_streams_share_one_tls_connection() {
    if let Err(e) = rf_net::system_name() {
        eprintln!("skipped: no system network stack ({e})");
        return;
    }
    let url = rf_util::env::text("RF_NET_TEST_URL").unwrap_or_else(|| "https://www.cloudflare.com/robots.txt".into());
    // no cache: every request must go to the server
    let client = Client::new().cache(None);
    let t = Instant::now();
    let first = client.get(&url).wait().unwrap();
    let cold = t.elapsed();
    assert!(first.ok(), "{first:?}");
    let t = Instant::now();
    assert!(client.get(&url).wait().unwrap().ok());
    let warm = t.elapsed();
    let t = Instant::now();
    let all: Vec<_> = (0..30).map(|i| client.fetch(Request::get(format!("{url}?n={i}")))).collect();
    let versions: Vec<u8> = all.into_iter().map(|f| f.wait().unwrap().http_version).collect();
    eprintln!("{url}: HTTP version {}; the first request {cold:?} (DNS, TCP, TLS), the next {warm:?}, then 30 at once {:?}", first.http_version, t.elapsed());
    // HTTP/2 (or 3): the 30 requests are streams of the connection that is there
    assert!(first.http_version >= 20, "the server answered with HTTP version {}", first.http_version);
    assert!(versions.iter().all(|v| *v >= 20), "{versions:?}");
    assert!(warm < cold, "a kept connection is faster than a new one: {warm:?} after {cold:?}");
}
