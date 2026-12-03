//! The profiler on a made-up app, without a window: run a workload, look
//! at it in the viewer, and write pictures of the viewer.
//!
//!   cargo run --release -p rf-profiler --example demo
//!
//! Writes to `out/profiler/`:
//! - `frames.png`, `flame.png`, `table.png`, `light.png`, `docked.png`,
//!   `window.png` (in a window of its own): the viewer;
//! - `demo.json`: Chrome trace events (open it in ui.perfetto.dev);
//! - `demo.rftrace`: the binary capture (the viewer's Load reads it).
//!
//! The app's frames are drawn on the GPU when there is one (offscreen), so
//! the trace has a GPU lane. The pictures are made by the CPU renderer.

use renderfi::{Input, Modifiers, PointerButton, Rect, Ui};
use rf_profiler::{Options, Profiler};
use rf_trace::{counter, event, zone};
use rf_vulkan::{VulkanOptions, VulkanRenderer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use renderfi::time::Instant;

const W: f32 = 1480.0;
const H: f32 = 940.0;

const DARK: &str = r#"
:root { --rf-bg: #1d1f23; --rf-panel: #26282d; --rf-header: #2f3238; --rf-line: #3a3d44; --rf-fg: #d8dbe0; --rf-muted: #9aa0aa;
        --rf-accent: #4a8cff; --rf-accent-fg: #ffffff; --rf-button: #383b42; --rf-button-hover: #454953; --rf-field: #1b1d21;
        --rf-danger: #e5534b; --rf-ok: #3fb950; --rf-warn: #e0b45c }"#;
const LIGHT: &str = r#"
:root { --rf-bg: #f2f3f5; --rf-panel: #ffffff; --rf-header: #e4e6ea; --rf-line: #c9cdd4; --rf-fg: #22252a; --rf-muted: #636a75;
        --rf-accent: #2f6fe0; --rf-accent-fg: #ffffff; --rf-button: #e1e4e9; --rf-button-hover: #d3d7de; --rf-field: #f7f8fa;
        --rf-danger: #cf222e; --rf-ok: #1a7f37; --rf-warn: #b7791f }"#;

/// The app under test: a small dashboard that changes every frame.
const APP: &str = r##"
<box id="app" class="app">
  <style>
    .app { flex-direction: column; background-color: var(--rf-bg); color: var(--rf-fg); padding: 20; gap: 14; font-size: 13 }
    .card { flex-direction: column; background-color: var(--rf-panel); border-radius: 8; padding: 14; gap: 8; border-width: 1; border-color: var(--rf-line) }
    .row { flex-direction: row; gap: 14; align-items: center }
    .big { font-size: 26; font-weight: bold }
    .muted { color: var(--rf-muted) }
    .cell { width: 150; height: 26; border-radius: 4; background-color: var(--rf-field); padding: 0 8; justify-content: center }
    .bar { height: 8; border-radius: 4; background-color: var(--rf-accent) }
  </style>
  <text class="big">Simulation</text>
  <box class="row">
    <box class="card" style="width: 260"><text class="muted">Entities</text><text class="big" text={sim.entities}/></box>
    <box class="card" style="width: 260"><text class="muted">Step</text><text class="big" text={sim.step}/></box>
    <box class="card" style="flex-grow: 1"><text class="muted">Load</text><box id="load" class="bar" style="width: 40%"/></box>
  </box>
  <box class="card" style="flex-grow: 1">
    <text class="muted">Events</text>
    <box id="grid" style="flex-direction: row; flex-wrap: wrap; gap: 6"/>
  </box>
  <box id="dock" style="height: 0"/>
</box>"##;

fn spin(micros: u64) {
    let t = Instant::now();
    while t.elapsed() < Duration::from_micros(micros) {
        std::hint::spin_loop();
    }
}

/// A number that looks random and is the same in every run.
fn noise(i: u64) -> u64 {
    let x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (i >> 7);
    (x ^ (x >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 40
}

/// The app's own work of one frame, as nested zones.
fn simulate(frame: u64) {
    zone!("sim.update");
    let entities = 400 + (frame * 7) % 300;
    counter!("entities", entities);
    {
        zone!("sim.physics");
        for island in 0..3 {
            zone!("physics.island");
            spin(25 + noise(frame * 3 + island) % 40);
            {
                zone!("physics.collide");
                spin(15 + noise(frame + island) % 25);
            }
            zone!("physics.solve");
            spin(20);
        }
    }
    {
        zone!("sim.ai");
        for agent in 0..6 {
            zone!("ai.agent");
            spin(6 + noise(frame * 11 + agent) % 10);
        }
        if frame % 37 == 30 {
            // now and then the path finder has a bad day
            zone!("ai.pathfind");
            event!("path cache miss", frame);
            spin(9_000 + noise(frame) % 9_000);
        }
    }
    {
        zone!("sim.audio");
        spin(18);
    }
    counter!("queue", (frame % 23) as f64 * 1.5);
}

/// A worker thread with jobs of its own.
fn worker(stop: Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("asset worker".into())
        .spawn(move || {
            let mut job = 0u64;
            while !stop.load(Ordering::Relaxed) {
                {
                    zone!("asset.job");
                    {
                        zone!("asset.read");
                        spin(120 + noise(job) % 200);
                    }
                    {
                        zone!("asset.decode");
                        spin(400 + noise(job * 5) % 900);
                        zone!("asset.resample");
                        spin(150);
                    }
                    counter!("assets loaded", job + 1);
                }
                job += 1;
                std::thread::sleep(Duration::from_micros(1500));
            }
        })
        .expect("spawn")
}

struct Demo {
    ui: Ui,
    profiler: Profiler,
    gpu: Option<VulkanRenderer>,
    frame: u64,
}

impl Demo {
    /// One frame of the app's loop: its work, the UI, a draw, the frame mark.
    fn app_frame(&mut self) {
        simulate(self.frame);
        let ui = &mut self.ui;
        ui.set_data("sim.entities", format!("{}", 400 + (self.frame * 7) % 300));
        ui.set_data("sim.step", format!("{}", self.frame));
        let load = ui.find("load").unwrap();
        ui.set(load, "width", renderfi::Length::percent(20.0 + (self.frame % 60) as f32)).unwrap();
        if self.frame.is_multiple_of(4) {
            // the event list grows and is cut: nodes come and go
            let grid = ui.find("grid").unwrap();
            let cell = ui.add(Some(grid), "box", "").unwrap();
            ui.add_class(cell, "cell").unwrap();
            ui.add_text(cell, &format!("event {}", self.frame / 4), "").unwrap();
            let cells = ui.context().node(grid).unwrap().children.clone();
            if cells.len() > 40 {
                ui.destroy(cells[0]).unwrap();
            }
        }
        self.profiler.frame(ui);
        // the app's frame, with the viewer over it while it is open (what
        // rf_app::Renderer::draw does in a window with the tools installed)
        let (list, fonts) = ui.prepare_frame(W, H);
        match (&mut self.gpu, self.profiler.overlay()) {
            (Some(gpu), Some(rf_profiler::OverlayFrame { ui: viewer, mut lane })) => {
                let over = {
                    let _lane = lane.enter();
                    viewer.prepare_frame(W, H).0
                };
                let over = rf_vulkan::Overlay { list: over, lane: &mut lane };
                gpu.draw_offscreen_with_overlay(list, Some(over), fonts, W as u32, H as u32, 1.0, 0xFF00_0000, false).expect("gpu frame");
            }
            (Some(gpu), None) => gpu.draw_offscreen(list, fonts, W as u32, H as u32, 1.0, 0xFF00_0000, false).expect("gpu frame"),
            // no GPU: the frame ends with the display lists
            (None, Some(rf_profiler::OverlayFrame { ui: viewer, mut lane })) => {
                let _lane = lane.enter();
                viewer.prepare_frame(W, H);
            }
            (None, None) => {}
        }
        rf_trace::frame_mark();
        self.frame += 1;
    }

    /// The viewer after input: bring it up to date and lay it out.
    fn settle(&mut self) {
        for _ in 0..3 {
            self.profiler.frame(&mut self.ui);
            self.ui.update(W, H);
        }
    }

    fn input(&mut self, input: Input) {
        self.profiler.event(&mut self.ui, &input);
        self.settle();
    }

    fn rect(&self, part: &str) -> Rect {
        let ui = self.profiler.ui().unwrap_or(&self.ui);
        ui.layout(self.profiler.node(part).expect("the viewer is open")).expect("laid out").rect
    }

    fn move_to(&mut self, x: f32, y: f32) {
        self.input(Input::PointerMove { x, y });
    }

    fn click(&mut self, x: f32, y: f32) {
        self.move_to(x, y);
        self.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        self.input(Input::PointerUp { x, y, button: PointerButton::Primary });
    }

    fn ctrl_wheel(&mut self, x: f32, y: f32, dy: f32) {
        self.move_to(x, y);
        self.ui.set_modifiers(Modifiers { ctrl: true, ..Modifiers::default() });
        self.input(Input::Wheel { dx: 0.0, dy });
        self.ui.set_modifiers(Modifiers::default());
    }

    fn png(&mut self, name: &str) {
        self.settle();
        let path = format!("out/profiler/{name}.png");
        let mut surface = renderfi::Surface::new(W as u32, H as u32);
        self.ui.render_into(&mut surface, 1.0);
        if let Some(mut o) = self.profiler.overlay() {
            let _lane = o.lane.enter();
            o.ui.render_over(&mut surface, 1.0);
            for warning in o.ui.take_warnings() {
                eprintln!("warning: {warning}");
            }
        }
        surface.save(path.as_ref()).expect("png");
        for warning in self.ui.take_warnings() {
            eprintln!("warning: {warning}");
        }
        println!("wrote {path}");
    }
}

fn main() {
    std::fs::create_dir_all("out/profiler").unwrap();
    let mut ui = Ui::new();
    ui.set_stylesheet("theme", DARK).unwrap();
    let root = ui.load_markup(APP).expect("markup");
    ui.set_root(root).unwrap();
    ui.update(W, H);

    // the two lines an app adds: make the profiler, and call it in the loop
    // (`Demo::app_frame` and `Demo::input`). `background` records from the
    // start, so the viewer has something to show when it opens.
    let options = Options { background: true, path: "out/profiler/demo.rftrace".into(), ..Options::default() };
    let profiler = Profiler::with_options(&mut ui, options).expect("profiler");
    rf_trace::set_thread_name("main");

    let gpu = VulkanRenderer::new(&VulkanOptions::default()).ok();
    match &gpu {
        Some(g) => println!("drawing the app's frames with Vulkan on {} (GPU timing: {:?})", g.device_name(), g.gpu_timing()),
        None => println!("no Vulkan: the trace has no GPU lane"),
    }
    let mut demo = Demo { ui, profiler, gpu, frame: 0 };

    let stop = Arc::new(AtomicBool::new(false));
    let job = worker(stop.clone());
    let t = Instant::now();
    for _ in 0..260 {
        demo.app_frame();
        std::thread::sleep(Duration::from_micros(300)); // the wait for the next event
    }
    println!("260 app frames in {:.0} ms", t.elapsed().as_secs_f64() * 1e3);

    // Ctrl+Shift+P: the viewer opens over the app. A few more frames with
    // it open and live, so its own lane shows too.
    let hotkey = Modifiers { ctrl: true, shift: true, ..Modifiers::default() };
    demo.input(Input::Key { key: renderfi::Key::Char('P'), pressed: true, mods: hotkey });
    assert!(demo.profiler.is_open());
    for _ in 0..12 {
        demo.app_frame();
        std::thread::sleep(Duration::from_millis(12));
    }
    stop.store(true, Ordering::Relaxed);
    job.join().unwrap();
    if let Some(gpu) = &mut demo.gpu {
        gpu.collect_gpu_timing();
    }
    demo.settle();
    demo.profiler.set_paused(true);
    demo.settle();
    let capture = demo.profiler.capture();
    println!("captured {} zones on {} lanes, {} frames, {} counters", capture.zone_count(), capture.threads.len(), capture.frames.len(), capture.counters.len());

    // what the viewer itself cost while it was open and live (its own lane)
    for lane in capture.threads.iter().filter(|t| t.kind == rf_trace::LaneKind::Tool) {
        let mut cost: std::collections::BTreeMap<&str, (u64, u64)> = std::collections::BTreeMap::new();
        for z in lane.rows.iter().flatten() {
            let c = cost.entry(capture.name(z.name)).or_default();
            *c = (c.0 + 1, c.1 + z.duration());
        }
        for (name, (count, total)) in cost {
            println!("  {name:<26} {count:>4} x {:>7.1} us", total as f64 / count as f64 / 1e3);
        }
    }

    // 1. the frame bars: the pointer on a slow frame
    let bars = demo.profiler.bars();
    let slow = bars.iter().enumerate().filter(|(i, _)| *i + 20 < bars.len()).max_by_key(|(_, f)| f.cpu).map(|(i, _)| i).unwrap();
    let r = demo.rect("bars");
    let (first, bar_width) = rf_profiler::bar_layout(bars.len(), r.width);
    let bar_x = |i: usize| r.x + (i - first) as f32 * bar_width + bar_width / 2.0;
    demo.move_to(bar_x(slow), r.y + 60.0);
    demo.png("frames");

    // 2. the flame chart of an ordinary frame, zoomed in, with a zone under the pointer
    let ordinary = slow - 9;
    demo.click(bar_x(ordinary), r.y + 60.0);
    assert_eq!(demo.profiler.selection().map(|s| s.0), Some(bars[ordinary].index));
    let f = demo.rect("flame");
    demo.ctrl_wheel(f.x + f.width * 0.22, f.y + 60.0, -180.0);
    demo.move_to(f.x + f.width * 0.17, f.y + 18.0 + 18.0 * 2.0 + 9.0);
    println!("under the pointer: {:?}", demo.profiler.hovered().map(|h| demo.profiler.capture().name(h.zone.name).to_string()));
    demo.png("flame");

    // 3. the slow frame and its neighbours as a range; the table sorted by
    //    self time, one row chosen: its zones stand out in the flame chart
    let (a, b) = (bar_x(slow - 1), bar_x(slow + 1));
    demo.move_to(a, r.y + 60.0);
    demo.input(Input::PointerDown { x: a, y: r.y + 60.0, button: PointerButton::Primary, mods: Modifiers::default() });
    demo.move_to(b, r.y + 60.0);
    demo.input(Input::PointerUp { x: b, y: r.y + 60.0, button: PointerButton::Primary });
    let t = demo.rect("table");
    demo.click(t.x + t.width - 30.0, t.y + 10.0); // the "Self" title
    demo.click(t.x + 120.0, t.y + 22.0 + 20.0 * 2.0 + 10.0); // the third row
    demo.move_to(t.x + 200.0, t.y + 22.0 + 20.0 * 4.0 + 10.0);
    println!("table sorted by {:?}; highlighted zone: {:?}", demo.profiler.sort(), demo.profiler.highlighted());
    demo.png("table");

    // the same picture drawn by the GPU, when there is one
    if let Some(gpu) = &mut demo.gpu {
        demo.ui.set_pixel_scale(1.0);
        let (list, fonts) = demo.ui.prepare_frame(W, H);
        let rf_profiler::OverlayFrame { ui: viewer, mut lane } = demo.profiler.overlay().expect("open over the app");
        viewer.set_pixel_scale(1.0);
        let over = rf_vulkan::Overlay { list: viewer.prepare_frame(W, H).0, lane: &mut lane };
        let surface = gpu.render_to_surface_with_overlay(list, Some(over), fonts, W as u32, H as u32, 1.0, 0xFF00_0000).expect("gpu picture");
        surface.save("out/profiler/table-gpu.png".as_ref()).expect("png");
        println!("wrote out/profiler/table-gpu.png (Vulkan: {} draw calls, {} instances)", gpu.stats().draws, gpu.stats().build.instances);
    }

    // the same in a light theme
    demo.ui.set_stylesheet("theme", LIGHT).unwrap();
    demo.png("light");
    demo.ui.set_stylesheet("theme", DARK).unwrap();

    // the files: Chrome JSON and the binary capture, read back
    capture.export_chrome_json("out/profiler/demo.json").expect("json");
    capture.save("out/profiler/demo.rftrace").expect("capture");
    let loaded = rf_trace::Capture::load("out/profiler/demo.rftrace").expect("load");
    assert_eq!(loaded, capture);
    println!("wrote out/profiler/demo.json ({} KB) and out/profiler/demo.rftrace ({} KB)", std::fs::metadata("out/profiler/demo.json").unwrap().len() / 1024, std::fs::metadata("out/profiler/demo.rftrace").unwrap().len() / 1024);

    // 4. as a panel in the app instead of over it
    demo.profiler.close(&mut demo.ui);
    let dock = demo.ui.find("dock").unwrap();
    demo.ui.set(dock, "height", 560.0).unwrap();
    demo.profiler.mount(&mut demo.ui, dock).expect("mount");
    demo.profiler.load_capture(loaded);
    demo.settle();
    demo.png("docked");

    // 5. in its own window (rf-app makes the window; here only its picture)
    demo.profiler.set_mode(&mut demo.ui, rf_profiler::Mode::Window).expect("own window");
    demo.settle();
    let (ww, wh) = (1000, 640);
    if let Some(mut o) = demo.profiler.window_frame(ww as f32, wh as f32, true) {
        let _lane = o.lane.enter();
        let mut surface = renderfi::Surface::new(ww, wh);
        o.ui.render_into(&mut surface, 1.0);
        surface.save("out/profiler/window.png".as_ref()).expect("png");
        println!("wrote out/profiler/window.png");
    }
    rf_trace::set_enabled(false);
}
