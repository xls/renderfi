//! The shared part of the egui benchmark apps.
//!
//! Each binary in `src/bin/` is one scenario from `bench/SCENARIOS.md`.
//! It implements [`Scenario`] and calls [`run`]. This file reads the
//! `BENCH_*` environment variables, opens the window, times the frames
//! and prints the `RFBENCH` lines.

use std::io::Write;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use eframe::egui;
use egui::Color32;

/// Colors from the common rules.
pub const BG: Color32 = Color32::from_rgb(0x1d, 0x1f, 0x23);
pub const TEXT: Color32 = Color32::from_rgb(0xd8, 0xdb, 0xe0);
pub const PANEL: Color32 = Color32::from_rgb(0x26, 0x28, 0x2d);
pub const LINE: Color32 = Color32::from_rgb(0x3a, 0x3d, 0x44);
pub const ACCENT: Color32 = Color32::from_rgb(0x4a, 0x8c, 0xff);
pub const ERROR: Color32 = Color32::from_rgb(0xe5, 0x53, 0x4b);

/// Window size in logical pixels.
pub const W: f32 = 1280.0;
pub const H: f32 = 800.0;

/// The data hash every toolkit uses.
pub fn hash(i: usize) -> u32 {
    (i as u32).wrapping_mul(2654435761)
}

/// Adds a widget in a fixed cell, left-aligned and vertically centered.
pub fn cell(ui: &mut egui::Ui, rect: egui::Rect, widget: impl egui::Widget) -> egui::Response {
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(layout), |ui| ui.add(widget))
        .inner
}

/// One benchmark app.
pub trait Scenario {
    /// The scenario name, used in the window title.
    const NAME: &'static str;
    /// Frames in the script when `BENCH_FRAMES` is not set.
    const FRAMES: usize;
    /// Applies script step `k`, as the app's own handler would.
    fn step(&mut self, k: usize);
    /// Builds the UI for this frame.
    fn ui(&mut self, ui: &mut egui::Ui);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Start,
    Idle,
    Script,
}

struct Config {
    mode: Mode,
    frames: usize,
    vsync: bool,
    idle_s: f64,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

impl Config {
    fn from_env(default_frames: usize) -> Self {
        let mode = match env("BENCH_MODE").as_deref() {
            Some("start") => Mode::Start,
            Some("idle") => Mode::Idle,
            _ => Mode::Script,
        };
        Config {
            mode,
            frames: env("BENCH_FRAMES").and_then(|v| v.parse().ok()).unwrap_or(default_frames),
            vsync: env("BENCH_VSYNC").as_deref() == Some("1"),
            idle_s: env("BENCH_IDLE_S").and_then(|v| v.parse().ok()).unwrap_or(15.0),
        }
    }
}

/// Prints one line and flushes stdout.
fn out(line: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "RFBENCH {line}");
    let _ = stdout.flush();
}

fn ms_list(values: &[f64]) -> String {
    let mut s = values.len().to_string();
    for v in values {
        s.push_str(&format!(" {v:.3}"));
    }
    s
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Wait between the first frame and the start of the script.
const SCRIPT_DELAY: Duration = Duration::from_millis(500);

struct Runner<S> {
    scenario: S,
    cfg: Config,
    /// Calls of `App::ui` so far.
    calls: u64,
    /// When the first frame was known to be on screen.
    first_frame: Option<Instant>,
    /// The next script step.
    k: usize,
    /// Start of the previous scripted `App::ui` call.
    last: Option<Instant>,
    intervals: Vec<f64>,
    work: Vec<f64>,
}

impl<S: Scenario> Runner<S> {
    fn finish(&self) -> ! {
        out(&format!("frames {}", ms_list(&self.intervals)));
        out(&format!("work {}", ms_list(&self.work)));
        out("done");
        std::process::exit(0);
    }
}

impl<S: Scenario> eframe::App for Runner<S> {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        let ctx = ui.ctx().clone();
        self.calls += 1;

        // egui has no "presented" callback. When the second `ui` call starts,
        // the first frame has been presented.
        if self.calls == 2 {
            let epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
            out(&format!("first_frame {:.3}", ms(epoch)));
            self.first_frame = Some(now);
            match self.cfg.mode {
                Mode::Start => {
                    out("done");
                    std::process::exit(0);
                }
                Mode::Idle => {
                    // Quit from another thread, so the UI thread does nothing.
                    let idle = Duration::from_secs_f64(self.cfg.idle_s.max(0.0));
                    std::thread::spawn(move || {
                        std::thread::sleep(idle);
                        out("done");
                        std::process::exit(0);
                    });
                }
                Mode::Script => {}
            }
        }

        let scripting = self.cfg.mode == Mode::Script
            && self.first_frame.is_some_and(|t| now >= t + SCRIPT_DELAY);

        if scripting {
            if let Some(last) = self.last {
                self.intervals.push(ms(now - last));
            }
            if self.k >= self.cfg.frames {
                self.finish();
            }
            self.scenario.step(self.k);
            self.k += 1;
            self.last = Some(now);
        }

        self.scenario.ui(ui);

        if scripting {
            self.work.push(ms(now.elapsed()));
            ctx.request_repaint();
        } else if self.calls == 1 {
            // Ask for the second `ui` call, which prints first_frame.
            ctx.request_repaint();
        } else if self.cfg.mode == Mode::Script {
            if let Some(t) = self.first_frame {
                ctx.request_repaint_after((t + SCRIPT_DELAY).saturating_duration_since(now));
            }
        }
    }
}

/// Sets the colors and the 13 px base font from the common rules.
fn style(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        use egui::{FontFamily, FontId, TextStyle};
        style.text_styles = [
            (TextStyle::Small, FontId::new(10.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(13.0, FontFamily::Proportional)),
            (TextStyle::Heading, FontId::new(24.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = Some(TEXT);
        v.panel_fill = BG;
        v.window_fill = PANEL;
        v.extreme_bg_color = PANEL;
        v.selection.bg_fill = ACCENT;
        v.widgets.noninteractive.bg_stroke.color = LINE;
    });
}

/// Opens the window and runs the scenario.
pub fn run<S: Scenario + 'static>(make: impl FnOnce(&egui::Context) -> S + 'static) {
    let cfg = Config::from_env(S::FRAMES);
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("bench {}", S::NAME))
            .with_inner_size([W, H])
            .with_resizable(false),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    if !cfg.vsync {
        options.wgpu_options.surface.present_mode = eframe::wgpu::PresentMode::AutoNoVsync;
    }
    let result = eframe::run_native(
        &format!("bench {}", S::NAME),
        options,
        Box::new(move |cc| {
            style(&cc.egui_ctx);
            let scenario = make(&cc.egui_ctx);
            Ok(Box::new(Runner {
                scenario,
                cfg,
                calls: 0,
                first_frame: None,
                k: 0,
                last: None,
                intervals: Vec::new(),
                work: Vec::new(),
            }))
        }),
    );
    if let Err(e) = result {
        eprintln!("eframe error: {e}");
        std::process::exit(1);
    }
}
