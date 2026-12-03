//! Asset files: bundles, folders, the network (docs/guide/assets.md).
//!
//!   cargo run --release -p renderfi --example guide_assets   # -> out/guide/*.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, AssetSink, AssetSource, BundleAssets, HttpAssets, Ui};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use rf_util::time::Instant;

pub fn main() {
    from_bundle();
    from_the_network();
}

// region: markup-files
/// ui/main.rfml: paths are from the root of the asset folder.
const MAIN: &str = r##"
<box class="app" style="flex-direction: column; gap: 10">
  <link rel="stylesheet" href="app.css"/>
  <include src="panels/header.rfml"/>
  <box style="gap: 10; align-items: center">
    <svg class="logo" src="icons/logo.svg"/>
    <image src="images/photo.qoi" style="width: 96; height: 64"/>
  </box>
</box>"##;

/// ui/app.css: its imports come first, so its own rules win over them.
const APP_CSS: &str = r#"@import "theme.css";
.logo { width: 32; height: 32; color: var(--rf-accent) }"#;
// endregion

const THEME_CSS: &str = ":root { --rf-accent: #e5a50a }";
const HEADER: &str = r#"<text class="title">Files from a bundle</text>"#;
const LOGO: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><circle cx="8" cy="8" r="7" fill="currentColor"/></svg>"#;

/// A 2x2 QOI picture (a format with no signature tricks, small to write here).
fn photo() -> Vec<u8> {
    let mut f = b"qoif\0\0\0\x02\0\0\0\x02\x04\0".to_vec();
    f.extend_from_slice(&[0xFE, 0x3a, 0x7b, 0xd5, 0xC2, 0, 0, 0, 0, 0, 0, 0, 1]);
    f
}

// region: sources
/// Where the files come from: the bundle in the binary for users, or the
/// folder named by RF_ASSETS_DIR during development (with hot reload).
pub fn use_files(ui: &mut Ui, bundle: BundleAssets) -> Result<(), String> {
    ui.set_assets_or_env(bundle);
    let root = ui.load_markup_file("main.rfml").map_err(|e| format!("{e:?}"))?;
    ui.set_root(root).map_err(|e| e.to_string())
}
// endregion

fn from_bundle() {
    // what `rf_bundle::embed` puts in a binary, made in memory here
    let files: Vec<(String, Vec<u8>)> = [("main.rfml", MAIN.as_bytes()), ("app.css", APP_CSS.as_bytes()), ("theme.css", THEME_CSS.as_bytes()), ("panels/header.rfml", HEADER.as_bytes()), ("icons/logo.svg", LOGO.as_bytes())]
        .into_iter()
        .map(|(p, b)| (p.to_string(), b.to_vec()))
        .chain(std::iter::once(("images/photo.qoi".to_string(), photo())))
        .collect();
    let bundle = BundleAssets::from_rfb(rf_bundle::write_rfb(&files, true)).unwrap();
    let mut ui = base_ui();
    use_files(&mut ui, bundle).unwrap();
    let mut h = Harness { widgets: rf_widgets::Widgets::new(&mut ui).unwrap(), ui, size: (360.0, 120.0) };
    // the image decodes on a worker thread: it shows at a later update
    wait_for_assets(&mut h, |_| {});
    h.png("assets-bundle");
    h.no_problems("assets-bundle");
}

// region: app-fetcher
/// An app's own fetcher (its own HTTP and TLS stack, a database, a zip
/// file): any `AssetSource` that says `is_async`. The Ui calls `request`
/// and keeps going; `sink.finish` may come later, from any thread.
pub struct MyFetcher {
    pub files: HashMap<String, Vec<u8>>,
}

impl AssetSource for MyFetcher {
    fn read(&self, _path: &str) -> Option<Cow<'_, [u8]>> {
        None // nothing at once
    }
    fn is_async(&self) -> bool {
        true
    }
    fn request(&self, url: &str, sink: AssetSink) {
        let file = self.files.get(url).cloned();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(5)); // the network
            if !sink.is_cancelled() {
                sink.finish(file.ok_or_else(|| "404 not found".to_string()));
            }
        });
    }
}
// endregion

