//! The image cache: pictures from asset files (`<image src="photos/a.jpg"/>`)
//! are decoded at the size they are drawn at, in the order the screen
//! needs them, and kept within a memory budget.
//!
//! - **Size.** After each layout the cache looks at where every `image`
//!   node is on screen (`FrameState::screen_boxes`) and asks for its
//!   picture at the node's size in device pixels, rounded up to a step
//!   ([`bucket`]) so a small change of size does not decode again. JPEG
//!   decodes at 1/2, 1/4 or 1/8 directly; other formats are scaled down
//!   on the worker (`rf_image::resize`). A node that grows asks for a
//!   larger copy; the image keeps its natural size, so the layout never
//!   changes with the copy (`rf_render::Image::natural_size`).
//! - **Order.** Decodes run on worker threads (`pool::Queue`),
//!   best priority first: pictures on screen (top rows first), then the
//!   ones near it (`set_image_prefetch`), then the rest. The rest wait
//!   while the cache is half full (`pool::HELD`). A decode whose
//!   nodes scroll away moves to the back; one whose nodes are gone is
//!   cancelled. The UI thread never decodes; on the web, which has no
//!   threads, `update` runs decodes for a few milliseconds per frame.
//! - **Memory.** The pixels of the decoded pictures are counted against a
//!   budget (`set_image_budget`). Over it, the pictures that were off
//!   screen the longest are dropped first; pictures on screen or near it
//!   are never dropped. A dropped picture leaves a tiny preview (8
//!   pixels on its longest side by default, drawn blurred at the node's size) and is decoded
//!   again when it comes back. GPU backends keep copies only of what they
//!   draw, inside their own atlas budget.
//! - **Loading state.** A node waiting for its picture matches `:loading`
//!   (also while it shows a preview); a picture that could not be loaded
//!   gives `:broken` (assets/mod.rs).
//!
//! [`ImageStats`] has the counters (bytes, peak, decodes, evictions...),
//! for tools and memory profilers.

use crate::assets::{FetchCheck, Got, Waiter};
use crate::frame::FrameStats;
use crate::pool::HELD;
use crate::{AssetSource, NodeId, Ui, Value, atoms};
use rf_image::resize::cover_size;
use std::collections::HashMap;
use std::sync::Arc;

/// Counters of the image cache (`Ui::image_stats`). Plain numbers, cheap to
/// read every frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageStats {
    /// Bytes of decoded pixels the cache holds (4 per pixel).
    pub bytes: usize,
    /// The most `bytes` ever held.
    pub peak_bytes: usize,
    /// The budget (`set_image_budget`).
    pub budget: usize,
    /// Pictures the cache manages, and how many of them are decoded now.
    pub images: usize,
    pub decoded: usize,
    /// Bytes of the tiny previews of dropped pictures.
    pub preview_bytes: usize,
    /// Bytes of every image of the UI, the app's own (`set_image`) too.
    pub all_bytes: usize,
    /// Decodes finished (all images, the app's async loads too).
    pub decodes: u64,
    /// Time spent in those decodes, on the worker threads, in microseconds.
    pub decode_micros: u64,
    /// Pictures dropped to stay within the budget.
    pub evictions: u64,
    /// Decodes cancelled or dropped before they ran.
    pub cancelled: u64,
    /// Decodes waiting, held back (far from the screen while the cache is
    /// half full) and running.
    pub queued: usize,
    pub held: usize,
    pub running: usize,
    /// `image` nodes whose place on screen the cache worked out, added up
    /// over all passes. A pass after a scroll looks at the nodes near the
    /// view, not at every picture of the page: this grows with what is in
    /// view, not with the length of the page.
    pub placed: u64,
}

/// How far a picture is from being shown (`Ui::image_state`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageState {
    /// Not known: no node, `warm_image` or `set_image` asked for it.
    Missing,
    /// Its file is fetched or decoded now.
    Loading,
    /// It was decoded and its pixels were dropped (out of use, or over the
    /// budget): only a tiny preview is left, and the file. A node that
    /// shows it has it again after a decode.
    Dropped,
    /// Its pixels are there: a node that shows it has it in its first frame.
    Decoded,
    /// It could not be loaded.
    Failed,
}

/// Where the cache gets a picture's file again (for a larger copy, or
/// after the picture was dropped).
#[derive(Clone)]
pub(crate) enum Origin {
    /// A file of a local source, read on the worker.
    Asset(Arc<dyn AssetSource>, String),
    /// A file asked from the assets each time (a URL, a sandboxed
    /// document's file), with the check its load carries.
    Fetch { path: String, check: Option<FetchCheck> },
}

/// What the image table holds for a managed picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Have {
    Nothing,
    /// The tiny preview of a dropped picture.
    Preview,
    /// A decoded copy of this size.
    Full(u32, u32),
    /// An animation: played by the loader, not managed here.
    Animated,
}

