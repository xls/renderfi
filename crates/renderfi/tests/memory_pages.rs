//! The memory of a page as a web app renders it (tests/common/web_page.rs):
//! cards that are alike share their styles, an idle frame allocates
//! nothing, and frames that replace rows do not let the heap grow.
//!
//!   cargo test --release -p renderfi --test memory_pages -- --nocapture
//!
//! One test, so that no other thread changes the allocator's counts.

#[path = "common/web_page.rs"]
mod web_page;

use renderfi::{Input, Ui};
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashSet;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};

/// Counts the allocations and the bytes in use.
struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);
static ALLOCS: AtomicU64 = AtomicU64::new(0);

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        LIVE.fetch_add(new_size as isize - layout.size() as isize, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Bytes per node of the page, with its text layouts.
const BUDGET: f64 = 2300.0;

const W: f32 = 1280.0;
const H: f32 = 800.0;

fn frame(ui: &mut Ui) {
    ui.update(W, H);
    let _ = ui.prepare_frame(W, H);
}

/// (bytes, items) of a category of `Ui::memory_usage`.
fn usage(ui: &Ui, category: &str) -> (u64, u64) {
    ui.memory_usage().get(category).map_or((0, 0), |e| (e.bytes, e.count))
}

/// The live heap and the nodes of a page of about `nodes` nodes after its
/// first frame.
fn loaded(nodes: usize) -> (isize, usize) {
    let before = LIVE.load(Ordering::Relaxed);
    let (src, row_count) = web_page::page(nodes);
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let root = ui.load_markup(&src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.set_list("rows", web_page::rows(row_count, 0));
    drop(src);
    frame(&mut ui);
    (LIVE.load(Ordering::Relaxed) - before, ui.context().tree().len())
}

#[test]
fn a_page_shares_its_styles_and_does_not_grow() {
    // ---- bytes per node: what 6,000 more nodes cost ----
    // (the difference of two pages, so that what a Ui has once does not count)
    let (small, big) = (loaded(2_000), loaded(8_000));
    let per_node = (big.0 - small.0) as f64 / (big.1 - small.1) as f64;
    println!("{} and {} nodes: {per_node:.0} bytes per node", small.1, big.1);
    assert!(per_node < BUDGET, "a node of the page costs {per_node:.0} bytes (budget {BUDGET})");

    let (src, row_count) = web_page::page(2_000);
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let root = ui.load_markup(&src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.set_list("rows", web_page::rows(row_count, 0));
    frame(&mut ui);

    // ---- cards that are alike share sheets, variables and styles ----
    // (each card sets `--accent` in its `style` attribute, one of six
    // colors, and has spans in flex rows, which get the display of a box)
    let ids: Vec<_> = ui.context().tree().iter().map(|n| n.id).collect();
    let styles: HashSet<usize> = ids.iter().filter_map(|&n| ui.layout(n)).map(|l| std::sync::Arc::as_ptr(&l.style) as usize).collect();
    let (sheets, vars) = (usage(&ui, "styles/cascade").1, usage(&ui, "styles/variables").1);
    println!("{} nodes: {} styles, {sheets} sheets, {vars} sets of variables", ids.len(), styles.len());
    assert!(ids.len() > 1_800, "the page has {} nodes", ids.len());
    assert!(styles.len() <= 160, "{} styles for {} nodes (budget 160)", styles.len(), ids.len());
    assert!(sheets <= 160, "{sheets} sheets (budget 160)");
    assert!(vars <= 12, "{vars} sets of variables (budget 12)");

    // ---- an idle frame allocates nothing ----
    for _ in 0..8 {
        frame(&mut ui);
    }
    let before = ALLOCS.load(Ordering::Relaxed);
    for _ in 0..50 {
        frame(&mut ui);
    }
    assert_eq!(ALLOCS.load(Ordering::Relaxed) - before, 0, "idle frames allocate");

    // ---- frames that replace rows and move the pointer: no growth ----
    let busy = |ui: &mut Ui, from: usize, n: usize| {
        for i in from..from + n {
            ui.set_list("rows", web_page::rows(row_count, i));
            let _ = ui.input(Input::PointerMove { x: 300.0 + (i % 40) as f32 * 20.0, y: 100.0 + (i % 23) as f32 * 25.0 });
            frame(ui);
        }
    };
    // (the first frames fill the caches and the tables)
    busy(&mut ui, 1, 300);
    let (live, cache) = (LIVE.load(Ordering::Relaxed), usage(&ui, "layout/cache").0);
    busy(&mut ui, 301, 1_000);
    let grew = LIVE.load(Ordering::Relaxed) - live;
    let cache_grew = usage(&ui, "layout/cache").0 as i64 - cache as i64;
    println!("1,000 frames: the heap grew {grew} bytes, the layout cache {cache_grew}");
    assert!(cache_grew < 256 * 1024, "the layout cache grew {cache_grew} bytes in 1,000 frames");
    assert!(grew < 1024 * 1024, "the heap grew {grew} bytes in 1,000 frames");
    drop(ui);

    // ---- rows with an inline svg icon: one picture, however many rows come and go ----
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let root = ui
        .load_markup(
            r##"<link rel="preset" href="html"><ul><repeat each={rows}><li>
            <svg viewBox="0 0 24 24" width="16" height="16"><path d="M2 2h20v20H2z"/></svg><span text={item.name}></span></li></repeat></ul>"##,
        )
        .unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    for i in 0..200 {
        ui.set_list("rows", web_page::rows(20, i));
        frame(&mut ui);
    }
    let (bytes, pictures) = usage(&ui, "images/vectors");
    println!("200 times 20 new rows with an svg icon: {pictures} pictures, {bytes} bytes");
    assert!(pictures <= 2, "{pictures} vector pictures are kept for the icon of 20 rows");
}
