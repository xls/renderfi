//! Asset files over HTTP from a local test server (127.0.0.1 only; never
//! the internet): frames do not wait, files swap in, on-load / on-error,
//! one request per URL, size limits, redirects, cancelling. The same runs
//! through the system stack (libcurl) when it is there.

use renderfi::{HttpAssets, Ui};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use rf_util::time::Instant;

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"><rect width="10" height="20"/></svg>"#;

fn qoi() -> Vec<u8> {
    let mut f = b"qoif\0\0\0\x03\0\0\0\x02\x03\0".to_vec();
    f.extend_from_slice(&[0xFE, 9, 9, 9, 0xC4, 0, 0, 0, 0, 0, 0, 0, 1]);
    f
}

/// A tiny HTTP server: returns its base URL and the hits per path.
fn server() -> (String, Arc<Mutex<HashMap<String, usize>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let hits: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
    let h = hits.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let h = h.clone();
            std::thread::spawn(move || serve(stream, &h));
        }
    });
    (base, hits)
}

fn serve(mut s: TcpStream, hits: &Mutex<HashMap<String, usize>>) {
    let mut req = Vec::new();
    let mut buf = [0u8; 1024];
    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => req.extend_from_slice(&buf[..n]),
        }
    }
    let line = String::from_utf8_lossy(&req).lines().next().unwrap_or_default().to_string();
    let path = line.split(' ').nth(1).unwrap_or("/").to_string();
    *hits.lock().unwrap().entry(path.clone()).or_default() += 1;
    let ok = |s: &mut TcpStream, body: &[u8]| {
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let _ = s.write_all(body);
    };
    match path.as_str() {
        "/img.qoi" | "/img2.qoi" => {
            std::thread::sleep(Duration::from_millis(150));
            ok(&mut s, &qoi());
        }
        "/icon.svg" => {
            // chunked, with a pause between the chunks
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
            let (a, b) = SVG.split_at(20);
            let _ = write!(s, "{:x}\r\n{a}\r\n", a.len());
            let _ = s.flush();
            std::thread::sleep(Duration::from_millis(50));
            let _ = write!(s, "{:x}\r\n{b}\r\n0\r\n\r\n", b.len());
        }
        "/app.css" => ok(&mut s, b"@import \"theme.css\";\n#t { width: 50 }"),
        "/theme.css" => ok(&mut s, b"#t { height: 7 }"),
        "/moved" => {
            let _ = s.write_all(b"HTTP/1.1 302 Found\r\nLocation: /img2.qoi\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
        "/loop" => {
            let _ = s.write_all(b"HTTP/1.1 302 Found\r\nLocation: /loop\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
        "/big.qoi" => ok(&mut s, &vec![0u8; 5000]),
        "/slow.qoi" => {
            std::thread::sleep(Duration::from_secs(3));
            ok(&mut s, &qoi());
        }
        _ => {
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    }
}

fn size(ui: &Ui, id: &str) -> (f32, f32) {
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    (r.width, r.height)
}

fn run(http: HttpAssets) {
    let (base, hits) = server();
    let mut ui = Ui::with_threads(1);
    let woken = Arc::new(Mutex::new(0));
    let w = woken.clone();
    ui.set_wake_callback(move || *w.lock().unwrap() += 1);
    ui.set_url_source(http.max_bytes(1000));
    let markup = format!(
        r#"<box style="align-items: flex-start"><link rel="stylesheet" href="{base}/app.css"/>
        <box id="t"/><image id="a" src="{base}/img.qoi" on-load="a-ok"/><image id="b" src="{base}/img.qoi"/>
        <svg id="s" src="{base}/icon.svg"/><image id="m" src="{base}/moved"/>
        <image id="nf" src="{base}/nothing.png" on-error="nf"/><image id="big" src="{base}/big.qoi" on-error="big"/>
        <image id="loop" src="{base}/loop" on-error="loop"/></box>"#
    );
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    let t = Instant::now();
    ui.update(300.0, 300.0);
    assert!(t.elapsed() < Duration::from_millis(100), "a frame does not wait for the network");
    assert_eq!(size(&ui, "a"), (0.0, 0.0));
    let t = Instant::now();
    while ui.assets_pending() > 0 {
        assert!(t.elapsed() < Duration::from_secs(10), "loads did not end: {} pending", ui.assets_pending());
        std::thread::sleep(Duration::from_millis(5));
        let f = Instant::now();
        ui.update(300.0, 300.0);
        assert!(f.elapsed() < Duration::from_millis(100));
    }
    ui.update(300.0, 300.0);
    assert_eq!(size(&ui, "t"), (50.0, 7.0), "the stylesheet and its import arrived");
    assert_eq!(size(&ui, "a"), (3.0, 2.0));
    assert_eq!(size(&ui, "b"), (3.0, 2.0));
    assert_eq!(size(&ui, "s"), (10.0, 20.0), "chunked body");
    assert_eq!(size(&ui, "m"), (3.0, 2.0), "redirect followed");
    assert_eq!(hits.lock().unwrap()["/img.qoi"], 1, "one request for two nodes");
    let mut names: Vec<String> = ui.take_actions().into_iter().map(|a| format!("{}:{}", a.event, a.name)).collect();
    names.sort();
    assert_eq!(names, ["error:big", "error:loop", "error:nf", "load:a-ok"]);
    assert!(*woken.lock().unwrap() > 0, "arrivals wake the event loop");

    // a request nobody wants any more is dropped at once
    let slow = ui.load_markup(&format!(r#"<image src="{base}/slow.qoi"/>"#)).unwrap();
    ui.append_child(root, slow).unwrap();
    ui.update(300.0, 300.0);
    assert_eq!(ui.assets_pending(), 1);
    ui.destroy(slow).unwrap();
    ui.update(300.0, 300.0);
    assert_eq!(ui.assets_pending(), 0);
}

#[test]
fn http_assets_with_the_built_in_client() {
    run(HttpAssets::new());
}

#[test]
fn http_assets_through_the_system_stack() {
    match rf_http::system_backend() {
        Ok(name) => {
            eprintln!("system stack: {name}");
            run(HttpAssets::new().system_stack());
        }
        Err(e) => eprintln!("skipped: no system HTTP stack ({e})"),
    }
}