pub(crate) struct Entry {
    origin: Origin,
    max_pixels: Option<u64>,
    natural: Option<(u32, u32)>,
    pub(crate) have: Have,
    /// Bytes counted for `have`.
    bytes: usize,
    preview: Option<Arc<rf_image::ImageBuf>>,
    /// The pass in which a node showed it on screen or near it.
    seen: u64,
    /// The UI clock (`Ui::now`) at that pass.
    near_at: f64,
    /// The pass in which some node showed it at all.
    alive: u64,
    /// The size and priority the latest pass asked for.
    want: (u32, u32),
    prio: u32,
    /// The size the running or waiting decode makes.
    job_want: Option<(u32, u32)>,
    /// A `Fetch` file asked from the assets and not here yet, or here and
    /// waiting for its decode.
    fetching: bool,
    fetched: Option<Vec<u8>>,
    failed: bool,
    /// The file changed on disk: decode it again.
    stale: bool,
    /// Asked for by `Ui::warm_image` and not decoded yet: its file is
    /// fetched also while the cache is half full, and it stays when the
    /// nodes that waited for it go.
    warm: bool,
}

impl Entry {
    /// The decode ended without a picture, or was dropped.
    pub(crate) fn forget_job(&mut self) {
        self.job_want = None;
    }

    /// The file could not be decoded: do not try again.
    pub(crate) fn fail(&mut self) {
        self.failed = true;
        self.warm = false;
        self.job_want = None;
    }

    /// Its file is asked for and not here yet, or here and not decoded.
    pub(crate) fn is_fetching(&self) -> bool {
        self.fetching || self.fetched.is_some()
    }

    /// It could not be decoded.
    pub(crate) fn has_failed(&self) -> bool {
        self.failed
    }
}

/// A 64-bit mix (SplitMix64's last step): every bit of the input moves
/// about half of the bits of the output.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A phone: a smaller budget, and pictures out of use go sooner.
const PHONE: bool = cfg!(any(target_os = "ios", target_os = "android"));

/// The budget of the image cache when the app sets none: 128 MiB on a
/// desktop; on a phone 1/64 of the device's memory, from 32 to 96 MiB (a
/// few screens of pictures: a screen of 1179 x 2556 pixels is 12 MB). The
/// GPU keeps its own copies of what it draws on top of this.
fn default_budget() -> usize {
    const MIB: usize = 1 << 20;
    if !PHONE {
        return 128 * MIB;
    }
    match rf_util::mem::physical_memory() {
        Some(bytes) => (bytes as usize / 64).clamp(32 * MIB, 96 * MIB),
        None => 64 * MIB,
    }
}

/// No size: the full picture (a node whose size comes from the picture).
const FULL: (u32, u32) = (u32::MAX, u32::MAX);
/// Priority classes (the low 28 bits order inside a class).
const NEAR: u32 = 1 << 28;
const DISTANCE: u32 = (1 << 28) - 1;

/// The device size to decode for a box: rounded up to a step of an eighth
/// of the next power of two (at least 16 pixels), so a picture is decoded
/// again only when its box grows by more than that.
pub(crate) fn bucket(v: f32) -> u32 {
    let v = v.max(0.0).ceil() as u32;
    if v == 0 {
        return 0;
    }
    let step = (v.next_power_of_two() / 8).max(16);
    v.div_ceil(step) * step
}

pub(crate) struct Cache {
    pub(crate) entries: HashMap<String, Entry>,
    budget: usize,
    /// Margin around the window that counts as near, in window sizes.
    prefetch: f32,
    preview_size: u32,
    pass: u64,
    /// The view the last pass saw, and whether something else changed.
    view: u64,
    dirty: bool,
    /// Nodes this cache set `:loading` on (a dropped picture that loads again).
    loading: HashMap<NodeId, String>,
    /// The pictures on screen or near it in the last pass.
    near: std::collections::HashSet<String>,
    /// Decoded pictures that no node shows on screen or near it are
    /// dropped after this many seconds (`set_image_unused_time`); `None`:
    /// only over the budget.
    unused_after: Option<f64>,
    /// Pictures that left the screen and its margin (or were decoded far
    /// from it), and when: looked at again when their time is up.
    left: std::collections::VecDeque<(String, f64)>,
    /// Pictures the app keeps in use (`Ui::keep_image`), with their hold
    /// count: the time out of use does not drop them.
    kept: HashMap<String, u32>,
    /// The image nodes of the frame (`FrameState::image_nodes`), sorted.
    nodes: Vec<NodeId>,
    /// Pictures whose pixels are only their tiny preview, or nothing (they
    /// were dropped). A node that shows another picture keeps it until
    /// such a picture is decoded again (`frame::image_of`).
    pub(crate) standing: std::collections::HashSet<String>,
    pub(crate) stats: ImageStats,
    /// Time per update for decodes on the UI thread when there are no
    /// worker threads (the web).
    pub(crate) slice: std::time::Duration,
}

impl Default for Cache {
    fn default() -> Self {
        Cache {
            entries: HashMap::new(),
            budget: default_budget(),
            prefetch: 1.0,
            preview_size: 8,
            pass: 0,
            view: 0,
            dirty: false,
            loading: HashMap::new(),
            near: Default::default(),
            unused_after: Some(if PHONE { 2.0 } else { 10.0 }),
            left: Default::default(),
            kept: HashMap::new(),
            nodes: Vec::new(),
            standing: Default::default(),
            stats: ImageStats::default(),
            slice: std::time::Duration::from_millis(6),
        }
    }
}