// region: network
/// Images from URLs. While they load the frames go on: `image:loading`
/// shows a frame of the right size, then the picture swaps in.
const GALLERY: &str = r##"
<box class="app" style="gap: 10">
  <style>
    image { width: 96; height: 64; border-radius: 4 }
    image:loading { background-color: #3a3f4b }
  </style>
  <image src="https://example.com/a.qoi" on-load="photo.ready" on-error="photo.failed"/>
  <image src="https://example.com/missing.qoi" on-error="photo.failed"/>
</box>"##;

/// `own`: an app fetcher, else the built-in HTTP client (HTTPS through the
/// system: libcurl on Linux, NSURLSession on Apple, WinHTTP on Windows,
/// Java's HttpURLConnection on Android).
pub fn url_source(ui: &mut Ui, own: Option<impl AssetSource>) {
    match own {
        Some(fetcher) => ui.set_url_source(fetcher),
        None => ui.set_url_source(HttpAssets::new().timeout(Duration::from_secs(20))),
    }
}

/// Loads end at an `update`, and send actions like input does.
pub fn on_load(action: &Action) -> Option<String> {
    match (&*action.name, action.event) {
        ("photo.ready", "load") => Some(format!("shown: {}", action.payload.as_str()?)),
        ("photo.failed", "error") => Some(format!("failed: {}", action.payload.as_str()?)),
        _ => None,
    }
}
// endregion

/// Frames until every load ended (or a generous deadline: a busy machine
/// is slow, and the asserts after this say what is missing).
fn wait_for_assets(h: &mut Harness, mut each: impl FnMut(&mut Harness)) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        h.frame();
        each(h);
        if h.ui.assets_pending() == 0 || Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    h.frame();
}

/// Holds a fetcher's requests until [`Gate::open`], so the "loading"
/// picture is sure to show the loading state. (The fetcher's 5 ms sleep is
/// no promise: on a busy machine the first frames can take longer, and
/// then the 404 came before the picture.)
struct Gate<S> {
    inner: Arc<S>,
    held: Arc<Mutex<Held>>,
}

/// Requests not passed on yet; None once open.
type Held = Option<Vec<(String, AssetSink)>>;

impl<S: AssetSource> Gate<S> {
    fn new(inner: S) -> Gate<S> {
        Gate { inner: Arc::new(inner), held: Arc::new(Mutex::new(Some(Vec::new()))) }
    }

    fn handle(&self) -> Gate<S> {
        Gate { inner: self.inner.clone(), held: self.held.clone() }
    }

    /// Pass the held requests on, and every later one at once.
    fn open(&self) {
        let held = self.held.lock().unwrap().take().unwrap_or_default();
        for (url, sink) in held {
            self.inner.request(&url, sink);
        }
    }
}

impl<S: AssetSource> AssetSource for Gate<S> {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        self.inner.read(path)
    }
    fn is_async(&self) -> bool {
        self.inner.is_async()
    }
    fn request(&self, url: &str, sink: AssetSink) {
        match &mut *self.held.lock().unwrap() {
            Some(held) => held.push((url.to_string(), sink)),
            None => self.inner.request(url, sink),
        }
    }
}

fn from_the_network() {
    let mut ui = base_ui();
    let gate = Gate::new(MyFetcher { files: HashMap::from([("https://example.com/a.qoi".to_string(), photo())]) });
    url_source(&mut ui, Some(gate.handle()));
    let mut h = Harness::new(ui, GALLERY, (360.0, 90.0));
    h.png("assets-loading");
    gate.open();
    let mut said = Vec::new();
    wait_for_assets(&mut h, |h| said.extend(h.ui.take_actions().iter().filter_map(on_load)));
    said.sort();
    assert_eq!(said, ["failed: https://example.com/missing.qoi: 404 not found", "shown: https://example.com/a.qoi"]);
    let w = h.ui.take_warnings();
    assert!(w.len() == 1 && w[0].contains("missing.qoi"), "{w:?}");
    h.png("assets-loaded");
}
