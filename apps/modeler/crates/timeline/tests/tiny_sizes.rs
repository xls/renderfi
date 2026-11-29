//! Tiny windows and huge scales must never panic: the timeline is laid
//! out, drawn, pointed at, zoomed and scrolled in windows of 0 x 0, 1 x 1
//! and 10 x 10, very narrow and very short ones, and at a scale of 16.
//! (The same sizes as the showcase's test of every widget.)

use renderfi::{Input, Key, Modifiers, PointerButton, Ui};

/// (width, height) of the window, in logical pixels.
const SIZES: &[(f32, f32)] = &[(0.0, 0.0), (1.0, 1.0), (10.0, 10.0), (3.0, 600.0), (800.0, 3.0), (24.0, 400.0), (600.0, 18.0)];
/// A huge scale, drawn in a small window (the picture stays small).
const SCALE: f32 = 16.0;
const SCALED: (f32, f32) = (40.0, 30.0);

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
fn the_timeline_survives_tiny_windows_and_a_huge_scale() {
    use rf_widgets::Widgets;
    let mut ui = Ui::with_threads(0);
    ui.set_time(0.0);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    timeline::register(&mut ui).unwrap();
    ui.set_stylesheet("timeline", timeline::STYLE).unwrap();
    ui.set_stylesheet("page", "#root { flex-direction: column } #timeline { flex-grow: 1 }").unwrap();
    let root = ui.load_markup(r#"<box id="root"><timeline id="timeline"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 600.0);
    let mut widgets = Widgets::new(&mut ui).unwrap();
    let mut model = timeline::demo::timeline();
    let node = ui.find("timeline").unwrap();
    let mut view = timeline::TimelineView::new(&mut ui, &widgets, node, &model).unwrap();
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
