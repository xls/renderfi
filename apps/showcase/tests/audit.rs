//! An audit of the showcase for people to look at, not a check that
//! fails: every live demo in the dark and the light scheme, through its
//! animation and its main control, at the window size. It writes a sheet
//! of pictures per demo to `out/audit/` (never committed) and prints the
//! frames where the picture drawn from the kept pieces differs from a
//! picture drawn from scratch (stale pixels).
//!
//!   cargo test --release -p showcase --test audit -- --ignored --nocapture
//!   RF_AUDIT_DEMO=scrolling cargo test ...   # only the demos whose id has this

use renderfi::{Action, FatmapRenderer, Input, Surface, Ui};
use rf_testkit::{Driver, TestApp, css};
use rf_widgets::skin::{Scheme, Skin};
use showcase::Showcase;
use showcase::demos::DEMOS;

struct App(Showcase);

impl Driver for App {
    fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        self.0.input(ui, event)
    }
    fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        self.0.take(ui, actions)
    }
    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.0.frame(ui)
    }
    fn wake_at(&self) -> Option<f64> {
        self.0.wake_at()
    }
}

/// Draws each frame three ways: from the kept pieces into a surface that
/// keeps the last frame (as a window does), fully from the same list, and
/// (every few frames) from a list made from scratch.
struct Watch {
    changes: FatmapRenderer,
    full: FatmapRenderer,
    kept: Surface,
    frames: usize,
    problems: Vec<String>,
}

const CLEAR: u32 = 0xFF00_0000;

impl Watch {
    fn new() -> Watch {
        let (w, h) = (showcase::SIZE.0 as u32, showcase::SIZE.1 as u32);
        Watch { changes: FatmapRenderer::new(1), full: FatmapRenderer::new(1), kept: Surface::new(w, h), frames: 0, problems: Vec::new() }
    }

    fn check(&mut self, t: &mut TestApp<App>, what: &str) {
        let (w, h) = showcase::SIZE;
        let mut full = Surface::new(w as u32, h as u32);
        {
            let (dl, fonts) = t.ui.prepare_frame(w, h);
            self.changes.render_changes(dl, fonts, &mut self.kept, 1.0, CLEAR);
            self.full.render(dl, fonts, &mut full, 1.0, CLEAR);
        }
        if let Some(r) = diff(&self.kept, &full) {
            self.problems.push(format!("{what} t={:.3}: damage missed {r:?}", t.now()));
            let (src, _) = full.pixels();
            let src = src.to_vec();
            self.kept.pixels_mut().0.copy_from_slice(&src);
        }
        self.frames += 1;
        if self.frames.is_multiple_of(4) {
            // a list from scratch: the text contrast changes twice
            t.ui.set_text_contrast(0.49);
            t.ui.set_text_contrast(f32::NAN);
            let mut fresh = Surface::new(w as u32, h as u32);
            let (dl, fonts) = t.ui.prepare_frame(w, h);
            self.full.render(dl, fonts, &mut fresh, 1.0, CLEAR);
            if let Some(r) = diff(&full, &fresh) {
                self.problems.push(format!("{what} t={:.3}: kept pieces differ {r:?}", t.now()));
                let dir = out_dir().join("stale");
                let _ = std::fs::create_dir_all(&dir);
                let n = self.problems.len();
                let _ = full.write_png(&dir.join(format!("{n}-kept.png")));
                let _ = fresh.write_png(&dir.join(format!("{n}-fresh.png")));
            }
        }
    }
}

