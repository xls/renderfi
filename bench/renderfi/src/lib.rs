//! The seven scenarios of `bench/SCENARIOS.md` for renderfi, and the two
//! ways to run them:
//!
//! - [`run`]: a real window on the GPU (what `bench/run.py` measures from
//!   outside the process),
//! - [`run_headless`]: no window, the CPU renderer (fatmap) into a pixel
//!   buffer, for the regression set in `bench/renderfi-only`.
//!
//! Both print the `RFBENCH` lines of the common format. The scenarios use
//! only the public renderfi API and markup.

pub mod scenarios;

use renderfi::{Surface, Ui};
use rf_app::Renderer;
use rf_platform as pf;
use rf_widgets::Widgets;
use std::io::Write;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The window size of every scenario, in logical pixels.
pub const W: f32 = 1280.0;
pub const H: f32 = 800.0;

/// The colors of SCENARIOS.md as theme variables, and the base look.
pub const THEME: &str = r#"
:root { --bg: #1d1f23; --panel: #26282d; --header: #2f3238; --line: #3a3d44; --fg: #d8dbe0; --muted: #9aa0aa;
        --accent: #4a8cff; --accent-fg: #ffffff; --button: #383b42; --button-hover: #454953; --field: #1b1d21;
        --danger: #e5534b; --ok: #3fb950 }
.app { flex-direction: column; background-color: var(--bg); color: var(--fg); font-size: 13; width: 1280; height: 800 }
.row { flex-direction: row; align-items: center }
.grow { flex-grow: 1 }
.title { font-size: 16; font-weight: bold; padding: 8 12 }
.btn { height: 26; padding: 0 12; justify-content: center; border-radius: 4; background-color: var(--button); cursor: pointer }
.btn:hover { background-color: var(--button-hover) }
.btn:disabled { opacity: 0.45 }
.field { height: 24; padding: 0 6; border-radius: 4; background-color: var(--field); border-width: 1; border-color: var(--line);
         justify-content: center; cursor: text; overflow: hidden }
.field:focus { border-color: var(--accent) }
"#;

/// The data hash of SCENARIOS.md: the same values in every toolkit.
pub fn hash(i: usize) -> u32 {
    (i as u32).wrapping_mul(2_654_435_761)
}

/// One scenario: its markup and its scripted steps.
pub trait Scenario {
    /// The name in SCENARIOS.md and in the result tables.
    const NAME: &'static str;
    /// Frames of the script when `BENCH_FRAMES` is not set.
    const FRAMES: usize;
    /// The scenario uses rf-widgets (its types, look and behavior). When
    /// false the widgets code is not even linked.
    const WIDGETS: bool = false;

    fn markup(&self) -> String;

    /// After the markup is loaded and laid out once, before the first
    /// frame is shown: fill data that needs sizes (canvases, the editor).
    fn setup(&mut self, _ui: &mut Ui) {}

    /// Step `k` of the script, done the way the app's own code would.
    fn step(&mut self, ui: &mut Ui, k: usize);
}

/// What to do after the first frame (`BENCH_MODE`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Start,
    Idle,
    Script,
}

/// The `BENCH_*` environment variables of SCENARIOS.md.
#[derive(Clone, Debug)]
pub struct Config {
    pub mode: Mode,
    pub frames: Option<usize>,
    pub vsync: bool,
    pub idle: Duration,
}

impl Config {
    pub fn from_env() -> Config {
        let var = |name: &str| std::env::var(name).ok();
        let mode = match var("BENCH_MODE").as_deref() {
            Some("start") => Mode::Start,
            Some("idle") => Mode::Idle,
            _ => Mode::Script,
        };
        Config {
            mode,
            frames: var("BENCH_FRAMES").and_then(|v| v.parse().ok()),
            vsync: var("BENCH_VSYNC").as_deref() == Some("1"),
            idle: Duration::from_secs_f64(var("BENCH_IDLE_S").and_then(|v| v.parse().ok()).unwrap_or(15.0)),
        }
    }
}

/// Print one `RFBENCH` line and flush, so the harness sees it at once.
pub fn report(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "RFBENCH {line}");
    let _ = out.flush();
}

fn epoch_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

fn report_list(name: &str, values: &[f64]) {
    let mut line = format!("{name} {}", values.len());
    for v in values {
        line.push_str(&format!(" {v:.3}"));
    }
    report(&line);
}

/// A `Ui` with the theme (and the widgets, when the scenario uses them)
/// showing the scenario's markup.
pub fn make_ui<S: Scenario>(s: &S) -> (Ui, Option<Widgets>) {
    let mut ui = Ui::new();
    if S::WIDGETS {
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).expect("widget types");
    }
    ui.set_stylesheet("theme", THEME).expect("theme");
    let root = ui.load_markup(&s.markup()).unwrap_or_else(|problems| {
        for p in &problems {
            eprintln!("markup {p}");
        }
        panic!("the markup of {} has errors", S::NAME);
    });
    ui.set_root(root).expect("root");
    let widgets = if S::WIDGETS { Some(Widgets::new(&mut ui).expect("widgets")) } else { None };
    (ui, widgets)
}

