//! What one frame of a common interaction costs on the UI side, and how
//! that cost grows with the size of the tree.
//!
//!   cargo run --release -p renderfi --example interact_bench
//!   cargo run --release -p renderfi --example interact_bench -- 1000 10000      # tree sizes
//!   RF_INTERACT_ZONES=1 cargo run --release -p renderfi --example interact_bench -- 10000
//!   cargo run --release -p renderfi --example interact_bench -- memory          # bytes per node
//!   cargo run --release -p renderfi --example interact_bench -- modeler         # the modeler app
//!   cargo run --release -p renderfi --example interact_bench -- ui              # what a new Ui costs
//!   cargo run --release -p renderfi --example interact_bench -- image           # a picture that is scaled
//!   RF_INTERACT_PLAIN=1 ...      # core nodes only: no select, no slider
//!   RF_INTERACT_ALLOCS=1 ...     # allocations per part of the frame
//!   RF_INTERACT_FRAMES=100000 ... 50000 hover   # a long run, to sample with a debugger
//!   RF_INTERACT_COUNT=20000 ... memory text     # the same for one kind of node
//!
//! The view is a form in an app shell (the form of `load_bench`, as a
//! column), with a slider, a spinner and a text field at the top. Each interaction
//! runs for some frames. For each one it prints the median and the worst
//! time of the parts of a frame (input, update, widgets, display list,
//! GPU builder), the heap allocations per frame, and what the GPU builder
//! made (instances, batches, clips, bytes to upload, and per frame the
//! instances taken from kept pieces and the ones copied into new pieces).
//!
//! - `wake`: a frame with no change at all (a timer woke the loop);
//! - `hover`: the pointer moves from row to row (`:hover` changes a colour);
//! - `type`: one character typed into a text field per frame;
//! - `slider`: a slider is dragged;
//! - `spin`: one element turns (a `transform` animation), nothing else changes;
//! - `grow`: one element changes its width (an animation that needs layout);
//! - `caret`: a focused text field, the clock moves half a second per frame;
//! - `resize`: the window gets wider by a pixel per frame.
//!
//! A cost that follows the change stays the same from 1,000 to 50,000
//! nodes. The other cases: `memory` prints the heap bytes, the time of
//! the first update and the allocations per node for some kinds of node;
//! `modeler` runs the modeler app (wake, hover, click, clock, and its
//! first frame); `ui` times a new `Ui` with the widgets; `image` times a
//! picture that is shown at another size than its pixels. The numbers of
//! 2026-11-28 are in docs/reviews/2026-11-28-performance.md.
//! Nothing is shown: there is no window.

#[path = "../tests/common/modeler.rs"]
mod modeler;

use renderfi::{Input, Modifiers, NodeId, PointerButton, Ui};
use rf_widgets::Widgets;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use rf_util::time::Instant;

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
/// Bytes asked for in single allocations of 64 KB and more, and how many.
static BIG: AtomicU64 = AtomicU64::new(0);
static BIG_COUNT: AtomicU64 = AtomicU64::new(0);
static BIGGEST: AtomicUsize = AtomicUsize::new(0);

