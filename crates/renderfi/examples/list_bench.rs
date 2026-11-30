//! What a changed label costs: a list of 1,000 rows whose labels change,
//! and a header with a frame counter next to a tagline that is cut.
//!
//!   cargo run --release -p renderfi --example list_bench
//!   cargo run --release -p renderfi --example list_bench -- header one     # some cases only
//!   RF_LIST_ROWS=10000 cargo run --release -p renderfi --example list_bench
//!
//! The cases (each frame changes text and nothing else):
//!
//! - `header`: the header of the showcase in a small window: a title, a
//!   tagline that ends in an ellipsis, and a label of fixed width whose
//!   text is new every frame (a frame rate);
//! - `one`: the label of one row is new every frame;
//! - `value`: the number of one row is new every frame (a text of fixed
//!   width in the row);
//! - `screen`: the labels of the 30 rows on the screen are new every frame;
//! - `all`: the labels of all rows are new every frame;
//! - `same`: the labels of the rows on the screen change between two texts
//!   (text that was shown before);
//! - `auto`: like `one`, in a list whose rows have no set height (the
//!   row's height comes from its label);
//! - `color`: the color of the icon of one row is new every frame;
//! - `hover`: the pointer moves from row to row (`.row:hover` changes the
//!   background);
//! - `move`: the icon of one row moves (a new `transform` every frame);
//! - `scroll`: the list scrolls by 40 pixels a frame;
//! - `chart`: a canvas in the header gets a new line of 200 points every
//!   frame (a live chart next to the list);
//! - `skip`: a list of ten times as many rows, plain and with
//!   `content-visibility: auto` on the rows: the first update, a frame
//!   that scrolls by 40 pixels, and a label that changes in a row out of
//!   view.
//!
//! For each case it prints the median time of the update (styles, layout,
//! text) and of the display list, the nodes the update styled and laid
//! out and the texts it shaped per frame, the nodes the display list
//! recorded and the kept pieces it used again, and the heap allocations
//! per frame of the update and of the display list. Nothing is shown:
//! there is no window.

use renderfi::{NodeId, Ui};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
use rf_util::time::Instant;

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);

// SAFETY: every call goes to the system allocator unchanged.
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
static GLOBAL: Counting = Counting;

