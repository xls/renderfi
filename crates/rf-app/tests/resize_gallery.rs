//! A window that the user resizes, through the path the real app loop
//! takes: the headless window gets a new size, the `AppWindow` turns its
//! loop (events, update, widget step, draw), and the frame it shows is
//! read back. Every frame shown must be the picture of the UI at the size
//! shown: nothing may be drawn where the layout of the size before put it
//! (a "ghost" that the next frame moves to its place).
//!
//! The UI is the skin gallery (examples/skins: every widget of
//! rf-widgets), with the widgets' step after each update, as apps/skins
//! runs it.

#[path = "../../../examples/skins/demo.rs"]
mod demo;

use demo::Gallery;
use renderfi::{Action, Input, Surface, Ui};
use rf_app::{AppOptions, AppWindow, PresentMode, WindowUi};
use rf_platform as pf;
use rf_widgets::skin::{Scheme, Skin};
use std::time::Duration;

/// One display frame of the virtual display.
const FRAME: Duration = Duration::from_millis(10);

/// The gallery as a window shows it: the widgets see the input first, and
/// their step runs after each update.
struct Stage {
    ui: Ui,
    gallery: Gallery,
}

impl WindowUi for Stage {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, input: Input) -> Vec<Action> {
        self.gallery.input(&mut self.ui, input);
        Vec::new()
    }
    fn after_update(&mut self) -> bool {
        self.gallery.frame(&mut self.ui)
    }
}

fn stage() -> Stage {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let gallery = demo::load(&mut ui, Skin::default(), Scheme::Dark);
    Stage { ui, gallery }
}

struct App {
    platform: pf::Platform,
    win: AppWindow<Stage>,
}

impl App {
    fn open(width: u32, height: u32, render_thread: bool) -> App {
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(FRAME);
        let desc = pf::WindowDesc { width, height, ..Default::default() };
        let options = AppOptions { render_thread, present_mode: Some(PresentMode::LowLatency), max_animation_fps: None };
        let win = AppWindow::open_with(&mut platform, &desc, stage(), None, &options).unwrap();
        let mut app = App { platform, win };
        // the widgets build their parts, and the start's animations end
        for _ in 0..300 {
            app.frame();
        }
        app
    }

    /// One turn of the loop: the events, then a draw.
    fn turn(&mut self) -> bool {
        for e in self.platform.wait_events(Some(Duration::ZERO)) {
            self.win.event(&e);
        }
        self.win.draw()
    }

    /// The display's next frame, then a turn.
    fn frame(&mut self) -> bool {
        self.platform.advance_clock(FRAME);
        self.turn()
    }

    fn shown(&self) -> Surface {
        let (pixels, width, height) = self.win.window.last_frame().expect("a frame was shown");
        let mut s = Surface::new(width, height);
        let (dst, stride) = s.pixels_mut();
        for (row, src) in pixels.chunks_exact(width as usize).enumerate() {
            dst[row * stride as usize..][..width as usize].copy_from_slice(src);
        }
        s
    }

    /// The picture of the UI as it is when nothing changes any more at
    /// this size and this time: the widgets' step and the layout run
    /// until they agree, then the UI is drawn in full.
    fn settled(&mut self) -> Surface {
        let (pw, ph) = self.win.window.physical_size();
        let scale = self.win.window.scale();
        let stage = &mut self.win.ui;
        for _ in 0..4 {
            stage.ui.update(pw as f32 / scale, ph as f32 / scale);
            stage.gallery.frame(&mut stage.ui);
        }
        let mut s = Surface::new(pw, ph);
        stage.ui.render_into(&mut s, scale);
        s
    }

    /// The window system gives the window a new size (and scale).
    fn resized(&mut self, width: u32, height: u32, scale: f32) {
        let window = self.win.id();
        self.platform.inject(pf::Event::Resized { window, width, height, scale });
    }
}

/// The box around the pixels that differ, and how many there are.
fn difference(a: &Surface, b: &Surface) -> Option<(u32, u32, u32, u32, usize)> {
    let mut found: Option<(u32, u32, u32, u32, usize)> = None;
    for (y, (ra, rb)) in a.rows().zip(b.rows()).enumerate() {
        for (x, _) in ra.iter().zip(rb).enumerate().filter(|(_, (p, q))| p != q) {
            let (x, y) = (x as u32, y as u32);
            found = Some(match found {
                None => (x, y, x, y, 1),
                Some((x0, y0, x1, y1, n)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y), n + 1),
            });
        }
    }
    found
}