impl Cache {
    /// Start managing `name` (its first load; assets/mod.rs).
    pub(crate) fn manage(&mut self, name: &str, origin: Origin, max_pixels: Option<u64>) {
        self.dirty = true;
        // a picture that `Ui::warm_image` loads: its fetch or decode goes on
        if self.entries.get(name).is_some_and(|e| !e.failed) {
            return;
        }
        if let Some(old) = self.entries.remove(name) {
            self.uncount(&old);
        }
        let e = Entry {
            origin,
            max_pixels,
            natural: None,
            have: Have::Nothing,
            bytes: 0,
            preview: None,
            seen: 0,
            near_at: 0.0,
            alive: 0,
            want: FULL,
            prio: HELD | DISTANCE,
            job_want: None,
            fetching: false,
            fetched: None,
            failed: false,
            stale: false,
            warm: false,
        };
        self.entries.insert(name.to_string(), e);
    }

    /// True while `Ui::warm_image` loads `name` and it is not decoded yet.
    pub(crate) fn is_warming(&self, name: &str) -> bool {
        self.entries.get(name).is_some_and(|e| e.warm)
    }

    /// Stop managing `name` (the app set or removed it, or nobody shows it).
    pub(crate) fn forget(&mut self, name: &str) {
        if let Some(e) = self.entries.remove(name) {
            self.uncount(&e);
        }
        self.standing.remove(name);
    }

    fn uncount(&mut self, e: &Entry) {
        match e.have {
            Have::Full(..) => self.stats.bytes -= e.bytes,
            Have::Preview => self.stats.preview_bytes -= e.bytes,
            _ => {}
        }
    }

    /// True for a first load that waits because it is far from the screen.
    pub(crate) fn is_deferred(&self, name: &str) -> bool {
        self.entries.get(name).is_some_and(|e| matches!(e.have, Have::Nothing) && !e.fetching && e.prio >= HELD)
    }

    fn needs_decode(e: &Entry) -> bool {
        if e.failed {
            return false;
        }
        match e.have {
            Have::Nothing | Have::Preview => true,
            Have::Animated => false,
            Have::Full(w, h) => {
                let Some(n) = e.natural else { return false };
                if e.stale {
                    return true;
                }
                let (cw, ch) = cover_size(n.0, n.1, e.want);
                (w, h) != n && (w < cw || h < ch)
            }
        }
    }
}

/// Settings and counters.
impl Ui {
    /// The most bytes of decoded pixels the image cache keeps (by default
    /// 128 MiB on a desktop, 32 to 96 MiB on a phone: `default_budget`; 4
    /// bytes per pixel). Over it, pictures that were off screen
    /// the longest are dropped (they leave a tiny preview) and decoded
    /// again when they come back. Pictures on screen or near it are never
    /// dropped, so a budget smaller than one screen of pictures is passed.
    pub fn set_image_budget(&mut self, bytes: usize) {
        self.loader.cache.budget = bytes;
        self.loader.cache.dirty = true;
        self.evict_images(self.loader.cache.pass);
    }

    /// The image cache's budget in bytes.
    pub fn image_budget(&self) -> usize {
        self.loader.cache.budget
    }

    /// A decoded picture that no node has shown on screen or near it (see
    /// `set_image_prefetch`) for `seconds` is dropped, also under the
    /// budget: its tiny preview stays, and it is decoded again when it
    /// comes back. A picture whose node took another `src`, or was
    /// destroyed, goes the same way. 10 seconds by default on a desktop,
    /// 2 on a phone; 0: at the next update; `None`: only over the budget.
    /// The drop happens in an update: an app that draws no frame keeps
    /// its pictures until the next one.
    pub fn set_image_unused_time(&mut self, seconds: Option<f64>) {
        self.loader.cache.unused_after = seconds.map(|s| s.max(0.0));
    }

    /// Keep the picture `src` in use while no node shows it (a picture
    /// warmed with `warm_image` for a box that comes later). A kept
    /// picture is not dropped by the time out of use
    /// (`set_image_unused_time`, `drop_unused_images`). Over the budget it
    /// is still dropped, after all pictures that are not kept, with a line
    /// in the log; it then waits for a node or for `warm_image` to decode
    /// it again. Each call adds a hold; `release_image` takes one away.
    /// The hold is by name: it may come before the picture loads, and it
    /// stays when the picture is removed and loaded again. It does not
    /// load the picture: call `warm_image` for that.
    pub fn keep_image(&mut self, src: &str) {
        *self.loader.cache.kept.entry(src.to_string()).or_insert(0) += 1;
    }

    /// Take away one hold of `keep_image`. After the last one the picture
    /// is out of use from now, unless a node shows it: the time out of use
    /// drops it later. Returns false when `src` had no hold.
    pub fn release_image(&mut self, src: &str) -> bool {
        let c = &mut self.loader.cache;
        let Some(n) = c.kept.get_mut(src) else { return false };
        *n -= 1;
        if *n > 0 {
            return true;
        }
        c.kept.remove(src);
        if c.unused_after.is_some() && !c.near.contains(src) && c.entries.get(src).is_some_and(|e| matches!(e.have, Have::Full(..))) {
            let now = self.now();
            let c = &mut self.loader.cache;
            if let Some(e) = c.entries.get_mut(src) {
                // (out of use from the release, not from when it was decoded)
                e.near_at = e.near_at.max(now);
            }
            c.left.push_back((src.to_string(), now));
        }
        true
    }

