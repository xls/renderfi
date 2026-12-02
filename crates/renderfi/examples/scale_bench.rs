//! How the cost of a scroll frame grows with the length of a page: a news
//! feed of N cards with pictures, as a React port makes it with the HTML
//! preset, on a phone (390 x 844 CSS pixels).
//!
//!   cargo run --release -p renderfi --example scale_bench
//!   RF_SCALE_N=10,200 cargo run --release -p renderfi --example scale_bench   # some lengths only
//!   RF_SCALE_DENSITY=2 ...                                                    # 2 device pixels per CSS pixel (3 by default)
//!   RF_SCALE_DOC=1 ...                                                        # the document scrolls, not a box in it
//!   RF_SCALE_FRAMES=600 ...                                                   # frames of flinging per length
//!   RF_SCALE_ZONES=1 ...                                                      # the trace zones per frame
//!   RF_SCALE_ALLOCS=1 ...                                                     # who allocates (slow)
//!   RF_SCALE_TOUCH=1 ...                                                      # a class on one node changes in every frame
//!   RF_SCALE_PAGE=path/to/page.html ...                                       # another page (its pictures are not made)
//!
//! Each card is a rounded box with `overflow: hidden`, an `<img>` with
//! `object-fit: cover` (a JPEG of 480 x 320 pixels, made here, one file
//! per card), a title, a deck clamped to two lines and a chip. The feed
//! is a scroll container between a top bar and a tab bar (or, with
//! `RF_SCALE_DOC=1`, the document scrolls, under a sticky top bar and a
//! fixed tab bar).
//!
//! A finger flings the feed at 120 Hz: it drags for 6 frames, lets go, and
//! the fling runs until it stops; then the next fling, down to the end and
//! back up. The pictures decode on worker threads, as in an app. First the
//! whole feed is flung through once (the decodes start), then the frames
//! are measured.
//!
//! For each length it prints per frame: the update (median, 95th
//! percentile, worst) and its parts (styles, layout, text, the rest), the
//! display list and the GPU build, and counted work: nodes styled,
//! matched, laid out, sizes measured, texts shaped, nodes painted,
//! commands, glyphs, allocations, decodes and evictions of the image
//! cache. A scroll frame should cost the same for 10 cards and for 400:
//! compare the counts first, they do not depend on the machine.

use renderfi::{AssetSource, Input, ScrollPhase, ScrollSource, Ui};
use rf_util::time::Instant;
use std::alloc::{GlobalAlloc, Layout, System};
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static TRACE: AtomicBool = AtomicBool::new(false);
static SITES: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
thread_local! {
    static INSIDE: Cell<bool> = const { Cell::new(false) };
    /// Only the allocations of the UI thread count (not the decoders').
    static UI_THREAD: Cell<bool> = const { Cell::new(false) };
}

