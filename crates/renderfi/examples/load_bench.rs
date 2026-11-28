//! How fast a view is made: from markup (or code) to the first painted frame.
//!
//!   cargo run --release -p renderfi --example load_bench
//!   cargo run --release -p renderfi --example load_bench -- form cards   # some cases only
//!   RF_LOAD_NODES=5000 cargo run --release -p renderfi --example load_bench -- form
//!
//! The cases:
//!
//! - `form`: a large form (labels, inputs, selects in sections) from markup;
//! - `code`: the same form made with the builder API (`Ui::build`);
//! - `cards`: 500 instances of a card component (slots, scoped style, two
//!   more components inside it: three levels);
//! - `popup`: a select list, a context menu and a dialog opened and closed
//!   again and again over a big app (the form);
//! - `scroll`: a wrap of 2,500 and 10,000 nodes scrolled one wheel step
//!   per frame (what grows with all nodes, not with the visible ones);
//! - `close` is part of every view case: the view is destroyed again.
//!
//! Each view is loaded into the same app shell some times. The first time
//! is "cold" (caches of fonts, styles and widgets are empty); the others
//! are "warm" and their median is shown. For each stage it prints the time,
//! the time per node, the allocations per node, and the peak of live heap
//! memory while the view was made. The rf-trace zones of the load path
//! (`load.*`, `ui.*`, `widgets.*`) show the same stages in the profiler.
//! Nothing is shown: there is no window.

use renderfi::{Input, Modifiers, NodeId, PointerButton, Ui};
use rf_render::{FatmapRenderer, Surface};
use rf_widgets::Widgets;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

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

const W: f32 = 1600.0;
const H: f32 = 1000.0;

