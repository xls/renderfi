//! The memory of a big HTML page: bytes per node, what holds them, the
//! allocations of idle and common frames, and what grows over many frames.
//!
//!   cargo run --release -p renderfi --example memory_pages              # 3,000 and 30,000 nodes
//!   cargo run --release -p renderfi --example memory_pages -- 3000      # one size
//!   cargo run --release -p renderfi --example memory_pages -- sizes     # only the sizes of the structs
//!
//! The page is what a React app renders with the HTML preset: a header, a
//! side bar, a grid of cards (divs and spans, flex and grid, `style`
//! attributes with `var()`, an inline svg icon in each card) and a list
//! made by `<repeat>`. The numbers are counted by the allocator (live
//! bytes, allocations), so they do not depend on how busy the machine is.
//! The resident numbers (`VmRSS`, `VmHWM`) come from `/proc/self/status`.
//! Nothing is shown: there is no window.

use renderfi::{Input, NodeId, Ui};
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Counts allocations and the live heap bytes (and their peak).
struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grow(n: usize) {
    let live = LIVE.fetch_add(n, Ordering::Relaxed) + n;
    PEAK.fetch_max(live, Ordering::Relaxed);
}

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        grow(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        grow(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        if new_size > layout.size() {
            grow(new_size - layout.size());
        } else {
            LIVE.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn live() -> usize {
    LIVE.load(Ordering::Relaxed)
}

fn allocs() -> u64 {
    ALLOCS.load(Ordering::Relaxed)
}

const W: f32 = 1280.0;
const H: f32 = 800.0;

#[path = "../tests/common/web_page.rs"]
mod web_page;
use web_page::{page, rows};

/// `VmRSS` and `VmHWM` of this process in KB.
fn resident() -> (usize, usize) {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| text.lines().find(|l| l.starts_with(name)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse().ok()).unwrap_or(0);
    (field("VmRSS:"), field("VmHWM:"))
}

fn node_ids(ui: &Ui) -> Vec<NodeId> {
    ui.context().tree().iter().map(|n| n.id).collect()
}

/// One frame as an app runs it: update, the display list, the GPU builder.
fn frame(ui: &mut Ui, gpu: &mut rf_render::gpu::Builder) {
    ui.update(W, H);
    let (list, fonts) = ui.prepare_frame(W, H);
    gpu.build(list, fonts, W as u32, H as u32, 1.0);
    gpu.uploads_done();
}

/// Allocations and the change of live bytes per frame over `n` frames;
/// `change` runs before each frame. The frames run twice: the second time
/// is counted.
fn frames(ui: &mut Ui, gpu: &mut rf_render::gpu::Builder, n: usize, mut change: impl FnMut(&mut Ui, usize)) -> (f64, f64) {
    // (the same frames once before: they fill the buffers and the caches
    // that are then used again)
    for i in 0..n {
        change(ui, i);
        frame(ui, gpu);
    }
    let (a, l) = (allocs(), live());
    for i in 0..n {
        change(ui, i);
        frame(ui, gpu);
    }
    ((allocs() - a) as f64 / n as f64, (live() as f64 - l as f64) / n as f64)
}

fn sizes() {
    println!("sizes of the structs (bytes):");
    println!("  Node {}", size_of::<rf_core::Node>());
    println!("  Value {}", size_of::<rf_core::Value>());
    println!("  NodeLayout {}  (Option<NodeLayout> {})", size_of::<renderfi::NodeLayout>(), size_of::<Option<renderfi::NodeLayout>>());
    println!("  ComputedStyle {}", size_of::<rf_core::style::ComputedStyle>());
    println!("  layout Style {}", size_of::<rf_layout::Style>());
    println!("  TextLayout {}", size_of::<rf_text::TextLayout>());
    println!("  display list Cmd {}", size_of::<rf_render::Cmd>());
}

fn run(nodes: usize) {
    let (src, row_count) = page(nodes);
    let l0 = live();
    PEAK.store(l0, Ordering::Relaxed);
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let mut gpu = rf_render::gpu::Builder::new(Default::default());
    let l_ui = live();
    let root = ui.load_markup(&src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.set_list("rows", rows(row_count, 0));
    ui.update(W, H);
    let warnings = ui.take_warnings();
    let count = node_ids(&ui).len();
    let l_update = live();
    for _ in 0..4 {
        frame(&mut ui, &mut gpu);
    }
    let l_frame = live();
    let peak = PEAK.load(Ordering::Relaxed);
    let (rss, hwm) = resident();
    let per = |a: usize, b: usize| (b as f64 - a as f64) / count as f64;
    println!("\n=== a page of {count} nodes ({} KB of markup, {row_count} rows in the repeat list) ===", src.len() / 1024);
    if !warnings.is_empty() {
        println!("  {} warnings, the first: {}", warnings.len(), warnings[0]);
    }
    println!("  live heap: {:.2} MB after the first update, {:.2} MB after the first frames; peak {:.2} MB", (l_update - l0) as f64 / 1e6, (l_frame - l0) as f64 / 1e6, (peak - l0) as f64 / 1e6);
    println!("  an empty Ui: {:.0} KB", (l_ui - l0) as f64 / 1024.0);
    println!("  bytes per node: {:.0} after the update, {:.0} with the display list and the GPU builder", per(l_ui, l_update), per(l_ui, l_frame));
    println!("  resident: {:.1} MB now, {:.1} MB at the peak (the whole process)", rss as f64 / 1024.0, hwm as f64 / 1024.0);

    // ---- what holds the bytes ----
    let usage = ui.memory_usage();
    let mut entries: Vec<_> = usage.entries.iter().filter(|e| e.bytes > 0).collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.bytes));
    println!("  Ui::memory_usage ({:.2} MB in all; bytes, per node, items):", usage.total() as f64 / 1e6);
    for e in entries {
        println!("    {:<28} {:>11} {:>7.1} {:>8}", e.category, e.bytes, e.bytes as f64 / count as f64, e.count);
    }

    // ---- styles and text layouts: how many are shared ----
    let ids = node_ids(&ui);
    let mut styles = HashSet::new();
    let mut texts = HashSet::new();
    let (mut with_layout, mut with_text) = (0, 0);
    for &id in &ids {
        if let Some(l) = ui.layout(id) {
            with_layout += 1;
            styles.insert(std::sync::Arc::as_ptr(&l.style) as usize);
            if let Some(t) = &l.text {
                with_text += 1;
                texts.insert(std::sync::Arc::as_ptr(t) as usize);
            }
        }
    }
    println!("  styles: {} for {with_layout} boxes ({:.1} boxes share one); text layouts: {} for {with_text} text boxes", styles.len(), with_layout as f64 / styles.len().max(1) as f64, texts.len());
    let t = ui.text_stats();
    println!("  text cache: {} entries, {:.2} MB", t.entries, t.bytes as f64 / 1e6);

    // ---- frames ----
    let (a, l) = frames(&mut ui, &mut gpu, 100, |_, _| {});
    println!("  idle frames: {a:.2} allocations and {l:+.1} bytes per frame");
    let (a, l) = frames(&mut ui, &mut gpu, 100, |ui, i| {
        let _ = ui.input(Input::PointerMove { x: 300.0 + (i % 40) as f32 * 20.0, y: 100.0 + (i % 23) as f32 * 25.0 });
    });
    println!("  the pointer moves over the cards: {a:.1} allocations and {l:+.1} bytes per frame");
    let title = ids.iter().copied().find(|&n| ui.context().node(n).is_some_and(|n| n.get_set(ui.context().lookup_atom("class").unwrap()).and_then(|v| v.as_str()) == Some("title")));
    if let Some(title) = title {
        let text = ui.context().node(title).unwrap().children.first().copied().unwrap_or(title);
        let (a, l) = frames(&mut ui, &mut gpu, 100, |ui, i| {
            let _ = ui.set(text, "text", format!("Changed {}", i % 2));
        });
        println!("  one text changes: {a:.1} allocations and {l:+.1} bytes per frame");
    }
    let (a, l) = frames(&mut ui, &mut gpu, 100, |ui, i| {
        let _ = ui.input(Input::Wheel { dx: 0.0, dy: if i % 20 < 10 { 60.0 } else { -60.0 } });
    });
    println!("  the page scrolls: {a:.1} allocations and {l:+.1} bytes per frame");

    // ---- growth: the rows of the list are replaced by new ones, again and again ----
    let small = row_count.min(200);
    ui.set_list("rows", rows(small, 1));
    for i in 0..100 {
        ui.set_list("rows", rows(small, 2 + i));
        frame(&mut ui, &mut gpu);
    }
    let (l1, n1, u1) = (live(), node_ids(&ui).len(), ui.memory_usage());
    for i in 0..1000 {
        ui.set_list("rows", rows(small, 200 + i));
        let _ = ui.input(Input::PointerMove { x: 300.0 + (i % 40) as f32 * 20.0, y: 100.0 + (i % 23) as f32 * 25.0 });
        frame(&mut ui, &mut gpu);
    }
    let (l2, n2, u2) = (live(), node_ids(&ui).len(), ui.memory_usage());
    println!("  1,000 frames, {small} rows replaced by new ones in each: live heap {:+} bytes ({:+.1} per frame), nodes {n1} to {n2}", l2 as i64 - l1 as i64, (l2 as f64 - l1 as f64) / 1000.0);
    for e in &u2.entries {
        let before = u1.get(&e.category).map_or(0, |b| b.bytes);
        if e.bytes > before + 4096 {
            println!("    grew: {:<28} {:+} bytes", e.category, e.bytes as i64 - before as i64);
        }
    }
    let (rss, hwm) = resident();
    println!("  resident at the end: {:.1} MB, peak {:.1} MB", rss as f64 / 1024.0, hwm as f64 / 1024.0);
    let before_drop = live();
    drop(gpu);
    drop(ui);
    println!("  freed with the Ui: {:.2} MB; still live: {} bytes", (before_drop - live()) as f64 / 1e6, live() as i64 - l0 as i64);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    sizes();
    if args.iter().any(|a| a == "sizes") {
        return;
    }
    let counts: Vec<usize> = args.iter().filter_map(|a| a.parse().ok()).collect();
    for nodes in if counts.is_empty() { vec![3_000, 30_000] } else { counts } {
        run(nodes);
    }
}
