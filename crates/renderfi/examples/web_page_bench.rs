//! What the frames of a ported web page cost: a dashboard as a React app
//! makes it, with the HTML preset.
//!
//!   cargo run --release -p renderfi --example web_page_bench
//!   cargo run --release -p renderfi --example web_page_bench -- hover type      # some cases only
//!   RF_WEB_ROWS=600 cargo run --release -p renderfi --example web_page_bench    # a longer table
//!   RF_WEB_FEED=2000 ...                                                        # more rows in the repeat
//!   RF_WEB_FRAMES=400 ...                                                       # more frames per case
//!   RF_WEB_ZONES=1 ...                                                          # the trace zones per frame
//!   RF_WEB_ALLOCS=1 ...                                                         # who allocates, per case (slow)
//!   RF_WEB_SHAPES=1 ...                                                         # with page rules for the shapes of the svg icons
//!   RF_WEB_CSS=".card p a { text-decoration: none }" ...                        # more rules at the end of the sheet
//!   RF_WEB_PLAIN=1 ...                                                          # inline styles without var()
//!
//! The page has a sidebar of links with svg icons, a top bar with a search
//! field, a grid of cards (a heading, a paragraph with spans and a link,
//! buttons), a table of rows made of `div` and `span` (flex), and a feed
//! from a `<repeat>`. The sheet uses custom properties, `ch`, `calc()`,
//! `:hover`, `:nth-child`, child and sibling combinators. Inline styles
//! use `var()`. About 3,000 nodes with 150 rows.
//!
//! The cases:
//!
//! - `first`: the first update and the first display list;
//! - `idle`: a frame with no change (it must do nothing);
//! - `hover`: the pointer moves from row to row of the table;
//! - `type`: one character per frame in the search field;
//! - `resize`: the window gets wider by a pixel per frame;
//! - `scroll`: the content scrolls by 40 pixels a frame;
//! - `class`: a class on the root of the app goes on and off (rules with
//!   that class above change the padding of every row and card);
//! - `one`: a class on one row goes on and off;
//! - `field`: one field of one row of the feed changes;
//! - `push`: the feed gets a row at its end;
//! - `theme`: a class on `html` gives every custom property a new value;
//! - `inline`: the inline style of one badge gets a new value with `var()`;
//! - `font`: a font is added to the collection.
//!
//! For each case it prints the median and the worst time of the update,
//! the median time of the display list and of the GPU build, and counted
//! work per frame: nodes styled, nodes whose selectors were matched, nodes
//! laid out, sizes measured, texts shaped, text layouts made from shaped
//! text, nodes painted, kept pieces used again, and heap allocations.
//! The counts do not depend on what else the machine does: compare those
//! first. Nothing is shown: there is no window.

