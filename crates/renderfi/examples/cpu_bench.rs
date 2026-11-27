//! How fast the CPU renderer (fatmap) draws interactive frames.
//!
//!   cargo run --release -p renderfi --example cpu_bench
//!   cargo run --release -p renderfi --example cpu_bench -- modeler 4k     # one app, one size
//!
//! Two apps (the modeler and the skin gallery) at three window sizes:
//! 1080p at scale 1, 1440p at scale 1.5 and 4K at scale 2 (the sizes are
//! device pixels). For each one it prints:
//!
//! - a full frame, and what each kind of command costs alone;
//! - frames of a hover, a click, a slider drag, a scroll and an animation:
//!   the render time (median and worst) and how much of the window was
//!   drawn again;
//! - the parts of the render time (the `cpu.*` zones of rf-trace);
//! - memory allocations per frame (Rust side) and new fatmap surfaces.
//!
//! `RF_BENCH_FULL=1` draws every frame in full (no damage regions), to
//! compare. Nothing is shown: there is no window.

#[path = "../../../examples/skins/demo.rs"]
mod gallery;
#[path = "../tests/common/modeler.rs"]
mod modeler;

use renderfi::{DisplayList, Input, Modifiers, NodeId, PointerButton, Ui};
use rf_render::Cmd;
use rf_render::{FatmapRenderer, Surface};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Counts the allocations of the Rust side.
struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(new_size as u64, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// An app the bench can drive.
trait App {
    fn ui(&mut self) -> &mut Ui;
    fn input(&mut self, e: Input);
    /// What the app does after each update (widgets, timeline).
    fn frame(&mut self, w: f32, h: f32);
}

struct ModelerApp {
    ui: Ui,
    m: modeler::Modeler,
}

impl App for ModelerApp {
    fn ui(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, e: Input) {
        let actions = self.m.timeline.input(&mut self.ui, &mut self.m.widgets, &mut self.m.scene, e);
        self.m.widgets.handle_all(&mut self.ui, actions);
    }
    fn frame(&mut self, w: f32, h: f32) {
        self.m.frame(&mut self.ui, w, h);
    }
}

struct GalleryApp {
    ui: Ui,
    g: gallery::Gallery,
}

impl App for GalleryApp {
    fn ui(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, e: Input) {
        self.g.input(&mut self.ui, e);
    }
    fn frame(&mut self, w: f32, h: f32) {
        self.ui.update(w, h);
        self.g.frame(&mut self.ui);
    }
}

fn open(name: &str, device: (u32, u32), scale: f32) -> Box<dyn App> {
    let mut ui = Ui::new();
    ui.set_time(0.0);
    ui.set_pixel_scale(scale);
    if name == "modeler" {
        let m = modeler::open(&mut ui, "dark", "en");
        // the 3D views show pixels at device size, as the app's do
        for v in ["top", "front", "right", "persp"] {
            let (w, h) = (device.0 / 3, device.1 / 3);
            let pixels = (0..w * h).map(|i| 0xFF2A_2D33 + ((i % w) * 40 / w) + (((i / w) * 40 / h) << 8)).collect();
            ui.set_image(&format!("view-{v}-3d"), w, h, pixels);
        }
        Box::new(ModelerApp { ui, m })
    } else {
        let g = gallery::load(&mut ui, rf_widgets::skin::Skin::default(), rf_widgets::skin::Scheme::Dark);
        Box::new(GalleryApp { ui, g })
    }
}

/// The first node of type `ty` that is on screen.
fn first_of(ui: &Ui, ty: &str, w: f32, h: f32) -> Option<NodeId> {
    let ctx = ui.context();
    let ty = ctx.registry().find(ctx.intern(ty))?;
    ctx.tree().iter().filter(|n| n.ty == ty).map(|n| n.id).find(|&n| ui.screen_rect(n).is_some_and(|r| r.width > 4.0 && r.height > 4.0 && r.x >= 0.0 && r.y >= 0.0 && r.x + r.width <= w && r.y + r.height <= h))
}

fn center(ui: &Ui, n: NodeId) -> (f32, f32) {
    let r = ui.screen_rect(n).expect("on screen");
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// Times of the frames of one scenario.
#[derive(Default)]
struct Times {
    render_us: Vec<f64>,
    /// The part of the window drawn again, 0 to 1.
    drawn: Vec<f64>,
    allocs: u64,
    bytes: u64,
    surfaces: u64,
    /// Page faults of the process during the renders: fresh memory pages
    /// the OS had to give (a big allocation per frame shows up here).
    faults: u64,
}

impl Times {
    fn line(&self, name: &str) -> String {
        if self.render_us.is_empty() {
            return format!("  {name:<12} (nothing to draw)");
        }
        let mut t = self.render_us.clone();
        t.sort_by(f64::total_cmp);
        let n = t.len() as f64;
        let drawn = self.drawn.iter().sum::<f64>() / n * 100.0;
        format!(
            "  {name:<12} {:>4} frames  render median {:>8.3} ms  worst {:>8.3} ms  drawn {:>5.1}%  allocs/frame {:>6.0} ({:>7.1} KB)  surfaces/frame {:>5.1}  page faults/frame {:>7.0}",
            t.len(),
            t[t.len() / 2] / 1000.0,
            t[t.len() - 1] / 1000.0,
            drawn,
            self.allocs as f64 / n,
            self.bytes as f64 / n / 1024.0,
            self.surfaces as f64 / n,
            self.faults as f64 / n
        )
    }
}

struct Bench {
    app: Box<dyn App>,
    renderer: FatmapRenderer,
    surface: Surface,
    scale: f32,
    size: (f32, f32),
    time: f64,
    full: bool,
}

impl Bench {
    /// One frame as an app draws it: update, the app's own work, render.
    /// The time of the render alone is recorded.
    fn draw(&mut self, into: &mut Times) {
        let (w, h) = self.size;
        self.app.frame(w, h);
        let ui = self.app.ui();
        if !ui.needs_render(w, h) {
            return;
        }
        ui.set_pixel_scale(self.scale);
        let (list, fonts) = ui.prepare_frame(w, h);
        let (allocs, bytes, surfaces) = (ALLOCS.load(Ordering::Relaxed), BYTES.load(Ordering::Relaxed), rf_render::surfaces_created());
        let faults = page_faults();
        let t = Instant::now();
        let pixels = (self.surface.width() * self.surface.height()) as f64;
        let drawn = if self.full {
            self.renderer.render(list, fonts, &mut self.surface, self.scale, 0xFF00_0000);
            pixels
        } else {
            self.renderer.render_changes(list, fonts, &mut self.surface, self.scale, 0xFF00_0000).iter().map(|r| r.area() as f64).sum()
        };
        into.render_us.push(t.elapsed().as_nanos() as f64 / 1000.0);
        into.drawn.push(drawn / pixels);
        into.allocs += ALLOCS.load(Ordering::Relaxed) - allocs;
        into.bytes += BYTES.load(Ordering::Relaxed) - bytes;
        into.surfaces += rf_render::surfaces_created() - surfaces;
        into.faults += page_faults().saturating_sub(faults);
    }

    fn send(&mut self, e: Input, into: &mut Times) {
        self.app.input(e);
        self.draw(into);
    }

    /// Let animations end, without recording.
    fn settle(&mut self) {
        let mut unused = Times::default();
        for _ in 0..8 {
            self.draw(&mut unused);
        }
        self.time += 3.0;
        self.app.ui().set_time(self.time);
        for _ in 0..4 {
            self.draw(&mut unused);
        }
    }

    fn hover(&mut self) -> Times {
        let mut t = Times::default();
        let (w, h) = self.size;
        let Some(button) = first_of(self.app.ui(), "button", w, h) else { return t };
        let (x, y) = center(self.app.ui(), button);
        // in and out of the button, and along its row
        for i in 0..60 {
            let dx = (i % 12) as f32 * 14.0 - 40.0;
            self.send(Input::PointerMove { x: x + dx, y: y + (i % 3) as f32 }, &mut t);
        }
        t
    }

    fn click(&mut self) -> Times {
        let mut t = Times::default();
        let (w, h) = self.size;
        let Some(button) = first_of(self.app.ui(), "button", w, h) else { return t };
        let (x, y) = center(self.app.ui(), button);
        self.send(Input::PointerMove { x, y }, &mut Times::default());
        for _ in 0..20 {
            self.send(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }, &mut t);
            self.send(Input::PointerUp { x, y, button: PointerButton::Primary }, &mut t);
        }
        t
    }

    fn slider(&mut self) -> Times {
        let mut t = Times::default();
        let (w, h) = self.size;
        let Some(slider) = first_of(self.app.ui(), "slider", w, h).or_else(|| first_of(self.app.ui(), "number-field", w, h)) else { return t };
        let r = self.app.ui().screen_rect(slider).expect("on screen");
        let (x, y) = (r.x + r.width * 0.3, r.y + r.height / 2.0);
        self.send(Input::PointerMove { x, y }, &mut Times::default());
        self.send(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }, &mut t);
        for i in 0..60 {
            let f = (i as f32 / 60.0 * std::f32::consts::TAU).sin();
            self.send(Input::PointerMove { x: x + f * r.width * 0.25, y }, &mut t);
        }
        self.send(Input::PointerUp { x, y, button: PointerButton::Primary }, &mut t);
        t
    }

    fn scroll(&mut self) -> Times {
        let mut t = Times::default();
        let (w, h) = self.size;
        let Some(tree) = first_of(self.app.ui(), "tree-view", w, h) else { return t };
        let (x, y) = center(self.app.ui(), tree);
        self.send(Input::PointerMove { x, y }, &mut Times::default());
        for i in 0..60 {
            let dy = if i < 30 { -24.0 } else { 24.0 };
            self.send(Input::Wheel { dx: 0.0, dy }, &mut t);
        }
        t
    }

    /// A transition: a toggle or a checkbox is clicked, then time goes on
    /// in steps of a 120 Hz screen until nothing moves.
    fn animation(&mut self) -> Times {
        let mut t = Times::default();
        let (w, h) = self.size;
        let Some(toggle) = ["toggle", "checkbox", "button"].iter().find_map(|ty| first_of(self.app.ui(), ty, w, h)) else { return t };
        let (x, y) = center(self.app.ui(), toggle);
        for _ in 0..4 {
            self.send(Input::PointerMove { x, y }, &mut Times::default());
            self.send(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }, &mut t);
            self.send(Input::PointerUp { x, y, button: PointerButton::Primary }, &mut t);
            for _ in 0..40 {
                self.time += 1.0 / 120.0;
                self.app.ui().set_time(self.time);
                self.draw(&mut t);
            }
        }
        t
    }
}