fn resize(render_thread: bool, scale: f32, sizes: &[(u32, u32)]) {
    let (w0, h0) = (1160, 760);
    let mut app = App::open(w0, h0, render_thread);
    if scale != 1.0 {
        app.resized(w0, h0, scale);
        for _ in 0..100 {
            app.frame();
        }
    }
    let mut wrong = Vec::new();
    for (k, &(w, h)) in sizes.iter().enumerate() {
        // a drag of the window's edge: the display goes on between sizes
        app.platform.advance_clock(FRAME);
        app.resized(w, h, scale);
        assert!(app.turn(), "size {k} ({w}x{h}): drawn in the same turn");
        let shown = app.shown();
        assert_eq!((shown.width(), shown.height()), app.win.window.physical_size(), "size {k}: the frame has the window's size");
        // a resize starts no transition: a part that glides from where the
        // size before put it is a ghost too, only a slower one
        for a in app.win.ui.ui.animations() {
            if a.kind == renderfi::AnimationKind::Transition && !a.finished {
                wrong.push(format!("size {k} ({w}x{h}): {} moves its {} from {} to {}", app.win.ui.ui.describe(a.node), a.name, a.from, a.to));
            }
        }
        let want = app.settled();
        if let Some((x0, y0, x1, y1, n)) = difference(&shown, &want) {
            let at = nodes_at(&app.win.ui.ui, (x0 + x1) as f32 / 2.0 / scale, (y0 + y1) as f32 / 2.0 / scale);
            wrong.push(format!("size {k} ({w}x{h}): {n} pixels differ from ({x0}, {y0}) to ({x1}, {y1}), in {at}"));
        }
    }
    assert!(wrong.is_empty(), "frames shown that differ from the settled picture:\n{}", wrong.join("\n"));
}

/// The smallest nodes under a point, for the message of a failed check.
fn nodes_at(ui: &Ui, x: f32, y: f32) -> String {
    let mut found: Vec<(f32, String)> = Vec::new();
    for n in ui.context().tree().iter() {
        if let Some(r) = ui.screen_rect(n.id)
            && r.x <= x
            && x <= r.x + r.width
            && r.y <= y
            && y <= r.y + r.height
        {
            found.push((r.width * r.height, ui.describe(n.id)));
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().take(3).map(|f| f.1).collect::<Vec<_>>().join(", ")
}

const WIDER: &[(u32, u32)] = &[(1360, 760), (1361, 760), (1200, 760), (1500, 760)];
const TALLER: &[(u32, u32)] = &[(1160, 960), (1160, 961), (1160, 800), (1160, 1000)];
const BOTH: &[(u32, u32)] = &[(1360, 960), (1290, 900), (1500, 700), (1000, 1000)];

fn burst(dw: i32, dh: i32) -> Vec<(u32, u32)> {
    let (mut w, mut h) = (1160i32, 760i32);
    let mut v = Vec::new();
    for _ in 0..40 {
        (w, h) = (w + dw, h + dh);
        v.push((w as u32, h as u32));
    }
    for _ in 0..40 {
        (w, h) = (w - dw, h - dh);
        v.push((w as u32, h as u32));
    }
    v
}

#[test]
fn a_window_dragged_wider_shows_no_ghost() {
    resize(false, 1.0, &burst(7, 0));
}

#[test]
fn a_window_dragged_taller_shows_no_ghost() {
    resize(false, 1.0, &burst(0, 7));
}

#[test]
fn a_window_made_wider_shows_no_ghost() {
    resize(false, 1.0, WIDER);
}

#[test]
fn a_window_made_taller_shows_no_ghost() {
    resize(false, 1.0, TALLER);
}

#[test]
fn a_window_resized_both_ways_shows_no_ghost() {
    resize(false, 1.0, BOTH);
}

#[test]
fn a_window_made_wider_shows_no_ghost_with_a_render_thread() {
    resize(true, 1.0, WIDER);
}

#[test]
fn a_window_dragged_wider_at_a_fractional_scale_shows_no_ghost() {
    resize(false, 1.5, &burst(7, 0));
    resize(false, 1.25, &burst(3, 0));
}

/// Narrow sizes: toolbars hide items in their menu, tabs get scroll
/// arrows, the menu bar runs out of room.
#[test]
fn a_window_dragged_narrow_shows_no_ghost() {
    let mut sizes = Vec::new();
    for k in 0..90 {
        sizes.push((1160 - 8 * k, 760));
    }
    for k in 0..90 {
        sizes.push((448 + 8 * k, 760));
    }
    resize(false, 1.0, &sizes);
}

#[test]
fn a_window_dragged_wider_with_a_render_thread_shows_no_ghost() {
    resize(true, 1.0, &burst(7, 0));
}
