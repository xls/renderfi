//! The remote UI example (examples/remote_ui): an app shows a page that a
//! server sends, in a sandbox. The server here is a small test server on
//! 127.0.0.1 that serves the `site` folder. Shared by
//! `cargo run -p renderfi --example remote_ui`, its test and the guide
//! (docs/guide/assets.md, "Loading remote UI safely").
#![allow(dead_code)]

use renderfi::{Action, DocumentLimits, DocumentPolicy, DocumentSource, HttpAssets, NodeId, OriginPolicy, PayloadKind, Ui};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

/// The folder the test server serves.
pub fn site() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/remote_ui/site")
}

// region: app
/// The app's own UI: trusted markup, loaded the usual way. The box
/// `#remote` is where the server's page goes.
const APP: &str = r##"
<box id="app" style="flex-direction: column; width: 100%; height: 100%; background-color: #15171b; color: #d8dbe0; padding: 12; gap: 8">
  <text id="app-title" style="font-size: 18">My app</text>
  <box id="remote" style="width: 360; height: 200"/>
  <text id="status" style="font-size: 12">Nothing clicked yet.</text>
</box>"##;

pub fn open_app(ui: &mut Ui) -> NodeId {
    let root = ui.load_markup(APP).expect("the app's markup");
    ui.set_root(root).unwrap();
    // URLs load through the built-in HTTP client (HTTPS: the system's stack)
    ui.set_url_source(HttpAssets::new());
    ui.find("remote").expect("the container")
}
// endregion

// region: policy
/// What the server's page may do. Start from the strict policy and allow
/// what this page needs, nothing else.
pub fn policy(local_test_server: bool) -> DocumentPolicy {
    // Files come from the page's own origin, over https, and never from
    // this computer or the local network.
    let mut origins = OriginPolicy::same_origin();
    if local_test_server {
        // only for the example's server on 127.0.0.1: a real app keeps
        // https and leaves private hosts off
        origins = origins.allow_scheme("http").allow_private_hosts();
    }
    DocumentPolicy::untrusted()
        .origins(origins)
        // the one action the app is ready to get from this page
        .allow_action("news.open", PayloadKind::None)
        // a frame and a label over the page: the user sees what is remote
        .badge("Remote content")
        .limits(DocumentLimits { nodes: 2000, includes: 8, image_pixels: 4 << 20, ..DocumentLimits::default() })
}
// endregion

// region: load
/// Show the page at `url` in the container. The call returns at once: the
/// page appears when it arrives (`ui.assets_pending()` counts what loads).
pub fn show_page(ui: &mut Ui, container: NodeId, url: &str, policy: &DocumentPolicy) -> Result<(), String> {
    ui.load_document(container, DocumentSource::File(url), policy)
}

/// Actions of the page come with the app's own, from `ui.input` and
/// `ui.take_actions`. Only the listed ones arrive; the others are in
/// `ui.take_blocked_actions()` and in the warnings.
pub fn on_action(ui: &mut Ui, action: &Action) -> Option<String> {
    match (&*action.name, action.event) {
        ("news.open", "click") => {
            let status = ui.find("status")?;
            ui.set(status, "text", "The page asked to open the story.").ok()?;
            Some("open the story".into())
        }
        _ => None,
    }
}

/// What the page tried and was not allowed to do, for a log.
pub fn report(ui: &mut Ui) -> Vec<String> {
    let mut lines: Vec<String> = ui.take_blocked_actions().into_iter().map(|b| format!("dropped action '{}' ({})", b.name, b.reason)).collect();
    lines.extend(ui.take_warnings());
    lines
}
// endregion

/// Update until the page and its files are there (at most 10 seconds).
pub fn settle(ui: &mut Ui, size: (f32, f32)) {
    let started = renderfi::time::Instant::now();
    loop {
        ui.update(size.0, size.1);
        if ui.assets_pending() == 0 || started.elapsed().as_secs() >= 10 {
            ui.update(size.0, size.1);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
}

/// A tiny HTTP server for the `site` folder, on 127.0.0.1 and a free
/// port. Returns its base URL. It lives as long as the process.
pub fn serve_site() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || answer(stream));
        }
    });
    base
}

fn answer(mut s: TcpStream) {
    let mut request = Vec::new();
    let mut buf = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&buf[..n]),
        }
    }
    let line = String::from_utf8_lossy(&request).lines().next().unwrap_or_default().to_string();
    let path = line.split(' ').nth(1).unwrap_or("/").split('?').next().unwrap_or("/").trim_start_matches('/').to_string();
    // only plain file names below the folder
    let safe = !path.is_empty() && path.split('/').all(|p| !p.is_empty() && p != ".." && p != "." && !p.contains('\\'));
    match safe.then(|| std::fs::read(site().join(&path)).ok()).flatten() {
        Some(body) => {
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(&body);
        }
        None => {
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    }
}