/// The zones of the CPU renderer since the collector was cleared: the
/// time of each per drawn frame. `cpu.render` is the whole render; the
/// others are parts of it (`cpu.flush` is fatmap drawing the recorded
/// commands, on all threads for large boxes).
fn zone_times(collector: &mut rf_trace::Collector, frames: usize) -> String {
    collector.collect();
    let capture = collector.capture();
    let mut total: Vec<(String, u64, u64)> = Vec::new();
    for zone in capture.threads.iter().flat_map(|t| t.rows.iter().flatten()) {
        let name = capture.name(zone.name);
        if !name.starts_with("cpu.") {
            continue;
        }
        match total.iter_mut().find(|t| t.0 == name) {
            Some(t) => (t.1, t.2) = (t.1 + zone.duration(), t.2 + 1),
            None => total.push((name.to_string(), zone.duration(), 1)),
        }
    }
    total.sort_by_key(|t| std::cmp::Reverse(t.1));
    let per_frame = |ns: u64| ns as f64 / 1e6 / frames.max(1) as f64;
    total.iter().map(|(name, ns, count)| format!("{} {:.3} ms ({:.1}x)", &name[4..], per_frame(*ns), *count as f64 / frames.max(1) as f64)).collect::<Vec<_>>().join(", ")
}