const STYLE: &str = r#"
.shell { width: 100%; height: 100%; flex-direction: column; background-color: #1e1f22; color: #ddd; font-size: 13 }
.toolbar { flex-direction: row; gap: 8; padding: 6; align-items: center; background-color: #2b2d30 }
.view { flex-grow: 1; min-height: 0; flex-direction: column; overflow: scroll; padding: 12; gap: 12 }
.section { gap: 6; padding: 10; border: 1 solid #3c3f41; border-radius: 6 }
.section-title { font-size: 15; font-weight: bold }
.row { flex-direction: row; gap: 8; align-items: center; height: 26 }
.label { width: 160; color: #aaa }
.field { flex-grow: 1; height: 24; padding: 0 6; border: 1 solid #555; border-radius: 4; background-color: #2b2d30 }
.hint { color: #888; font-size: 11 }
.cards { flex-direction: row; flex-wrap: wrap; gap: 8 }
.body { color: #ccc }
.tile { width: 120; gap: 4; padding: 4; border-radius: 4; background-color: #2b2d30 }
.thumb { height: 80; background-color: #3a4a6a; border-radius: 3 }
"#;

const COMPONENTS: &str = r#"
<component name="badge" props="label">
  <style scoped> :host { padding: 1 6; border-radius: 8; background-color: #3a4a6a } .t { font-size: 11 } </style>
  <text class="t">{label}</text>
</component>
<component name="card-header" props="title count">
  <style scoped> :host { flex-direction: row; gap: 6; align-items: center } .title { font-weight: bold; flex-grow: 1 } </style>
  <text class="title">{title}</text>
  <badge label="{count}"/>
</component>
<component name="card" props="title count subtitle=''">
  <style scoped>
    :host { width: 220; padding: 8; gap: 4; border: 1 solid #444; border-radius: 6; background-color: #26282b }
    .sub { color: #999; font-size: 12 }
    .actions { flex-direction: row; gap: 4 }
  </style>
  <card-header title="{title}" count="{count}"/>
  <text class="sub" part="subtitle">{subtitle}</text>
  <slot/>
  <box class="actions"><slot name="actions"><text>No actions</text></slot></box>
</component>
"#;

/// The shell of the app: a toolbar with a select and a context menu, and
/// a scrolling area for views.
const SHELL: &str = r#"
<box class="shell">
  <box class="toolbar">
    <select id="mode" style="width: 140" value="b">
      <option value="a">Alpha</option><option value="b">Beta</option><option value="c">Gamma</option>
      <option value="d">Delta</option><option value="e">Epsilon</option><option value="f">Zeta</option>
      <option value="g">Eta</option><option value="h">Theta</option>
    </select>
    <button id="go"><text>Go</text></button>
    <context-menu id="menu">
      <menu-item on-click="cut">Cut</menu-item><menu-item on-click="copy">Copy</menu-item>
      <menu-item on-click="paste">Paste</menu-item><menu-separator/>
      <menu-item on-click="all">Select all</menu-item><menu-item on-click="find">Find</menu-item>
    </context-menu>
  </box>
  <box id="views" class="view"/>
</box>
"#;

/// A form of about `nodes` nodes: sections of rows; a row is a label and
/// an input, every third row a select with three options instead, every
/// fifth row has a hint.
fn form_markup(nodes: usize) -> String {
    let mut s = String::from("<box class=\"form\">\n");
    let (mut made, mut i) = (1, 0);
    while made < nodes {
        s.push_str(&format!("<box class=\"section\"><text class=\"section-title\">Section {}</text>\n", i / 20 + 1));
        made += 2;
        for _ in 0..20 {
            if i % 3 == 2 {
                s.push_str(&format!(
                    "<box class=\"row\"><text class=\"label\">Choice {i}</text><select class=\"field\" value=\"b\"><option value=\"a\">Low</option><option value=\"b\">Medium</option><option value=\"c\">High</option></select></box>\n"
                ));
                made += 6;
            } else {
                s.push_str(&format!("<box class=\"row\"><text class=\"label\">Field {i}</text><input class=\"field\" placeholder=\"Value {i}\"/></box>\n"));
                made += 3;
            }
            if i % 5 == 4 {
                s.push_str(&format!("<text class=\"hint\">Hint for field {i}: write a short value.</text>\n"));
                made += 1;
            }
            i += 1;
        }
        s.push_str("</box>\n");
    }
    s.push_str("</box>");
    s
}

/// The same form as `form_markup`, with the builder API.
fn build_form(ui: &mut Ui, parent: NodeId, nodes: usize) {
    ui.build(parent, |b| {
        b.node("box").class("form").children(|b| {
            let (mut made, mut i) = (1, 0);
            while made < nodes {
                made += 2;
                b.node("box").class("section").children(|b| {
                    b.text(&format!("Section {}", i / 20 + 1)).class("section-title");
                    for _ in 0..20 {
                        if i % 3 == 2 {
                            b.node("box").class("row").children(|b| {
                                b.text(&format!("Choice {i}")).class("label");
                                b.node("select").class("field").set("value", "b").children(|b| {
                                    for (v, t) in [("a", "Low"), ("b", "Medium"), ("c", "High")] {
                                        b.node("option").set("value", v).set("text", t);
                                    }
                                });
                            });
                            made += 5; // (the builder has no text nodes in options)
                        } else {
                            b.node("box").class("row").children(|b| {
                                b.text(&format!("Field {i}")).class("label");
                                b.node("input").class("field").set("placeholder", format!("Value {i}"));
                            });
                            made += 3;
                        }
                        if i % 5 == 4 {
                            b.text(&format!("Hint for field {i}: write a short value.")).class("hint");
                            made += 1;
                        }
                        i += 1;
                    }
                });
            }
        });
    });
}

/// `count` cards, each with a body in its default slot and a button in
/// its "actions" slot.
fn cards_markup(count: usize) -> String {
    let mut s = String::from("<box class=\"cards\">\n");
    for i in 0..count {
        s.push_str(&format!(
            "<card title=\"Card {i}\" count=\"{}\" subtitle=\"Subtitle of card {i}\"><text class=\"body\">The body of card {i}.</text><button slot=\"actions\"><text>Open</text></button></card>\n",
            i % 17
        ));
    }
    s.push_str("</box>");
    s
}

// ---- measuring --------------------------------------------------------------

/// One measured stage: time, allocations.
#[derive(Clone, Copy, Default)]
struct Sample {
    us: f64,
    allocs: u64,
}

struct Meter {
    t: Instant,
    allocs: u64,
}

impl Meter {
    fn start() -> Meter {
        Meter { t: Instant::now(), allocs: ALLOCS.load(Ordering::Relaxed) }
    }
    fn stop(self) -> Sample {
        Sample { us: self.t.elapsed().as_nanos() as f64 / 1000.0, allocs: ALLOCS.load(Ordering::Relaxed) - self.allocs }
    }
}

/// The stages of one run, in order, and the peak of live heap bytes.
#[derive(Default)]
struct Run {
    stages: Vec<(&'static str, Sample)>,
    peak: usize,
    nodes: usize,
}

impl Run {
    fn add(&mut self, name: &'static str, s: Sample) {
        match self.stages.iter_mut().find(|x| x.0 == name) {
            Some(x) => (x.1.us, x.1.allocs) = (x.1.us + s.us, x.1.allocs + s.allocs),
            None => self.stages.push((name, s)),
        }
    }
    fn time<R>(&mut self, name: &'static str, f: impl FnOnce() -> R) -> R {
        let m = Meter::start();
        let r = f();
        self.add(name, m.stop());
        r
    }
}

/// Print the cold run and the median of the warm runs.
fn report(title: &str, runs: &[Run]) {
    let nodes = runs[0].nodes.max(1);
    println!("\n{title}: {} nodes", runs[0].nodes);
    println!("  {:<26} {:>10} {:>9} {:>10} {:>11}   {:>10}", "stage", "warm us", "us/node", "allocs", "allocs/node", "cold us");
    let warm = &runs[1.min(runs.len() - 1)..];
    let median = |name: &str, f: fn(&Sample) -> f64| {
        let mut v: Vec<f64> = warm.iter().filter_map(|r| r.stages.iter().find(|s| s.0 == name)).map(|s| f(&s.1)).collect();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    };
    let mut total = (0.0, 0.0, 0.0);
    for (name, cold) in &runs[0].stages {
        let (us, allocs) = (median(name, |s| s.us), median(name, |s| s.allocs as f64));
        if !name.starts_with("close") && !name.starts_with("  ") && !name.contains("alone") {
            total = (total.0 + us, total.1 + allocs, total.2 + cold.us);
        }
        println!("  {name:<26} {us:>10.1} {:>9.3} {allocs:>10.0} {:>11.2}   {:>10.1}", us / nodes as f64, allocs / nodes as f64, cold.us);
    }
    println!("  {:<26} {:>10.1} {:>9.3} {:>10.0} {:>11.2}   {:>10.1}", "= ready to paint + paint", total.0, total.0 / nodes as f64, total.1, total.1 / nodes as f64, total.2);
    let mut peaks: Vec<usize> = warm.iter().map(|r| r.peak).collect();
    peaks.sort();
    println!("  peak live heap while loading: {:.1} KB warm ({:.0} B/node), {:.1} KB cold", peaks[peaks.len() / 2] as f64 / 1024.0, peaks[peaks.len() / 2] as f64 / nodes as f64, runs[0].peak as f64 / 1024.0);
}

/// An app: the shell, its widgets, a CPU renderer and a GPU frame builder.
struct App {
    ui: Ui,
    widgets: Widgets,
    views: NodeId,
    cpu: FatmapRenderer,
    surface: Surface,
    gpu: rf_render::gpu::Builder,
    time: f64,
}

impl App {
    fn new() -> App {
        let mut ui = Ui::new();
        ui.set_time(0.0);
        rf_widgets::register(&mut ui).unwrap();
        ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
        ui.set_stylesheet("app", STYLE).unwrap();
        ui.load_components(COMPONENTS).unwrap_or_else(|e| panic!("components: {e:#?}"));
        let root = ui.load_markup(SHELL).unwrap_or_else(|e| panic!("shell: {e:#?}"));
        ui.set_root(root).unwrap();
        let views = ui.find("views").unwrap();
        let widgets = Widgets::new(&mut ui).unwrap();
        let mut app = App { ui, widgets, views, cpu: FatmapRenderer::new(0), surface: Surface::new(W as u32, H as u32), gpu: rf_render::gpu::Builder::new(Default::default()), time: 0.0 };
        app.settle();
        app
    }

    /// Frames until nothing changes (not measured).
    fn settle(&mut self) {
        for _ in 0..6 {
            self.ui.update(W, H);
            let changed = self.widgets.frame(&mut self.ui);
            if !changed {
                break;
            }
        }
        let (list, fonts) = self.ui.prepare_frame(W, H);
        self.cpu.render_changes(list, fonts, &mut self.surface, 1.0, 0xFF00_0000);
    }

    /// Update, widgets, again until the widgets are done; the display
    /// list; the CPU and the GPU paint. Each part is a stage of `run`.
    fn frame(&mut self, run: &mut Run) {
        // (the widgets build their parts after the first update: a second one shows them)
        const UPDATES: [&str; 4] = ["ui.update", "ui.update (again)", "ui.update (3rd)", "ui.update (4th)"];
        for name in UPDATES {
            let stats = run.time(name, || self.ui.update(W, H));
            if stats.relayout {
                for (name, us) in [("  of it: style", stats.style_micros), ("  of it: layout", stats.flex_micros), ("  of it: text", stats.text_micros)] {
                    run.add(name, Sample { us: us as f64, allocs: 0 });
                }
            }
            let changed = run.time("widgets.frame", || self.widgets.frame(&mut self.ui));
            if !changed {
                break;
            }
        }
        run.time("display list", || {
            self.ui.display_list();
        });
        let (ui, cpu, surface, gpu) = (&mut self.ui, &mut self.cpu, &mut self.surface, &mut self.gpu);
        let (list, fonts) = ui.prepare_frame(W, H);
        run.time("paint: CPU (changes)", || {
            cpu.render_changes(list, fonts, surface, 1.0, 0xFF00_0000);
        });
        run.time("paint: GPU builder", || {
            gpu.build(list, fonts, W as u32, H as u32, 1.0);
        });
    }

    fn nodes(&self) -> usize {
        self.ui.context().tree().iter().count()
    }
}

/// Load a view `reps` times into one app; each time it is destroyed again.
fn view_case(title: &str, reps: usize, load: &dyn Fn(&mut App, &mut Run) -> NodeId) {
    let mut app = App::new();
    let base_nodes = app.nodes();
    let mut runs = Vec::new();
    let mut collector = rf_trace::enabled().then(|| rf_trace::Collector::new(60.0));
    let mut memory = None;
    for rep in 0..reps {
        if rep == 1
            && let Some(c) = collector.as_mut()
        {
            c.collect();
            c.clear();
        }
        let mut run = Run::default();
        let base = LIVE.load(Ordering::Relaxed);
        PEAK.store(base, Ordering::Relaxed);
        let view = load(&mut app, &mut run);
        app.frame(&mut run);
        run.peak = PEAK.load(Ordering::Relaxed) - base;
        run.nodes = app.nodes() - base_nodes;
        if rep == reps - 1 {
            memory = Some(app.ui.memory_usage());
        }
        run.time("close: destroy", || app.ui.destroy(view).unwrap());
        app.close_frame(&mut run);
        runs.push(run);
    }
    report(title, &runs);
    if let Some(u) = memory {
        // what the Ui holds with the view loaded (the shell's share too)
        let nodes = runs[0].nodes.max(1) as f64;
        let mut big: Vec<_> = u.entries.iter().filter(|e| e.bytes >= 64 << 10).collect();
        big.sort_by_key(|e| std::cmp::Reverse(e.bytes));
        let parts: Vec<String> = big.iter().take(6).map(|e| format!("{} {:.0} KB ({} entries)", e.category, e.bytes as f64 / 1024.0, e.count)).collect();
        println!("  memory with the view (Ui::memory_usage): {:.0} KB, {:.0} B/node; {}", u.total() as f64 / 1024.0, u.total() as f64 / nodes, parts.join(", "));
    }
    if let Some(c) = collector.as_mut() {
        print_zones(c, reps - 1);
    }
}

/// The time of each rf-trace zone per warm run, the longest first.
fn print_zones(collector: &mut rf_trace::Collector, runs: usize) {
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
    println!("  zones per warm run:");
    for (name, ns, count) in total.iter().take(40) {
        println!("    {name:<28} {:>9.1} us  ({:.0}x)", *ns as f64 / 1e3 / runs.max(1) as f64, *count as f64 / runs.max(1) as f64);
    }
}

impl App {
    /// The frame after a view closed, as one stage.
    fn close_frame(&mut self, run: &mut Run) {
        let mut sub = Run::default();
        self.frame(&mut sub);
        let us = sub.stages.iter().filter(|s| !s.0.starts_with("  ")).map(|s| s.1.us).sum();
        let allocs = sub.stages.iter().map(|s| s.1.allocs).sum();
        run.add("close: next frame", Sample { us, allocs });
    }
}

fn markup_view(app: &mut App, run: &mut Run, src: &str) -> NodeId {
    // parsing alone, to split the load in two (the load parses again)
    run.time("parse (alone, not summed)", || rf_markup::parse_document(src).unwrap());
    let view = run.time("load_markup", || app.ui.load_markup(src).unwrap_or_else(|e| panic!("markup: {e:#?}")));
    run.time("append", || app.ui.append_child(app.views, view).unwrap());
    view
}

/// Open and close popups over a big app, `reps` times each.
fn popup_case(nodes: usize, reps: usize) {
    let mut app = App::new();
    let src = form_markup(nodes);
    let view = app.ui.load_markup(&src).unwrap();
    app.ui.append_child(app.views, view).unwrap();
    app.settle();
    println!("\npopups over an app of {} nodes ({reps} times each; median, worst; first time)", app.nodes());
    let select = app.ui.find("mode").unwrap();
    let r = app.ui.screen_rect(select).unwrap();
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let menu = app.ui.find("menu").unwrap();
    type Step = fn(&mut App, (f32, f32), NodeId, NodeId);
    let cases: [(&str, Step, Step); 3] = [
        (
            "select list",
            |app, (x, y), _, _| {
                let mods = Modifiers::default();
                app.widgets.input(&mut app.ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods });
                app.widgets.input(&mut app.ui, Input::PointerUp { x, y, button: PointerButton::Primary });
                assert!(app.widgets.popup_open(), "the select list opens");
            },
            |app, _, _, _| app.widgets.close_popup(&mut app.ui),
        ),
        (
            "context menu",
            |app, _, menu, _| app.widgets.open_context_menu(&mut app.ui, menu, 400.0, 300.0).unwrap(),
            |app, _, _, _| app.widgets.close_popup(&mut app.ui),
        ),
        (
            "dialog",
            |app, _, _, _| {
                app.widgets.confirm(&mut app.ui, "Delete the file?", "It cannot be undone.", "close").unwrap();
            },
            |app, _, _, _| {
                let d = app.widgets.open_dialogs()[0];
                app.widgets.close_dialog(&mut app.ui, d, "cancel");
            },
        ),
    ];
    for (name, open, close) in cases {
        let (mut opens, mut closes) = (Vec::new(), Vec::new());
        for _ in 0..reps {
            for (step, into) in [(open, &mut opens), (close, &mut closes)] {
                let mut run = Run::default();
                run.time("request", || step(&mut app, (x, y), menu, select));
                app.frame(&mut run);
                into.push(run);
                // let animations end (dialogs fade), not measured
                app.time += 2.0;
                app.ui.set_time(app.time);
                app.settle();
            }
        }
        for (what, runs) in [("open", &opens), ("close", &closes)] {
            let total = |r: &Run| r.stages.iter().filter(|s| !s.0.starts_with("  ")).map(|s| s.1.us).sum::<f64>();
            let mut t: Vec<f64> = runs[1..].iter().map(total).collect();
            t.sort_by(f64::total_cmp);
            let allocs: u64 = runs[1..].iter().map(|r| r.stages.iter().map(|s| s.1.allocs).sum::<u64>()).sum::<u64>() / (runs.len() as u64 - 1);
            let parts: Vec<String> = runs[runs.len() / 2].stages.iter().map(|s| format!("{} {:.0}", s.0.trim(), s.1.us)).collect();
            println!("  {name:<13} {what:<6} {:>8.1} us  worst {:>8.1} us  first {:>8.1} us  allocs {allocs:>6}   ({})", t[t.len() / 2], t[t.len() - 1], total(&runs[0]), parts.join(", "));
        }
    }
}

/// A wrap of tiles, about `nodes` nodes (3 per tile): what a gallery or
/// a long list without virtualization is.
fn tiles_markup(nodes: usize) -> String {
    let mut s = String::from("<box class=\"cards\">\n");
    for i in 0..nodes / 3 {
        s.push_str(&format!("<box class=\"tile\"><box class=\"thumb\"/><text class=\"body\">Tile {i}</text></box>\n"));
    }
    s.push_str("</box>");
    s
}

/// Scroll a large live tree: a new scroll offset per frame, the
/// parts of each frame. What grows with the nodes and not with what is
/// on screen shows here.
fn scroll_case(nodes: usize, frames: usize) {
    let mut app = App::new();
    let src = tiles_markup(nodes);
    let view = app.ui.load_markup(&src).unwrap();
    app.ui.append_child(app.views, view).unwrap();
    app.settle();
    let mut runs = Vec::new();
    for i in 0..frames {
        let mut run = Run::default();
        // 40 pixels down per frame, then up again
        let y = 40.0 * if i < frames / 2 { i + 1 } else { frames - i } as f32;
        run.time("scroll offset", || app.ui.set_scroll_offset(app.views, 0.0, y));
        app.frame(&mut run);
        run.nodes = app.nodes();
        runs.push(run);
        if i == frames / 2 - 1 {
            assert!(app.ui.scroll_offset(app.views).1 > 0.0, "the view scrolls");
        }
    }
    report(&format!("scroll a live tree, 40 px per frame ({frames} frames)"), &runs);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let wanted = |name: &str| args.is_empty() || args.iter().any(|a| a == name);
    let nodes: usize = std::env::var("RF_LOAD_NODES").ok().and_then(|v| v.parse().ok()).unwrap_or(2000);
    let reps: usize = std::env::var("RF_LOAD_REPS").ok().and_then(|v| v.parse().ok()).unwrap_or(9);
    rf_trace::set_enabled(std::env::var_os("RF_LOAD_TRACE").is_some());
    if wanted("form") {
        let src = form_markup(nodes);
        view_case(&format!("form from markup ({} KB of markup)", src.len() / 1024), reps, &|app, run| markup_view(app, run, &src));
    }
    if wanted("code") {
        view_case("form from code (builder API)", reps, &|app, run| {
            let holder = run.time("build", || {
                let holder = app.ui.add(Some(app.views), "box", "").unwrap();
                build_form(&mut app.ui, holder, nodes);
                holder
            });
            holder
        });
    }
    if wanted("cards") {
        let src = cards_markup(500);
        view_case("500 card components (3 levels, slots, scoped style)", reps, &|app, run| markup_view(app, run, &src));
    }
    if wanted("scroll") {
        for n in [2500, 10000] {
            scroll_case(n, 60);
        }
    }
    if wanted("popup") {
        popup_case(nodes, reps.max(5) * 2);
    }
}
