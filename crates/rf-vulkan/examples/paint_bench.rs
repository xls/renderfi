//! What a small change costs from the input to the finished GPU frame.
//!
//!   cargo run --release -p rf-vulkan --example paint_bench
//!   cargo run --release -p rf-vulkan --example paint_bench -- hover color     # some cases
//!   RF_GPU_RETAIN=0 cargo run --release -p rf-vulkan --example paint_bench      # as before: nothing kept
//!   PAINT_BENCH_FRAMES=2000 ...                                               # longer runs
//!
//! Nothing is shown: the frames are drawn offscreen with Vulkan, as a
//! window frame is drawn, and the bench waits for the GPU after each one.
//! The window is 1600 x 1000 pixels. The view is an app shell with a tool
//! bar, a side list of 10,000 rows in a scroll container, a "heavy" panel
//! (2,400 cells with text, gradients and shadows) and a small spinner.
//!
//! The cases:
//! - `wake`: a frame with no change, drawn again in full by the caller;
//! - `hover`: the pointer moves from row to row (`:hover` changes a color);
//! - `color`: one button changes its color with a transition;
//! - `scroll`: the long list scrolls by 7 pixels a frame;
//! - `heavy`: only the spinner turns, next to the heavy panel.
//!
//! The columns (microseconds, the median of the frames):
//! `ui`: input and `Ui::update`; `list`: the display list; `build`: the GPU
//! builder; `record`: uploads and commands; `submit`: giving the frame to
//! the GPU; `gpu`: the wait until the GPU has drawn it (with the driver's
//! own work); `sum`: all of it. `upload`: bytes of instances and clips
//! written to GPU buffers; `drawn`: the share of the window's pixels that
//! were drawn again.

use renderfi::{Input, Ui};
use rf_vulkan::{VulkanOptions, VulkanRenderer};
use renderfi::time::Instant;

const W: f32 = 1600.0;
const H: f32 = 1000.0;

