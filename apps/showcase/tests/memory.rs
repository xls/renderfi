//! The memory of the showcase in its real window loop on the headless
//! platform: the heap with every demo opened in turn, what is left after
//! each round through all demos (a leak shows as growth from round to
//! round), and the allocations of the loop at rest.
//!
//!   cargo test --release -p showcase --test memory -- --nocapture
//!
//! One test, so that no other thread changes the allocator's counts.

use rf_app::{App as _, Flow};
use rf_platform as pf;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::time::Duration;

/// Counts the allocations and the bytes in use (and their peak).
struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);
static ALLOCS: AtomicU64 = AtomicU64::new(0);

fn grow(n: isize) {
    let live = LIVE.fetch_add(n, Ordering::Relaxed) + n;
    PEAK.fetch_max(live, Ordering::Relaxed);
}

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        grow(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        grow(new_size as isize - layout.size() as isize);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

const DISPLAY: Duration = Duration::from_micros(8333);

struct T {
    platform: pf::Platform,
    app: showcase::app::App,
}

impl T {
    fn new() -> T {
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(DISPLAY);
        let mut app = showcase::app::App::new();
        app.init(&mut platform).expect("a headless window");
        T { platform, app }
    }

    /// `n` display frames.
    fn run(&mut self, n: usize) {
        for _ in 0..n {
            self.platform.advance_clock(DISPLAY);
            assert_eq!(rf_app::turn(&mut self.app, &mut self.platform, Some(Duration::ZERO)), Flow::Continue);
        }
    }

    fn open(&mut self, i: usize) {
        let stage = &mut self.app.window().ui;
        stage.show.open(&mut stage.ui, i);
    }

    /// Every demo opened in turn, each for some frames; then the first one
    /// again, at rest.
    fn round(&mut self) {
        for i in 0..showcase::demos::DEMOS.len() {
            self.open(i);
            self.run(12);
        }
        self.open(0);
        self.run(240);
    }
}

/// `VmRSS` and `VmHWM` of this process in MB (0 where the system has no
/// such file).
fn resident() -> (f64, f64) {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| text.lines().find(|l| l.starts_with(name)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) / 1024.0;
    (field("VmRSS:"), field("VmHWM:"))
}

/// The categories of 256 KB and more, the biggest first.
fn print_usage(usage: &renderfi::mem::Usage) {
    let mut entries: Vec<_> = usage.entries.iter().filter(|e| e.bytes >= 256 * 1024).collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.bytes));
    for e in entries {
        println!("    {:<30} {:>10} bytes {:>7} items", e.category, e.bytes, e.count);
    }
}

#[test]
fn the_showcase_does_not_grow_from_round_to_round() {
    let live = || LIVE.load(Ordering::Relaxed);
    let mb = |b: isize| b as f64 / 1e6;
    let start = live();
    let mut t = T::new();
    t.run(240);
    let first = live();
    println!("the showcase with its first demo: {:.2} MB of heap, {} nodes; resident {:.1} MB", mb(first - start), t.app.window().ui.ui.context().tree().len(), resident().0);

    print_usage(&t.app.window().ui.ui.memory_usage());

    // ---- the loop at rest allocates next to nothing ----
    let before = ALLOCS.load(Ordering::Relaxed);
    t.run(120);
    let idle = ALLOCS.load(Ordering::Relaxed) - before;
    println!("120 turns at rest: {idle} allocations");

    // ---- rounds through all demos ----
    // The text layouts (`TextCache` in frame.rs) have a budget: two
    // generations of 8 MB. When the young one is full, the old one goes,
    // so once it was full the cache holds between 8 and 16 MB. The
    // showcase shapes some 8 MB of new text in a round (7,000 texts), so
    // the cache turns over once or twice a round, at a place that moves
    // from run to run (some text depends on time: the frame times of the
    // #perf line). After one round it may hold 8.5 MB, after the next
    // 16.5 MB: a step of 8 MB in the heap that comes once, in round 3, 4
    // or 5, and is no leak. So the test checks that the cache keeps to its
    // budget, and compares the heap without it. Everything else must not
    // grow. (The CPU renderer's line images are not in this heap: fatmap
    // allocates them in C.)
    const TEXT_CACHE_MAX: usize = 16 << 20;
    const RUNS_MAX: usize = 32 << 20;
    let bounded = |usage: &renderfi::mem::Usage| usage.get("text/layouts").map_or(0, |e| e.bytes as isize);
    let mut after = Vec::new();
    for round in 0..5 {
        t.round();
        let usage = t.app.window().ui.ui.memory_usage();
        let text = t.app.window().ui.ui.text_stats();
        let rest = live() - bounded(&usage);
        after.push(rest);
        println!("round {}: {:.2} MB of heap after it, {:.2} MB without the text cache, peak {:.2} MB; Ui::memory_usage {:.2} MB; resident {:.1} MB, peak {:.1} MB", round + 1, mb(live() - start), mb(rest - start), mb(PEAK.load(Ordering::Relaxed) - start), usage.total() as f64 / 1e6, resident().0, resident().1);
        println!("    the text cache: {:.2} MB in {} entries, {} texts shaped, {} entries dropped so far", text.bytes as f64 / 1e6, text.entries, text.shaped, text.evicted);
        print_usage(&usage);
        // (the text cache was full and turned over by the end of the
        // second round: what it holds from then on is between one and two
        // budgets; the line images of the CPU renderer keep to theirs too)
        assert!(round == 0 || text.evicted > 0, "the text cache did not get full in round {}: the rounds do not show its budget", round + 1);
        assert!(text.bytes <= TEXT_CACHE_MAX + (1 << 20), "the text cache holds {} bytes, over its two budgets", text.bytes);
        let runs = usage.get("text/glyph runs (cpu)").map_or(0, |e| e.bytes as usize);
        assert!(runs <= RUNS_MAX, "the CPU renderer's line images take {runs} bytes, over their budget");
    }
    // (the first round is a warm-up: the other caches fill in it)
    let grew = after[4] - after[1];
    println!("without the text cache, the heap after the fifth round is {grew} bytes above the second ({} demos a round)", showcase::demos::DEMOS.len());
    assert!(grew < 4 << 20, "the heap grew {grew} bytes in three rounds through the demos, after a round to warm up (the text cache not counted)");
    // (five small ones per turn now: the headless platform's list of
    // windows, the add-ins' claims, one of the widgets)
    assert!(idle <= 8 * 120, "the loop at rest makes {idle} allocations in 120 turns");
}
