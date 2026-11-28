//! Tiny windows and huge scales must never panic. Every Widgets and
//! Skinning demo (so every widget, the data grid, the code editor, the
//! node graph, the time ruler and the carousel), the profiler, the
//! inspector and the timeline are laid out, drawn and pointed at in
//! windows of 0 x 0, 1 x 1 and 10 x 10, very narrow and very short ones,
//! and at a scale of 16.
//!
//! The cause of such panics is mostly `f32::clamp(min, max)` with bounds
//! from sizes: it panics when `max < min`, and a size that gets small
//! makes `max` small (a profiler tooltip crashed this way).

use renderfi::{Action, Input, Key, Modifiers, PointerButton, Ui};
use rf_testkit::{Driver, TestApp};
use rf_widgets::skin::Scheme;
use showcase::demos::DEMOS;

/// (width, height) of the window, in logical pixels.
const SIZES: &[(f32, f32)] = &[(0.0, 0.0), (1.0, 1.0), (10.0, 10.0), (3.0, 600.0), (800.0, 3.0), (24.0, 400.0), (600.0, 18.0)];
/// A huge scale, drawn in a small window (the picture stays small).
const SCALE: f32 = 16.0;
const SCALED: (f32, f32) = (40.0, 30.0);

struct App(showcase::Showcase);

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

/// A surface for a window of this size (a surface has at least one pixel).
fn surface(w: f32, h: f32, scale: f32) -> renderfi::Surface {
    renderfi::Surface::new(((w * scale) as u32).max(1), ((h * scale) as u32).max(1))
}

/// Points spread over a window of this size (also outside it).
fn points((w, h): (f32, f32)) -> Vec<(f32, f32)> {
    let mut out = vec![(-5.0, -5.0), (w + 5.0, h + 5.0)];
    for i in 0..4 {
        for j in 0..4 {
            out.push((w * (i as f32 + 0.5) / 4.0, h * (j as f32 + 0.5) / 4.0));
        }
    }
    out
}

/// Move the pointer over the window and press and drag a little, so that
/// tooltips, hover states and drags run at this size too.
fn poke(input: &mut dyn FnMut(Input), size: (f32, f32)) {
    for (x, y) in points(size) {
        input(Input::PointerMove { x, y });
    }
    let (x, y) = (size.0 / 2.0, size.1 / 2.0);
    input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    input(Input::PointerMove { x: x + 3.0, y: y + 2.0 });
    input(Input::PointerUp { x: x + 3.0, y: y + 2.0, button: PointerButton::Primary });
    input(Input::Key { key: Key::Escape, pressed: true, mods: Modifiers::default() });
}

#[test]
fn every_widget_demo_survives_tiny_windows_and_a_huge_scale() {
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    let show = showcase::load_named(&mut ui, "default", Scheme::Dark);
    let mut t = TestApp::new(ui, App(show), showcase::SIZE);
    t.settle();
    for (i, d) in DEMOS.iter().enumerate().filter(|(_, d)| matches!(d.group(), "widgets" | "skinning")) {
        t.set_size(showcase::SIZE.0, showcase::SIZE.1);
        t.app.0.open(&mut t.ui, i);
        t.frame();
        for &(w, h) in SIZES {
            t.set_size(w, h);
            t.advance(0.6); // (tooltips wait this long)
            poke(&mut |e| drop(t.send(e)), (w, h));
            t.frame();
            let _ = t.ui.render(w as u32, h as u32, 1.0);
        }
        t.set_size(SCALED.0, SCALED.1);
        poke(&mut |e| drop(t.send(e)), SCALED);
        t.frame();
        let _ = t.ui.render(SCALED.0 as u32, SCALED.1 as u32, SCALE);
        eprintln!("{}: fine", d.id);
    }
}