    /// Drop now every decoded picture that no node showed on screen or
    /// near it in the last update (what `set_image_unused_time` drops,
    /// without waiting). Kept pictures (`keep_image`) stay. Returns the
    /// bytes freed.
    pub fn drop_unused_images(&mut self) -> usize {
        let c = &self.loader.cache;
        let pass = c.pass;
        let names: Vec<String> = c.entries.iter().filter(|(n, e)| matches!(e.have, Have::Full(..)) && e.seen < pass && !c.kept.contains_key(n.as_str())).map(|(n, _)| n.clone()).collect();
        self.drop_decoded(names.iter().map(String::as_str))
    }

    /// Drop the decoded pixels of these pictures of the image cache: the
    /// picture stays known (its size, its nodes, its file) with its tiny
    /// preview, and is decoded again when a node shows it. A picture on
    /// screen is decoded again at once. Names the cache does not manage
    /// (pictures set with `set_image`) are left alone. Returns the bytes
    /// freed. Unlike `remove_image`, nothing is laid out again.
    pub fn drop_decoded_images(&mut self, names: &[&str]) -> usize {
        self.drop_decoded(names.iter().copied())
    }

    fn drop_decoded<'a>(&mut self, names: impl Iterator<Item = &'a str>) -> usize {
        let before = self.loader.cache.stats.bytes;
        for name in names {
            if self.loader.cache.entries.get(name).is_some_and(|e| matches!(e.have, Have::Full(..))) {
                self.evict_image(name);
            }
        }
        // (one on screen asks for its decode in the next pass)
        self.loader.cache.dirty = true;
        self.hold_far_decodes();
        before - self.loader.cache.stats.bytes
    }

    /// How far around the window pictures count as near and are decoded
    /// before they scroll in, in window sizes (1.0 by default: one window
    /// height above and below, one width to each side). 0: only what is
    /// on screen.
    pub fn set_image_prefetch(&mut self, screens: f32) {
        self.loader.cache.prefetch = screens.max(0.0);
        self.loader.cache.dirty = true;
    }

    /// The longest side of the preview a dropped picture leaves, in pixels
    /// (8 by default; 1 keeps only the main colour; 0 keeps nothing, and
    /// the node is empty until the picture is decoded again).
    pub fn set_image_preview_size(&mut self, pixels: u32) {
        self.loader.cache.preview_size = pixels;
    }

    /// The number of threads that decode images (by default the cores, at
    /// most 4). Set it before the first image loads. 0: decodes run in
    /// `update`, a few milliseconds per frame, on the UI thread (the web
    /// always works this way: it has no threads).
    pub fn set_image_threads(&mut self, threads: usize) {
        self.loader.set_threads(threads);
    }

    /// Time per `update` for decodes when there are no decode threads (the
    /// web, or `set_image_threads(0)`); 6 ms by default.
    pub fn set_image_time_slice(&mut self, slice: std::time::Duration) {
        self.loader.cache.slice = slice;
    }

    /// Counters of the image cache: bytes held, peak, decodes, evictions,
    /// queued decodes.
    pub fn image_stats(&self) -> ImageStats {
        let mut s = self.loader.cache.stats;
        s.budget = self.loader.cache.budget;
        s.images = self.loader.cache.entries.len();
        s.decoded = self.loader.cache.entries.values().filter(|e| matches!(e.have, Have::Full(..))).count();
        s.all_bytes = self.images.values().map(|i| i.pixels.len() * 4).sum();
        let (queued, held, running) = self.loader.queue_counts();
        (s.queued, s.held, s.running) = (queued, held, running);
        s
    }
}