use renderfi::{Input, NodeId, Row, Ui};
use rf_util::time::Instant;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
/// `RF_WEB_ALLOCS=1`: the callers of each allocation are counted while a
/// case runs (slow: the times of such a run say nothing).
static TRACE: AtomicBool = AtomicBool::new(false);
static SITES: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
thread_local! {
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

fn count() {
    ALLOCS.fetch_add(1, Ordering::Relaxed);
    if TRACE.load(Ordering::Relaxed) && !INSIDE.replace(true) {
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        // the first callers that are not the allocator, the bench or a std collection
        let skip = ["backtrace", "Counting", "web_page_bench::count", "alloc::", "__rust", "__rustc", "hashbrown::", "core::ops", "<alloc::", "std::collections", "core::iter", "<core::", "core::ptr", "core::option", "core::result"];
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

const STYLE: &str = r#"
:root { --bg: #f6f7f9; --panel: #ffffff; --ink: #1c2330; --muted: #6b7686; --line: #e2e6ec; --accent: #3b6cf6; --good: #1a9a5b; --bad: #d1435b;
  --radius: 8px; --gap: 12px; --col: 96; --tag-0: #e8efff; --tag-1: #e6f6ee; --tag-2: #fdecef; --tag-3: #fff4dc }
html.dark { --bg: #14171c; --panel: #1c2128; --ink: #e6e9ee; --muted: #8b95a5; --line: #2b323c; --accent: #7aa2ff; --good: #4cc38a; --bad: #ff7b8e;
  --tag-0: #22304f; --tag-1: #1d3a2c; --tag-2: #47222a; --tag-3: #473a1a }
body { margin: 0; font: 14px sans-serif; color: var(--ink); background-color: var(--bg) }
.app { display: grid; grid-template-columns: 220px 1fr; height: 100vh }
.sidebar { display: flex; flex-direction: column; gap: var(--gap); padding: 16px 12px; background-color: var(--panel); border-right: 1px solid var(--line); overflow: hidden }
.brand { display: flex; align-items: center; gap: 8px; font-weight: bold; font-size: 16px }
.sidebar ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 2px }
.nav-item a { display: flex; align-items: center; gap: 8px; padding: 6px 8px; border-radius: 6px; color: var(--muted); text-decoration: none }
.nav-item a:hover { background-color: var(--bg); color: var(--ink) }
.nav-item.active a { background-color: var(--tag-0); color: var(--accent) }
.nav-item .count { margin-left: auto; font-size: 12px; padding: 0 6px; border-radius: 999px; background-color: var(--line) }
.icon { width: 16px; height: 16px; flex: none }
.main { display: flex; flex-direction: column; min-width: 0; min-height: 0 }
.topbar { display: flex; align-items: center; gap: var(--gap); padding: 10px 20px; border-bottom: 1px solid var(--line); background-color: var(--panel) }
.topbar h1 { font-size: 18px; margin: 0; flex: 1 }
.topbar input { width: 30ch; padding: 6px 10px; border: 1px solid var(--line); border-radius: 6px }
.btn { display: inline-flex; align-items: center; gap: 6px; padding: 6px 12px; border: 1px solid var(--line); border-radius: 6px; background-color: var(--panel); color: var(--ink); cursor: pointer }
.btn:hover { border-color: var(--accent) }
.btn.primary { background-color: var(--accent); color: white; border-color: transparent }
.btn.ghost { border-color: transparent; color: var(--muted) }
.content { flex: 1; min-height: 0; overflow: auto; padding: 20px; display: flex; flex-direction: column; gap: 20px }
.stats { display: grid; grid-template-columns: repeat(4, 1fr); gap: var(--gap) }
.stat { display: flex; flex-direction: column; gap: 4px; padding: 12px 16px; border: 1px solid var(--line); border-radius: var(--radius); background-color: var(--panel) }
.stat-label { color: var(--muted); font-size: 12px }
.stat-value { font-size: 22px }
.delta { font-size: 12px; width: fit-content; padding: 0 6px; border-radius: 4px }
.cards { display: grid; grid-template-columns: repeat(4, 1fr); gap: var(--gap) }
.card { display: flex; flex-direction: column; gap: 8px; padding: 14px; border: 1px solid var(--line); border-radius: var(--radius); background-color: var(--panel) }
.card > header { display: flex; align-items: center; gap: 8px }
.card > header h3 { margin: 0; font-size: 15px; flex: 1 }
.card p { margin: 0; color: var(--muted); max-width: 60ch; line-height: 1.5 }
.card p a { color: var(--accent) }
.card:hover { border-color: var(--accent) }
.card-foot { display: flex; align-items: center; gap: 8px }
.card-foot .meta { margin-left: auto; font-size: 12px; color: var(--muted) }
.badge { font-size: 11px; padding: 2px 8px; border-radius: 999px }
.table { display: flex; flex-direction: column; border: 1px solid var(--line); border-radius: var(--radius); background-color: var(--panel) }
.tr { display: flex; align-items: center; gap: var(--gap); padding: 8px 14px }
.tr + .tr { border-top: 1px solid var(--line) }
.tr:nth-child(even) { background-color: color-mix(in srgb, var(--bg) 50%, transparent) }
.tr:hover { background-color: var(--tag-0) }
.tr.picked { background-color: var(--tag-3) }
.tr.picked .name { font-weight: bold }
.td { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap }
.td.name { display: flex; align-items: center; gap: 8px; flex: 2 }
.td.num { flex: none; text-align: right; font-variant-numeric: tabular-nums }
.td.status { flex: none; width: 90px }
.pill { font-size: 12px; padding: 1px 8px; border-radius: 999px }
.pill.ok { background-color: var(--tag-1); color: var(--good) }
.pill.off { background-color: var(--tag-2); color: var(--bad) }
.icon-btn { flex: none; display: inline-flex; padding: 4px; border: 0; border-radius: 4px; background-color: transparent; color: var(--muted) }
.icon-btn:hover { background-color: var(--line) }
.feed { display: flex; flex-direction: column; gap: 6px }
.feed-item { display: flex; gap: 8px; padding: 6px 10px; border-radius: 6px; background-color: var(--panel) }
.feed-item .who { font-weight: bold }
.feed-item .what { color: var(--muted) }
.compact .tr { padding: 4px 14px }
.compact .card { padding: 8px; gap: 4px }
.compact .stat { padding: 6px 10px }
@media (max-width: 900px) { .cards { grid-template-columns: repeat(2, 1fr) } .stats { grid-template-columns: repeat(2, 1fr) } }
"#;

const ICONS: [&str; 4] = [
    r#"<svg class="icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M2 8 L8 2 L14 8 V14 H2 Z"/></svg>"#,
    r#"<svg class="icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><circle cx="8" cy="8" r="6"/><path d="M8 4 V8 L11 10"/></svg>"#,
    r#"<svg class="icon" viewBox="0 0 16 16" fill="currentColor"><rect x="2" y="2" width="5" height="5"/><rect x="9" y="2" width="5" height="5"/><rect x="2" y="9" width="5" height="5"/><rect x="9" y="9" width="5" height="5"/></svg>"#,
    r#"<svg class="icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M3 4 H13 M3 8 H13 M3 12 H9"/></svg>"#,
];

/// The markup of the page. `plain`: the inline styles have no `var()`
/// (`RF_WEB_PLAIN=1`), to see what `var()` in a style attribute costs.
fn page(rows: usize, plain: bool) -> String {
    let mut s = String::with_capacity(rows * 700 + 40_000);
    s.push_str("<!DOCTYPE html>\n<link rel=\"preset\" href=\"html\">\n<html id=\"html\"><head><style>");
    s.push_str(STYLE);
    s.push_str("</style></head><body><div id=\"app\" class=\"app\">\n<aside class=\"sidebar\"><div class=\"brand\">");
    s.push_str(ICONS[2]);
    s.push_str("<span>Acme Console</span></div><nav><ul>\n");
    let names = ["Overview", "Projects", "Deployments", "Domains", "Storage", "Functions", "Logs", "Analytics", "Billing", "Team", "Tokens", "Settings"];
    for i in 0..24 {
        let active = if i == 1 { " active" } else { "" };
        s.push_str(&format!(
            "<li class=\"nav-item{active}\"><a href=\"#p{i}\">{}<span>{} {}</span><span class=\"count\">{}</span></a></li>\n",
            ICONS[i % 4],
            names[i % names.len()],
            i / names.len() + 1,
            i * 7 % 40
        ));
    }
    s.push_str("</ul></nav></aside>\n<main class=\"main\"><header class=\"topbar\"><h1>Dashboard</h1><input id=\"search\" type=\"text\" placeholder=\"Search projects\">");
    s.push_str(&format!("<button class=\"btn\">{}Filter</button><button class=\"btn primary\">{}New project</button></header>\n", ICONS[3], ICONS[0]));
    s.push_str("<div id=\"content\" class=\"content\"><section class=\"stats\">\n");
    for i in 0..8 {
        let (color, sign) = if i % 3 == 0 { ("--bad", "-") } else { ("--good", "+") };
        s.push_str(&format!(
            "<div class=\"stat\"><span class=\"stat-label\">Requests in region {i}</span><strong class=\"stat-value\">{}.{}k</strong><span class=\"delta\" style=\"color: var({color}); background-color: var(--tag-{})\">{sign}{}%</span></div>\n",
            12 + i * 3,
            i,
            i % 4,
            i + 2
        ));
    }
    s.push_str("</section><div id=\"table\" class=\"table\">\n");
    for i in 0..rows {
        let (pill, state) = if i % 5 == 3 { ("off", "Stopped") } else { ("ok", "Active") };
        s.push_str(&format!(
            "<div id=\"row-{i}\" class=\"tr\"><span class=\"td name\">{}<span>service-{i}.internal</span></span><span class=\"td\">owner{}@example.com</span>\
             <span class=\"td status\"><span class=\"pill {pill}\">{state}</span></span><span class=\"td num\" style=\"width: calc(var(--col) * 1px)\">{}</span>\
             <button class=\"icon-btn\" aria-label=\"More\">{}</button></div>\n",
            ICONS[i % 4],
            i % 17,
            1000 + i * 37 % 9000,
            ICONS[3]
        ));
    }
    s.push_str("</div><section class=\"cards\">\n");
    for i in 0..40 {
        let id = if i == 0 { " id=\"badge\"" } else { "" };
        s.push_str(&format!(
            "<article class=\"card\"><header>{}<h3>Project {i}</h3><span{id} class=\"badge\" style=\"background-color: var(--tag-{}); color: var(--ink)\">{}</span></header>\
             <p>The <b>production</b> build of this project took <em>{} seconds</em> and went out to every region. See <a href=\"#log{i}\">the build log</a> for the steps.</p>\
             <footer class=\"card-foot\"><button class=\"btn\">Open</button><button class=\"btn ghost\">Share</button><span class=\"meta\">{} min ago</span></footer></article>\n",
            ICONS[i % 4],
            i % 4,
            ["New", "Live", "Failed", "Paused"][i % 4],
            20 + i * 3 % 50,
            i + 1
        ));
    }
    s.push_str("</section><repeat class=\"feed\" each={feed}><div class=\"feed-item\"><span class=\"who\">{item.who}</span><span class=\"what\">{item.what}</span></div></repeat>\n");
    s.push_str("</div></main></div></body></html>");
    if plain {
        for (var, value) in [("var(--bad)", "#d1435b"), ("var(--good)", "#1a9a5b"), ("var(--ink)", "#1c2330"), ("calc(var(--col) * 1px)", "96px")] {
            s = s.replace(&format!("style=\"color: {var}"), &format!("style=\"color: {value}")).replace(&format!("; color: {var}\""), &format!("; color: {value}\"")).replace(&format!("width: {var}\""), &format!("width: {value}\""));
        }
        for (i, value) in ["#e8efff", "#e6f6ee", "#fdecef", "#fff4dc"].iter().enumerate() {
            s = s.replace(&format!("background-color: var(--tag-{i})"), &format!("background-color: {value}"));
        }
        assert!(!s[s.find("</style>").unwrap()..].contains("var("), "an inline style still has var()");
    }
    s
}

fn feed_row(i: usize) -> Row {
    Row::new(format!("f{i}")).with("who", format!("user{}", i % 9)).with("what", format!("deployed service-{i} to production"))
}

/// What the frames of one case did, added up.
#[derive(Default)]
struct Sum {
    update: Vec<f64>,
    list: Vec<f64>,
    gpu: Vec<f64>,
    counts: [u64; 11],
}

const COUNTS: [&str; 11] = ["styled", "matched", "memo", "laid", "measured", "shaped", "derived", "painted", "reused", "cmds", "allocs"];

struct Bench {
    ui: Ui,
    gpu: rf_render::gpu::Builder,
    size: (f32, f32),
}

impl Bench {
    /// One frame: the update, the display list and the GPU build.
    fn frame(&mut self, into: &mut Sum) {
        let (w, h) = self.size;
        let a0 = ALLOCS.load(Ordering::Relaxed);
        let text0 = self.ui.text_stats();
        let t = Instant::now();
        let stats = self.ui.update(w, h);
        into.update.push(t.elapsed().as_nanos() as f64 / 1000.0);
        let text = self.ui.text_stats();
        let t = Instant::now();
        let cmds = self.ui.prepare_frame(w, h).0.total_len();
        into.list.push(t.elapsed().as_nanos() as f64 / 1000.0);
        let paint = self.ui.stats();
        let t = Instant::now();
        let (list, fonts) = self.ui.prepare_frame(w, h);
        self.gpu.build(list, fonts, w as u32, h as u32, 1.0);
        self.gpu.uploads_done();
        into.gpu.push(t.elapsed().as_nanos() as f64 / 1000.0);
        let allocs = ALLOCS.load(Ordering::Relaxed) - a0;
        let add = [
            stats.styled as u64,
            stats.matched as u64,
            stats.memo_hits as u64,
            stats.laid_out as u64,
            stats.measured as u64,
            text.shaped - text0.shaped,
            text.derived - text0.derived,
            paint.painted as u64,
            paint.reused as u64,
            cmds as u64,
            allocs,
        ];
        for (c, a) in into.counts.iter_mut().zip(add) {
            *c += a;
        }
    }

    fn settle(&mut self) {
        let mut unused = Sum::default();
        for _ in 0..6 {
            self.frame(&mut unused);
        }
    }

    fn run(&mut self, name: &str, frames: usize, mut change: impl FnMut(&mut Bench, usize)) {
        self.settle();
        let mut sum = Sum::default();
        let trace = rf_util::env::on("RF_WEB_ALLOCS");
        for k in 0..if trace { frames.min(16) } else { frames } {
            change(self, k);
            TRACE.store(trace, Ordering::Relaxed);
            self.frame(&mut sum);
            TRACE.store(false, Ordering::Relaxed);
        }
        report(name, &sum);
        zones(sum.update.len());
        if let Some(sites) = SITES.lock().unwrap().take() {
            let mut sites: Vec<(String, u64)> = sites.into_iter().collect();
            sites.sort_by_key(|s| std::cmp::Reverse(s.1));
            for (site, n) in sites.iter().take(14) {
                println!("          {:>7.1} allocations per frame: {site}", *n as f64 / sum.update.len() as f64);
            }
        }
    }

    fn center(&self, id: &str) -> (f32, f32) {
        let n = self.ui.find(id).unwrap_or_else(|| panic!("no node {id}"));
        let r = self.ui.screen_rect(n).unwrap_or_else(|| panic!("{id} has no place"));
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }
}

fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

fn head() {
    print!("  {:<7} {:>9} {:>9} {:>8} {:>8} |", "", "update us", "worst", "list us", "gpu us");
    for c in COUNTS {
        print!(" {c:>8}");
    }
    println!();
}

fn report(name: &str, s: &Sum) {
    let n = s.update.len().max(1) as f64;
    let worst = s.update.iter().copied().fold(0.0, f64::max);
    print!("  {name:<7} {:>9.1} {:>9.1} {:>8.1} {:>8.1} |", median(&s.update), worst, median(&s.list), median(&s.gpu));
    for c in s.counts {
        let per = c as f64 / n;
        if per >= 100.0 || per.fract() == 0.0 { print!(" {per:>8.0}") } else { print!(" {per:>8.1}") }
    }
    println!();
}

thread_local! {
    static COLLECTOR: std::cell::RefCell<Option<rf_trace::Collector>> = const { std::cell::RefCell::new(None) };
}

/// `RF_WEB_ZONES=1`: the time of each trace zone per frame, the longest first.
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
        let line: Vec<String> = total.iter().take(12).map(|t| format!("{} {:.1} us (x{:.1})", t.0, t.1 as f64 / 1000.0 / frames as f64, t.2 as f64 / frames as f64)).collect();
        println!("          zones per frame: {}", line.join(", "));
        collector.clear();
    });
}

fn main() {
    let only: Vec<String> = std::env::args().skip(1).collect();
    let wanted = |name: &str| only.is_empty() || only.iter().any(|o| o == name);
    let rows: usize = rf_util::env::number("RF_WEB_ROWS").unwrap_or(150);
    let frames: usize = rf_util::env::number("RF_WEB_FRAMES").unwrap_or(120);
    if rf_util::env::on("RF_WEB_ZONES") {
        rf_trace::set_enabled(true);
        COLLECTOR.set(Some(rf_trace::Collector::new(60.0)));
    }
    let plain = rf_util::env::on("RF_WEB_PLAIN");
    let mut markup = page(rows, plain);
    // (`RF_WEB_CSS`: more rules at the end of the sheet, to try what a rule costs)
    if let Some(css) = rf_util::env::text("RF_WEB_CSS") {
        markup = markup.replace("</style>", &format!("{css}</style>"));
    }
    // (`RF_WEB_SHAPES=1`: page rules for the shapes inside the svg icons)
    if rf_util::env::on("RF_WEB_SHAPES") {
        markup = markup.replace("</style>", ".icon path { stroke-width: 2 } .nav-item.active .icon rect { fill: var(--accent) } .tr:hover .icon circle { stroke: var(--accent) }</style>");
    }

    let mut ui = Ui::new();
    ui.set_time(0.0);
    let feed: usize = rf_util::env::number("RF_WEB_FEED").unwrap_or(40);
    ui.set_list("feed", (0..feed).map(feed_row).collect());
    let t = Instant::now();
    let root = ui.load_markup(&markup).unwrap_or_else(|e| panic!("the page: {e:#?}"));
    ui.set_root(root).unwrap();
    let load = t.elapsed().as_secs_f64() * 1e3;
    let mut b = Bench { ui, gpu: rf_render::gpu::Builder::new(Default::default()), size: (1440.0, 900.0) };
    let mut first = Sum::default();
    b.frame(&mut first);
    let warnings = b.ui.take_warnings();
    println!("a page of {} nodes ({rows} rows, {feed} in the feed{}), window 1440 x 900; markup loaded in {load:.1} ms; {} warnings", b.ui.context().tree().iter().count(), if plain { ", no var() in inline styles" } else { "" }, warnings.len());
    for w in warnings.iter().take(if rf_util::env::on("RF_WEB_WARNINGS") { 100 } else { 0 }) {
        println!("    {w}");
    }
    // (the content must scroll inside the window: else every row is laid out and drawn below it)
    let content = b.ui.find("content").and_then(|n| b.ui.screen_rect(n)).map_or(0.0, |r| r.height);
    println!("the scroll container is {content} px tall; times in microseconds (the median of {frames} frames); the counts are per frame\n");
    head();
    if wanted("first") {
        report("first", &first);
        zones(1);
    }
    b.ui.set_time(1.0);
    if wanted("idle") {
        b.run("idle", frames, |_, _| {});
    }
    if wanted("hover") {
        let places: Vec<(f32, f32)> = (0..12).map(|i| b.center(&format!("row-{i}"))).filter(|p| p.1 < 890.0).collect();
        assert!(places.len() >= 2, "the rows are not in view: {places:?}");
        b.run("hover", frames, |b, k| {
            let (x, y) = places[k % places.len()];
            b.ui.input(Input::PointerMove { x, y });
        });
        b.ui.input(Input::PointerLeave);
    }
    if wanted("type") {
        let (x, y) = b.center("search");
        b.ui.input(Input::PointerMove { x, y });
        b.ui.input(Input::PointerDown { x, y, button: renderfi::PointerButton::Primary, mods: Default::default() });
        b.ui.input(Input::PointerUp { x, y, button: renderfi::PointerButton::Primary });
        b.run("type", frames, |b, k| {
            b.ui.input(Input::Text(((b'a' + (k % 26) as u8) as char).to_string()));
        });
        b.ui.input(Input::PointerLeave);
    }
    if wanted("resize") {
        b.run("resize", frames.min(40), |b, k| b.size.0 = 1440.0 + (k % 20) as f32);
        b.size.0 = 1440.0;
    }
    if wanted("scroll") {
        let content = b.ui.find("content").unwrap();
        b.run("scroll", frames, |b, k| b.ui.set_scroll_offset(content, 0.0, ((k % 40) * 40) as f32));
        b.ui.set_scroll_offset(content, 0.0, 0.0);
    }
    if wanted("class") {
        let app = b.ui.find("app").unwrap();
        b.run("class", frames.min(40), |b, k| b.ui.set_class(app, "compact", k % 2 == 0).unwrap());
    }
    if wanted("one") {
        let row = b.ui.find("row-3").unwrap();
        b.run("one", frames, |b, k| b.ui.set_class(row, "picked", k % 2 == 0).unwrap());
    }
    if wanted("field") {
        b.run("field", frames, |b, k| b.ui.set_data("feed.f3.what", format!("deployed build {k} to production")));
    }
    if wanted("push") {
        let mut n = feed;
        b.run("push", frames.min(60), |b, _| {
            n += 1;
            b.ui.set_list("feed", (0..n).map(feed_row).collect());
        });
    }
    if wanted("theme") {
        let html = b.ui.find("html").unwrap();
        b.run("theme", frames.min(40), |b, k| b.ui.set_class(html, "dark", k % 2 == 0).unwrap());
    }
    if wanted("inline") {
        let badge: NodeId = b.ui.find("badge").unwrap();
        b.run("inline", frames, |b, k| {
            let style = if plain { format!("background-color: {}; color: #1c2330", ["#e8efff", "#e6f6ee", "#fdecef", "#fff4dc"][k % 4]) } else { format!("background-color: var(--tag-{}); color: var(--ink)", k % 4) };
            b.ui.set_style(badge, &style).unwrap()
        });
    }
    if wanted("font") {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSansMono-Regular.ttf")).expect("the font file");
        b.run("font", 8, |b, _| {
            let font = rf_text::Font::from_bytes(bytes.clone()).expect("a font");
            b.ui.fonts_mut().add(font);
        });
    }
}
