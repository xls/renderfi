//! Memory per node, counted by the allocator: everything a node costs
//! after an update (the node, its style and box, the layout cache, the
//! side tables), divided by the number of nodes. The budgets keep the
//! numbers from creeping back up.
//!
//!   cargo test --release -p renderfi --test memory -- --nocapture

use renderfi::{NodeId, Ui};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

/// Counts the bytes in use (only one test runs in this binary, so the
/// count is not mixed with other threads' work).
struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        LIVE.fetch_add(new_size as isize - layout.size() as isize, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

fn live() -> isize {
    LIVE.load(Ordering::Relaxed)
}

/// Nodes under the root at the end, and at the first count: with the
/// root, powers of two, so that tables that grow by doubling are full both
/// times and do not skew the numbers.
const N: usize = 16_383;
const QUARTER: usize = 4_095;

/// Bytes per node for `N` nodes made by `make` under one root, after the
/// first update. Measured as the growth from a quarter to all of the nodes, so
/// that what the UI has once (fonts, the root, tables of types) does not
/// count, and both counts are taken after an update.
fn per_node(css: &str, setup: impl Fn(&mut Ui), make: impl Fn(&mut Ui, NodeId)) -> f64 {
    let mut ui = Ui::with_threads(1);
    setup(&mut ui);
    ui.set_stylesheet("main", css).unwrap();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    let at = |ui: &mut Ui, count: usize| {
        while ui.context().node(root).unwrap().children.len() < count {
            make(ui, root);
        }
        ui.update(800.0, 600.0);
        // (side tables grow by doubling: shrink nothing, measure after both
        // updates the same way)
        live()
    };
    let quarter = at(&mut ui, QUARTER);
    let all = at(&mut ui, N);
    let bytes = (all - quarter) as f64 / (N - QUARTER) as f64;
    drop(ui);
    bytes
}

#[test]
fn bytes_per_node() {
    let css = ".cell { padding: 2; background-color: #202020 } .label { color: #ddd; font-size: 13 }";
    let plain = per_node(css, |_| {}, |ui, root| {
        let n = ui.add(Some(root), "box", "").unwrap();
        ui.set(n, "class", "cell").unwrap();
    });
    let text = per_node(css, |_| {}, |ui, root| {
        let n = ui.add_text(root, "a label", "").unwrap();
        ui.set(n, "class", "label").unwrap();
    });
    let widget = per_node(
        css,
        |ui| {
            rf_widgets::register(ui).unwrap();
            ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
        },
        |ui, root| {
            ui.add(Some(root), "checkbox", "").unwrap();
        },
    );
    println!("bytes per node: plain box {plain:.0}, text {text:.0}, checkbox {widget:.0}");
    // Before the work on memory: 1,516, 1,540 and 1,364 bytes. Now: about
    // 356, 612 and 324 (styles shared by Arc, rare fields boxed, a compact
    // layout cache, shared class strings).
    assert!(plain < 400.0, "a plain box costs {plain:.0} bytes (budget 400)");
    assert!(text < 700.0, "a text node costs {text:.0} bytes (budget 700)");
    assert!(widget < 400.0, "a checkbox costs {widget:.0} bytes (budget 400)");
    println!(
        "sizes: Node {}, NodeLayout {}, ComputedStyle {}, layout Style {}",
        std::mem::size_of::<rf_core::Node>(),
        std::mem::size_of::<renderfi::NodeLayout>(),
        std::mem::size_of::<rf_core::style::ComputedStyle>(),
        std::mem::size_of::<rf_layout::Style>(),
    );
}