const STYLE: &str = r#"
.app { flex-direction: column; width: 100%; height: 100%; background: #16181d; color: #d8dbe2; font-size: 13 }
.bar { flex-direction: row; height: 40; padding: 6; gap: 8; background: #1e2128; align-items: center }
.btn { padding: 4 12; border-radius: 4; background: #2b303b; transition: background-color 0.4s }
.btn.on { background: #3d6fd9 }
.spin { width: 20; height: 20; border-radius: 4; background: #e0a030; animation: turn 1s linear infinite }
.spin.off { animation: none }
@keyframes turn { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
.main { flex-direction: row; flex-grow: 1; min-height: 0 }
.side { width: 320; flex-shrink: 0; overflow: scroll; flex-direction: column; background: #1a1c22 }
.row { flex-direction: row; height: 24; padding: 0 10; align-items: center; gap: 8; flex-shrink: 0 }
.row:hover { background: #2a2f3a }
.dot { width: 10; height: 10; border-radius: 5; background: #4a90d9 }
.heavy { flex-grow: 1; flex-basis: 0; min-width: 0; flex-direction: row; flex-wrap: wrap; align-content: flex-start; gap: 4; padding: 8; overflow: hidden }
.cell { width: 48; height: 30; border-radius: 5; background: linear-gradient(#3a4050, #262a34); box-shadow: 0 1 3 #000000a0; align-items: center; justify-content: center; font-size: 10 }
"#;

fn markup() -> String {
    let mut s = String::from("<box class=\"app\"><box class=\"bar\"><box id=\"go\" class=\"btn\"><text>Go</text></box><box id=\"spin\" class=\"spin\"/><text>paint bench</text></box><box class=\"main\"><box id=\"side\" class=\"side\">");
    for i in 0..10_000 {
        s.push_str(&format!("<box class=\"row\"><box class=\"dot\"/><text>Row number {i}</text></box>"));
    }
    s.push_str("</box><box id=\"heavy\" class=\"heavy\">");
    for i in 0..2400 {
        s.push_str(&format!("<box class=\"cell\"><text>{i}</text></box>"));
    }
    s.push_str("</box></box></box>");
    s
}

const PARTS: [&str; 7] = ["ui", "list", "build", "record", "submit", "gpu", "sum"];

#[derive(Default)]
struct Frames {
    parts: [Vec<f64>; 7],
    upload: Vec<f64>,
    drawn: Vec<f64>,
    instances: usize,
    draws: usize,
}

struct App {
    ui: Ui,
    gpu: VulkanRenderer,
    time: f64,
}

impl App {
    fn new() -> Option<App> {
        let gpu = match VulkanRenderer::new(&VulkanOptions::default()) {
            Ok(gpu) => gpu,
            Err(e) => {
                println!("no Vulkan device ({e}): nothing measured");
                return None;
            }
        };
        let mut ui = Ui::new();
        ui.set_time(0.0);
        ui.set_stylesheet("app", STYLE).unwrap();
        let root = ui.load_markup(&markup()).unwrap_or_else(|e| panic!("markup: {e:#?}"));
        ui.set_root(root).unwrap();
        let mut app = App { ui, gpu, time: 0.0 };
        for _ in 0..8 {
            app.frame(None, 1.0 / 240.0, &mut Frames::default());
        }
        Some(app)
    }

    /// One frame as an app makes it: input, update, display list, GPU frame.
    fn frame(&mut self, event: Option<Input>, dt: f64, into: &mut Frames) {
        let us = |t: Instant| t.elapsed().as_nanos() as f64 / 1000.0;
        self.time += dt;
        let t0 = Instant::now();
        self.ui.set_time(self.time);
        if let Some(e) = event {
            self.ui.input(e);
        }
        let styled = self.ui.update(W, H).styled;
        if std::env::var_os("PAINT_BENCH_DEBUG").is_some() {
            println!("styled {styled} hovered {:?} cmds {}", self.ui.hovered(), self.ui.display_list().total_len());
        }
        let ui = us(t0);
        let t1 = Instant::now();
        self.ui.prepare_frame(W, H);
        let list = us(t1);
        let t2 = Instant::now();
        let (dl, fonts) = self.ui.prepare_frame(W, H);
        self.gpu.draw_offscreen(dl, fonts, W as u32, H as u32, 1.0, 0xFF16_181D, false).unwrap();
        let all = us(t2);
        let stats = self.gpu.stats();
        let build = stats.build.micros as f64;
        let (submit, gpu) = (stats.submit_micros as f64, stats.gpu_micros as f64);
        let record = (all - build - gpu).max(0.0);
        for (i, v) in [ui, list, build, record - submit.min(record), submit, gpu - submit.min(gpu), ui + list + all].into_iter().enumerate() {
            into.parts[i].push(v);
        }
        into.upload.push(stats.bytes_written as f64);
        into.drawn.push(drawn_share(&stats));
        (into.instances, into.draws) = (stats.build.instances, stats.draws_recorded);
    }
}

/// The share of the window's pixels the last frame drew again.
fn drawn_share(stats: &rf_render::gpu::FrameStats) -> f64 {
    stats.drawn_pixels as f64 / (W as f64 * H as f64)
}

fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

fn report(name: &str, f: &Frames) {
    print!("  {name:<7}");
    for p in &f.parts {
        print!(" {:>8.1}", median(p));
    }
    println!(" | {:>8.0} {:>6.1}% | {:>6} {:>5}", median(&f.upload), median(&f.drawn) * 100.0, f.instances, f.draws);
}

fn main() {
    let only: Vec<String> = std::env::args().skip(1).collect();
    let wanted = |name: &str| only.is_empty() || only.iter().any(|o| o == name);
    let n: usize = rf_util::env::number("PAINT_BENCH_FRAMES").unwrap_or(400);
    let Some(mut app) = App::new() else { return };
    let dt = 1.0 / 240.0;
    println!("{} nodes, window {W}x{H}, {} frames per case, on {}", app.ui.context().tree().iter().count(), n, app.gpu.device_name());
    print!("  {:<7}", "");
    for p in PARTS {
        print!(" {p:>8}");
    }
    println!(" | {:>8} {:>7} | {:>6} {:>5}", "upload", "drawn", "inst", "draws");

    if wanted("wake") {
        let mut f = Frames::default();
        let spin = app.ui.find("spin").unwrap();
        app.ui.set_class(spin, "off", true).unwrap();
        app.frame(None, dt, &mut Frames::default());
        for _ in 0..n {
            app.frame(None, 0.0, &mut f);
        }
        report("wake", &f);
    }
    if wanted("hover") {
        let mut f = Frames::default();
        // the spinner would add its own work: stop it
        let spin = app.ui.find("spin").unwrap();
        app.ui.set_class(spin, "off", true).unwrap();
        app.frame(Some(Input::PointerMove { x: 100.0, y: 60.0 }), dt, &mut Frames::default());
        for i in 0..n {
            let k = i % 60;
            let row = if k < 30 { k } else { 60 - k };
            app.frame(Some(Input::PointerMove { x: 100.0, y: 52.0 + 24.0 * row as f32 }), dt, &mut f);
        }
        report("hover", &f);
        app.frame(Some(Input::PointerLeave), dt, &mut Frames::default());
    }
    if wanted("color") {
        let mut f = Frames::default();
        let (spin, go) = (app.ui.find("spin").unwrap(), app.ui.find("go").unwrap());
        app.ui.set_class(spin, "off", true).unwrap();
        for i in 0..n {
            // the class changes every 0.5 s: the color is on its way most of the time
            if i % 120 == 0 {
                app.ui.set_class(go, "on", i % 240 == 0).unwrap();
            }
            app.frame(None, dt, &mut f);
        }
        report("color", &f);
    }
    if wanted("scroll") {
        let mut f = Frames::default();
        let spin = app.ui.find("spin").unwrap();
        app.ui.set_class(spin, "off", true).unwrap();
        app.frame(Some(Input::PointerMove { x: 100.0, y: 400.0 }), dt, &mut Frames::default());
        for i in 0..n {
            let dy = if (i / 200) % 2 == 0 { 7.0 } else { -7.0 };
            app.frame(Some(Input::Wheel { dx: 0.0, dy }), dt, &mut f);
        }
        report("scroll", &f);
        app.frame(Some(Input::PointerLeave), dt, &mut Frames::default());
    }
    if wanted("heavy") {
        let mut f = Frames::default();
        let spin = app.ui.find("spin").unwrap();
        app.ui.set_class(spin, "off", false).unwrap();
        for _ in 0..8 {
            app.frame(None, dt, &mut Frames::default());
        }
        for _ in 0..n {
            app.frame(None, dt, &mut f);
        }
        report("heavy", &f);
    }
}