/// Says which drawing commands stay in a list.
type Keep = fn(&Cmd) -> bool;

/// `list` with no nested lists, and only the commands `keep` wants (clips
/// and transforms stay).
fn only(list: &DisplayList, keep: impl Fn(&Cmd) -> bool) -> DisplayList {
    let mut out = DisplayList::new();
    out.cmds = list.flatten().cmds.into_iter().filter(|c| matches!(c, Cmd::PushClip { .. } | Cmd::PopClip | Cmd::PushTransform { .. } | Cmd::PopTransform) || keep(c)).collect();
    out
}

/// The best of some runs of a full render of `list`, in ms.
fn full_ms(renderer: &mut FatmapRenderer, list: &DisplayList, fonts: &renderfi::FontCollection, surface: &mut Surface, scale: f32) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..7 {
        let t = Instant::now();
        renderer.render(list, fonts, surface, scale, 0xFF00_0000);
        best = best.min(t.elapsed().as_nanos() as f64 / 1e6);
    }
    best
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // names of apps and sizes pick what runs; without any of a kind, all of that kind run
    let wanted = |name: &str, all: &[&str]| !args.iter().any(|a| all.contains(&a.as_str())) || args.iter().any(|a| a == name);
    let full = std::env::var_os("RF_BENCH_FULL").is_some_and(|v| v != "0");
    println!("fatmap: {}", rf_render::cpu_info());
    // the renderer's own zones (rf-trace) give the parts of a frame
    rf_trace::set_enabled(true);
    let mut collector = rf_trace::Collector::new(30.0);
    for app_name in ["modeler", "gallery"] {
        if !wanted(app_name, &["modeler", "gallery"]) {
            continue;
        }
        for (size_name, device, scale) in [("1080p", (1920u32, 1080u32), 1.0f32), ("1440p", (2560, 1440), 1.5), ("4k", (3840, 2160), 2.0)] {
            if !wanted(size_name, &["1080p", "1440p", "4k"]) {
                continue;
            }
            let size = (device.0 as f32 / scale, device.1 as f32 / scale);
            let mut b = Bench { app: open(app_name, device, scale), renderer: FatmapRenderer::new(0), surface: Surface::new(device.0, device.1), scale, size, time: 0.0, full };
            b.settle();
            println!("\n{app_name} at {size_name}: {}x{} device pixels, scale {scale}{}", device.0, device.1, if full { " (every frame in full)" } else { "" });
            // a full frame, and each kind of command alone
            {
                let (w, h) = size;
                let ui = b.app.ui();
                ui.set_pixel_scale(scale);
                let (list, fonts) = ui.prepare_frame(w, h);
                let list = list.clone();
                let r = &mut b.renderer;
                let s = &mut b.surface;
                let count = |f: Keep| list.flatten().cmds.iter().filter(|c| f(c)).count();
                let kinds: [(&str, Keep); 7] = [
                    ("clear only", |_| false),
                    ("rects", |c| matches!(c, Cmd::Rect { .. })),
                    ("borders", |c| matches!(c, Cmd::Border { .. })),
                    ("text", |c| matches!(c, Cmd::Glyphs { .. })),
                    ("paths", |c| matches!(c, Cmd::Path { .. })),
                    ("images", |c| matches!(c, Cmd::Image { .. })),
                    ("shadows", |c| matches!(c, Cmd::Shadow { .. })),
                ];
                let ms = full_ms(r, &list, fonts, s, scale);
                println!("  full frame   {ms:>8.3} ms  ({} commands, {} round clips, {} of them drawn as masks)", list.total_len(), count(|c| matches!(c, Cmd::PushClip { radius, .. } if *radius > 0.0)), r.stats().round_clips);
                for (name, keep) in kinds {
                    let ms = full_ms(r, &only(&list, keep), fonts, s, scale);
                    println!("    {name:<10} {ms:>8.3} ms  ({} commands, {} masks)", count(keep), r.stats().round_clips);
                }
                // the surface shows the last test list: the next frame is a full one
                b.renderer.forget_target();
            }
            b.settle();
            for (name, run) in [("hover", Bench::hover as fn(&mut Bench) -> Times), ("click", Bench::click), ("slider drag", Bench::slider), ("scroll", Bench::scroll), ("animation", Bench::animation)] {
                collector.clear();
                let t = run(&mut b);
                println!("{}", t.line(name));
                if !t.render_us.is_empty() {
                    println!("  {:<12} per frame: {}", "", zone_times(&mut collector, t.render_us.len()));
                }
                b.settle();
            }
        }
    }
}

