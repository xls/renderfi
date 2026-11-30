//! What a list of 100 000 rows costs: a virtual `repeat` (rows of one
//! height with `item-size`, rows of many heights with `virtual`) against
//! 100 000 real rows with `content-visibility: auto` (and against plain
//! rows, with `-- plain`).
//!
//!   cargo run --release -p renderfi --example virtual_bench
//!   cargo run --release -p renderfi --example virtual_bench -- 20000 plain
//!
//! For each form it prints: the first frame (set_list, update, display
//! list), a scroll step of 7 px (with the time of the call that makes its
//! display list, which also brings the update up to date when a row came
//! into view, and the nodes the list recorded) and a jump of 20 000 px (update and
//! display list), one row put in the middle of the list (splice_list),
//! one row taken out of it, the nodes in the tree and the live heap.
//! Nothing draws and no window opens.

use renderfi::{Row, Ui};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
use rf_util::time::Instant;

static LIVE: AtomicU64 = AtomicU64::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        LIVE.fetch_add(new_size as u64, Ordering::Relaxed);
        LIVE.fetch_sub(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const W: f32 = 800.0;
const H: f32 = 800.0;

/// A row: a title and a text of one to four lines.
const ROW: &str = r#"<box class="row"><text class="title">{item.title}</text><text>{item.text}</text></box>"#;

fn rows(n: usize, from: usize) -> Vec<Row> {
    (from..from + n).map(|i| Row::new(format!("r{i}")).with("title", format!("Row {i}")).with("text", "word ".repeat(4 + (i * 7919) % 40))).collect()
}

fn page(form: &str) -> String {
    let repeat = match form {
        "item-size" => format!(r#"<repeat id="list" each={{rows}} item-size="40">{ROW}</repeat>"#),
        "virtual" => format!(r#"<repeat id="list" each={{rows}} virtual estimate-size="40">{ROW}</repeat>"#),
        _ => format!(r#"<repeat id="list" each={{rows}} style="flex-direction: column">{ROW}</repeat>"#),
    };
    let rule = match form {
        "content-visibility" => ".row { content-visibility: auto; contain-intrinsic-size: auto 40px }",
        "item-size" => ".row { overflow: hidden }",
        _ => "",
    };
    format!(
        r#"<box style="flex-direction: column; width: 600; height: 700">
             <style>.row {{ flex-direction: column; padding: 4 8; flex-shrink: 0 }} {rule}</style>
             <box id="scroller" style="flex-direction: column; flex-grow: 1; overflow: scroll">{repeat}</box>
           </box>"#
    )
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn bench(form: &str, n: usize) {
    let heap0 = LIVE.load(Ordering::Relaxed);
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(&page(form)).unwrap();
    ui.set_root(root).unwrap();
    let list = rows(n, 0);
    let t = Instant::now();
    ui.set_list("rows", list);
    ui.update(W, H);
    ui.display_list();
    let first = ms(t);
    let scroller = ui.find("scroller").unwrap();
    // settle the first measures
    for _ in 0..3 {
        ui.update(W, H);
    }
    // small scroll steps
    let steps = 300;
    let (mut list_ms, mut painted) = (0.0, 0);
    let t = Instant::now();
    for i in 0..steps {
        ui.set_scroll_offset(scroller, 0.0, 50_000.0 + i as f32 * 7.0);
        ui.update(W, H);
        let tl = Instant::now();
        ui.display_list();
        list_ms += ms(tl);
        painted += ui.stats().painted;
    }
    let step = ms(t) / steps as f64;
    let (list_us, painted) = (list_ms * 1000.0 / steps as f64, painted as f64 / steps as f64);
    // jumps
    let jumps = 50;
    let t = Instant::now();
    for i in 0..jumps {
        ui.set_scroll_offset(scroller, 0.0, 100_000.0 + i as f32 * 20_000.0);
        ui.update(W, H);
        ui.display_list();
    }
    let jump = ms(t) / jumps as f64;
    // a row put in the middle, and taken out again
    let t = Instant::now();
    ui.splice_list("rows", n / 2, 0, rows(1, n + 1));
    ui.update(W, H);
    ui.display_list();
    let insert = ms(t);
    let t = Instant::now();
    ui.splice_list("rows", n / 2, 1, Vec::new());
    ui.update(W, H);
    ui.display_list();
    let remove = ms(t);
    let nodes = ui.context().tree().len();
    let heap = LIVE.load(Ordering::Relaxed).saturating_sub(heap0);
    println!("| {form} | {first:.1} ms | {step:.3} ms ({list_us:.1} µs, {painted:.0} nodes) | {jump:.2} ms | {insert:.2} ms | {remove:.2} ms | {nodes} | {:.1} MB |", heap as f64 / 1_048_576.0);
    drop(ui);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let n = args.iter().find_map(|a| a.parse().ok()).unwrap_or(100_000);
    let mut forms = vec!["item-size", "virtual", "content-visibility"];
    if args.iter().any(|a| a == "plain") {
        forms.push("plain");
    }
    println!("{n} rows, a view of 700 px, release; per step: update and display list\n");
    println!("| form | first frame | scroll step 7 px (`display_list()`, nodes recorded) | jump 20 000 px | insert in the middle | remove in the middle | nodes | heap |");
    println!("|---|---|---|---|---|---|---|---|");
    for f in forms {
        bench(f, n);
    }
}
