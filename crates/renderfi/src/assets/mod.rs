//! Asset files: markup, CSS, language tables, SVGs, images and fonts read
//! through an [`AssetSource`] (a folder, a bundle in the binary, the network).
//!
//! - Paths are from the asset root with `/` separators (`icons/save.svg`); a
//!   leading `/` is allowed, `..` may not leave the root. URLs
//!   (`https://host/x.png`) go to the URL source (`Ui::set_url_source`).
//! - Inside a file loaded from a URL, relative paths are resolved against
//!   that URL (web rules) and may only point to the same origin: a remote
//!   file can never reach local files. Redirects of such loads must stay
//!   on that origin too.
//! - A document loaded with a `DocumentPolicy` (sandbox.rs) has its own,
//!   stricter rules for every file it loads.
//! - Local sources are read when asked (fast: a bundle or a disk). Network
//!   sources never block: the Ui requests the file, keeps building, and
//!   applies the file when it arrives (at an `update`).
//! - Problems never fail a load: they become warnings (`take_warnings`) with
//!   the path and line, asset events (`asset_events`), and `on-error`
//!   actions on the node that wanted the file.
//!
//! The parts: this file (sources, requests, images), `refs.rs` (`<include>`,
//! `<link>`, `@import`), `watch.rs` (hot reload), `http.rs` (`HttpAssets`).

mod http;
mod refs;
mod watch;

pub use http::HttpAssets;
pub use rf_bundle::Bundle as BundleAssets;

use crate::{Action, NodeId, Ui, Value, atoms};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use rf_util::time::Instant;
use std::time::SystemTime;

pub(crate) use refs::SheetSource;
pub(crate) use watch::Use;

type Notify = Arc<dyn Fn() + Send + Sync>;
/// The wake-up callback, shared with worker and watcher threads (it can be
/// set after they start).
pub(crate) type SharedNotify = Arc<Mutex<Option<Notify>>>;

fn wake(notify: &SharedNotify) {
    if let Some(f) = notify.lock().ok().and_then(|n| n.clone()) {
        f();
    }
}

/// One step of a network load that a [`FetchCheck`] may refuse: a URL
/// (the first one, then every redirect) or an address to connect to.
pub use rf_http::Hop as FetchStep;

/// The rule a load for content that is not trusted carries to the source:
/// `Err(why)` for a URL or an address that must not be reached.
pub type FetchCheck = Arc<dyn Fn(FetchStep) -> Result<(), String> + Send + Sync>;

/// Where asset files come from. `read` is for sources that answer at once
/// (a folder, a bundle); a source that has to wait (the network, an app's
/// own fetcher) says so with `is_async` and answers `request` later, from
/// any thread.
pub trait AssetSource: Send + Sync + 'static {
    /// The file at `path` (normalized, from the root), or None when there is
    /// none. Async sources return None.
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>>;

    /// Is there a file at `path`? (Cheaper than `read` for some sources.)
    fn exists(&self, path: &str) -> bool {
        self.read(path).is_some()
    }

    /// When the file last changed, for hot reload. None: it never changes.
    fn modified(&self, _path: &str) -> Option<SystemTime> {
        None
    }

    /// The files under folder `dir` (`""` for all), recursively, sorted.
    fn list(&self, _dir: &str) -> Vec<String> {
        Vec::new()
    }

    /// True when files come through `request` only (the network).
    fn is_async(&self) -> bool {
        false
    }

    /// Start loading `path` and call `sink.finish` when done (now, or later
    /// on any thread). The default answers at once with `read`.
    fn request(&self, path: &str, sink: AssetSink) {
        let r = self.read(path).map(Cow::into_owned).ok_or_else(|| "not found".to_string());
        sink.finish(r);
    }

    /// Like `request`, for a file that content which is not trusted asked
    /// for (a remote file, a sandboxed document). The source must ask
    /// `check` about every URL it requests on the way (redirects too) and,
    /// when it can tell, about every address it connects to, and fail the
    /// load when the check says no. [`HttpAssets`] does. The default asks
    /// about `path` only: a source of your own that follows redirects
    /// should do better.
    fn request_checked(&self, path: &str, check: FetchCheck, sink: AssetSink) {
        match check(FetchStep::Url(path)) {
            Ok(()) => self.request(path, sink),
            Err(e) => sink.finish(Err(format!("blocked: {e}"))),
        }
    }

    /// The folder on disk to watch for changes (hot reload), if any.
    fn watch_dir(&self) -> Option<PathBuf> {
        None
    }

    /// The file on disk behind `path`, for sources that read from a folder
    /// (also when the file is not there yet). Tools that write changes
    /// back (the layout editor) save there. `None`: a bundle, the network.
    fn file_path(&self, _path: &str) -> Option<PathBuf> {
        None
    }
}

/// Where an async source delivers a file. Dropping it without `finish`
/// counts as a failure.
pub struct AssetSink {
    ticket: u64,
    inbox: Arc<Inbox>,
    cancel: Arc<AtomicBool>,
    done: bool,
}

impl AssetSink {
    /// Nobody wants the file any more (its node went away): stop early.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// The flag behind `is_cancelled`, for code that polls it while it works.
    pub fn cancel_flag(&self) -> &AtomicBool {
        &self.cancel
    }

    /// Deliver the file, or why it could not be loaded.
    pub fn finish(mut self, result: Result<Vec<u8>, String>) {
        self.done = true;
        self.inbox.push(self.ticket, result);
    }
}

impl Drop for AssetSink {
    fn drop(&mut self) {
        if !self.done {
            self.inbox.push(self.ticket, Err("the source dropped the request".into()));
        }
    }
}

/// A finished request: (ticket, the file or why it failed).
type Arrived = (u64, Result<Vec<u8>, String>);

/// Finished requests, filled by any thread, emptied by `update`.
#[derive(Default)]
struct Inbox {
    done: Mutex<Vec<Arrived>>,
    notify: SharedNotify,
}

impl Inbox {
    fn push(&self, ticket: u64, r: Result<Vec<u8>, String>) {
        if let Ok(mut d) = self.done.lock() {
            d.push((ticket, r));
        }
        wake(&self.notify);
    }
}

// ---- sources -------------------------------------------------------------------

/// Files in a folder on disk. Supports hot reload (modification times).
pub struct DirAssets {
    root: PathBuf,
}

impl DirAssets {
    pub fn new(root: impl Into<PathBuf>) -> DirAssets {
        let root = root.into();
        DirAssets { root: std::fs::canonicalize(&root).unwrap_or(root) }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn file(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }
}

impl AssetSource for DirAssets {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        std::fs::read(self.file(path)).ok().map(Cow::Owned)
    }

    fn exists(&self, path: &str) -> bool {
        self.file(path).is_file()
    }

    fn modified(&self, path: &str) -> Option<SystemTime> {
        std::fs::metadata(self.file(path)).and_then(|m| m.modified()).ok()
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let mut out = Vec::new();
        list_dir(&self.root, &self.file(dir), &mut out);
        rf_util::sort::sort(&mut out);
        out
    }

    fn watch_dir(&self) -> Option<PathBuf> {
        Some(self.root.clone())
    }

    fn file_path(&self, path: &str) -> Option<PathBuf> {
        Some(self.file(path))
    }
}

fn list_dir(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        let hidden = e.file_name().to_string_lossy().starts_with('.');
        match e.file_type() {
            Ok(t) if t.is_dir() && !hidden => list_dir(root, &p, out),
            Ok(t) if t.is_file() && !hidden => {
                if let Ok(rel) = p.strip_prefix(root) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
            _ => {}
        }
    }
}

impl AssetSource for BundleAssets {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        self.get(path)
    }

    fn exists(&self, path: &str) -> bool {
        self.contains(path)
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let prefix = if dir.is_empty() || dir.ends_with('/') { dir.to_string() } else { format!("{dir}/") };
        self.paths().filter(|p| p.starts_with(&prefix)).map(str::to_string).collect()
    }
}