#[test]
fn the_profiler_survives_tiny_windows_and_a_huge_scale() {
    use rf_profiler::{Options, Profiler};
    let mut ui = Ui::new();
    ui.set_time(0.0);
    let root = ui.load_markup(r#"<box id="app"><box style="width: 200; height: 100"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 600.0);
    let options = Options { background: false, open_at_start: false, modal: true, ..Options::default() };
    let mut p = Profiler::with_options(&mut ui, options).unwrap();
    let ctrl_shift = Modifiers { ctrl: true, shift: true, ..Modifiers::default() };
    p.event(&mut ui, &Input::Key { key: Key::Char('P'), pressed: true, mods: ctrl_shift });
    assert!(p.is_open());
    p.load_capture(capture());
    let sizes = SIZES.iter().map(|&s| (s, 1.0)).chain([(SCALED, SCALE)]);
    for ((w, h), scale) in sizes {
        for _ in 0..3 {
            p.frame(&mut ui);
            ui.update(w, h);
        }
        poke(
            &mut |e| {
                p.event(&mut ui, &e);
                p.frame(&mut ui);
                ui.update(w, h);
            },
            (w, h),
        );
        // the tooltips show after a rest of the pointer
        ui.set_time(ui.now() + 1.0);
        for _ in 0..3 {
            p.frame(&mut ui);
            ui.update(w, h);
        }
        let mut surface = surface(w, h, scale);
        ui.render_into(&mut surface, scale);
        if let Some(rf_profiler::OverlayFrame { ui: viewer, mut lane }) = p.overlay() {
            let _lane = lane.enter();
            viewer.render_over(&mut surface, scale);
        }
    }
    rf_trace::set_enabled(false);
}

/// A small capture: 20 frames with a few zones on two threads.
fn capture() -> rf_trace::Capture {
    use rf_trace::{Capture, LaneKind};
    const MS: u64 = 1_000_000;
    let mut c = Capture::new();
    let main = c.add_thread("main", LaneKind::Thread);
    let worker = c.add_thread("worker", LaneKind::Thread);
    let [update, layout, job] = ["update", "layout", "job"].map(|n| c.name_id(n));
    for f in 0..20u64 {
        let t = f * 16 * MS;
        c.push_zone(main, update, t + 2 * MS, t + 6 * MS, 0);
        c.push_zone(main, layout, t + 3 * MS, t + 4 * MS, 1);
        c.push_zone(worker, job, t + 4 * MS, t + 9 * MS, 0);
        c.push_frame(0, t + 16 * MS);
    }
    c.frame_thread = Some(main);
    c
}

#[test]
fn the_inspector_survives_tiny_windows_and_a_huge_scale() {
    use rf_inspector::Inspector;
    let mut ui = TestApp::widgets_ui();
    ui.set_mode(renderfi::Mode::Debug);
    let mut t = TestApp::with_widgets(ui, r#"<box id="root" style="padding: 10; gap: 8"><button id="go"><text>Go</text></button><slider value="0.5"/></box>"#, (900.0, 700.0));
    let mut ins = Inspector::new(&t.ui);
    ins.open(&mut t.ui).unwrap();
    let sizes = SIZES.iter().map(|&s| (s, 1.0)).chain([(SCALED, SCALE)]);
    for ((w, h), scale) in sizes {
        t.set_size(w, h);
        for _ in 0..3 {
            ins.frame(&mut t.ui);
        }
        poke(
            &mut |e| {
                if !ins.event(&mut t.ui, &e) {
                    t.send(e);
                }
                ins.frame(&mut t.ui);
            },
            (w, h),
        );
        t.advance(1.0);
        ins.frame(&mut t.ui);
        let mut surface = surface(w, h, scale);
        t.ui.render_into(&mut surface, scale);
        if let Some(rf_inspector::OverlayFrame { ui: own, mut lane }) = ins.overlay() {
            let _lane = lane.enter();
            own.render_over(&mut surface, scale);
        }
    }
}

#[test]
fn the_timeline_survives_tiny_windows_and_a_huge_scale() {
    use rf_timeline::TimelineView;
    use rf_widgets::Widgets;
    let mut ui = Ui::with_threads(0);
    ui.set_time(0.0);
    rf_widgets::register(&mut ui).unwrap();
    rf_timeline::register(&mut ui).unwrap();
    ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
    ui.set_stylesheet("timeline", rf_timeline::STYLE).unwrap();
    ui.set_stylesheet("page", "#root { flex-direction: column } #timeline { flex-grow: 1 }").unwrap();
    let root = ui.load_markup(r#"<box id="root"><timeline id="timeline"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 600.0);
    let mut widgets = Widgets::new(&mut ui).unwrap();
    let mut model = rf_timeline::demo::timeline();
    let node = ui.find("timeline").unwrap();
    let mut view = TimelineView::new(&mut ui, &widgets, node, &model).unwrap();
    let sizes = SIZES.iter().map(|&s| (s, 1.0)).chain([(SCALED, SCALE)]);
    for ((w, h), scale) in sizes {
        for _ in 0..4 {
            ui.update(w, h);
            widgets.frame(&mut ui);
            view.frame(&mut ui, &widgets, &mut model);
        }
        poke(
            &mut |e| {
                view.input(&mut ui, &mut widgets, &mut model, e);
                ui.update(w, h);
                widgets.frame(&mut ui);
                view.frame(&mut ui, &widgets, &mut model);
            },
            (w, h),
        );
        // zoom and scroll at this size (the view's range math)
        for dy in [-400.0, 400.0] {
            ui.set_modifiers(Modifiers { ctrl: true, ..Modifiers::default() });
            view.input(&mut ui, &mut widgets, &mut model, Input::Wheel { dx: 0.0, dy });
            ui.set_modifiers(Modifiers::default());
            view.input(&mut ui, &mut widgets, &mut model, Input::Wheel { dx: dy, dy: 0.0 });
            ui.update(w, h);
            widgets.frame(&mut ui);
            view.frame(&mut ui, &widgets, &mut model);
        }
        let _ = ui.render(w as u32, h as u32, scale);
    }
}