fn count(size: usize) {
    ALLOCS.fetch_add(1, Ordering::Relaxed);
    BYTES.fetch_add(size as u64, Ordering::Relaxed);
    if size >= 64 << 10 {
        BIG.fetch_add(size as u64, Ordering::Relaxed);
        BIG_COUNT.fetch_add(1, Ordering::Relaxed);
        BIGGEST.fetch_max(size, Ordering::Relaxed);
    }
}

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(new_size);
        if new_size > layout.size() {
            LIVE.fetch_add(new_size - layout.size(), Ordering::Relaxed);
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
.form { flex-direction: column; gap: 12 }
.section { flex-direction: column; gap: 6; padding: 10; border: 1 solid #3c3f41; border-radius: 6 }
.section-title { font-size: 15; font-weight: bold }
.row { flex-direction: row; gap: 8; align-items: center; height: 26 }
.row:hover { background-color: #34373b }
.label { width: 160; color: #aaa }
.field { flex-grow: 1; height: 24; padding: 0 6; border: 1 solid #555; border-radius: 4; background-color: #2b2d30 }
.hint { color: #888; font-size: 11 }
.spinner { width: 16; height: 16; border-radius: 3; background-color: #6a9 }
.spinner.on { animation: spin 1s linear infinite }
.bar { width: 40; height: 6; background-color: #a96 }
.bar.on { animation: grow 1s linear infinite alternate }
@keyframes spin { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
@keyframes grow { from { width: 40 } to { width: 200 } }
.item { height: 20 }
"#;

const SHELL: &str = r#"
<box class="shell">
  <box class="toolbar">
    <button id="go"><text>Go</text></button>
    <slider id="amount" min="0" max="100" step="1" value="50" style="width: 300"/>
    <box id="spinner" class="spinner"/>
    <box id="bar" class="bar"/>
    <input id="name" class="field" style="flex-grow: 0; width: 300" placeholder="Name"/>
  </box>
  <box id="views" class="view"/>
</box>
"#;

/// `RF_INTERACT_PLAIN=1`: only core nodes (boxes, texts, inputs): no
/// select in the form and no slider in the toolbar.
fn plain() -> bool {
    rf_util::env::on("RF_INTERACT_PLAIN")
}

/// A form of about `nodes` nodes (see `load_bench`).
fn form_markup(nodes: usize) -> String {
    let mut s = String::from("<box class=\"form\">\n");
    let (mut made, mut i) = (1, 0);
    while made < nodes {
        s.push_str(&format!("<box class=\"section\"><text class=\"section-title\">Section {}</text>\n", i / 20 + 1));
        made += 2;
        for _ in 0..20 {
            if i % 3 == 2 && !plain() {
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

const PARTS: [&str; 5] = ["input", "update", "widgets", "list", "gpu build"];

/// The frames of one interaction.
#[derive(Default)]
struct Frames {
    parts: [Vec<f64>; 5],
    total: Vec<f64>,
    allocs: Vec<u64>,
    bytes: Vec<u64>,
    part_allocs: [u64; 5],
    updates: u64,
    stats: rf_render::gpu::BuildStats,
    /// Sprites drawn into the atlas, per frame.
    sprites: Vec<usize>,
    upload: usize,
    cmds: usize,
    /// Instances the GPU builder took from kept pieces, and instances it
    /// copied into new kept pieces: sums over the frames.
    kept: usize,
    stored: usize,
    styled: usize,
    relayouts: usize,
}

struct App {
    ui: Ui,
    widgets: Widgets,
    gpu: rf_render::gpu::Builder,
    time: f64,
    size: (f32, f32),
}

impl App {
    fn new(nodes: usize) -> App {
        let mut ui = Ui::new();
        ui.set_time(0.0);
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
        ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
        ui.set_stylesheet("app", STYLE).unwrap();
        let shell = if plain() { SHELL.replace("<slider id=\"amount\" min=\"0\" max=\"100\" step=\"1\" value=\"50\" style=\"width: 300\"/>", "").replace("<button id=\"go\"><text>Go</text></button>", "") } else { SHELL.to_string() };
        let root = ui.load_markup(&shell).unwrap_or_else(|e| panic!("shell: {e:#?}"));
        ui.set_root(root).unwrap();
        let views = ui.find("views").unwrap();
        let widgets = Widgets::new(&mut ui).unwrap();
        let form = ui.load_markup(&form_markup(nodes)).unwrap();
        ui.append_child(views, form).unwrap();
        let mut app = App { ui, widgets, gpu: rf_render::gpu::Builder::new(Default::default()), time: 0.0, size: (W, H) };
        app.settle();
        app
    }

    /// One frame as an app makes it; each part is timed.
    fn frame(&mut self, event: Option<Input>, into: &mut Frames) {
        let (w, h) = self.size;
        let (a0, b0) = (ALLOCS.load(Ordering::Relaxed), BYTES.load(Ordering::Relaxed));
        let mut part = [0.0f64; 5];
        let timed = |i: usize, part: &mut [f64; 5], pa: &mut [u64; 5], f: &mut dyn FnMut()| {
            let (t, a) = (Instant::now(), ALLOCS.load(Ordering::Relaxed));
            f();
            part[i] += t.elapsed().as_nanos() as f64 / 1000.0;
            pa[i] += ALLOCS.load(Ordering::Relaxed) - a;
        };
        let (ui, widgets, gpu) = (&mut self.ui, &mut self.widgets, &mut self.gpu);
        if let Some(e) = event {
            let mut e = Some(e);
            timed(0, &mut part, &mut into.part_allocs, &mut || {
                let actions = widgets.input(ui, e.take().unwrap());
                widgets.handle_all(ui, actions);
            });
        }
        for _ in 0..4 {
            let mut stats = None;
            timed(1, &mut part, &mut into.part_allocs, &mut || stats = Some(ui.update(w, h)));
            let stats = stats.unwrap();
            into.updates += 1;
            into.styled += stats.styled;
            into.relayouts += stats.relayout as usize;
            let mut again = false;
            timed(2, &mut part, &mut into.part_allocs, &mut || again = widgets.frame(ui));
            if !again {
                break;
            }
        }
        timed(3, &mut part, &mut into.part_allocs, &mut || {
            ui.prepare_frame(w, h);
        });
        // (all commands, with the ones in nested lists: what a renderer walks)
        into.cmds = ui.prepare_frame(w, h).0.total_len();
        timed(4, &mut part, &mut into.part_allocs, &mut || {
            let (list, fonts) = ui.prepare_frame(w, h);
            let frame = gpu.build(list, fonts, w as u32, h as u32, 1.0);
            into.upload = std::mem::size_of_val(frame.instances) + std::mem::size_of_val(frame.clips);
            gpu.uploads_done();
        });
        into.stats = gpu.stats();
        into.kept += into.stats.kept_instances;
        into.stored += into.stats.stored_instances;
        for (i, p) in part.iter().enumerate() {
            into.parts[i].push(*p);
        }
        into.total.push(part.iter().sum());
        into.allocs.push(ALLOCS.load(Ordering::Relaxed) - a0);
        into.bytes.push(BYTES.load(Ordering::Relaxed) - b0);
    }

    fn tick(&mut self, dt: f64) {
        self.time += dt;
        self.ui.set_time(self.time);
    }

    fn settle(&mut self) {
        let mut unused = Frames::default();
        for _ in 0..6 {
            self.frame(None, &mut unused);
        }
        self.tick(3.0);
        for _ in 0..4 {
            self.frame(None, &mut unused);
        }
    }

    fn nodes(&self) -> usize {
        self.ui.context().tree().iter().count()
    }

    fn center(&self, n: NodeId) -> (f32, f32) {
        let r = self.ui.screen_rect(n).expect("on screen");
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    fn click(&mut self, x: f32, y: f32) {
        let mut unused = Frames::default();
        self.frame(Some(Input::PointerMove { x, y }), &mut unused);
        self.frame(Some(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }), &mut unused);
        self.frame(Some(Input::PointerUp { x, y, button: PointerButton::Primary }), &mut unused);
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

fn report(name: &str, f: &Frames) {
    let mut a: Vec<f64> = f.allocs.iter().map(|&a| a as f64).collect();
    a.sort_by(f64::total_cmp);
    let mut b: Vec<f64> = f.bytes.iter().map(|&a| a as f64).collect();
    b.sort_by(f64::total_cmp);
    let n = f.total.len().max(1);
    print!("  {name:<7} {:>8.1} {:>8.1} |", median(&f.total), worst(&f.total));
    for p in &f.parts {
        print!(" {:>7.1}", median(p));
    }
    println!(
        " | {:>6.0} {:>8.0} | {:>5.1} {:>6.1} | {:>6} {:>4} {:>4} {:>7} {:>6} {:>6.0} {:>6.0}",
        a[a.len() / 2],
        b[b.len() / 2],
        f.styled as f64 / n as f64,
        f.updates as f64 / n as f64,
        f.stats.instances,
        f.stats.batches,
        f.stats.clips,
        f.upload,
        f.cmds,
        f.kept as f64 / n as f64,
        f.stored as f64 / n as f64
    );
    // the slowest frame, when it is far from the median: its parts
    if let Some((k, &t)) = f.total.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).filter(|(_, t)| **t > 4.0 * median(&f.total) && **t > 500.0) {
        let per: Vec<String> = PARTS.iter().zip(&f.parts).map(|(p, v)| format!("{p} {:.0}", v[k])).collect();
        let sprites = f.sprites.get(k).map_or(String::new(), |n| format!(", {n} sprites drawn into the atlas"));
        println!("          the slowest frame (number {k}, {t:.0} us): {}{sprites}; frames over 1 ms: {}; sprites drawn in all: {}", per.join(", "), f.total.iter().filter(|t| **t > 1000.0).count(), f.sprites.iter().sum::<usize>());
    }
    if rf_util::env::on("RF_INTERACT_ALLOCS") {
        let per: Vec<String> = PARTS.iter().zip(f.part_allocs).map(|(p, a)| format!("{p} {:.1}", a as f64 / n as f64)).collect();
        println!("          allocations per frame by part: {}", per.join(", "));
    }
}

/// The time of each rf-trace zone per frame, the longest first.
fn print_zones(collector: &mut rf_trace::Collector, frames: usize) {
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
}

fn interactions(nodes: usize, only: &[String]) {
    let mut app = App::new(nodes);
    println!("\nform of {} nodes ({} asked), window {W}x{H}", app.nodes(), nodes);
    println!(
        "  {:<7} {:>8} {:>8} | {:>7} {:>7} {:>7} {:>7} {:>7} | {:>6} {:>8} | {:>5} {:>6} | {:>6} {:>4} {:>4} {:>7} {:>6} {:>6} {:>6}",
        "", "frame us", "worst", "input", "update", "widgets", "list", "gpu", "allocs", "bytes", "style", "update", "inst", "bat", "clip", "upload", "cmds", "kept", "stored"
    );
    let zones = rf_util::env::on("RF_INTERACT_ZONES");
    rf_trace::set_enabled(zones);
    let mut collector = zones.then(|| rf_trace::Collector::new(60.0));
    // (`RF_INTERACT_FRAMES`: more frames, to sample the bench with a debugger)
    let n: usize = rf_util::env::number("RF_INTERACT_FRAMES").unwrap_or(120);
    let wanted = |name: &str| only.is_empty() || only.iter().any(|o| o == name);
    let mut done = |name: &str, f: Frames, app: &mut App| {
        report(name, &f);
        if let Some(c) = collector.as_mut() {
            print_zones(c, f.total.len());
        }
        app.settle();
        if let Some(c) = collector.as_mut() {
            c.collect();
            c.clear();
        }
    };

    if wanted("wake") {
        let mut f = Frames::default();
        for _ in 0..n {
            app.frame(None, &mut f);
        }
        done("wake", f, &mut app);
    }
    if wanted("hover") {
        // the rows on screen, top to bottom and back
        let rows: Vec<(f32, f32)> = {
            let ctx = app.ui.context();
            let ty = ctx.registry().find(ctx.intern("input")).expect("input type");
            ctx.tree().iter().filter(|n| n.ty == ty).filter_map(|n| app.ui.screen_rect(n.id)).filter(|r| r.y > 40.0 && r.y + r.height < H).map(|r| (r.x - 60.0, r.y + r.height / 2.0)).take(40).collect()
        };
        if rows.len() <= 4 {
            let ctx = app.ui.context();
            let ty = ctx.registry().find(ctx.intern("input")).expect("input type");
            let all: Vec<_> = ctx.tree().iter().filter(|n| n.ty == ty).take(6).map(|n| app.ui.screen_rect(n.id)).collect();
            panic!("rows on screen: {rows:?}; the first inputs: {all:?}; views: {:?}", app.ui.screen_rect(app.ui.find("views").unwrap()));
        }
        let mut f = Frames::default();
        app.frame(Some(Input::PointerMove { x: rows[0].0, y: rows[0].1 }), &mut Frames::default());
        for i in 0..n {
            let k = i % (2 * rows.len() - 2);
            let (x, y) = rows[if k < rows.len() { k } else { 2 * rows.len() - 2 - k }];
            app.frame(Some(Input::PointerMove { x, y }), &mut f);
        }
        done("hover", f, &mut app);
        app.frame(Some(Input::PointerLeave), &mut Frames::default());
    }
    if wanted("type") {
        let name = app.ui.find("name").unwrap();
        let (x, y) = app.center(name);
        app.click(x, y);
        let mut f = Frames::default();
        for i in 0..n {
            let c = (b'a' + (i % 26) as u8) as char;
            app.frame(Some(Input::Text(c.to_string())), &mut f);
        }
        done("type", f, &mut app);
    }
    if wanted("caret") {
        let name = app.ui.find("name").unwrap();
        let (x, y) = app.center(name);
        app.click(x, y);
        let mut f = Frames::default();
        for _ in 0..n {
            app.tick(0.5);
            app.frame(None, &mut f);
        }
        println!("          (focused text field: is_animating {}, next_frame_in {:?})", app.ui.is_animating(), app.ui.next_frame_in());
        done("caret", f, &mut app);
    }
    if wanted("slider") && !plain() {
        let slider = app.ui.find("amount").unwrap();
        let r = app.ui.screen_rect(slider).unwrap();
        let (x, y) = app.center(slider);
        let mut f = Frames::default();
        app.frame(Some(Input::PointerMove { x, y }), &mut Frames::default());
        app.frame(Some(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }), &mut Frames::default());
        for i in 0..n {
            let t = ((i as f32 * 0.21).sin() * 0.45 + 0.5) * r.width;
            app.frame(Some(Input::PointerMove { x: r.x + t, y }), &mut f);
        }
        app.frame(Some(Input::PointerUp { x, y, button: PointerButton::Primary }), &mut Frames::default());
        done("slider", f, &mut app);
    }
    for (name, id) in [("spin", "spinner"), ("grow", "bar")] {
        if !wanted(name) {
            continue;
        }
        let node = app.ui.find(id).unwrap();
        app.ui.add_class(node, "on").unwrap();
        app.frame(None, &mut Frames::default());
        let mut f = Frames::default();
        for _ in 0..n {
            app.tick(1.0 / 60.0);
            app.frame(None, &mut f);
        }
        app.ui.remove_class(node, "on").unwrap();
        done(name, f, &mut app);
    }
    if wanted("resize") {
        let mut f = Frames::default();
        for i in 0..n {
            app.size = (W - 200.0 + i as f32, H);
            app.frame(None, &mut f);
        }
        app.size = (W, H);
        done("resize", f, &mut app);
    }
}

/// The modeler (the markup app of the tests, about 800 nodes with a dock,
/// trees and a property grid; its timeline panel is app code and empty here): the UI side of a pointer that
/// moves over the whole window, of clicks, and of frames where only the
/// clock moves. The parts: input, the app's frame (update and widgets),
/// the display list, the GPU builder.
fn modeler_case() {
    let (w, h) = (1920.0f32, 1080.0f32);
    let mut ui = Ui::new();
    ui.set_time(0.0);
    let mut m = modeler::open(&mut ui, "dark", "en");
    for v in ["top", "front", "right", "persp"] {
        ui.set_image(&format!("view-{v}-3d"), 64, 64, vec![0xFF2A_2D33; 64 * 64]);
    }
    let mut gpu = rf_render::gpu::Builder::new(Default::default());
    let mut time = 0.0;
    let mut frame = |ui: &mut Ui, m: &mut modeler::Modeler, event: Option<Input>, into: &mut Frames| {
        let (a0, b0) = (ALLOCS.load(Ordering::Relaxed), BYTES.load(Ordering::Relaxed));
        let mut part = [0.0f64; 5];
        let mut t = Instant::now();
        let mut lap = |i: usize, part: &mut [f64; 5]| {
            part[i] += t.elapsed().as_nanos() as f64 / 1000.0;
            t = Instant::now();
        };
        if let Some(e) = event {
            let actions = m.widgets.input(ui, e);
            m.widgets.handle_all(ui, actions);
        }
        lap(0, &mut part);
        m.frame(ui, w, h);
        lap(1, &mut part);
        let drew = ui.needs_render(w, h);
        ui.prepare_frame(w, h);
        lap(3, &mut part);
        if drew {
            let (list, fonts) = ui.prepare_frame(w, h);
            let f = gpu.build(list, fonts, w as u32, h as u32, 1.0);
            into.upload = std::mem::size_of_val(f.instances) + std::mem::size_of_val(f.clips);
            gpu.uploads_done();
            into.stats = gpu.stats();
            into.kept += into.stats.kept_instances;
            into.stored += into.stats.stored_instances;
            into.updates += 1; // (here: frames that were drawn)
        }
        into.sprites.push(if drew { gpu.stats().sprites_drawn } else { 0 });
        lap(4, &mut part);
        into.cmds = ui.prepare_frame(w, h).0.total_len();
        into.styled += ui.stats().styled;
        for (i, p) in part.iter().enumerate() {
            into.parts[i].push(*p);
        }
        into.total.push(part.iter().sum());
        into.allocs.push(ALLOCS.load(Ordering::Relaxed) - a0);
        into.bytes.push(BYTES.load(Ordering::Relaxed) - b0);
    };
    // the first frame: every glyph, icon and path is drawn into the atlas
    let mut first = Frames::default();
    frame(&mut ui, &mut m, None, &mut first);
    println!(
        "\nmodeler, the first frame: update {:.0} us, display list {:.0} us, GPU builder {:.0} us ({} sprites drawn, {} of them glyphs in {} us; {} instances)",
        first.parts[1][0], first.parts[3][0], first.parts[4][0], first.stats.sprites_drawn, first.stats.glyphs_drawn, first.stats.glyph_micros, first.stats.instances
    );
    for _ in 0..8 {
        frame(&mut ui, &mut m, None, &mut Frames::default());
    }
    time += 3.0;
    ui.set_time(time);
    for _ in 0..4 {
        frame(&mut ui, &mut m, None, &mut Frames::default());
    }
    println!("\nmodeler: {} nodes, window {w}x{h} (update = the app's frame: Ui::update and its widgets; the update column: frames drawn / frames)", ui.context().tree().iter().count());
    println!(
        "  {:<7} {:>8} {:>8} | {:>7} {:>7} {:>7} {:>7} {:>7} | {:>6} {:>8} | {:>5} {:>6} | {:>6} {:>4} {:>4} {:>7} {:>6} {:>6} {:>6}",
        "", "frame us", "worst", "input", "update", "widgets", "list", "gpu", "allocs", "bytes", "style", "drawn", "inst", "bat", "clip", "upload", "cmds", "kept", "stored"
    );
    // nothing changes
    let mut f = Frames::default();
    for _ in 0..120 {
        frame(&mut ui, &mut m, None, &mut f);
    }
    report("wake", &f);
    // the pointer crosses the window on a zigzag
    let mut f = Frames::default();
    for i in 0..480 {
        let t = i as f32 / 480.0;
        let (x, y) = (20.0 + t * (w - 40.0), 20.0 + ((t * 7.0).fract()) * (h - 40.0));
        frame(&mut ui, &mut m, Some(Input::PointerMove { x, y }), &mut f);
    }
    report("hover", &f);
    // clicks on a grid of places (buttons, rows, tabs: whatever is there)
    let mut f = Frames::default();
    for i in 0..60 {
        let (x, y) = (40.0 + (i % 10) as f32 * (w - 80.0) / 9.0, 30.0 + (i / 10) as f32 * (h - 60.0) / 5.0);
        frame(&mut ui, &mut m, Some(Input::PointerMove { x, y }), &mut Frames::default());
        frame(&mut ui, &mut m, Some(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }), &mut f);
        frame(&mut ui, &mut m, Some(Input::PointerUp { x, y, button: PointerButton::Primary }), &mut f);
        // (close what the click opened)
        frame(&mut ui, &mut m, Some(Input::Key { key: renderfi::Key::Escape, pressed: true, mods: Modifiers::default() }), &mut Frames::default());
    }
    report("click", &f);
    // the clock moves (transitions the clicks started run out)
    let mut f = Frames::default();
    for _ in 0..120 {
        time += 1.0 / 60.0;
        ui.set_time(time);
        frame(&mut ui, &mut m, None, &mut f);
    }
    report("clock", &f);
}

/// A picture shown at another size than its pixels: the GPU builder
/// scales it on the CPU into the atlas (`rf_render::gpu` sprites). The
/// first frame, a frame where nothing changed, frames where the box of
/// the picture gets a pixel smaller (a window being resized, an animated
/// size), and frames where the pixels are replaced (a video, a 3D view).
fn image_case() {
    let build_us = |ui: &mut Ui, gpu: &mut rf_render::gpu::Builder| {
        let (list, fonts) = ui.prepare_frame(W, H);
        let t = Instant::now();
        gpu.build(list, fonts, W as u32, H as u32, 1.0);
        gpu.uploads_done();
        t.elapsed().as_nanos() as f64 / 1000.0
    };
    println!("\na picture of 512 x 512 pixels shown at another size (GPU builder, microseconds per frame; window {W}x{H})");
    println!("  {:>12} {:>12} {:>12} {:>14} {:>16} {:>14}", "shown at", "first frame", "no change", "box 1 px less", "pixels replaced", "ns per pixel");
    // (square boxes: a picture keeps its shape inside its box)
    for (w, h) in [(256.0f32, 256.0f32), (600.0, 600.0), (900.0, 900.0)] {
        let mut ui = Ui::new();
        ui.set_time(0.0);
        let pixels: Vec<u32> = (0..512u32 * 512).map(|i| 0xFF00_0000 | (i.wrapping_mul(2_654_435_761) >> 8)).collect();
        ui.set_image("pic", 512, 512, pixels.clone());
        let root = ui.load_markup(&format!("<box style=\"width: 100%; height: 100%\"><image id=\"pic\" src=\"pic\" style=\"width: {w}; height: {h}\"/></box>")).unwrap();
        ui.set_root(root).unwrap();
        let pic = ui.find("pic").unwrap();
        let mut gpu = rf_render::gpu::Builder::new(Default::default());
        let first = build_us(&mut ui, &mut gpu);
        let mut same = Vec::new();
        for _ in 0..20 {
            same.push(build_us(&mut ui, &mut gpu));
        }
        let mut grow = Vec::new();
        for i in 1..=20 {
            ui.set_style(pic, &format!("width: {}; height: {}", w - i as f32, h - i as f32)).unwrap();
            grow.push(build_us(&mut ui, &mut gpu));
        }
        ui.set_style(pic, &format!("width: {w}; height: {h}")).unwrap();
        build_us(&mut ui, &mut gpu);
        let mut replaced = Vec::new();
        for i in 0..20u32 {
            let mut px = pixels.clone();
            px[0] = 0xFF00_0000 | i;
            ui.set_image("pic", 512, 512, px);
            replaced.push(build_us(&mut ui, &mut gpu));
        }
        println!("  {:>12} {first:>12.0} {:>12.1} {:>14.0} {:>16.0} {:>14.1}", format!("{w} x {h}"), median(&same), median(&grow), median(&replaced), median(&grow) * 1000.0 / ((w - 10.0) * (h - 10.0)) as f64);
    }
}

/// What a new `Ui` costs before it has a node: a second window, a tool
/// window, a document in a view. Median of 30, in microseconds.
fn new_ui_case() {
    const REPS: usize = 30;
    let mut parts: [Vec<f64>; 6] = Default::default();
    let mut allocs = 0;
    let mut bytes = 0;
    let mut big = [(0u64, 0u64, 0usize); 6];
    for _ in 0..REPS {
        let (a0, l0) = (ALLOCS.load(Ordering::Relaxed), LIVE.load(Ordering::Relaxed));
        let mut t = Instant::now();
        let mut lap = |i: usize, parts: &mut [Vec<f64>; 6]| {
            parts[i].push(t.elapsed().as_nanos() as f64 / 1000.0);
            big[i] = (BIG.swap(0, Ordering::Relaxed), BIG_COUNT.swap(0, Ordering::Relaxed), BIGGEST.swap(0, Ordering::Relaxed));
            t = Instant::now();
        };
        BIG.store(0, Ordering::Relaxed);
        BIG_COUNT.store(0, Ordering::Relaxed);
        BIGGEST.store(0, Ordering::Relaxed);
        let mut ui = Ui::new();
        lap(0, &mut parts);
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
        lap(1, &mut parts);
        ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
        lap(2, &mut parts);
        ui.set_stylesheet("app", STYLE).unwrap();
        lap(3, &mut parts);
        let root = ui.load_markup(SHELL).unwrap();
        ui.set_root(root).unwrap();
        let widgets = Widgets::new(&mut ui).unwrap();
        lap(4, &mut parts);
        ui.update(W, H);
        lap(5, &mut parts);
        allocs = ALLOCS.load(Ordering::Relaxed) - a0;
        bytes = LIVE.load(Ordering::Relaxed) - l0;
        drop(widgets);
        drop(ui);
    }
    println!("\na new Ui with the widgets and a small shell (median of {REPS}, microseconds):");
    for ((name, v), big) in ["Ui::new", "rf_widgets::install", "set_stylesheet(widgets): parse and index", "set_stylesheet(app): parse and index again", "shell markup, Widgets::new", "the first update"].iter().zip(&parts).zip(big) {
        println!("  {:>9.1}  {name:<44} allocations of 64 KB and more: {} with {:.0} KB in all, the biggest {:.0} KB", median(v), big.1, big.0 as f64 / 1024.0, big.2 as f64 / 1024.0);
    }
    println!("  {:>9.1}  in all; {allocs} allocations, {:.0} KB live heap; the widget stylesheet is {:.1} KB of CSS", parts.iter().map(|v| median(v)).sum::<f64>(), bytes as f64 / 1024.0, rf_widgets::STYLE.len() as f64 / 1024.0);
}

/// Heap bytes per node for `count` nodes of one kind.
fn memory(only: &[String]) {
    // (`RF_INTERACT_COUNT`: more items, to sample one kind with a debugger)
    let count: usize = rf_util::env::number("RF_INTERACT_COUNT").unwrap_or(2000);
    let kinds: [(&str, &str); 9] = [
        ("box (no class)", "<box/>"),
        ("box (one class)", "<box class=\"item\"/>"),
        ("text", "<text class=\"item\">Row number NNN</text>"),
        ("button", "<button><text>Button NNN</text></button>"),
        ("checkbox", "<checkbox>Check NNN</checkbox>"),
        ("input", "<input class=\"field\" placeholder=\"Value NNN\"/>"),
        ("slider", "<slider min=\"0\" max=\"100\" value=\"50\"/>"),
        ("select (3 options)", "<select class=\"field\" value=\"b\"><option value=\"a\">Low</option><option value=\"b\">Medium</option><option value=\"c\">High</option></select>"),
        ("form row", "<box class=\"row\"><text class=\"label\">Field NNN</text><input class=\"field\" placeholder=\"Value NNN\"/></box>"),
    ];
    println!("\nheap bytes for {count} of each (live heap, counting allocator); per item and per node;");
    println!("load us, update us: the time to make one item from markup and to style and lay it out the first time (every text is new)");
    println!("  {:<20} {:>6} {:>12} {:>12} {:>12} {:>12} {:>10} | {:>10} {:>12} {:>12}", "kind", "nodes", "tree B/item", "+update", "+list+gpu", "= B/item", "B/node", "load us", "update us", "allocs/item");
    for (name, one) in kinds {
        if !only.is_empty() && !only.iter().any(|o| name.starts_with(o.as_str())) {
            continue;
        }
        let mut app = App::new(10);
        let views = app.ui.find("views").unwrap();
        let before_nodes = app.nodes();
        let mut s = String::from("<box>");
        for i in 0..count {
            s.push_str(&one.replace("NNN", &i.to_string()));
        }
        s.push_str("</box>");
        let l0 = LIVE.load(Ordering::Relaxed);
        let (t0, a0) = (Instant::now(), ALLOCS.load(Ordering::Relaxed));
        let view = app.ui.load_markup(&s).unwrap();
        app.ui.append_child(views, view).unwrap();
        let load_us = t0.elapsed().as_nanos() as f64 / 1000.0 / count as f64;
        let l1 = LIVE.load(Ordering::Relaxed);
        let t1 = Instant::now();
        for _ in 0..4 {
            app.ui.update(W, H);
            if !app.widgets.frame(&mut app.ui) {
                break;
            }
        }
        let update_us = t1.elapsed().as_nanos() as f64 / 1000.0 / count as f64;
        let allocs = (ALLOCS.load(Ordering::Relaxed) - a0) as f64 / count as f64;
        let l2 = LIVE.load(Ordering::Relaxed);
        app.settle();
        let l3 = LIVE.load(Ordering::Relaxed);
        let nodes = app.nodes() - before_nodes;
        let per = |a: usize, b: usize| (b as f64 - a as f64) / count as f64;
        println!(
            "  {name:<20} {:>6.1} {:>12.0} {:>12.0} {:>12.0} {:>12.0} {:>10.0} | {load_us:>10.2} {update_us:>12.2} {allocs:>12.1}",
            nodes as f64 / count as f64,
            per(l0, l1),
            per(l1, l2),
            per(l2, l3),
            per(l0, l3),
            (l3 as f64 - l0 as f64) / nodes as f64
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "memory") {
        let only: Vec<String> = args.iter().filter(|a| *a != "memory").cloned().collect();
        memory(&only);
        return;
    }
    if args.iter().any(|a| a == "image") {
        image_case();
        return;
    }
    if args.iter().any(|a| a == "ui") {
        new_ui_case();
        return;
    }
    if args.iter().any(|a| a == "modeler") {
        modeler_case();
        return;
    }
    let sizes: Vec<usize> = args.iter().filter_map(|a| a.parse().ok()).collect();
    let only: Vec<String> = args.iter().filter(|a| a.parse::<usize>().is_err()).cloned().collect();
    let sizes = if sizes.is_empty() { vec![1000, 10_000, 50_000] } else { sizes };
    println!("times in microseconds, median of 120 frames; allocs and bytes are the median per frame;");
    println!("style = nodes styled per frame, update = Ui::update calls per frame; inst/bat/clip/upload/cmds are of the last frame;");
    println!("kept = instances the GPU builder took from kept pieces, stored = instances it copied into new kept pieces (both per frame)");
    for n in sizes {
        interactions(n, &only);
    }
}