/// Several sources tried in order: the first that has a file wins. A
/// bundle then a folder ships the bundle and lets a folder add files; a
/// folder then the bundle is for development (edit files on disk, the
/// rest comes from the bundle).
pub struct ChainAssets {
    sources: Vec<Box<dyn AssetSource>>,
}

impl ChainAssets {
    pub fn new() -> ChainAssets {
        ChainAssets { sources: Vec::new() }
    }

    /// Add a source after the ones already there.
    pub fn then(mut self, source: impl AssetSource) -> ChainAssets {
        self.sources.push(Box::new(source));
        self
    }

    fn owner(&self, path: &str) -> Option<&dyn AssetSource> {
        self.sources.iter().map(|s| &**s).find(|s| s.exists(path))
    }
}

impl Default for ChainAssets {
    fn default() -> Self {
        Self::new()
    }
}

impl AssetSource for ChainAssets {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        self.sources.iter().find_map(|s| s.read(path))
    }

    fn exists(&self, path: &str) -> bool {
        self.owner(path).is_some()
    }

    fn modified(&self, path: &str) -> Option<SystemTime> {
        self.owner(path)?.modified(path)
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let mut all: Vec<String> = self.sources.iter().flat_map(|s| s.list(dir)).collect();
        rf_util::sort::sort(&mut all);
        all.dedup();
        all
    }

    fn watch_dir(&self) -> Option<PathBuf> {
        self.sources.iter().find_map(|s| s.watch_dir())
    }

    fn file_path(&self, path: &str) -> Option<PathBuf> {
        self.owner(path)?.file_path(path)
    }
}

/// `RF_ASSETS_DIR`: when set to a folder, files come from it first (with
/// hot reload), then from `shipped`. So one binary runs from its bundle
/// and, during development, from the files being edited.
pub fn assets_from_env(shipped: impl AssetSource) -> Box<dyn AssetSource> {
    match rf_util::env::text("RF_ASSETS_DIR").map(PathBuf::from).filter(|d| d.is_dir()) {
        Some(dir) => Box::new(ChainAssets::new().then(DirAssets::new(dir)).then(shipped)),
        None => Box::new(shipped),
    }
}

impl AssetSource for Box<dyn AssetSource> {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        (**self).read(path)
    }
    fn exists(&self, path: &str) -> bool {
        (**self).exists(path)
    }
    fn modified(&self, path: &str) -> Option<SystemTime> {
        (**self).modified(path)
    }
    fn list(&self, dir: &str) -> Vec<String> {
        (**self).list(dir)
    }
    fn is_async(&self) -> bool {
        (**self).is_async()
    }
    fn request(&self, path: &str, sink: AssetSink) {
        (**self).request(path, sink)
    }
    fn request_checked(&self, path: &str, check: FetchCheck, sink: AssetSink) {
        (**self).request_checked(path, check, sink)
    }
    fn watch_dir(&self) -> Option<PathBuf> {
        (**self).watch_dir()
    }
    fn file_path(&self, path: &str) -> Option<PathBuf> {
        (**self).file_path(path)
    }
}

// ---- paths -----------------------------------------------------------------------