impl Ui {
    /// After layout: where are the managed pictures on screen, what size
    /// do they need, which decodes go first, what can be dropped. Costs
    /// nothing when no picture is managed or nothing moved.
    pub(crate) fn image_cache_pass(&mut self, stats: &FrameStats) {
        // (a style change moves no box on screen, unless it is a transform)
        let moved = std::mem::take(&mut self.frame.style_moved);
        if self.loader.cache.entries.is_empty() {
            self.frame.image_touched.clear();
            return;
        }
        let now = self.now();
        self.drop_unused_due(now);
        let view = self.view_key();
        let changed = stats.relayout || (stats.styled > 0 && moved);
        let c = &mut self.loader.cache;
        if !changed && !c.dirty && view == c.view {
            return;
        }
        rf_trace::zone!("image.cache");
        c.view = view;
        c.dirty = false;
        c.pass += 1;
        let pass = c.pass;
        // (before the first render the scale is not known: 1)
        let scale = if self.frame.pixel_scale > 0.0 { self.frame.pixel_scale } else { 1.0 };
        let window = self.viewport;
        let prefetch = c.prefetch;
        // nodes laid out since the last pass may show another picture:
        // those are looked at even when they are far from the screen
        let fresh: std::collections::HashSet<NodeId> = std::mem::take(&mut self.frame.image_touched).into_iter().collect();
        // (sorted again only when the set changed; tree order is close to
        // the order of creation)
        let mut nodes = std::mem::take(&mut self.loader.cache.nodes);
        let nodes_changed = std::mem::take(&mut self.frame.image_nodes_changed);
        if nodes_changed {
            nodes.clear();
            nodes.extend(self.frame.image_nodes.iter().copied());
            nodes.sort_unstable();
        }
        // nodes that lost their box (only a new layout or a new set takes it)
        let dead: Vec<NodeId> = if stats.relayout || nodes_changed { nodes.iter().copied().filter(|&n| self.frame.layout(n).is_none()).collect() } else { Vec::new() };
        // where the nodes are: a walk that costs what is near the view
        // (`near_images`), then one at a time the nodes it does not place
        // and the fresh ones; all one at a time where the walk is not known
        let mut seen: Vec<(NodeId, rf_render::Rect, crate::frame::ImageSeen)> = Vec::new();
        let mut slow = Vec::new();
        if self.frame.near_images(&self.ctx, &self.input.scroll, window, prefetch, &mut slow, |id, r, s| seen.push((id, r, s))) {
            if !fresh.is_empty() {
                let met: std::collections::HashSet<NodeId> = seen.iter().map(|s| s.0).chain(slow.iter().copied()).collect();
                slow.extend(fresh.iter().copied().filter(|n| !met.contains(n)));
            }
        } else {
            slow = nodes.clone();
        }
        if !slow.is_empty() {
            self.frame.image_boxes(&self.ctx, &self.input.scroll, slow.into_iter(), window, prefetch, |id, r, s| seen.push((id, r, s)));
        }
        self.loader.cache.stats.placed += seen.len() as u64;
        let mut asks: Vec<(NodeId, bool)> = Vec::new();
        let mut touched: Vec<String> = Vec::new();
        {
            let ctx = &self.ctx;
            let entries = &mut self.loader.cache.entries;
            // per picture: the largest size and the best priority its nodes ask for
            let mut acc: HashMap<&str, ((u32, u32), u32)> = HashMap::new();
            for &(id, r, s) in &seen {
                if !s.near && !fresh.contains(&id) {
                    continue;
                }
                let Some(src) = ctx.get_set(id, atoms::SRC).and_then(Value::as_str) else { continue };
                if !entries.contains_key(src) {
                    continue;
                }
                let class = if s.visible { 0 } else if s.near { NEAR } else { HELD };
                let prio = class | (s.order as u32).min(DISTANCE);
                // a side of 0 comes from the picture (`width: 60` and no
                // height): the other side sets the size; no side: full size
                let side = |v: f32| if v < 0.5 { 0 } else { bucket(v * scale) };
                let want = if r.width < 0.5 && r.height < 0.5 { FULL } else { (side(r.width), side(r.height)) };
                let a = acc.entry(src).or_insert(((0, 0), u32::MAX));
                a.0 = if want == FULL || a.0 == FULL { FULL } else { (a.0.0.max(want.0), a.0.1.max(want.1)) };
                a.1 = a.1.min(prio);
                asks.push((id, s.near));
            }
            for (src, (want, prio)) in acc {
                let Some(e) = entries.get_mut(src) else { continue };
                e.alive = pass;
                e.prio = prio;
                e.want = want;
                if prio < HELD {
                    e.seen = pass;
                    e.near_at = now;
                }
                touched.push(src.to_string());
            }
        }
        if !dead.is_empty() {
            for n in &dead {
                self.frame.image_nodes.remove(n);
            }
            // (both lists are sorted)
            nodes.retain(|n| dead.binary_search(n).is_err());
        }
        self.loader.cache.nodes = nodes;
        // decodes: start, move or cancel. Only the pictures the pass saw,
        // and those that were near before, are looked at.
        let was_near = std::mem::take(&mut self.loader.cache.near);
        for name in &was_near {
            let Some(e) = self.loader.cache.entries.get_mut(name) else { continue };
            if e.seen == pass {
                continue;
            }
            // it left the screen and its margin: dropped when it stays away
            if self.loader.cache.unused_after.is_some() {
                self.loader.cache.left.push_back((name.clone(), now));
            }
            let Some(e) = self.loader.cache.entries.get(name) else { continue };
            if e.alive != pass && e.job_want.is_some() {
                if !self.wanted(name) {
                    // no node shows it now (its node has another `src`), and
                    // nobody warms or keeps it: its decode is not done
                    if let Some(e) = self.loader.cache.entries.get_mut(name) {
                        e.job_want = None;
                    }
                    self.loader.cancel(name);
                    continue;
                }
                // it scrolled away before its decode ran: to the back of the queue
                if let Some(e) = self.loader.cache.entries.get_mut(name) {
                    e.prio = HELD | DISTANCE;
                }
                self.loader.set_priority(name, HELD | DISTANCE);
            }
        }
        for name in touched {
            let Some(e) = self.loader.cache.entries.get(&name) else { continue };
            if e.seen == pass {
                self.loader.cache.near.insert(name.clone());
            }
            if Cache::needs_decode(e) {
                self.request_decode(&name);
            }
        }
        // `:loading` on nodes that show a preview while it loads again
        let mut loading: Vec<(NodeId, String)> = Vec::new();
        for (id, near) in asks {
            if !near {
                continue;
            }
            let Some(src) = self.ctx.get_set(id, atoms::SRC).and_then(Value::as_str) else { continue };
            if let Some(e) = self.loader.cache.entries.get(src)
                && e.have == Have::Preview
                && !self.loader.cache.loading.contains_key(&id)
            {
                loading.push((id, src.to_string()));
            }
        }
        for (id, src) in loading {
            self.set_loading(id, true);
            self.loader.cache.loading.insert(id, src);
        }
        self.evict_images(pass);
        self.drop_unused_due(now);
        self.hold_far_decodes();
        // idle workers look at the new priorities now
        self.loader.poke();
    }