const STYLE: &str = r#"
.shell { width: 100%; height: 100%; flex-direction: column; background-color: #1e1f22; color: #ddd; font-size: 13 }
.bar { flex-direction: row; align-items: center; gap: 10; padding: 6 10; flex-shrink: 0; background-color: #2b2d30 }
.title { font-weight: bold; flex-shrink: 0; white-space: nowrap }
.tagline { flex-shrink: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font-size: 11 }
.grow { flex-grow: 1; min-width: 0 }
.perf { font-size: 11; width: 240; flex-shrink: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
.list { flex-grow: 1; min-height: 0; flex-direction: column; overflow: scroll }
.row:hover { background-color: #2a3040 }
.chart { width: 200; height: 24; flex-shrink: 0 }
.row { flex-direction: row; align-items: center; gap: 8; height: 24; padding: 0 8; flex-shrink: 0 }
.auto .row { height: auto; padding: 4 8 }
.skip .row { content-visibility: auto; contain-intrinsic-size: auto 24px }
.icon { width: 14; height: 14; border-radius: 3; background-color: #6a9; flex-shrink: 0 }
.name { flex-grow: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
.num { width: 70; flex-shrink: 0; color: #aaa; white-space: nowrap; overflow: hidden }
"#;

fn markup(rows: usize, class: &str) -> String {
    let mut s = String::from(
        r#"<box class="shell"><box class="bar"><text class="title">renderfi Showcase</text><text class="tagline">CSS animations, effects, every widget and skinning. Edit the CSS below: it applies as you type.</text><box class="grow"/><text id="perf" class="perf">-</text></box>"#,
    );
    s.push_str(&format!(r#"<box id="list" class="list {class}">"#));
    for i in 0..rows {
        s.push_str(&format!(r#"<box class="row"><box class="icon"/><text class="name">Row {i} of the list</text><text class="num">{i}</text></box>"#));
    }
    s.push_str("</box></box>");
    s
}

struct Bench {
    ui: Ui,
    size: (f32, f32),
    perf: NodeId,
    list: NodeId,
    names: Vec<NodeId>,
    nums: Vec<NodeId>,
    icons: Vec<NodeId>,
    /// The time of the first update and of the first display list (ms).
    first: (f64, f64),
}

impl Bench {
    /// `class`: a class of the list ("", `auto` or `skip`, see the styles).
    fn new(rows: usize, size: (f32, f32), class: &str) -> Bench {
        let mut ui = Ui::with_threads(1);
        ui.set_time(0.0);
        ui.set_stylesheet("app", STYLE).unwrap();
        let root = ui.load_markup(&markup(rows, class)).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        let perf = ui.find("perf").unwrap();
        let list = ui.find("list").unwrap();
        let kids = |ui: &Ui, n: NodeId| ui.context().node(n).map(|n| n.children.clone()).unwrap_or_default();
        let (mut names, mut nums, mut icons) = (Vec::new(), Vec::new(), Vec::new());
        for row in kids(&ui, list) {
            let k = kids(&ui, row);
            icons.push(k[0]);
            names.push(k[1]);
            nums.push(k[2]);
        }
        let t = Instant::now();
        ui.update(size.0, size.1);
        let update = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        ui.prepare_frame(size.0, size.1);
        let mut b = Bench { ui, size, perf, list, names, nums, icons, first: (update, t.elapsed().as_secs_f64() * 1e3) };
        for _ in 0..4 {
            b.ui.update(size.0, size.1);
            b.ui.prepare_frame(size.0, size.1);
        }
        b
    }

    /// `frames` frames; `change` sets the texts of frame `k`.
    fn run(&mut self, name: &str, frames: usize, mut change: impl FnMut(&mut Bench, usize)) {
        let (w, h) = self.size;
        // (the first frames fill the caches of the case)
        for k in 0..8 {
            change(self, k);
            self.ui.update(w, h);
            self.ui.prepare_frame(w, h);
        }
        let (mut update, mut list, mut allocs, mut list_allocs) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let (mut styled, mut laid_out, mut shaped, mut painted, mut reused) = (0, 0, 0, 0, 0);
        for k in 8..8 + frames {
            change(self, k);
            let a = ALLOCS.load(Ordering::Relaxed);
            let t = Instant::now();
            let stats = self.ui.update(w, h);
            update.push(t.elapsed().as_nanos() as f64 / 1000.0);
            allocs.push((ALLOCS.load(Ordering::Relaxed) - a) as f64);
            let a = ALLOCS.load(Ordering::Relaxed);
            let t = Instant::now();
            self.ui.prepare_frame(w, h);
            list.push(t.elapsed().as_nanos() as f64 / 1000.0);
            list_allocs.push((ALLOCS.load(Ordering::Relaxed) - a) as f64);
            styled += stats.styled;
            laid_out += stats.laid_out;
            shaped += stats.shaped;
            let s = self.ui.stats();
            painted += s.painted;
            reused += s.reused;
        }
        let n = frames as f64;
        println!(
            "  {name:<7} {:>9.1} {:>9.1} | {:>7.1} {:>7.1} {:>7.1} | {:>8.1} {:>7.1} {:>7.1} | {:>7.0} {:>7.0}",
            median(&update),
            worst(&update),
            styled as f64 / n,
            laid_out as f64 / n,
            shaped as f64 / n,
            median(&list),
            painted as f64 / n,
            reused as f64 / n,
            median(&allocs),
            median(&list_allocs),
        );
    }
}

fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

fn worst(v: &[f64]) -> f64 {
    v.iter().copied().fold(0.0, f64::max)
}

fn main() {
    let only: Vec<String> = std::env::args().skip(1).collect();
    let wanted = |name: &str| only.is_empty() || only.iter().any(|o| o == name);
    let rows: usize = rf_util::env::number("RF_LIST_ROWS").unwrap_or(1000);
    let frames: usize = rf_util::env::number("RF_LIST_FRAMES").unwrap_or(400);
    let head = || {
        println!("  {:<7} {:>9} {:>9} | {:>7} {:>7} {:>7} | {:>8} {:>7} {:>7} | {:>7} {:>7}", "", "update us", "worst", "styled", "laid", "shaped", "list us", "painted", "reused", "allocs", "list al");
    };
    let set = |b: &mut Bench, n: NodeId, text: String| b.ui.set(n, "text", text).unwrap();

    if wanted("header") {
        // the showcase in a small window: the tagline is cut
        let mut b = Bench::new(rows, (700.0, 500.0), "");
        println!("\nheader in a small window (700 x 500), {} nodes", b.ui.context().tree().iter().count());
        head();
        b.run("header", frames, |b, k| {
            let perf = b.perf;
            set(b, perf, format!("{:>3} fps {:>5.1} ms  1 copy  {:>5} nodes", 200 + k % 40, 1.0 + (k % 17) as f32 * 0.1, 500 + k % 3));
        });
    }
    let list_cases = ["one", "value", "screen", "all", "same", "color", "hover", "move", "scroll", "chart"];
    let mut b = Bench::new(if list_cases.iter().any(|c| wanted(c)) { rows } else { 1 }, (1200.0, 800.0), "");
    if list_cases.iter().any(|c| wanted(c)) {
        println!("\nlist of {rows} rows, {} nodes, window 1200 x 800", b.ui.context().tree().iter().count());
        head();
    }
    if wanted("one") {
        b.run("one", frames, |b, k| {
            let n = b.names[5];
            set(b, n, format!("Row 5 of the list, frame {k}"));
        });
    }
    if wanted("value") {
        b.run("value", frames, |b, k| {
            let n = b.nums[5];
            set(b, n, format!("{}", k * 37 % 100_000));
        });
    }
    if wanted("screen") {
        b.run("screen", frames, |b, k| {
            for i in 0..30.min(b.names.len()) {
                let n = b.names[i];
                set(b, n, format!("Row {i} of the list, frame {k}"));
            }
        });
    }
    if wanted("all") {
        b.run("all", frames.min(100), |b, k| {
            for i in 0..b.names.len() {
                let n = b.names[i];
                set(b, n, format!("Row {i} of the list, frame {k}"));
            }
        });
    }
    if wanted("same") {
        b.run("same", frames, |b, k| {
            for i in 0..30.min(b.names.len()) {
                let n = b.names[i];
                set(b, n, format!("Row {i} of the list, state {}", k % 2));
            }
        });
    }
    if wanted("color") {
        b.run("color", frames, |b, k| {
            let n = b.icons[5];
            b.ui.set_style(n, &format!("background-color: #{:06x}", 0x406080 + (k % 64) * 0x010101)).unwrap();
        });
    }
    if wanted("hover") {
        b.run("hover", frames, |b, k| {
            // the list starts below the header; a row is 24 pixels high
            let y = 60.0 + (k % 20) as f32 * 24.0;
            b.ui.input(renderfi::Input::PointerMove { x: 300.0, y });
        });
        b.ui.input(renderfi::Input::PointerMove { x: -10.0, y: -10.0 });
    }
    if wanted("move") {
        b.run("move", frames, |b, k| {
            let n = b.icons[5];
            b.ui.set_style(n, &format!("transform: translate({}px, 0px)", k % 30)).unwrap();
        });
        let n = b.icons[5];
        b.ui.set_style(n, "").unwrap();
    }
    if wanted("scroll") {
        b.run("scroll", frames, |b, k| {
            let step = (k % 400) as f32;
            let y = if step < 200.0 { step * 40.0 } else { (400.0 - step) * 40.0 };
            let list = b.list;
            b.ui.set_scroll_offset(list, 0.0, y.min(20_000.0));
        });
        let list = b.list;
        b.ui.set_scroll_offset(list, 0.0, 0.0);
    }
    if wanted("chart") {
        // a canvas in the header, as the live charts of a dashboard
        let bar = b.ui.context().node(b.perf).and_then(|n| n.parent).unwrap();
        let c = b.ui.add(Some(bar), "canvas", "").unwrap();
        b.ui.set(c, "class", "chart").unwrap();
        b.ui.set(c, "src", "chart").unwrap();
        b.run("chart", frames, |b, k| {
            let mut d = renderfi::canvas::Drawing::new();
            d.move_to(0.0, 12.0);
            for i in 0..200 {
                let v = ((i + k) as f32 * 0.37).sin() * 10.0 + 12.0;
                d.line_to(i as f32, v);
            }
            d.stroke(0xFF60_C0FF, 1.5);
            b.ui.set_drawing("chart", &d);
        });
    }
    if wanted("auto") {
        let mut b = Bench::new(rows, (1200.0, 800.0), "auto");
        println!("\nlist of {rows} rows with no set height");
        head();
        b.run("auto", frames, |b, k| {
            let n = b.names[5];
            set(b, n, format!("Row 5 of the list, frame {k}"));
        });
    }
    if wanted("skip") {
        let many = rows * 10;
        for class in ["", "skip"] {
            let mut b = Bench::new(many, (1200.0, 800.0), class);
            println!("\nlist of {many} rows, {} nodes, {}: the first update {:.1} ms, the first display list {:.2} ms", b.ui.context().tree().iter().count(), if class.is_empty() { "plain rows" } else { "rows with content-visibility: auto" }, b.first.0, b.first.1);
            head();
            b.run("scroll", frames, |b, k| {
                // down and up again, 40 pixels a frame
                let step = (k % 400) as f32;
                let y = if step < 200.0 { step * 40.0 } else { (400.0 - step) * 40.0 };
                let list = b.list;
                b.ui.set_scroll_offset(list, 0.0, y);
            });
            b.ui.set_scroll_offset(b.list, 0.0, 0.0);
            b.run("far", frames, |b, k| {
                // a row far out of view
                let n = b.names[many / 2];
                set(b, n, format!("Row in the middle of the list, frame {k}"));
            });
        }
    }
}