/// The box of the pixels that differ.
fn diff(a: &Surface, b: &Surface) -> Option<(u32, u32, u32, u32)> {
    let ((pa, sa), (pb, sb)) = (a.pixels(), b.pixels());
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..a.height() {
        for x in 0..a.width() {
            let (ca, cb) = (pa[(y * sa + x) as usize], pb[(y * sb + x) as usize]);
            let close = (0..4).all(|i| ((ca >> (i * 8)) & 255).abs_diff((cb >> (i * 8)) & 255) <= 2);
            if !close {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    (x1 >= x0 && x0 != u32::MAX).then_some((x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

fn out_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/audit")
}

/// A sheet of pictures, each half size.
struct Sheet {
    surface: Surface,
    cell: (u32, u32),
    cols: u32,
    n: u32,
    /// `RF_AUDIT_FULL=1`: each picture at full size too, named after this.
    full: Option<String>,
}

impl Sheet {
    fn new(cell: (u32, u32), cols: u32, rows: u32) -> Sheet {
        let (w, h) = (cell.0 / 2, cell.1 / 2);
        Sheet { surface: Surface::new(w * cols + cols - 1, h * rows + rows - 1), cell, cols, n: 0, full: None }
    }

    fn add(&mut self, s: &Surface) {
        if let Some(name) = &self.full {
            let _ = s.write_png(&out_dir().join(format!("{name}-{}.png", self.n)));
        }
        let (w, h) = (self.cell.0 / 2, self.cell.1 / 2);
        let (cx, cy) = ((self.n % self.cols) * (w + 1), (self.n / self.cols) * (h + 1));
        self.n += 1;
        let (src, ss) = s.pixels();
        let src = src.to_vec();
        let (dst, ds) = self.surface.pixels_mut();
        for y in 0..h.min(s.height() / 2) {
            for x in 0..w.min(s.width() / 2) {
                let mut sum = [0u32; 4];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let c = src[((y * 2 + dy) * ss + x * 2 + dx) as usize];
                    for (i, v) in sum.iter_mut().enumerate() {
                        *v += (c >> (i * 8)) & 255;
                    }
                }
                let c = sum.iter().enumerate().fold(0u32, |acc, (i, v)| acc | ((v / 4) << (i * 8)));
                dst[((cy + y) * ds + cx + x) as usize] = c;
            }
        }
    }
}

fn open_app(scheme: Scheme) -> TestApp<App> {
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    let show = showcase::load(&mut ui, Skin::Default, scheme);
    let mut t = TestApp::new(ui, App(show), showcase::SIZE);
    t.settle();
    t
}

/// Run `seconds` at 60 frames a second, watching every frame.
fn run(t: &mut TestApp<App>, watch: &mut Watch, seconds: f64, what: &str) {
    let frames = (seconds * 60.0).round() as usize;
    for _ in 0..frames {
        t.advance(1.0 / 60.0);
        watch.check(t, what);
    }
}

fn stage(t: &mut TestApp<App>) -> Surface {
    t.screenshot_of(&css("#stage"))
}

fn try_control(t: &mut TestApp<App>) {
    if let Some(node) = t.ui.select(".copy .try").ok().and_then(|v| v.first().copied()) {
        t.click(rf_testkit::node(node));
        t.send(Input::Wheel { dx: 0.0, dy: 80.0 });
    }
}

#[test]
#[ignore]
fn audit() {
    let only = std::env::var("RF_AUDIT_DEMO").unwrap_or_default();
    let mut report = Vec::new();
    let scheme_only = std::env::var("RF_AUDIT_SCHEME").ok();
    for scheme in [Scheme::Dark, Scheme::Light] {
        if scheme_only.as_deref().is_some_and(|s| s != if scheme == Scheme::Dark { "dark" } else { "light" }) {
            continue;
        }
        let mut t = open_app(scheme);
        for (i, d) in DEMOS.iter().enumerate() {
            if d.needs.is_some() || !d.id.contains(&only) {
                continue;
            }
            let mut watch = Watch::new();
            t.app.0.open(&mut t.ui, i);
            t.frame();
            watch.check(&mut t, "open");
            let cell = {
                let s = stage(&mut t);
                (s.width(), s.height())
            };
            let mut sheet = Sheet::new(cell, 3, 3);
            let name = format!("{}-{}", d.id.replace('/', "-"), if scheme == Scheme::Dark { "dark" } else { "light" });
            if std::env::var_os("RF_AUDIT_FULL").is_some() {
                sheet.full = Some(name.clone());
            }
            sheet.add(&stage(&mut t));
            run(&mut t, &mut watch, 0.3, "start");
            try_control(&mut t);
            watch.check(&mut t, "click");
            run(&mut t, &mut watch, 0.3, "after click");
            sheet.add(&stage(&mut t));
            run(&mut t, &mut watch, 0.9, "after click");
            sheet.add(&stage(&mut t));
            run(&mut t, &mut watch, 1.8, "later");
            sheet.add(&stage(&mut t));
            // Replay
            t.click(rf_testkit::css("#replay"));
            watch.check(&mut t, "replay");
            run(&mut t, &mut watch, 0.1, "replay");
            sheet.add(&stage(&mut t));
            run(&mut t, &mut watch, 1.0, "replay");
            sheet.add(&stage(&mut t));
            // stress x50
            t.click(rf_testkit::text("x50"));
            run(&mut t, &mut watch, 0.5, "stress");
            sheet.add(&stage(&mut t));
            t.click(rf_testkit::text("x1"));
            // reduced motion
            t.click(rf_testkit::text("Reduced motion"));
            t.click(rf_testkit::css("#replay"));
            run(&mut t, &mut watch, 0.5, "reduced");
            sheet.add(&stage(&mut t));
            try_control(&mut t);
            run(&mut t, &mut watch, 0.5, "reduced click");
            sheet.add(&stage(&mut t));
            t.click(rf_testkit::text("Reduced motion"));
            t.frame();
            let dir = out_dir();
            let _ = std::fs::create_dir_all(&dir);
            sheet.surface.write_png(&dir.join(format!("{name}.png"))).unwrap();
            let problems: Vec<String> = t.app.0.problems().to_vec();
            report.push(format!("{name}: {} frames; problems {problems:?}", watch.frames));
            for p in watch.problems.iter().take(8) {
                report.push(format!("    {p}"));
            }
            if watch.problems.len() > 8 {
                report.push(format!("    ... {} in all", watch.problems.len()));
            }
        }
    }
    println!("{}", report.join("\n"));
}