fn count() {
    if !UI_THREAD.with(|t| t.get()) {
        return;
    }
    ALLOCS.fetch_add(1, Ordering::Relaxed);
    if TRACE.load(Ordering::Relaxed) && !INSIDE.replace(true) {
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        let skip = ["backtrace", "Counting", "scale_bench::count", "alloc::", "__rust", "__rustc", "hashbrown::", "core::ops", "<alloc::", "std::collections", "core::iter", "<core::", "core::ptr", "core::option", "core::result"];
        let names = trace.lines().filter_map(|l| l.trim_start().split_once(": ")).filter(|(n, _)| n.parse::<u32>().is_ok()).map(|(_, name)| name);
        let site: Vec<&str> = names.skip_while(|n| skip.iter().any(|s| n.contains(s))).take(3).collect();
        let mut sites = SITES.lock().unwrap();
        *sites.get_or_insert_with(HashMap::new).entry(site.join("  <  ")).or_insert(0) += 1;
        drop(sites);
        INSIDE.set(false);
    }
}

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// The CSS of the feed. `doc`: the document scrolls.
fn style(doc: bool) -> String {
    let frame = if doc {
        ".app { display: flex; flex-direction: column; padding-bottom: 64px }
         .top { position: sticky; top: 0; z-index: 2 }
         .tabs { position: fixed; left: 0; right: 0; bottom: 0; z-index: 2 }
         .feed { display: flex; flex-direction: column; gap: 14px; padding: 12px }"
    } else {
        ".app { display: flex; flex-direction: column; height: 100vh }
         .feed { flex: 1; min-height: 0; overflow-y: auto; display: flex; flex-direction: column; gap: 14px; padding: 12px }"
    };
    format!(
        r#"
:root {{ --bg: #0d0f14; --panel: #1b1f2a; --ink: #eef1f6; --muted: #9aa3b2; --hot: #e5484d; --radius: 16px }}
body {{ margin: 0; font: 15px/1.4 sans-serif; color: var(--ink); background-color: var(--bg) }}
{frame}
.top {{ display: flex; align-items: center; gap: 8px; height: 56px; padding: 0 16px; background-color: var(--bg); border-bottom: 1px solid #252a36 }}
.top h1 {{ margin: 0; font-size: 22px; flex: 1 }}
.top h1.lit {{ color: var(--hot) }}
.tabs {{ display: flex; justify-content: space-around; align-items: center; height: 64px; background-color: var(--panel); border-top: 1px solid #252a36 }}
.tab {{ color: var(--muted); font-size: 12px }}
.tab.on {{ color: var(--ink) }}
.card {{ position: relative; flex: none; display: flex; flex-direction: column; border-radius: var(--radius); overflow: hidden; background-color: var(--panel); box-shadow: 0 2px 8px rgb(0 0 0 / 0.4) }}
.card img {{ display: block; width: 100%; aspect-ratio: 3 / 2; object-fit: cover; background-color: #2a3040 }}
.card .body {{ display: flex; flex-direction: column; gap: 6px; padding: 12px 14px 14px }}
.card h3 {{ margin: 0; font-size: 18px; line-height: 1.25 }}
.card p {{ margin: 0; color: var(--muted); display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden }}
.chip {{ align-self: flex-start; padding: 2px 10px; border-radius: 999px; font-size: 12px; font-weight: bold; background-color: var(--hot); color: white }}
.chip.calm {{ background-color: #2f6fed }}
.age {{ position: absolute; top: 10px; right: 10px; z-index: 1; padding: 2px 8px; border-radius: 8px; font-size: 12px; background-color: rgb(0 0 0 / 0.6); color: white }}
.card:hover {{ outline: 2px solid #3d4558 }}
"#
    )
}

/// The page: a top bar, the feed of `n` cards and a tab bar.
fn page(n: usize, doc: bool) -> String {
    let mut s = String::with_capacity(n * 600 + 4000);
    s.push_str("<!DOCTYPE html>\n<link rel=\"preset\" href=\"html\">\n<html><head><style>");
    s.push_str(&style(doc));
    s.push_str("</style></head><body><div class=\"app\"><header class=\"top\"><h1 id=\"title\">News</h1><span class=\"tab\">Following</span></header>\n<main id=\"feed\" class=\"feed\">\n");
    let shows = ["Love Island", "The Traitors", "Survivor", "Big Brother", "Married at First Sight", "The Bachelor"];
    for i in 0..n {
        let show = shows[i % shows.len()];
        let (chip, calm) = if i % 3 == 0 { ("On air", "") } else { ("New", " calm") };
        s.push_str(&format!(
            "<article class=\"card\" id=\"c{i}\"><img src=\"p/{i}.jpg\" alt=\"\"><span class=\"age\">{}h</span><div class=\"body\"><h3>{show}: what happened in episode {} of the season</h3>\
             <p>The islanders woke up to a text, and by the end of the night two couples were gone. Here is everything that went on, and what comes next week ({i}).</p>\
             <span class=\"chip{calm}\">{chip}</span></div></article>\n",
            i % 23 + 1,
            i % 40 + 1
        ));
    }
    s.push_str("</main><nav class=\"tabs\"><span class=\"tab\">Play</span><span class=\"tab on\">News</span><span class=\"tab\">Store</span><span class=\"tab\">Me</span></nav></div></body></html>");
    s
}

/// A photo-like picture (no sin or cos: the same bits everywhere).
fn picture(w: u32, h: u32, seed: u32) -> rf_image::ImageBuf {
    let px = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let ring = ((x as i64 - 200).pow(2) + (y as i64 - 150 - seed as i64 % 50).pow(2)) as u32 / 700 % 64;
            let r = (x * 200 / w + ring + seed * 37 % 50).min(255);
            let g = (y * 180 / h + 40).min(255);
            let b = if (x / 40 + y / 40 + seed).is_multiple_of(2) { 200 } else { 90 };
            0xFF00_0000 | (r << 16) | (g << 8) | b
        })
        .collect();
    rf_image::ImageBuf::new(w, h, px).unwrap()
}

/// Files in memory, shared by every length.
#[derive(Clone)]
struct Mem(Arc<HashMap<String, Vec<u8>>>);

impl AssetSource for Mem {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        self.0.get(path).map(|b| Cow::Borrowed(b.as_slice()))
    }
}

/// The counts of one frame, in the order of `COUNTS`.
const COUNTS: [&str; 12] = ["styled", "matched", "laid", "measured", "shaped", "painted", "reused", "cmds", "glyphs", "allocs", "decodes", "evicted"];

#[derive(Default)]
struct Sum {
    update: Vec<f64>,
    style: Vec<f64>,
    layout: Vec<f64>,
    text: Vec<f64>,
    list: Vec<f64>,
    gpu: Vec<f64>,
    counts: [u64; 12],
}

struct Bench {
    ui: Ui,
    gpu: rf_render::gpu::Builder,
    size: (f32, f32),
    scale: f32,
    time: f64,
    scroller: Option<renderfi::NodeId>,
    /// `RF_SCALE_TOUCH=1`: a class on the title of the top bar goes on and
    /// off in each frame (an app that writes a little in every frame).
    touch: Option<renderfi::NodeId>,
}

impl Bench {
    /// One frame at 120 Hz: the update, the display list and the GPU build.
    fn frame(&mut self, into: Option<&mut Sum>) {
        self.time += 1.0 / 120.0;
        self.ui.set_time(self.time);
        if let Some(n) = self.touch {
            let on = !self.ui.has_class(n, "lit");
            self.ui.set_class(n, "lit", on).unwrap();
        }
        let (w, h) = self.size;
        let image0 = self.ui.image_stats();
        let a0 = ALLOCS.load(Ordering::Relaxed);
        let text0 = self.ui.text_stats();
        let t = Instant::now();
        let stats = self.ui.update(w, h);
        let update = t.elapsed().as_nanos() as f64 / 1000.0;
        let text = self.ui.text_stats();
        let t = Instant::now();
        let (list, fonts) = self.ui.prepare_frame(w, h);
        let cmds = list.total_len();
        let list_us = t.elapsed().as_nanos() as f64 / 1000.0;
        let t = Instant::now();
        let s = self.scale;
        self.gpu.build(list, fonts, (w * s) as u32, (h * s) as u32, s);
        self.gpu.uploads_done();
        let gpu = t.elapsed().as_nanos() as f64 / 1000.0;
        let allocs = ALLOCS.load(Ordering::Relaxed) - a0;
        let paint = self.ui.stats();
        let Some(into) = into else { return };
        let image = self.ui.image_stats();
        into.update.push(update);
        into.style.push(stats.style_micros as f64);
        into.layout.push(stats.flex_micros as f64);
        into.text.push(stats.text_micros as f64);
        into.list.push(list_us);
        into.gpu.push(gpu);
        let add = [
            stats.styled as u64,
            stats.matched as u64,
            stats.laid_out as u64,
            stats.measured as u64,
            text.shaped - text0.shaped,
            paint.painted as u64,
            paint.reused as u64,
            cmds as u64,
            paint.glyphs as u64,
            allocs,
            image.decodes - image0.decodes,
            image.evictions - image0.evictions,
        ];
        for (c, a) in into.counts.iter_mut().zip(add) {
            *c += a;
        }
    }

    /// Fling the feed for `frames` frames: 6 frames of a finger dragging,
    /// then the fling until it stops; down to the end, then up.
    fn fling(&mut self, frames: usize, mut sum: Option<&mut Sum>, down: &mut bool) {
        let (x, y) = (self.size.0 / 2.0, self.size.1 / 2.0);
        self.ui.input(Input::PointerMove { x, y });
        let mut k = 0;
        while k < frames {
            let dir = if *down { 1.0 } else { -1.0 };
            let before = self.offset();
            self.ui.input(Input::ScrollPhase(ScrollPhase::Began));
            for _ in 0..6 {
                self.ui.input(Input::Scroll { dx: 0.0, dy: 30.0 * dir, source: ScrollSource::Touch });
                self.frame(sum.as_deref_mut());
                k += 1;
            }
            self.ui.input(Input::ScrollPhase(ScrollPhase::Ended));
            // the fling runs until it stops (or for 2 seconds)
            let mut last = self.offset();
            for _ in 0..240 {
                self.frame(sum.as_deref_mut());
                k += 1;
                let now = self.offset();
                if now == last {
                    break;
                }
                last = now;
            }
            if (self.offset() - before).abs() < 1.0 {
                *down = !*down; // at an end
            }
        }
    }

    /// The scroll offset of the feed (or of the document).
    fn offset(&mut self) -> f32 {
        if let Some(n) = self.scroller {
            return self.ui.scroll_offset(n).1;
        }
        let ui = &self.ui;
        self.scroller = ui.context().tree().iter().map(|n| n.id).find(|&id| ui.scroll_offset(id).1 > 0.0);
        self.scroller.map_or(0.0, |n| self.ui.scroll_offset(n).1)
    }
}

fn pct(v: &[f64], p: f64) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v.get(((v.len() as f64 - 1.0) * p).round() as usize).copied().unwrap_or(0.0)
}

thread_local! {
    static COLLECTOR: std::cell::RefCell<Option<rf_trace::Collector>> = const { std::cell::RefCell::new(None) };
}

/// `RF_SCALE_ZONES=1`: the time of each trace zone per frame, the longest first.
fn zones(frames: usize) {
    COLLECTOR.with_borrow_mut(|c| {
        let Some(collector) = c.as_mut() else { return };
        collector.collect();
        let capture = collector.capture();
        let mut total: Vec<(String, u64, u64)> = Vec::new();
        for zone in capture.threads.iter().flat_map(|t| t.rows.iter().flatten()) {
            let name = capture.name(zone.name);
            match total.iter_mut().find(|t| t.0 == name) {
                Some(t) => (t.1, t.2) = (t.1 + zone.duration(), t.2 + 1),
                None => total.push((name.to_string(), zone.duration(), 1)),
            }
        }
        total.sort_by_key(|t| std::cmp::Reverse(t.1));
        let line: Vec<String> = total.iter().take(16).map(|t| format!("{} {:.1} us (x{:.1})", t.0, t.1 as f64 / 1000.0 / frames as f64, t.2 as f64 / frames as f64)).collect();
        println!("        zones per frame: {}", line.join(", "));
        collector.clear();
    });
}

fn main() {
    UI_THREAD.set(true);
    let lengths: Vec<usize> = rf_util::env::text("RF_SCALE_N").map_or(vec![10, 50, 100, 200, 400], |t| t.split(',').filter_map(|n| n.trim().parse().ok()).collect());
    let density: f32 = rf_util::env::number("RF_SCALE_DENSITY").unwrap_or(3.0);
    let doc = rf_util::env::on("RF_SCALE_DOC");
    let frames: usize = rf_util::env::number("RF_SCALE_FRAMES").unwrap_or(480);
    let trace_allocs = rf_util::env::on("RF_SCALE_ALLOCS");
    let own_page = rf_util::env::text("RF_SCALE_PAGE");
    if rf_util::env::on("RF_SCALE_ZONES") {
        rf_trace::set_enabled(true);
        COLLECTOR.set(Some(rf_trace::Collector::new(60.0)));
    }
    let most = lengths.iter().copied().max().unwrap_or(0);
    let t = Instant::now();
    let files: HashMap<String, Vec<u8>> = (0..most).map(|i| (format!("p/{i}.jpg"), rf_image::jpeg::encode(&picture(480, 320, i as u32), 80).unwrap())).collect();
    let file_bytes: usize = files.values().map(Vec::len).sum();
    let files = Mem(Arc::new(files));
    println!(
        "a news feed at 390 x 844 CSS px, {density} device px per CSS px, {}; flung at 120 Hz for {frames} frames per length",
        if doc { "the document scrolls" } else { "a scroll container" }
    );
    println!("{most} JPEG files of 480 x 320 made in {:.0} ms ({} KB); times in microseconds; counts per frame\n", t.elapsed().as_secs_f64() * 1e3, file_bytes / 1024);
    print!("  {:>4} {:>6} | {:>7} {:>7} {:>7} | {:>6} {:>6} {:>6} {:>6} | {:>6} {:>6} |", "N", "nodes", "update", "p95", "worst", "style", "layout", "text", "rest", "list", "gpu");
    for c in COUNTS {
        print!(" {c:>8}");
    }
    println!();
    for &n in &lengths {
        let mut ui = Ui::new();
        ui.set_time(0.0);
        ui.set_assets(files.clone());
        ui.set_pixel_scale(density);
        let markup = match &own_page {
            Some(path) => std::fs::read_to_string(path).expect("the page"),
            None => page(n, doc),
        };
        let root = ui.load_markup(&markup).unwrap_or_else(|e| panic!("the page: {e:#?}"));
        ui.set_root(root).unwrap();
        let mut b = Bench { ui, gpu: rf_render::gpu::Builder::new(Default::default()), size: (390.0, 844.0), scale: density, time: 0.0, scroller: None, touch: None };
        for _ in 0..4 {
            b.frame(None);
        }
        if rf_util::env::on("RF_SCALE_TOUCH") {
            b.touch = b.ui.find("title");
        }
        let warnings = b.ui.take_warnings();
        for w in warnings.iter().take(5) {
            println!("    warning: {w}");
        }
        // once through the whole feed and back: the decodes start, the caches fill
        let mut down = true;
        let mut k = 0;
        while k < 20_000 {
            b.fling(60, None, &mut down);
            k += 60;
            if !down {
                break;
            }
        }
        // wait for the decodes that are on their way
        let end = Instant::now() + std::time::Duration::from_secs(10);
        while b.ui.image_stats().running + b.ui.image_stats().queued > 0 && Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(2));
            b.frame(None);
        }
        // (the zones of the frames before are not counted)
        COLLECTOR.with_borrow_mut(|c| {
            if let Some(c) = c.as_mut() {
                c.collect();
                c.clear();
            }
        });
        let mut sum = Sum::default();
        let nodes = b.ui.context().tree().iter().count();
        TRACE.store(trace_allocs, Ordering::Relaxed);
        b.fling(if trace_allocs { frames.min(60) } else { frames }, Some(&mut sum), &mut down);
        TRACE.store(false, Ordering::Relaxed);
        let rest: Vec<f64> = (0..sum.update.len()).map(|i| sum.update[i] - sum.style[i] - sum.layout[i] - sum.text[i]).collect();
        print!(
            "  {n:>4} {nodes:>6} | {:>7.0} {:>7.0} {:>7.0} | {:>6.0} {:>6.0} {:>6.0} {:>6.0} | {:>6.0} {:>6.0} |",
            pct(&sum.update, 0.5),
            pct(&sum.update, 0.95),
            pct(&sum.update, 1.0),
            pct(&sum.style, 0.5),
            pct(&sum.layout, 0.5),
            pct(&sum.text, 0.5),
            pct(&rest, 0.5),
            pct(&sum.list, 0.5),
            pct(&sum.gpu, 0.5)
        );
        let f = sum.update.len().max(1) as f64;
        for c in sum.counts {
            let per = c as f64 / f;
            if per >= 100.0 || per.fract() == 0.0 { print!(" {per:>8.0}") } else { print!(" {per:>8.1}") }
        }
        println!();
        zones(sum.update.len());
        if let Some(sites) = SITES.lock().unwrap().take() {
            let mut sites: Vec<(String, u64)> = sites.into_iter().collect();
            sites.sort_by_key(|s| std::cmp::Reverse(s.1));
            for (site, c) in sites.iter().take(14) {
                println!("        {:>7.1} allocations per frame: {site}", *c as f64 / f);
            }
        }
        let s = b.ui.image_stats();
        println!(
            "        pictures: {} managed, {} decoded, {} KB decoded pixels (peak {} KB, budget {} KB), {} KB all images on the CPU, {} decodes, {} evictions; per picture {} KB",
            s.images,
            s.decoded,
            s.bytes / 1024,
            s.peak_bytes / 1024,
            s.budget / 1024,
            s.all_bytes / 1024,
            s.decodes,
            s.evictions,
            s.bytes / s.decoded.max(1) / 1024
        );
    }
}
