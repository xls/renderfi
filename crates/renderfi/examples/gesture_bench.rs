//! What gestures, motion values and drag and drop cost per frame, and that
//! the cost follows the change, not the size of the tree.
//!
//!   cargo run --release -p renderfi --example gesture_bench
//!   cargo run --release -p renderfi --example gesture_bench -- 1000 20000   # list sizes
//!
//! The view is a list of rows; every row swipes sideways (`on-pan` with
//! `gesture-axis="x"`) and is a drag source (`draggable`, `drag-data`), and
//! the list is a drop target. For each list size it prints the median time
//! of one frame (input, update, display list) of:
//!
//! - `idle`: a frame with no change (the recognizers cost nothing then);
//! - `move`: the pointer moves over the rows with no button down;
//! - `pan`: a row follows a pressed pointer, moved by a motion value;
//! - `pan-css`: the same with `transform` set as a string each frame (the
//!   old way of the drawer), for comparison;
//! - `spring`: a row glides back by a spring, nothing else moves;
//! - `drag`: a row is dragged over the list with its picture under the
//!   pointer (drag and drop inside the app).
//!
//! Nothing is shown: there is no window.

use renderfi::{Input, Modifiers, MotionChannel, MotionInfo, MotionKind, PointerButton, Ui};
use rf_util::time::Instant;

const FRAMES: usize = 200;

fn list(rows: usize) -> Ui {
    let mut ui = Ui::with_threads(1);
    let mut m = String::from(r#"<box style="flex-direction: column"><box id="list" on-drop="list" drop-accept="application/x-row" style="overflow: scroll; height: 600; flex-direction: column">"#);
    for i in 0..rows {
        m.push_str(&format!(r#"<box class="row" on-pan="row" gesture-axis="x" draggable="true" drag-data="application/x-row {i}" style="height: 30; flex-shrink: 0; padding: 4; background-color: #20242a"><text>Row {i}</text></box>"#));
    }
    m.push_str("</box></box>");
    let root = ui.load_markup(&m).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(800.0, 600.0);
    ui.display_list();
    ui
}

/// Run `frames` frames of `step` and return the median time in µs.
fn measure(ui: &mut Ui, mut step: impl FnMut(&mut Ui, usize)) -> f64 {
    let mut times = Vec::with_capacity(FRAMES);
    for i in 0..FRAMES {
        let t = Instant::now();
        ui.set_time(1.0 + i as f64 / 60.0);
        step(ui, i);
        ui.update(800.0, 600.0);
        ui.display_list();
        times.push(t.elapsed().as_secs_f64() * 1e6);
    }
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

fn press(ui: &mut Ui, x: f32, y: f32) {
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
}

fn lift(ui: &mut Ui, x: f32, y: f32) {
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
}

fn main() {
    let sizes: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let sizes = if sizes.is_empty() { vec![1000, 10000] } else { sizes };
    println!("{:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8}   (median µs per frame)", "rows", "idle", "move", "pan", "pan-css", "spring", "drag");
    for rows in sizes {
        let mut ui = list(rows);
        let idle = measure(&mut ui, |_, _| {});
        let moving = measure(&mut ui, |ui, i| {
            ui.input(Input::PointerMove { x: 100.0, y: 15.0 + (i % 18) as f32 * 30.0 });
        });
        // a pan: the row follows the pointer by a motion value
        ui.input(Input::PointerMove { x: 100.0, y: 45.0 });
        press(&mut ui, 100.0, 45.0);
        let pan = measure(&mut ui, |ui, i| {
            for a in ui.input(Input::PointerMove { x: 110.0 + (i % 50) as f32 * 2.0, y: 45.0 }) {
                if a.event == "pan" || a.event == "pan-start" {
                    ui.set_motion(&MotionInfo { node: a.node, channel: MotionChannel::TranslateX, kind: MotionKind::Set, to: a.dx, ..Default::default() }).unwrap();
                }
            }
        });
        lift(&mut ui, 110.0, 45.0);
        // the same row moved by its CSS transform, set as text each frame
        let row = ui.find_by_class("row")[1];
        ui.clear_motion(row);
        let css = measure(&mut ui, |ui, i| {
            ui.set(row, "transform", format!("translateX({}px)", 10 + (i % 50) * 2)).unwrap();
        });
        ui.set(row, "transform", "").unwrap();
        // a spring that glides the row back, run to its end and again
        let spring = measure(&mut ui, |ui, i| {
            if i % 30 == 0 {
                ui.set_motion(&MotionInfo { node: row, channel: MotionChannel::TranslateX, kind: MotionKind::Spring, from: Some(200.0), to: 0.0, ..Default::default() }).unwrap();
            }
        });
        // drag and drop inside the app: the row's picture follows the pointer
        ui.input(Input::PointerMove { x: 300.0, y: 75.0 });
        press(&mut ui, 300.0, 75.0);
        ui.input(Input::PointerMove { x: 300.0, y: 90.0 });
        assert!(ui.drag_payload().is_some(), "the drag started");
        let drag = measure(&mut ui, |ui, i| {
            ui.input(Input::PointerMove { x: 300.0, y: 100.0 + (i % 100) as f32 * 4.0 });
        });
        lift(&mut ui, 300.0, 300.0);
        println!("{rows:>8} {idle:>8.1} {moving:>8.1} {pan:>8.1} {css:>8.1} {spring:>8.1} {drag:>8.1}");
    }
}