/// A path from the asset root: `/` separators, no `.` or empty parts, no
/// leading `/`. None when `..` would leave the root, or for parts a file
/// name cannot have (`\`, `:`, NUL).
pub fn normalize_path(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p if p.contains(['\\', ':', '\0']) => return None,
            p => parts.push(p),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// `scheme://...` (http, https, or an app's own scheme), or a `blob:` URL
/// of the web (`blob:https://host/id`, `blob:null/id` in a page without
/// an origin: a file the user picked or dropped on the page).
pub fn is_url(path: &str) -> bool {
    if let Some(rest) = path.strip_prefix("blob:") {
        return !rest.is_empty();
    }
    match path.find("://") {
        Some(i) if i > 0 => {
            let scheme = &path[..i];
            scheme.starts_with(|c: char| c.is_ascii_alphabetic()) && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        }
        _ => false,
    }
}

/// The path a reference means. `referrer` is the file it is written in
/// (None: code or local markup). Local referrers use paths from the root;
/// a URL referrer resolves relative paths against itself and allows only
/// its own origin.
pub(crate) fn resolve(referrer: Option<&str>, href: &str) -> Result<String, String> {
    let href = href.trim();
    match referrer.filter(|r| is_url(r)) {
        Some(base) => {
            let url = rf_http::join(base, href).map_err(|e| format!("'{href}': {e}"))?;
            // (an origin that cannot be read is no origin: `file:///x`
            // from an `app://` file is not "the same")
            let origin = crate::sandbox::origin_of(base);
            if origin.is_none() || crate::sandbox::origin_of(&url) != origin {
                return Err(format!("'{href}': a file from {} may only load files from the same origin", origin.unwrap_or_default()));
            }
            Ok(url)
        }
        None if is_url(href) => Ok(href.to_string()),
        None => normalize_path(href).ok_or_else(|| format!("'{href}' is not a path inside the assets")),
    }
}

/// "file:line:col: message" (or "line:col: message" without a file).
pub(crate) fn at(file: Option<&str>, pos: rf_markup::Pos, msg: impl std::fmt::Display) -> String {
    match file {
        Some(f) => format!("{f}:{pos}: {msg}"),
        None => format!("{pos}: {msg}"),
    }
}

/// True for a `data:` URL: the file is in the URL itself.
pub(crate) fn is_data_url(src: &str) -> bool {
    src.trim_start().get(..5).is_some_and(|s| s.eq_ignore_ascii_case("data:"))
}

/// True when `src` names an SVG file: by its extension, or a `data:` URL of
/// type `image/svg+xml`. (A file of another name is known by its content
/// when it arrives, see [`looks_like_svg`].)
pub(crate) fn is_svg_src(src: &str) -> bool {
    let s = src.trim();
    if is_data_url(s) {
        return s[5..].trim_start().get(..13).is_some_and(|t| t.eq_ignore_ascii_case("image/svg+xml"));
    }
    let path = s.split(['?', '#']).next().unwrap_or(s);
    path.len() > 4 && path[path.len() - 4..].eq_ignore_ascii_case(".svg")
}

/// True when the bytes of a file are SVG text: `<svg` or `<?xml` at the
/// start (after a byte order mark and white space).
pub(crate) fn looks_like_svg(bytes: &[u8]) -> bool {
    let b = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let start = b.iter().position(|c| !c.is_ascii_whitespace()).unwrap_or(b.len());
    let b = &b[start..];
    b.starts_with(b"<svg") || b.starts_with(b"<?xml") || b.starts_with(b"<!DOCTYPE svg")
}

/// True when the name of a file ends with the extension of a picture
/// format that is not SVG (its content is then not looked at for SVG).
fn has_raster_extension(path: &str) -> bool {
    const EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "qoi", "ico", "tga", "tif", "tiff", "avif", "hdr", "exr", "pnm", "ppm", "pgm", "dds", "ktx2", "jxl", "heic"];
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(_, e)| EXT.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// The media type and the bytes of a `data:` URL: base64 (`;base64,`) or
/// percent-encoded text.
pub(crate) fn decode_data_url(src: &str) -> Result<(String, Vec<u8>), String> {
    let body = src.trim()[5..].trim_start();
    let comma = body.find(',').ok_or("a data: URL needs a comma before its data")?;
    let (head, data) = (&body[..comma], &body[comma + 1..]);
    let mut parts = head.split(';').map(str::trim);
    let media = parts.next().unwrap_or("").to_ascii_lowercase();
    let base64 = parts.any(|p| p.eq_ignore_ascii_case("base64"));
    let bytes = if base64 { decode_base64(&percent_decode(data))? } else { percent_decode(data) };
    Ok((if media.is_empty() { "text/plain".into() } else { media }, bytes))
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

fn decode_base64(s: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0);
    for &c in s {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            c if c.is_ascii_whitespace() => continue,
            _ => return Err(format!("a data: URL has '{}' in its base64", c as char)),
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

// ---- events ----------------------------------------------------------------------

/// What happened to an asset file (see `Ui::asset_events`).
#[derive(Clone, Debug, PartialEq)]
pub enum AssetEvent {
    /// A file that had to be waited for (or decoded) is in use.
    Loaded { path: String },
    /// It could not be loaded; the thing that wanted it stays without it.
    Failed { path: String, error: String },
    /// A watched file changed on disk and was applied again.
    Changed { path: String },
    /// Markup loaded with `load_markup_file` (or a file it includes)
    /// changed and was built again: `old` is destroyed, `new` is in its
    /// place. Node ids the app keeps from the old tree are stale; find them
    /// again by id. State kept in nodes (scroll, text being typed) is lost.
    MarkupReplaced { path: String, old: NodeId, new: NodeId },
    /// A file the app asked for with `Ui::load_file` arrived, or why not.
    File { path: String, data: Result<Arc<[u8]>, String> },
}

// ---- the Ui's asset state ----------------------------------------------------------

/// Who waits for a requested file.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Waiter {
    Image(String),
    Svg(String),
    /// An `<include>` node; `chain` is the files that include it (cycles).
    Include { node: NodeId, chain: Vec<String> },
    Sheet(String),
    Language(String),
    /// The file of an `@font-face` rule (its number in fontface.rs).
    Font(usize),
    /// A file of markup components (component.rs).
    Components,
    /// The app (`Ui::load_file`).
    App,
    /// The picture of a CSS `url()` (a background, a mask, a border image).
    Css(String),
}

struct Pending {
    ticket: u64,
    cancel: Arc<AtomicBool>,
    waiters: Vec<Waiter>,
}

/// An `svg` or `image` src being loaded from the assets.
struct ImageLoad {
    nodes: Vec<NodeId>,
    svg: bool,
    /// The resolved path.
    path: String,
    /// The pixel limit of a sandboxed document's image.
    max_pixels: Option<u64>,
    /// Who started the load, and so whose rules it follows: the app
    /// (None) or a sandboxed document (its container).
    doc: Option<NodeId>,
}

/// Files from async sources, kept for reuse (several nodes, reloads).
/// Oldest first out when over the limit.
struct Cache {
    files: HashMap<String, (Arc<[u8]>, u64)>,
    bytes: usize,
    limit: usize,
    clock: u64,
}

impl Default for Cache {
    fn default() -> Self {
        Cache { files: HashMap::new(), bytes: 0, limit: 32 << 20, clock: 0 }
    }
}

impl Cache {
    fn get(&mut self, path: &str) -> Option<Arc<[u8]>> {
        self.clock += 1;
        let (data, used) = self.files.get_mut(path)?;
        *used = self.clock;
        Some(data.clone())
    }

    fn put(&mut self, path: &str, data: Arc<[u8]>) {
        if data.len() > self.limit {
            return;
        }
        self.clock += 1;
        self.bytes += data.len();
        if let Some((old, _)) = self.files.insert(path.to_string(), (data, self.clock)) {
            self.bytes -= old.len();
        }
        self.trim();
    }

    fn trim(&mut self) {
        while self.bytes > self.limit {
            let Some(oldest) = self.files.iter().min_by_key(|(_, (_, used))| *used).map(|(k, _)| k.clone()) else { break };
            if let Some((d, _)) = self.files.remove(&oldest) {
                self.bytes -= d.len();
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Assets {
    local: Option<Arc<dyn AssetSource>>,
    urls: Option<Arc<dyn AssetSource>>,
    inbox: Arc<Inbox>,
    pending: HashMap<String, Pending>,
    tickets: HashMap<u64, String>,
    next_ticket: u64,
    cache: Cache,
    images: HashMap<String, ImageLoad>,
    /// The load each node waits for (its src then), to find the nodes
    /// that left a load (`prune_image_loads`).
    load_of: HashMap<NodeId, String>,
    /// Pictures of CSS `url()`s being read or decoded, by name.
    css: HashSet<String>,
    /// Grows when an image or an svg gets a new name (it may be one that
    /// a load waits for).
    pub(crate) registered: u64,
    /// The tree's structure version and `registered` when the loads were
    /// last looked at in full.
    pruned: Option<(u64, u64)>,
    /// srcs that failed: not tried again (until `set_assets`). Each with
    /// who asked: the app (None) or a sandboxed document (its container).
    /// What a document's policy or limits refuse is refused for that
    /// document only, so a document cannot take an image away from the app.
    failed: HashSet<(Option<NodeId>, String)>,
    /// Image nodes that show `:broken`.
    broken: HashSet<NodeId>,
    /// Stylesheet slots put together from files (refs.rs).
    pub(crate) sheets: HashMap<String, SheetSource>,
    /// Markup roots loaded from files, for hot reload: root -> path.
    pub(crate) markup: HashMap<NodeId, String>,
    /// `<include>` nodes made while building, waiting for their file.
    pub(crate) new_includes: Vec<NodeId>,
    /// The files that include the markup being built (cycle check).
    pub(crate) chain: Vec<String>,
    /// Bundles of sandboxed documents by URL scheme (`rfdoc1`, ...).
    pub(crate) doc_bundles: HashMap<String, Arc<dyn AssetSource>>,
    /// `set_max_image_pixels`: the pixel limit of image files from the assets.
    max_image_pixels: Option<u64>,
    events: Vec<AssetEvent>,
    /// `hold_render_for_styles`: no frame before this while sheets wait.
    hold_until: Option<Instant>,
    pub(crate) watch: watch::Watch,
}

/// The most failed srcs that are remembered.
const MAX_FAILED: usize = 4096;

/// A document bundle seen through its URLs: `rfdoc1://b/x.png` is `x.png`.
struct Rooted {
    source: Arc<dyn AssetSource>,
    prefix: String,
}

impl AssetSource for Rooted {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        // (query and fragment are not part of a file name)
        let inner = path.strip_prefix(self.prefix.as_str())?.split(['?', '#']).next()?;
        self.source.read(&normalize_path(inner)?)
    }
}

/// What `fetch` found.
pub(crate) enum Got {
    Now(Vec<u8>),
    Later,
    Err(String),
}

impl Assets {
    /// The source for `path`: (source, true when it answers later).
    fn route(&self, path: &str) -> Result<(Arc<dyn AssetSource>, bool), String> {
        if !self.doc_bundles.is_empty()
            && let Some((scheme, rest)) = path.split_once("://")
            && let Some(src) = self.doc_bundles.get(scheme)
        {
            // `rfdoc1://b/dir/file`: a file of a document's own bundle
            let inner = rest.split_once('/').map_or("", |(_, p)| p);
            return Ok((Arc::new(Rooted { source: src.clone(), prefix: path[..path.len() - inner.len()].to_string() }), false));
        }
        if is_url(path) {
            let src = self.urls.clone().ok_or_else(|| format!("{path}: no source for URLs; call Ui::set_url_source(HttpAssets::new())"))?;
            return Ok((src, true));
        }
        let src = self.local.clone().ok_or_else(|| format!("{path}: no asset source; call Ui::set_assets"))?;
        let remote = src.is_async();
        Ok((src, remote))
    }

    /// Did the load of `src` fail for `doc` (None: the app)?
    fn has_failed(&self, doc: Option<NodeId>, src: &str) -> bool {
        !self.failed.is_empty() && self.failed.contains(&(doc, src.to_string()))
    }

    /// Remember that `src` failed for `doc` (None: the app). The list has
    /// a limit: when it is full it starts again, and the srcs are tried
    /// once more.
    fn note_failed(&mut self, doc: Option<NodeId>, src: &str) {
        if self.failed.len() >= MAX_FAILED {
            self.failed.clear();
        }
        self.failed.insert((doc, src.to_string()));
    }

    /// Forget the failed loads of a document that is gone.
    pub(crate) fn forget_failed_of(&mut self, doc: NodeId) {
        if !self.failed.is_empty() {
            self.failed.retain(|(d, _)| *d != Some(doc));
        }
    }

    /// True when `path` is read at once (a local, non-async source).
    pub(crate) fn is_sync(&self, path: &str) -> bool {
        matches!(self.route(path), Ok((_, false)))
    }

    /// Read `path` now, or request it for `waiter` (one request per path).
    pub(crate) fn fetch(&mut self, path: &str, waiter: Waiter) -> Got {
        self.fetch_with(path, waiter, None)
    }

    /// `fetch` with the check a load for content that is not trusted
    /// carries to the source (redirects, addresses).
    pub(crate) fn fetch_with(&mut self, path: &str, waiter: Waiter, check: Option<FetchCheck>) -> Got {
        let (src, remote) = match self.route(path) {
            Ok(r) => r,
            Err(e) => return Got::Err(e),
        };
        if !remote {
            return match src.read(path) {
                Some(b) => Got::Now(b.into_owned()),
                None => Got::Err(format!("{path}: not found in the assets")),
            };
        }
        if let Some(b) = self.cache.get(path) {
            return Got::Now(b.to_vec());
        }
        if let Some(p) = self.pending.get_mut(path) {
            if !p.waiters.contains(&waiter) {
                p.waiters.push(waiter);
            }
            return Got::Later;
        }
        self.next_ticket += 1;
        let ticket = self.next_ticket;
        let cancel = Arc::new(AtomicBool::new(false));
        self.pending.insert(path.to_string(), Pending { ticket, cancel: cancel.clone(), waiters: vec![waiter] });
        self.tickets.insert(ticket, path.to_string());
        let sink = AssetSink { ticket, inbox: self.inbox.clone(), cancel, done: false };
        match check {
            Some(check) => src.request_checked(path, check, sink),
            None => src.request(path, sink),
        }
        Got::Later
    }

    /// Like `fetch`, but a local file is read on a thread too, so nothing
    /// blocks: the file always arrives at a later update.
    pub(crate) fn fetch_in_background(&mut self, path: &str, waiter: Waiter) -> Result<(), String> {
        let (src, remote) = self.route(path)?;
        if let Some(p) = self.pending.get_mut(path) {
            if !p.waiters.contains(&waiter) {
                p.waiters.push(waiter);
            }
            return Ok(());
        }
        self.next_ticket += 1;
        let ticket = self.next_ticket;
        let cancel = Arc::new(AtomicBool::new(false));
        self.pending.insert(path.to_string(), Pending { ticket, cancel: cancel.clone(), waiters: vec![waiter] });
        self.tickets.insert(ticket, path.to_string());
        let sink = AssetSink { ticket, inbox: self.inbox.clone(), cancel, done: false };
        match self.cache.get(path) {
            Some(b) => sink.finish(Ok(b.to_vec())),
            None if remote => src.request(path, sink),
            None => {
                let path = path.to_string();
                crate::pool::detached(move || {
                    let r = src.read(&path).map(Cow::into_owned).ok_or_else(|| "not found".to_string());
                    sink.finish(r);
                });
            }
        }
        Ok(())
    }

    /// Stop waiting for `path` on behalf of `waiter`; the request is
    /// cancelled when nobody else waits.
    pub(crate) fn unwait(&mut self, path: &str, waiter: &Waiter) {
        let Some(p) = self.pending.get_mut(path) else { return };
        p.waiters.retain(|w| w != waiter);
        if p.waiters.is_empty() {
            p.cancel.store(true, Ordering::Relaxed);
            self.tickets.remove(&p.ticket);
            self.pending.remove(path);
        }
    }

    pub(crate) fn event(&mut self, e: AssetEvent) {
        // an app that never reads the events keeps only the latest ones
        if self.events.len() >= 4096 {
            self.events.drain(..2048);
        }
        self.events.push(e);
    }

    /// The local source, when it can tell modification times (hot reload).
    pub(crate) fn local(&self) -> Option<&Arc<dyn AssetSource>> {
        self.local.as_ref()
    }
}

impl Ui {
    // ---- sources ---------------------------------------------------------------

    /// Read asset files from `source`: a [`DirAssets`] folder, a
    /// [`BundleAssets`] in the binary, a [`ChainAssets`], or an app's own.
    /// `<link>`, `<include>`, `@import`, image and svg `src` and the
    /// `*_file` functions use it. Files loaded from a folder reload when
    /// they change (see `asset_events`).
    pub fn set_assets(&mut self, source: impl AssetSource) {
        self.assets.local = Some(Arc::new(source));
        self.assets_reset();
    }

    /// Like [`Ui::set_assets`], but the `RF_ASSETS_DIR` folder (when set)
    /// comes first: the same binary runs from its bundle and, during
    /// development, from the files being edited, with hot reload.
    pub fn set_assets_or_env(&mut self, shipped: impl AssetSource) {
        let src = assets_from_env(shipped);
        if let Some(dir) = src.watch_dir() {
            eprintln!("renderfi: assets from {} (RF_ASSETS_DIR), with hot reload", dir.display());
        }
        self.set_assets(src);
    }

    /// The source for URLs (`https://...` in `src`, `<link>`, `<include>`,
    /// `@import`): [`HttpAssets`], or an app's own fetcher (any async
    /// [`AssetSource`]; the full URL is its path). There is none by default.
    pub fn set_url_source(&mut self, source: impl AssetSource) {
        self.assets.urls = Some(Arc::new(source));
        self.assets_reset();
    }

    /// Is a local asset source set?
    pub fn has_assets(&self) -> bool {
        self.assets.local.is_some()
    }

    /// Files under folder `dir` of the local assets (`""` for all), sorted.
    pub fn asset_list(&self, dir: &str) -> Vec<String> {
        let dir = normalize_path(dir).unwrap_or_default();
        self.assets.local.as_ref().map(|s| s.list(&dir)).unwrap_or_default()
    }

    /// Read a local asset file now (None: no such file, or not local).
    pub fn read_asset(&self, path: &str) -> Option<Vec<u8>> {
        let path = normalize_path(path)?;
        match self.assets.route(&path) {
            Ok((src, false)) => src.read(&path).map(Cow::into_owned),
            _ => None,
        }
    }

    /// The file on disk behind a local asset path, when the assets come
    /// from a folder ([`AssetSource::file_path`]). `None` for a file of a
    /// bundle or a URL: it cannot be written.
    pub fn asset_file_path(&self, path: &str) -> Option<PathBuf> {
        let path = normalize_path(path)?;
        match self.assets.route(&path) {
            Ok((src, false)) => src.file_path(&path),
            _ => None,
        }
    }

    /// The most pixels (width times height) an image file from the assets
    /// may have; larger files fail to load before memory is taken for
    /// them. None (the default): the decoders' own limit of 2^30 pixels,
    /// which is 4 GiB of memory. Set it when images come from places the
    /// app does not control (URLs): a file of a few bytes can claim any
    /// size. Sandboxed documents have their own limit
    /// (`DocumentLimits::image_pixels`).
    pub fn set_max_image_pixels(&mut self, pixels: Option<u64>) {
        self.assets.max_image_pixels = pixels;
    }

    /// Most bytes of files from async sources kept in memory (32 MiB by default).
    pub fn set_asset_cache_limit(&mut self, bytes: usize) {
        self.assets.cache.limit = bytes;
        self.assets.cache.trim();
    }

    fn assets_reset(&mut self) {
        // images that failed may be there now
        self.assets.failed.clear();
        self.assets.watch = watch::Watch::default();
        self.frame.invalidate();
    }

    // ---- notification --------------------------------------------------------

    /// Called on another thread when something arrived that the next
    /// `update` shows: an async image decode, a file from the network, a
    /// changed file on disk. An event loop wakes up with it (for example
    /// `rf_platform::Waker::wake`; `rf_app` does this).
    pub fn set_wake_callback(&mut self, f: impl Fn() + Send + Sync + 'static) {
        let f: Notify = Arc::new(f);
        self.loader.notify = Some(f.clone());
        if let Ok(mut n) = self.assets.inbox.notify.lock() {
            *n = Some(f);
        }
    }

    /// The callback of [`Ui::set_wake_callback`], for other code whose
    /// work ends on other threads and is shown at the next update (the
    /// network requests of the C API).
    pub fn wake_callback(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        self.loader.notify.clone()
    }

    /// Load a file from the asset source (a path, or a URL with a URL
    /// source) without blocking: it is read on a thread (or by the async
    /// source) and arrives as `AssetEvent::File` from `asset_events` at a
    /// later update. The wake callback runs when it is there. Err: no
    /// source can have it (the path is bad or there is no source).
    pub fn load_file(&mut self, path: &str) -> Result<(), String> {
        let p = if is_url(path) { path.to_string() } else { normalize_path(path).ok_or_else(|| format!("{path}: not a valid asset path"))? };
        self.assets.fetch_in_background(&p, Waiter::App)
    }

    /// What happened to asset files since the last call: loaded, failed,
    /// changed on disk, markup rebuilt, files for `load_file`.
    pub fn asset_events(&mut self) -> Vec<AssetEvent> {
        std::mem::take(&mut self.assets.events)
    }

    /// How many files are still loading (requests, image decodes, stylesheet parts).
    /// Pictures far from the screen that the image cache holds back do
    /// not count (`Ui::image_stats` has them).
    pub fn assets_pending(&self) -> usize {
        let decoding = self.assets.images.iter().filter(|(src, l)| !l.svg && !self.assets.pending.contains_key(&l.path) && !self.loader.cache.is_deferred(src)).count();
        // (CSS pictures being read or decoded; one being read is in `pending` too)
        let css = self.assets.css.len();
        self.assets.pending.len() + decoding + css
    }

    /// Hold back frames (`needs_render` says false) while stylesheets from
    /// `<link>` or `@import` are still loading, for at most `timeout` from
    /// now. Without it the first frames show the content unstyled and then
    /// change when the styles arrive. Local files never wait.
    pub fn hold_render_for_styles(&mut self, timeout: std::time::Duration) {
        self.assets.hold_until = Some(Instant::now() + timeout);
    }

    /// True while `hold_render_for_styles` holds frames back.
    pub fn is_holding(&self) -> bool {
        self.assets.hold_until.is_some_and(|t| Instant::now() < t) && self.assets.sheets.values().any(|s| !s.waiting.is_empty())
    }

    // ---- loading files ---------------------------------------------------------

    /// Load a language table (`key = value` lines) from an asset file and
    /// make it the active language. A file from the network applies when
    /// it arrives. The language keeps its file: a change of the file on
    /// disk loads it again (hot reload), and tools write their changes of
    /// its texts back to it (rf-editor).
    pub fn load_language_file(&mut self, code: &str, path: &str) -> Result<(), String> {
        self.read_language_file(code, path, true)
    }

    /// Like [`Ui::load_language_file`], but the active language stays: a
    /// language the app can switch to ([`Ui::use_language`]) and tools
    /// can show and edit beside the active one.
    pub fn add_language_file(&mut self, code: &str, path: &str) -> Result<(), String> {
        self.read_language_file(code, path, false)
    }

    fn read_language_file(&mut self, code: &str, path: &str, activate: bool) -> Result<(), String> {
        let path = resolve(None, path)?;
        match self.assets.fetch(&path, Waiter::Language(code.to_string())) {
            Got::Now(b) => {
                self.put_language_file(code, &String::from_utf8_lossy(&b), &path, activate);
                self.watch_file(&path, Use::Language(code.to_string()));
                Ok(())
            }
            Got::Later => {
                // (empty until it arrives)
                self.put_language_file(code, "", &path, activate);
                Ok(())
            }
            Got::Err(e) => Err(e),
        }
    }

    /// Add a font (TTF/OTF) from a local asset file to the font collection.
    pub fn add_font_file(&mut self, path: &str) -> Result<rf_text::FontId, String> {
        let path = resolve(None, path)?;
        if !self.assets.is_sync(&path) {
            return Err(format!("{path}: fonts load from local assets only"));
        }
        let bytes = self.read_asset(&path).ok_or_else(|| format!("{path}: not found in the assets"))?;
        let font = rf_text::Font::from_bytes(bytes).map_err(|e| format!("{path}: {e:?}"))?;
        Ok(self.fonts_mut().add(font))
    }

    // ---- frames ------------------------------------------------------------------

    /// At the start of `update`: apply files that arrived, drop requests
    /// nobody wants, apply changed files. Nothing to do (no cost) when no
    /// assets are in use.
    pub(crate) fn assets_before_update(&mut self) {
        if !self.assets.pending.is_empty() {
            rf_trace::zone!("assets.arrived");
            self.apply_arrived();
        }
        if !self.assets.images.is_empty() {
            rf_trace::zone!("assets.prune");
            self.prune_image_loads();
        }
        if !self.assets.broken.is_empty() {
            rf_trace::zone!("assets.broken");
            self.check_broken();
        }
        if self.assets.watch.is_dirty() {
            rf_trace::zone!("assets.check");
            self.check_assets();
        }
    }

    /// After styling: load the images that nodes asked for and do not have.
    /// Returns true when some arrived at once (update again to show them).
    pub(crate) fn assets_after_update(&mut self) -> bool {
        let missing = std::mem::take(&mut self.frame.missing);
        let mut now = false;
        for (node, src, svg) in missing {
            // `loading="lazy"`: when it comes near the view (observe.rs);
            // a file asked for already is not asked for again
            if !self.assets.load_of.contains_key(&node) && self.lazy_image(node, &src, svg) {
                continue;
            }
            now |= self.load_image_src(node, &src, svg);
        }
        for (node, src) in std::mem::take(&mut self.frame.css_missing) {
            now |= self.load_css_image(node, &src);
            // a picture that does not load (no source, a bad name): its
            // nodes do not keep their old backgrounds for it
            if !self.assets.css.contains(&src) && !self.assets.images.contains_key(&src) && !self.images.contains_key(&src) && !self.vectors.has(&src) {
                self.frame.css_picture_failed(&src);
            }
        }
        now
    }

    fn apply_arrived(&mut self) {
        let done = match self.assets.inbox.done.lock() {
            Ok(mut d) => std::mem::take(&mut *d),
            Err(_) => return,
        };
        for (ticket, result) in done {
            let Some(path) = self.assets.tickets.remove(&ticket) else { continue }; // cancelled
            let Some(p) = self.assets.pending.remove(&path) else { continue };
            // (files only the app asked for are the app's to keep)
            if let Ok(b) = &result
                && p.waiters.iter().any(|w| *w != Waiter::App)
            {
                self.assets.cache.put(&path, Arc::from(b.as_slice()));
            }
            // each waiter reports its own event (an image is loaded once decoded)
            for w in p.waiters {
                self.deliver(&path, w, result.as_ref().map(|b| b.as_slice()).map_err(|e| e.as_str()));
            }
        }
    }

    /// Hand a file that arrived to one that waited for it.
    fn deliver(&mut self, path: &str, waiter: Waiter, result: Result<&[u8], &str>) {
        match waiter {
            Waiter::Image(src) => match result {
                // decode on a worker; `asset_image_done` follows
                Ok(b) => {
                    if !self.image_bytes_arrived(&src, b.to_vec()) {
                        let max_pixels = self.assets.images.get(&src).and_then(|l| l.max_pixels);
                        self.loader.submit(&src, crate::images::Input::Bytes(b.to_vec()), crate::images::Job::app(max_pixels))
                    }
                }
                Err(e) if self.loader.cache.entries.contains_key(&src) => self.image_failed(&src, e.to_string()),
                Err(e) => {
                    self.image_load_done(&src, Err(e.to_string()), true);
                }
            },
            Waiter::Svg(src) => {
                let r = result.map_err(str::to_string).and_then(|b| self.put_svg(&src, b));
                self.image_load_done(&src, r, true);
            }
            Waiter::Include { node, chain } => self.include_arrived(node, path, chain, result),
            Waiter::Css(src) => {
                self.css_image_arrived(&src, path, result);
            }
            Waiter::App => self.assets.event(AssetEvent::File { path: path.to_string(), data: result.map(Arc::from).map_err(str::to_string) }),
            Waiter::Sheet(slot) => self.sheet_part_arrived(&slot, path, result),
            Waiter::Components => self.components_arrived(path, result),
            Waiter::Font(i) => self.font_face_arrived(i, path, result),
            Waiter::Language(code) => {
                if self.language_is_from(&code, path) {
                    match result {
                        Ok(b) => {
                            self.put_language_file(&code, &String::from_utf8_lossy(b), path, false);
                            self.assets.event(AssetEvent::Loaded { path: path.to_string() });
                        }
                        Err(e) => {
                            self.frame.warn(format!("language '{code}': {path}: {e}"));
                            self.assets.event(AssetEvent::Failed { path: path.to_string(), error: e.to_string() });
                        }
                    }
                }
            }
        }
    }

    // ---- images and svgs of asset files --------------------------------------------

    /// An `svg` or `image` node wants `src`, which is not registered.
    /// Returns true when it was loaded at once.
    pub(crate) fn load_image_src(&mut self, node: NodeId, src: &str, svg: bool) -> bool {
        if src.is_empty() {
            return false; // (a reference that was refused)
        }
        if is_data_url(src) {
            return self.load_data_url(node, src, svg);
        }
        // a node of a sandboxed document: its policy decides; a node of a
        // remote file: redirects stay on that file's origin
        let doc = self.document_for(node);
        if self.assets.has_failed(doc, src) {
            self.set_broken(node, true);
            return false;
        }
        if let Some(l) = self.assets.images.get_mut(src) {
            if !l.nodes.contains(&node) {
                l.nodes.push(node);
                self.assets.load_of.insert(node, src.to_string());
                self.set_loading(node, true);
            }
            return false;
        }
        // (a document's own bundle is a source too)
        let no_source = if is_url(src) { self.assets.urls.is_none() && self.assets.route(src).is_err() } else { self.assets.local.is_none() };
        if no_source {
            // no assets: the message from before assets existed
            self.frame.warn(match svg {
                true => format!("svg: no image named '{src}' (register it with Ui::add_svg)"),
                false => format!("image: no image named '{src}' (set it with Ui::set_image)"),
            });
            return false;
        }
        let resolved = match doc {
            Some(d) => self.document_resolve(d, None, src, crate::sandbox::RefKind::Image),
            None => resolve(None, src),
        };
        let path = match resolved {
            Ok(p) => p,
            Err(e) => {
                self.frame.warn(format!("{}: {e}", if svg { "svg" } else { "image" }));
                self.assets.note_failed(doc, src);
                return false;
            }
        };
        // a local file with no picture's extension may be SVG text
        let svg = svg
            || (doc.is_none()
                && self.assets.is_sync(&path)
                && !has_raster_extension(&path)
                && self.assets.local.as_ref().and_then(|l| l.read(&path)).is_some_and(|b| looks_like_svg(&b)));
        let (check, max_pixels) = match doc {
            Some(d) => match self.document_image_limit(d) {
                Ok(max) => (self.document_fetch_check(d, crate::sandbox::RefKind::Image), Some(max)),
                Err(e) => {
                    self.frame.warn(format!("image '{src}': {e}"));
                    self.assets.note_failed(doc, src);
                    return false;
                }
            },
            None => (self.remote_referrer(node).map(|r| crate::sandbox::same_origin_check(&r)), self.assets.max_image_pixels),
        };
        self.assets.images.insert(src.to_string(), ImageLoad { nodes: vec![node], svg, path: path.clone(), max_pixels, doc });
        self.assets.load_of.insert(node, src.to_string());
        self.set_loading(node, true);
        if !svg && self.assets.is_sync(&path) && doc.is_none() {
            // read and decode on a worker, at the size and in the order the
            // screen needs (image_cache.rs)
            let local = self.assets.local.clone().expect("a local source");
            if !local.exists(&path) {
                self.image_load_done(src, Err(format!("{path}: not found in the assets")), true);
                return false;
            }
            self.loader.cache.manage(src, crate::image_cache::Origin::Asset(local, path.clone()), max_pixels);
            self.watch_file(&path, Use::Image(src.to_string()));
            return false;
        }
        if !svg {
            // the cache asks for the file when the screen needs it
            self.loader.cache.manage(src, crate::image_cache::Origin::Fetch { path, check }, max_pixels);
            return false;
        }
        // (the file of a node styled in the same pass: it is read and parsed once)
        if doc.is_none() && self.assets.is_sync(&path) && self.vectors.has(src) {
            return self.image_load_done(src, Ok(()), true);
        }
        match self.assets.fetch_with(&path, Waiter::Svg(src.to_string()), check) {
            Got::Now(b) => {
                let r = self.put_svg(src, &b);
                if r.is_ok() && self.assets.is_sync(&path) {
                    self.watch_file(&path, Use::Svg(src.to_string()));
                }
                self.image_load_done(src, r, true)
            }
            Got::Later => false,
            Got::Err(e) => self.image_load_done(src, Err(e), true),
        }
    }

    /// Fetch and decode the picture `src` (an asset file or a URL) before
    /// any node shows it, as the web's `new Image().src = url` does. A
    /// later `<image src=...>` with the same `src` then shows it in its
    /// first frame. `size` is the size the picture will be shown at, in
    /// CSS pixels (a side of 0 follows the picture); `None` decodes it at
    /// its full size.
    ///
    /// It has the lowest priority of the image cache: the decode waits
    /// while the cache is half full ([`Ui::set_image_budget`]), and over
    /// the budget a warmed picture that no node showed is dropped first
    /// (it leaves its tiny preview). Nothing goes to the GPU before a node
    /// draws it. A picture that is there or loading already is left as it
    /// is (a dropped one is decoded again). [`Ui::remove_image`] forgets
    /// it; [`Ui::image_size`] tells when it is there.
    ///
    /// Errors: an empty `src`, an SVG file, no source for it (no assets,
    /// no URL source), a file that is not in the assets, a `src` that
    /// failed before.
    pub fn warm_image(&mut self, src: &str, size: Option<(f32, f32)>) -> Result<(), String> {
        if src.is_empty() {
            return Err("warm_image: an empty src".into());
        }
        if self.loader.cache.entries.contains_key(src) {
            // managed already: decode it again if it was dropped
            self.warm_decode(src, size);
            return Ok(());
        }
        if self.images.contains_key(src) || self.assets.images.contains_key(src) {
            return Ok(()); // the app's own picture, or an SVG or a data URL that loads
        }
        if is_data_url(src) || is_svg_src(src) {
            return Err(format!("warm_image: '{src}' is not a picture file (an SVG or a data: URL loads at once)"));
        }
        if self.assets.has_failed(None, src) {
            return Err(format!("warm_image: '{src}' could not be loaded before"));
        }
        let no_source = if is_url(src) { self.assets.urls.is_none() && self.assets.route(src).is_err() } else { self.assets.local.is_none() };
        if no_source {
            return Err(format!("warm_image: no source for '{src}' (set the assets or a URL source)"));
        }
        let path = resolve(None, src).map_err(|e| format!("warm_image: {e}"))?;
        let max_pixels = self.assets.max_image_pixels;
        if self.assets.is_sync(&path) {
            let local = self.assets.local.clone().expect("a local source");
            if !local.exists(&path) {
                return Err(format!("warm_image: {path}: not found in the assets"));
            }
            self.loader.cache.manage(src, crate::image_cache::Origin::Asset(local, path.clone()), max_pixels);
            self.watch_file(&path, Use::Image(src.to_string()));
        } else {
            self.loader.cache.manage(src, crate::image_cache::Origin::Fetch { path, check: None }, max_pixels);
        }
        self.warm_decode(src, size);
        Ok(())
    }

    /// How far the picture `src` is from being shown: decoded (a node that
    /// shows it has it in its first frame), dropped (only its preview and
    /// its file are left), loading, failed or not known. Cheap: a loader
    /// that climbs from a small picture to a large one can skip to the
    /// largest one that is decoded.
    pub fn image_state(&self, src: &str) -> crate::ImageState {
        use crate::ImageState as S;
        if self.assets.has_failed(None, src) {
            return S::Failed;
        }
        let c = &self.loader.cache;
        let busy = self.loader.is_pending(src) || self.assets.images.contains_key(src);
        if let Some(e) = c.entries.get(src) {
            if e.has_failed() {
                return S::Failed;
            }
            if c.standing.contains(src) || e.have == crate::image_cache::Have::Preview || e.have == crate::image_cache::Have::Nothing {
                return if busy || e.is_fetching() { S::Loading } else if c.standing.contains(src) { S::Dropped } else { S::Missing };
            }
            return S::Decoded;
        }
        if self.images.contains_key(src) || self.vectors.has(src) {
            return S::Decoded;
        }
        if busy { S::Loading } else { S::Missing }
    }

    /// A `data:` URL: the picture is in it, so it loads at once. Its media
    /// type (or its content) picks SVG or the image decoders.
    fn load_data_url(&mut self, node: NodeId, src: &str, svg: bool) -> bool {
        let what = if svg { "svg" } else { "image" };
        let short: String = src.chars().take(40).collect();
        if self.assets.has_failed(None, src) {
            return false;
        }
        // (the same URL on a node styled in the same pass: it is decoded once)
        if self.vectors.has(src) || self.images.contains_key(src) {
            self.send_load_action(node, src, None);
            return true;
        }
        let r = decode_data_url(src).and_then(|(media, bytes)| {
            if media == "image/svg+xml" || looks_like_svg(&bytes) {
                self.put_svg(src, &bytes)
            } else {
                self.load_image(src, &bytes).map_err(|e| e.to_string())
            }
        });
        match &r {
            Ok(()) => self.send_load_action(node, src, None),
            Err(e) => {
                self.frame.warn(format!("{what} '{short}...': {e}"));
                self.assets.note_failed(None, src);
                self.set_broken(node, !svg);
                self.send_load_action(node, src, Some(e));
            }
        }
        r.is_ok()
    }

    /// The picture `src` of a CSS `url()` of `node` (a background, a mask,
    /// a border image) is not registered: load it from the assets. An SVG
    /// (by its name, a `data:image/svg+xml` URL or its content) is kept as
    /// vectors, other files are decoded on a worker. Problems are
    /// warnings, once per name. Returns true when it is there at once.
    fn load_css_image(&mut self, node: NodeId, src: &str) -> bool {
        if self.images.contains_key(src) || self.vectors.has(src) || self.assets.css.contains(src) || self.assets.images.contains_key(src) || self.assets.has_failed(None, src) {
            return false;
        }
        // (a node of a sandboxed document: its policy would have to decide; not yet)
        if self.document_for(node).is_some() {
            return false;
        }
        if is_data_url(src) {
            let short: String = src.chars().take(40).collect();
            let r = decode_data_url(src).and_then(|(media, bytes)| {
                if media == "image/svg+xml" || looks_like_svg(&bytes) {
                    self.put_svg(src, &bytes)
                } else {
                    self.load_image(src, &bytes).map_err(|e| e.to_string())
                }
            });
            if let Err(e) = &r {
                self.frame.warn(format!("url('{short}...'): {e}"));
                self.assets.note_failed(None, src);
            }
            return r.is_ok();
        }
        // no assets: the app registers its pictures itself (Ui::set_image, Ui::add_svg)
        let no_source = if is_url(src) { self.assets.urls.is_none() } else { self.assets.local.is_none() };
        if no_source {
            return false;
        }
        let path = match resolve(None, src) {
            Ok(p) => p,
            Err(e) => {
                self.frame.warn(format!("url({src}): {e}"));
                self.assets.note_failed(None, src);
                return false;
            }
        };
        // a local SVG is read now (it shows in the first frame); other
        // files are read on a thread or by the async source
        let waiter = Waiter::Css(src.to_string());
        if is_svg_src(&path) && self.assets.is_sync(&path) {
            return match self.assets.fetch(&path, waiter) {
                Got::Now(b) => self.css_image_arrived(src, &path, Ok(&b)),
                Got::Later => {
                    self.assets.css.insert(src.to_string());
                    false
                }
                Got::Err(e) => self.css_image_arrived(src, &path, Err(&e)),
            };
        }
        match self.assets.fetch_in_background(&path, waiter) {
            Ok(()) => {
                self.assets.css.insert(src.to_string());
            }
            Err(e) => {
                self.css_image_arrived(src, &path, Err(&e));
            }
        }
        false
    }

    /// The file of the CSS picture `src` arrived from `path`, or failed.
    /// Returns true when it shows at once (an SVG).
    fn css_image_arrived(&mut self, src: &str, path: &str, r: Result<&[u8], &str>) -> bool {
        self.assets.css.remove(src);
        let r = match r {
            Ok(b) if is_svg_src(path) || looks_like_svg(b) => self.put_svg(src, b).map(|()| true),
            Ok(b) => {
                // decode on a worker; `asset_image_done` follows
                self.assets.css.insert(src.to_string());
                self.loader.submit(src, crate::images::Input::Bytes(b.to_vec()), crate::images::Job::app(self.assets.max_image_pixels));
                Ok(false)
            }
            Err(e) => Err(e.to_string()),
        };
        match r {
            Ok(now) => {
                if now {
                    if self.assets.is_sync(path) {
                        self.watch_file(path, Use::Svg(src.to_string()));
                    }
                    self.assets.event(AssetEvent::Loaded { path: path.to_string() });
                }
                now
            }
            Err(e) => {
                self.frame.warn(format!("url({src}): {e}"));
                self.assets.note_failed(None, src);
                self.assets.event(AssetEvent::Failed { path: path.to_string(), error: e });
                false
            }
        }
    }

    /// Parse the SVG file of a load and keep it under `name`. The load of
    /// a sandboxed document has a pixel limit for the pictures inside.
    pub(crate) fn put_svg(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let text = std::str::from_utf8(bytes).map_err(|_| "not UTF-8 text".to_string())?;
        let limit = self.assets.images.get(name).and_then(|l| l.max_pixels);
        let parsed = match limit {
            Some(max) => crate::VectorImage::parse_limited(text, max),
            None => crate::VectorImage::parse(text),
        };
        self.add_vector(name, parsed.map_err(|e| format!("{}:{}: {}", e.line, e.col, e.message))?);
        // (a `filter` in it can be the `filter: url(file.svg#id)` of a node)
        if crate::svg_filters::has_filter(text) {
            self.frame.add_filter_svg(name, text);
        }
        Ok(())
    }

    /// Called for every finished async image decode (images.rs).
    pub(crate) fn asset_image_done(&mut self, name: &str, r: Result<(), String>) {
        if !self.assets.css.is_empty() && self.assets.css.remove(name) && r.is_err() {
            self.assets.note_failed(None, name); // (finish_load warned)
            self.frame.css_picture_failed(name);
        }
        if self.assets.images.contains_key(name) {
            self.image_load_done(name, r, false); // finish_load warned already
        }
    }

    /// The nodes that wait for the first load of image `src`, if it loads.
    pub(crate) fn image_load_nodes(&self, src: &str) -> Option<Vec<NodeId>> {
        self.assets.images.get(src).map(|l| l.nodes.clone())
    }

    /// The load of `src` ended: clear `:loading`, send `on-load` /
    /// `on-error`. Returns true when it worked.
    pub(crate) fn image_load_done(&mut self, src: &str, r: Result<(), String>, warn: bool) -> bool {
        let Some(l) = self.assets.images.remove(src) else { return false };
        let (mut nodes, svg, path) = (l.nodes, l.svg, l.path);
        if let Err(e) = &r {
            // the load followed the rules of the one who started it (the
            // app or one document). It failed for that one. A node of
            // another one that waited too asks again, by its own rules.
            let mut again = Vec::new();
            nodes.retain(|&n| {
                let same = self.document_for(n) == l.doc;
                if !same {
                    again.push(n);
                }
                same
            });
            self.assets.note_failed(l.doc, src);
            for n in again {
                self.set_loading(n, false);
                self.frame.missing.push((n, src.to_string(), svg));
            }
            if warn {
                self.frame.warn(format!("{} '{src}': {e}", if svg { "svg" } else { "image" }));
            }
        }
        self.assets.event(match &r {
            Ok(()) => AssetEvent::Loaded { path: path.clone() },
            Err(e) => AssetEvent::Failed { path: path.clone(), error: e.clone() },
        });
        for n in nodes {
            self.set_loading(n, false);
            if r.is_err() && !svg {
                self.set_broken(n, true);
            }
            self.send_load_action(n, &path, r.as_ref().err().map(|e| e.as_str()));
            if r.is_ok()
                && let Some(d) = self.document_for(n)
            {
                self.document_image_loaded(d, src);
            }
        }
        r.is_ok()
    }

    /// Drop loads whose nodes went away or show something else now; cancel
    /// requests nobody wants. Runs only while images load.
    /// End the loads whose nodes all went (destroyed, or another src) and
    /// the ones whose image got registered meanwhile. Each frame, so it
    /// costs little: only when nodes were destroyed or images registered
    /// does it look at every load (a gallery of thousands of pictures
    /// waits for most of them); else only at the nodes that changed.
    fn prune_image_loads(&mut self) {
        let key = (self.ctx.structure_version(), self.assets.registered);
        if self.assets.pruned == Some(key) {
            let mut dead = Vec::new();
            for &n in self.ctx.tree().changed() {
                let Some(old) = self.assets.load_of.get(&n) else { continue };
                if self.ctx.get_set(n, atoms::SRC).and_then(Value::as_str) == Some(old.as_str()) {
                    continue;
                }
                let old = self.assets.load_of.remove(&n).unwrap_or_default();
                if let Some(l) = self.assets.images.get_mut(&old) {
                    l.nodes.retain(|&m| m != n);
                    if l.nodes.is_empty() {
                        dead.push(old);
                    }
                }
            }
            self.end_image_loads(dead);
            return;
        }
        self.assets.pruned = Some(key);
        let mut dead = Vec::new();
        for (src, l) in self.assets.images.iter_mut() {
            let ctx = &self.ctx;
            l.nodes.retain(|&n| ctx.get_set(n, atoms::SRC).and_then(Value::as_str) == Some(src.as_str()));
            let registered = self.images.contains_key(src) || (l.svg && self.vectors.get(src).is_ok());
            if l.nodes.is_empty() || registered {
                dead.push(src.clone());
            }
        }
        let images = &self.assets.images;
        self.assets.load_of.retain(|n, src| images.get(src).is_some_and(|l| l.nodes.contains(n)));
        self.end_image_loads(dead);
    }

    /// Stop the loads of `dead`: their nodes are no longer `:loading`.
    fn end_image_loads(&mut self, dead: Vec<String>) {
        for src in dead {
            let Some(l) = self.assets.images.remove(&src) else { continue };
            for n in l.nodes {
                self.set_loading(n, false);
            }
            let waiter = if l.svg { Waiter::Svg(src.clone()) } else { Waiter::Image(src.clone()) };
            self.assets.unwait(&l.path, &waiter);
            // (a picture of `warm_image` goes on loading)
            if !self.images.contains_key(&src) && !self.loader.cache.is_warming(&src) {
                // a load that no node waits for any more (its node has
                // another `src`): stopped before it ended
                self.loader.cache.stats.cancelled += 1;
                self.loader.forget(&src);
            }
        }
    }

    // ---- helpers -------------------------------------------------------------------

    /// Set or clear `:loading` on a node.
    pub(crate) fn set_loading(&mut self, node: NodeId, on: bool) {
        self.set_state_bit(node, rf_markup::state::LOADING, on);
    }

    /// Set or clear `:broken` on an image node (its file could not be
    /// loaded). It goes when the node shows another `src` (see
    /// `check_broken`).
    pub(crate) fn set_broken(&mut self, node: NodeId, on: bool) {
        self.set_state_bit(node, rf_markup::state::BROKEN, on);
        if on {
            // the picture it kept while the file loaded goes (frame.rs, `image_of`)
            self.frame.invalidate_layout_of(node);
            self.assets.broken.insert(node);
        } else {
            self.assets.broken.remove(&node);
        }
    }

    /// Clear `:broken` from nodes that are gone or show another `src`.
    fn check_broken(&mut self) {
        let stale: Vec<NodeId> = self
            .assets
            .broken
            .iter()
            .copied()
            .filter(|&n| self.ctx.get_set(n, atoms::SRC).and_then(Value::as_str).is_none_or(|s| !self.assets.has_failed(self.document_for(n), s)))
            .collect();
        for n in stale {
            self.set_broken(n, false);
        }
    }

    fn set_state_bit(&mut self, node: NodeId, bit: u32, on: bool) {
        if self.ctx.node(node).is_none() {
            return;
        }
        let (old, new) = if on { (vec![], vec![node]) } else { (vec![node], vec![]) };
        let changed = self.update_bits(old, new, bit);
        self.restyle(&changed, bit);
    }

    /// Queue the node's `on-load` (error None) or `on-error` action.
    pub(crate) fn send_load_action(&mut self, node: NodeId, path: &str, error: Option<&str>) {
        let (prop, event) = match error {
            None => (atoms::ON_LOAD, "load"),
            Some(_) => (atoms::ON_ERROR, "error"),
        };
        let Some(name) = self.ctx.get_set(node, prop).and_then(Value::as_str).filter(|s| !s.is_empty()) else { return };
        let payload = match error {
            None => path.to_string(),
            Some(e) => format!("{path}: {e}"),
        };
        // (a node of a sandboxed document: its policy decides now, while the node is known to be the document's)
        let doc = self.document_for(node);
        self.queue_action_of(doc, Action { name: name.into(), event, node, target: node, payload: Value::String(payload.into()), ..Default::default() });
    }

    /// The URL of the remote file whose markup made `node`: the `src` of
    /// the nearest include node above it that came from a URL. None for
    /// nodes of local markup.
    pub(crate) fn remote_referrer(&self, node: NodeId) -> Option<String> {
        let mut cur = self.ctx.node(node)?.parent;
        while let Some(p) = cur {
            let n = self.ctx.node(p)?;
            if let Some(src) = n.get_set(atoms::SRC).and_then(Value::as_str)
                && is_url(src)
                && self.is_type(p, atoms::INCLUDE)
            {
                return Some(src.to_string());
            }
            cur = n.parent;
        }
        None
    }

    pub(crate) fn queue_action(&mut self, a: Action) {
        self.input.pending.push(a);
    }

    pub(crate) fn assets_warn(&mut self, w: String) {
        self.frame.warn(w);
    }

    pub(crate) fn asset_event(&mut self, e: AssetEvent) {
        self.assets.event(e);
    }
}

/// Paths of every element's file in a set (for watching).
pub(crate) fn unique(paths: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    paths.into_iter().filter(|p| seen.insert(p.clone())).collect()
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod swap_tests;

#[cfg(test)]
mod blank_tests;