/// Update the UI and the widgets. True when the picture changed.
fn update(ui: &mut Ui, widgets: &mut Option<Widgets>, w: f32, h: f32) -> bool {
    let mut changed = ui.needs_render(w, h);
    if let Some(widgets) = widgets
        && widgets.frame(ui)
    {
        // the widgets built parts or placed popups: update again
        ui.needs_render(w, h);
        changed = true;
    }
    changed
}

/// Run the scenario as a window app on the GPU (the CPU renderer when no
/// GPU works). `--headless` on the command line runs [`run_headless`].
pub fn run<S: Scenario>(mut s: S) {
    if std::env::args().any(|a| a == "--headless") {
        return run_headless(s, &Config::from_env());
    }
    let cfg = Config::from_env();
    let t_main = Instant::now();
    let dbg = |what: &str| if std::env::var("BENCH_DEBUG").is_ok() { eprintln!("{:8.2} ms {what}", t_main.elapsed().as_secs_f64() * 1000.0) };
    let mut platform = pf::Platform::new().expect("no window system");
    let desc = pf::WindowDesc {
        title: format!("bench {}", S::NAME),
        width: W as u32,
        height: H as u32,
        resizable: false,
        app_id: "renderfi.bench".into(),
        ..Default::default()
    };
    dbg("platform");
    let mut window = platform.create_window(&desc).expect("window");
    dbg("window");
    // After the window, so it is dropped (and its GPU surface freed) first.
    let mut renderer = Renderer::new(&window);
    if !cfg.vsync {
        // throughput runs: never wait for the display
        renderer.set_present_mode(rf_app::PresentMode::Immediate);
    }
    eprintln!("renderer: {}", renderer.name());
    dbg("renderer");
    // A real app has the screen reader bridge; it costs nothing until one runs.
    let mut access = rf_app::accessibility(&platform, "bench");
    dbg("access");
    let (mut ui, mut widgets) = make_ui(&s);
    dbg("ui");
    let auto_close = rf_app::auto_close().map(|d| Instant::now() + d);
    let frames = cfg.frames.unwrap_or(S::FRAMES);
    let mut set_up = false;
    let mut force = true;
    let mut first: Option<Instant> = None;
    let mut last_present = Instant::now();
    let mut k = 0;
    let mut intervals = Vec::with_capacity(frames);
    let mut work = Vec::with_capacity(frames);
    // `BENCH_PARTS=1`: where the time of each scripted frame goes (stderr)
    let mut parts = std::env::var_os("BENCH_PARTS").map(|_| Parts::default());
    loop {
        let now = Instant::now();
        let scripting = cfg.mode == Mode::Script && first.is_some_and(|t| now >= t + Duration::from_millis(500)) && k < frames;
        let timeout = match first {
            // until the first frame is shown, and while the script runs: no sleep
            None => Some(Duration::ZERO),
            Some(_) if scripting => Some(Duration::ZERO),
            Some(t) => {
                let until = match cfg.mode {
                    Mode::Script => t + Duration::from_millis(500),
                    _ => t + cfg.idle,
                };
                let ui_wake = ui.is_animating().then(|| Duration::from_millis(8));
                let tooltip = widgets.as_ref().and_then(|w| w.wake_at()).map(|at| Duration::from_secs_f64((at - ui.now()).max(0.0)));
                [Some(until.saturating_duration_since(now)), ui_wake, tooltip].into_iter().flatten().min()
            }
        };
        for event in platform.wait_events(timeout) {
            if let pf::Event::Focused { focused, .. } = event {
                access.set_window("bench", focused);
            }
            match &event {
                pf::Event::CloseRequested { .. } => return,
                pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => force = true,
                e => {
                    if let Some(input) = rf_app::map_event(e) {
                        match &mut widgets {
                            Some(w) => w.input(&mut ui, input),
                            None => ui.input(input),
                        };
                    }
                }
            }
        }
        if auto_close.is_some_and(|t| Instant::now() >= t) {
            return;
        }
        if cfg.mode != Mode::Script && first.is_some_and(|t| Instant::now() >= t + cfg.idle) {
            return;
        }
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        if pw == 0 || ph == 0 {
            continue;
        }
        let (lw, lh) = (pw as f32 / scale, ph as f32 / scale);
        let t0 = Instant::now();
        if scripting {
            s.step(&mut ui, k);
        }
        let t_step = Instant::now();
        let mut changed = update(&mut ui, &mut widgets, lw, lh);
        let t_update = Instant::now();
        if !set_up {
            s.setup(&mut ui);
            set_up = true;
            changed |= update(&mut ui, &mut widgets, lw, lh);
        }
        // A step that changed nothing (its value was already shown) makes
        // no frame, but it still counts as a step of the script.
        let drew = changed || force;
        if drew {
            if first.is_none() { dbg("before first draw"); }
            force = false;
            if let Err(e) = renderer.draw(&mut ui, &mut window, pw, ph, scale) {
                eprintln!("render failed: {e}");
            }
        }
        let done = Instant::now();
        if let Some(p) = parts.as_mut().filter(|_| scripting && drew && first.is_some()) {
            p.add(&renderer, [t_step - t0, t_update - t_step, done - t_update]);
        }
        rf_app::update_access(&mut access, &window, &ui, drew);
        if !drew {
            k += usize::from(scripting);
        } else if first.is_none() {
            first = Some(done);
            report(&format!("first_frame {:.3}", epoch_ms()));
            if cfg.mode == Mode::Start {
                return;
            }
        } else if scripting {
            if k > 0 {
                intervals.push((done - last_present).as_secs_f64() * 1000.0);
            }
            work.push((done - t0).as_secs_f64() * 1000.0);
            k += 1;
        }
        if drew || scripting {
            // (a step without a frame does not make the next interval long)
            last_present = done;
        }
        if scripting && k == frames {
            if let Some(p) = &parts {
                p.print();
            }
            report_list("frames", &intervals);
            report_list("work", &work);
            report("done");
            return;
        }
    }
}

