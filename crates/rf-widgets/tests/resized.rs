//! A gallery that was made narrow and then wide again looks like a
//! gallery that was always wide. Widgets that change their parts by the
//! room they have (tab scroll arrows, toolbar items that move into the
//! overflow menu) must give the room back when it comes back.

#[path = "../../../examples/skins/demo.rs"]
mod demo;

use demo::{Gallery, SIZE};
use renderfi::{Surface, Ui};
use rf_widgets::skin::{Scheme, Skin};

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

/// One frame as an app draws it: the update, the widgets' step, the picture.
fn frame(ui: &mut Ui, g: &mut Gallery, w: f32, h: f32) -> Surface {
    let _ = ui.needs_render(w, h);
    g.frame(ui);
    let mut s = Surface::new(w as u32, h as u32);
    ui.render_into(&mut s, 1.0);
    s
}

fn gallery() -> (Ui, Gallery) {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let mut g = demo::load(&mut ui, Skin::default(), Scheme::Dark);
    g.settle(&mut ui);
    (ui, g)
}

/// A gallery that was always `width` wide, at `time`.
fn fresh(width: f32, time: f64) -> Surface {
    let (mut ui, mut g) = gallery();
    ui.set_time(time);
    // (as an app does it: the widgets' step after each update)
    for _ in 0..3 {
        frame(&mut ui, &mut g, width, SIZE.1);
    }
    frame(&mut ui, &mut g, width, SIZE.1)
}

#[test]
fn a_gallery_made_narrow_and_wide_again_looks_as_before() {
    let h = SIZE.1;
    let (mut ui, mut g) = gallery();
    let mut time = ui.now();
    // narrow, step by step (as a drag of the window's edge)
    for k in 0..=20 {
        time += 0.016;
        ui.set_time(time);
        frame(&mut ui, &mut g, SIZE.0 - 45.0 * k as f32, h);
    }
    // and wide again: at each width it looks like a gallery that was
    // always that wide
    let mut wrong = Vec::new();
    for k in 0..=22 {
        let width = 460.0 + 30.0 * k as f32;
        for step in [-20.0, -10.0, 0.0] {
            time += 0.016;
            ui.set_time(time);
            frame(&mut ui, &mut g, width + step, h);
        }
        let resized = frame(&mut ui, &mut g, width, h);
        if let Some((x0, y0, x1, y1, n)) = difference(&resized, &fresh(width, time)) {
            wrong.push(format!("width {width}: {n} pixels differ from ({x0}, {y0}) to ({x1}, {y1})"));        }
    }
    assert!(wrong.is_empty(), "a resized gallery differs from a fresh one:\n{}", wrong.join("\n"));
}