    /// Drop the decoded pictures whose time out of use is up
    /// (`set_image_unused_time`): the ones that left the screen and its
    /// margin that long ago and did not come back. Costs the pictures that
    /// left, not all of them; nothing when none is due.
    fn drop_unused_due(&mut self, now: f64) {
        let c = &mut self.loader.cache;
        let Some(after) = c.unused_after else {
            c.left.clear();
            return;
        };
        let pass = c.pass;
        let mut drop = Vec::new();
        while let Some((_, at)) = c.left.front() {
            if now < at + after {
                break;
            }
            let (name, _) = c.left.pop_front().expect("there is one");
            // (still decoded, not near in the last pass, nor since it
            // left, and not kept; `release_image` puts it back here)
            if let Some(e) = c.entries.get(&name)
                && matches!(e.have, Have::Full(..))
                && e.seen != pass
                && now >= e.near_at + after
                && !c.kept.contains_key(&name)
            {
                drop.push(name);
            }
        }
        for name in drop {
            self.evict_image(&name);
        }
    }

    /// A number that changes when the window, the pixel scale or a scroll
    /// offset changes. Each scroll offset is mixed with its node before
    /// the sum (the map has no order), so offsets of two nodes that move
    /// together do not cancel out (gap 521: html and body at 800, then
    /// both at 1600, gave the same number with a plain product).
    pub(crate) fn view_key(&self) -> u64 {
        let mut k = mix((self.viewport.0.to_bits() as u64) << 32 | self.viewport.1.to_bits() as u64);
        k ^= mix(self.frame.pixel_scale.to_bits() as u64 ^ 0x9E37_79B9_7F4A_7C15);
        for (id, (x, y)) in &self.input.scroll {
            let at = (x.to_bits() as u64) << 32 | y.to_bits() as u64;
            k = k.wrapping_add(mix(mix(id.index().unwrap_or(0) as u64 + 1) ^ at));
        }
        k
    }

    /// `Ui::warm_image` (assets/mod.rs): decode the managed picture `name`
    /// before a node shows it, at `size` (CSS pixels; `None`: its full
    /// size), with the lowest priority: it waits while the cache is half
    /// full, and it is dropped first when the cache is over its budget.
    pub(crate) fn warm_decode(&mut self, name: &str, size: Option<(f32, f32)>) {
        let scale = if self.frame.pixel_scale > 0.0 { self.frame.pixel_scale } else { 1.0 };
        let side = |v: f32| if v < 0.5 { 0 } else { bucket(v * scale) };
        let want = match size {
            Some((w, h)) if w >= 0.5 || h >= 0.5 => (side(w), side(h)),
            _ => FULL,
        };
        let Some(e) = self.loader.cache.entries.get_mut(name) else { return };
        if e.failed {
            return;
        }
        // (a node that showed it asked for a size: the larger one wins)
        e.want = if e.alive == 0 { want } else if e.want == FULL || want == FULL { FULL } else { (e.want.0.max(want.0), e.want.1.max(want.1)) };
        e.warm = true;
        if Cache::needs_decode(e) && e.job_want.is_none() && !e.fetching {
            self.request_decode(name);
            self.hold_far_decodes();
            self.loader.poke();
        }
    }

    /// Start or move the decode of `name` for the size and priority its
    /// entry asks for now.
    fn request_decode(&mut self, name: &str) {
        let loader = &mut self.loader;
        let c = &mut loader.cache;
        let preview = c.preview_size;
        let half_full = c.stats.bytes.saturating_mul(2) >= c.budget;
        let Some(e) = c.entries.get_mut(name) else { return };
        let target = (e.want != FULL).then_some(e.want);
        if let Some(job) = e.job_want {
            // a decode of at least this size is on its way: only move it
            let covers = job == FULL || target.is_some_and(|t| job.0 >= t.0 && job.1 >= t.1);
            if covers && !e.stale {
                let prio = e.prio;
                loader.set_priority(name, prio);
                return;
            }
            e.job_want = None;
            loader.cancel(name);
        }
        let Some(e) = loader.cache.entries.get_mut(name) else { return };
        e.stale = false;
        let (prio, max_pixels) = (e.prio, e.max_pixels);
        let job = crate::images::Job { priority: prio, target, max_pixels, preview };
        match e.origin.clone() {
            Origin::Asset(src, path) => {
                e.job_want = Some(e.want);
                loader.submit(name, crate::images::Input::Asset(src, path), job);
            }
            Origin::Fetch { path, check } => {
                if let Some(bytes) = e.fetched.take() {
                    e.fetching = false;
                    e.job_want = Some(e.want);
                    loader.submit(name, crate::images::Input::Bytes(bytes), job);
                    return;
                }
                // (the network has no priorities: files far from the screen
                // are asked for only while the cache is less than half full)
                if e.fetching || (e.prio >= HELD && half_full && !e.warm) {
                    return;
                }
                e.fetching = true;
                match self.assets.fetch_with(&path, Waiter::Image(name.to_string()), check) {
                    Got::Now(b) => {
                        self.image_bytes_arrived(name, b);
                    }
                    Got::Later => {}
                    Got::Err(err) => self.image_failed(name, err),
                }
            }
        }
    }

