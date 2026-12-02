//! What a page of new rows costs when it lands at the end of a feed
//! (tests/common/feed_page.rs): the allocations of the frame, from the
//! `splice_list` to the display list. A count, so it holds on any
//! machine. It has a limit per new node, and it must not grow with the
//! length of the list. The counts of the style work are in
//! src/feed_landing_tests.rs; the times are in docs/perf-log.md,
//! section 19.
//!
//!   cargo test --release -p renderfi --test feed_landing -- --nocapture

use renderfi::{Row, Ui, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "common/feed_page.rs"]
mod feed_page;

/// Counts the allocations (one test runs in this binary).
struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;

/// The rows that land.
const NEW: usize = 5;
/// Allocations per new node, for all of the frame.
const PER_NODE: f64 = 32.0;

/// (allocations of the frame of the landing, nodes that came)
fn landing(len: usize) -> (usize, usize) {
    let mut ui = feed_page::feed(len);
    let nodes = ui.stats().nodes;
    let before = ALLOCS.load(Ordering::Relaxed);
    feed_page::land(&mut ui, len, NEW);
    let allocs = ALLOCS.load(Ordering::Relaxed) - before;
    (allocs, ui.stats().nodes - nodes)
}

#[test]
fn new_rows_allocate_the_same_at_the_end_of_a_long_list() {
    let (short, nodes) = landing(12);
    let (long, long_nodes) = landing(96);
    println!("{NEW} rows, {nodes} nodes: {short} allocations after 12 rows ({:.1} per node), {long} after 96 rows", short as f64 / nodes as f64);
    assert_eq!(nodes, long_nodes, "the same rows land");
    assert!(short as f64 <= PER_NODE * nodes as f64, "{short} allocations for {nodes} new nodes: over {PER_NODE} per node");
    // (not the same to the last one: a list that grows doubles its room at another moment)
    assert!((long as f64 - short as f64).abs() <= 0.03 * short as f64, "{short} allocations after 12 rows, {long} after 96: the list's length counts");
}