/// The parts of the scripted frames (`BENCH_PARTS=1`), in microseconds.
#[derive(Default)]
struct Parts {
    /// step, update, draw (display list, GPU build, record, submit, present),
    /// GPU build, record, submit
    times: [Vec<f64>; 6],
    /// atlas bytes uploaded, buffer bytes written, sprites drawn, share of the pixels drawn, instances
    counts: [Vec<f64>; 5],
}

impl Parts {
    fn add(&mut self, renderer: &Renderer, t: [Duration; 3]) {
        let us = |d: Duration| d.as_secs_f64() * 1e6;
        for (v, d) in self.times.iter_mut().zip(t) {
            v.push(us(d));
        }
        if let Renderer::Gpu { gpu, .. } = renderer {
            let st = gpu.stats();
            self.times[3].push(st.build.micros as f64);
            self.times[4].push(st.record_micros as f64);
            self.times[5].push(st.submit_micros as f64);
            let (pw, ph) = (W as f64, H as f64);
            for (v, x) in self.counts.iter_mut().zip([st.atlas_bytes as f64, st.bytes_written as f64, st.build.sprites_drawn as f64, st.drawn_pixels as f64 / (pw * ph), st.build.instances as f64]) {
                v.push(x);
            }
        }
    }

    fn print(&self) {
        let median = |v: &[f64]| {
            let mut v = v.to_vec();
            v.sort_by(f64::total_cmp);
            v.get(v.len() / 2).copied().unwrap_or(0.0)
        };
        let names = ["step", "update", "draw", "gpu build", "record", "submit"];
        let times: Vec<String> = names.iter().zip(&self.times).map(|(n, v)| format!("{n} {:.1}", median(v))).collect();
        eprintln!("parts (us, median): {}", times.join(", "));
        let names = ["atlas bytes", "buffer bytes", "sprites drawn", "pixels drawn (share)", "instances"];
        let counts: Vec<String> = names.iter().zip(&self.counts).map(|(n, v)| format!("{n} {:.2}", median(v))).collect();
        eprintln!("counts (median): {}", counts.join(", "));
    }
}

/// Run the scenario without a window: the CPU renderer draws into a pixel
/// buffer, only the parts that changed (as the CPU window renderer does).
/// `frames` is the time of each step (the step, the update and the
/// drawing) and `work` the same without the drawing. `BENCH_PNG=path`
/// writes the last frame to a PNG, to check what was drawn.
pub fn run_headless<S: Scenario>(mut s: S, cfg: &Config) {
    let t0 = Instant::now();
    let (mut ui, mut widgets) = make_ui(&s);
    update(&mut ui, &mut widgets, W, H);
    s.setup(&mut ui);
    update(&mut ui, &mut widgets, W, H);
    let mut surface = Surface::new(W as u32, H as u32);
    let mut damage = Vec::new();
    ui.render_changes_into(&mut surface, 1.0, &mut damage);
    report(&format!("first_frame {:.3}", epoch_ms()));
    report(&format!("startup {:.3}", t0.elapsed().as_secs_f64() * 1000.0));
    if cfg.mode == Mode::Script {
        let frames = cfg.frames.unwrap_or(S::FRAMES);
        let mut total = Vec::with_capacity(frames);
        let mut work = Vec::with_capacity(frames);
        for k in 0..frames {
            let t = Instant::now();
            s.step(&mut ui, k);
            update(&mut ui, &mut widgets, W, H);
            work.push(t.elapsed().as_secs_f64() * 1000.0);
            ui.render_changes_into(&mut surface, 1.0, &mut damage);
            total.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        report_list("frames", &total);
        report_list("work", &work);
    }
    if let Ok(path) = std::env::var("BENCH_PNG") {
        ui.render_to_image(&path, &renderfi::ImageOptions::new(W as u32, H as u32)).expect("png");
    }
    for warning in ui.take_warnings() {
        eprintln!("warning: {warning}");
    }
    report("done");
}