    /// The file of a managed picture arrived from the assets (assets/mod.rs).
    /// Returns false when the cache does not manage `name`.
    pub(crate) fn image_bytes_arrived(&mut self, name: &str, bytes: Vec<u8>) -> bool {
        if !self.loader.cache.entries.contains_key(name) {
            return false;
        }
        // an `<img>` of an SVG file whose name does not say so: drawn as vectors
        if crate::assets::looks_like_svg(&bytes) {
            self.loader.cache.forget(name);
            let r = self.put_svg(name, &bytes);
            self.image_load_done(name, r, true);
            return true;
        }
        let wanted = self.wanted(name);
        let Some(e) = self.loader.cache.entries.get_mut(name) else { return false };
        e.fetched = Some(bytes);
        e.fetching = false;
        e.job_want = None;
        if !wanted {
            // its node has another `src` now: the file stays here, and a
            // node that shows it later decodes it (the pass asks)
            self.loader.cache.stats.cancelled += 1;
            return true;
        }
        self.request_decode(name);
        true
    }

    /// Does anyone want the managed picture `name` decoded: a node whose
    /// `src` it is, `warm_image` or `keep_image`?
    fn wanted(&self, name: &str) -> bool {
        let c = &self.loader.cache;
        c.entries.get(name).is_some_and(|e| e.warm) || c.kept.contains_key(name) || !self.nodes_showing(name).is_empty()
    }

    /// A managed picture could not be loaded.
    pub(crate) fn image_failed(&mut self, name: &str, err: String) {
        if let Some(e) = self.loader.cache.entries.get_mut(name) {
            e.fail();
            e.fetching = false;
        }
        self.frame.warn(format!("image '{name}': {err}"));
        self.cache_loaded(name);
        self.asset_image_done(name, Err(err));
    }

    /// A decode of a managed picture ended: count it, keep its preview.
    pub(crate) fn cache_decoded(&mut self, name: &str, size: Option<(u32, u32)>, natural: Option<(u32, u32)>, preview: Option<rf_image::ImageBuf>) {
        let c = &mut self.loader.cache;
        let Some(mut e) = c.entries.remove(name) else { return };
        c.uncount(&e);
        // (decoded again: the nodes that kept another picture meanwhile show it)
        if c.standing.remove(name)
            && let Some(id) = self.images.get(name).map(|i| i.id())
        {
            self.frame.picture_decoded(&self.ctx, name, id);
        }
        let c = &mut self.loader.cache;
        e.job_want = None;
        e.warm = false;
        match size {
            Some((w, h)) => {
                e.have = Have::Full(w, h);
                e.bytes = w as usize * h as usize * 4;
                e.natural = natural.or(Some((w, h)));
                if preview.is_some() {
                    e.preview = preview.map(Arc::new);
                }
                c.stats.bytes += e.bytes;
            }
            None => {
                e.have = Have::Animated;
                e.bytes = 0;
            }
        }
        // (decoded while no node shows it near the screen: out of use from now)
        if c.unused_after.is_some() && !c.near.contains(name) {
            let now = self.now();
            self.loader.cache.left.push_back((name.to_string(), now));
        }
        let c = &mut self.loader.cache;
        c.entries.insert(name.to_string(), e);
        c.dirty = true;
        self.cache_loaded(name);
        // (room for it is made once for all decodes of an update: `make_room`)
    }

    /// After the decodes that ended in an update: drop what was off screen
    /// longest (not what shows now) until the cache is within its budget.
    /// Once per update, not per picture: with a full cache each eviction
    /// looks at every picture.
    pub(crate) fn make_room(&mut self) {
        self.evict_images(self.loader.cache.pass);
        let s = &mut self.loader.cache.stats;
        s.peak_bytes = s.peak_bytes.max(s.bytes);
        self.hold_far_decodes();
    }

    /// Clear the `:loading` this cache set on the nodes of `name`.
    fn cache_loaded(&mut self, name: &str) {
        if self.loader.cache.loading.is_empty() {
            return;
        }
        let nodes: Vec<NodeId> = self.loader.cache.loading.iter().filter(|(_, n)| n.as_str() == name).map(|(&id, _)| id).collect();
        for id in nodes {
            self.loader.cache.loading.remove(&id);
            self.set_loading(id, false);
        }
    }