/// Page faults of this process so far (minor and major), or 0 where the
/// count is not known. Linux: getrusage; Windows: GetProcessMemoryInfo.
fn page_faults() -> u64 {
    #[cfg(target_os = "linux")]
    {
        #[repr(C)]
        struct Rusage {
            utime: [i64; 2],
            stime: [i64; 2],
            /// maxrss, ixrss, idrss, isrss, minflt, majflt, and the rest
            fields: [i64; 14],
        }
        unsafe extern "C" {
            fn getrusage(who: i32, usage: *mut Rusage) -> i32;
        }
        let mut u = Rusage { utime: [0; 2], stime: [0; 2], fields: [0; 14] };
        // SAFETY: RUSAGE_SELF (0) fills the struct.
        if unsafe { getrusage(0, &mut u) } == 0 {
            return (u.fields[4] + u.fields[5]) as u64;
        }
        0
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct Counters {
            cb: u32,
            page_fault_count: u32,
            rest: [usize; 8],
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
            fn K32GetProcessMemoryInfo(process: *mut std::ffi::c_void, counters: *mut Counters, cb: u32) -> i32;
        }
        let mut c = Counters { cb: size_of::<Counters>() as u32, ..Default::default() };
        // SAFETY: the struct is PROCESS_MEMORY_COUNTERS, with its size in cb.
        if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) } != 0 {
            return c.page_fault_count as u64;
        }
        0
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        0
    }
}