    /// Drop pictures, longest off screen first, until the cache is within
    /// its budget. Pictures seen in pass `pass` (on screen or near) stay.
    /// Pictures never seen on screen or near it (`Ui::warm_image`) go
    /// first; kept pictures (`Ui::keep_image`) go last, with a line in the
    /// log. Pictures of the same rank go in the order of their names, so
    /// the same pictures go in every run (the order of the map is random).
    fn evict_images(&mut self, pass: u64) {
        let c = &mut self.loader.cache;
        if c.stats.bytes <= c.budget {
            return;
        }
        let kept = &c.kept;
        let mut old: Vec<((bool, u64), &str, usize)> = c.entries.iter().filter(|(_, e)| matches!(e.have, Have::Full(..)) && (e.seen < pass || e.seen == 0)).map(|(n, e)| ((kept.contains_key(n.as_str()), e.seen), n.as_str(), e.bytes)).collect();
        rf_util::sort::sort_by(&mut old, |a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        let mut drop = Vec::new();
        let mut bytes = c.stats.bytes;
        for ((is_kept, _), name, size) in old {
            if bytes <= c.budget {
                break;
            }
            bytes -= size;
            drop.push((name.to_string(), is_kept));
        }
        let budget = c.budget;
        for (name, is_kept) in drop {
            if is_kept {
                self.frame.warn(format!("image '{name}': kept (keep_image), but dropped: the image cache is over its budget of {} MiB", budget >> 20));
            }
            self.evict_image(&name);
        }
        // nodes that still show :loading for a dropped picture keep it
        self.hold_far_decodes();
    }

    /// Replace a decoded picture with its preview (or nothing).
    fn evict_image(&mut self, name: &str) {
        let c = &mut self.loader.cache;
        let Some(mut e) = c.entries.remove(name) else { return };
        c.uncount(&e);
        c.stats.evictions += 1;
        c.standing.insert(name.to_string());
        let natural = e.natural.unwrap_or((1, 1));
        match e.preview.clone().filter(|_| c.preview_size > 0) {
            Some(p) => {
                e.have = Have::Preview;
                e.bytes = p.pixels().len() * 4;
                c.stats.preview_bytes += e.bytes;
                c.entries.insert(name.to_string(), e);
                self.store_sized(name, p.width(), p.height(), p.pixels().to_vec(), natural);
            }
            None => {
                e.have = Have::Nothing;
                e.bytes = 0;
                c.entries.insert(name.to_string(), e);
                // a clear pixel keeps the natural size, so the layout stays
                self.store_sized(name, 1, 1, vec![0], natural);
            }
        }
    }

    /// Hold the decodes far from the screen while the cache is half full.
    fn hold_far_decodes(&mut self) {
        let c = &self.loader.cache;
        self.loader.set_fill(c.stats.bytes, c.budget / 2);
    }

    /// The file of a managed picture changed on disk (hot reload).
    pub(crate) fn image_file_changed(&mut self, name: &str) -> bool {
        let Some(e) = self.loader.cache.entries.get_mut(name) else { return false };
        e.stale = true;
        e.failed = false;
        if e.have == Have::Full(0, 0) {
            e.have = Have::Nothing;
        }
        self.loader.cache.dirty = true;
        // decode now if it shows, else when it comes near
        if e.seen == self.loader.cache.pass {
            self.request_decode(name);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gap 521: two scroll nodes that move together to other offsets give
    /// another key (html is node 1 and body node 4 in the port: 800 and
    /// 1600 on both gave the same number before).
    #[test]
    fn the_view_key_follows_two_nodes_that_scroll_together() {
        let mut ui = Ui::new();
        let (html, body) = (NodeId::new(1, 0), NodeId::new(4, 0));
        let mut keys = Vec::new();
        for y in [0.0, 800.0, 1600.0, 2400.0, 3200.0] {
            ui.input.scroll.insert(html, (0.0, y));
            ui.input.scroll.insert(body, (0.0, y));
            keys.push(ui.view_key());
        }
        for (i, a) in keys.iter().enumerate() {
            assert!(keys[i + 1..].iter().all(|b| a != b), "two views have the same key: {keys:x?}");
        }
        // the same view, the same key; one node moved, another key
        ui.input.scroll.insert(body, (0.0, 3200.0));
        assert_eq!(ui.view_key(), keys[4]);
        ui.input.scroll.insert(body, (0.0, 0.0));
        assert_ne!(ui.view_key(), keys[4]);
        // a node that was not there before counts too
        ui.input.scroll.insert(NodeId::new(9, 0), (0.0, 0.0));
        assert_ne!(ui.view_key(), keys[4]);
    }

    #[test]
    fn buckets_round_up_in_steps() {
        assert_eq!(bucket(0.0), 0);
        assert_eq!(bucket(1.0), 16);
        assert_eq!(bucket(100.0), 112);
        assert_eq!(bucket(150.0), 160);
        assert_eq!(bucket(200.0), 224);
        assert_eq!(bucket(300.0), 320);
        assert_eq!(bucket(1000.0), 1024);
        for v in [5.0, 77.0, 129.5, 640.0, 3001.0] {
            let b = bucket(v) as f32;
            assert!(b >= v && b <= v * 1.25 + 16.0, "{v} -> {b}");
        }
    }
}
