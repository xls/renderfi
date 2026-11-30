//! Measures what dragging costs in the modeler (examples/modeler), headless.
//!
//!   cargo run --release -p rf-widgets --example dock_drag_cost
//!
//! One step is: `Ui::input` for a pointer move, `Dock::handle`, `Ui::update`
//! and a new display list. A plain hover move is the baseline.

#[path = "../../renderfi/tests/common/modeler.rs"]
mod modeler;

use renderfi::{Input, Modifiers, PointerButton, Ui};
use rf_widgets::dock::Dock;
use renderfi::time::Instant;

const W: f32 = 1600.0;
const H: f32 = 1000.0;
const STEPS: usize = 500;

/// Move the pointer `STEPS` times along a line from `from`; return (microseconds per step, relayouts).
fn moves(ui: &mut Ui, dock: &mut Dock, from: (f32, f32), step: (f32, f32)) -> (f64, usize) {
    let mut relayouts = 0;
    let t = Instant::now();
    for i in 0..STEPS {
        // go there and back so the pointer stays on screen
        let k = (if (i / 100) % 2 == 0 { i % 100 } else { 100 - i % 100 }) as f32;
        for a in ui.input(Input::PointerMove { x: from.0 + step.0 * k, y: from.1 + step.1 * k }) {
            dock.handle(ui, &a);
        }
        relayouts += ui.update(W, H).relayout as usize;
        dock.frame(ui);
        ui.display_list();
    }
    (t.elapsed().as_micros() as f64 / STEPS as f64, relayouts)
}

fn main() {
    let mut ui = Ui::with_threads(1);
    modeler::load(&mut ui, "dark", "en");
    let node = modeler::dock_node(&ui);
    let mut dock = Dock::attach(&mut ui, node).expect("dock");
    let nodes = ui.update(W, H).nodes;
    let report = |what: &str, (micros, relayouts): (f64, usize)| println!("{what:<28} {micros:>7.1} us per move, {relayouts} relayouts in {STEPS} moves");
    println!("modeler, {nodes} nodes, {W}x{H}");

    report("hover (no drag)", moves(&mut ui, &mut dock, (300.0, 300.0), (6.0, 3.0)));

    // drag the Outliner tab around over the views
    let tab = ui.layout(dock.tab_of(&ui, ui.find("outliner").unwrap()).unwrap()).unwrap().rect;
    let (x, y) = (tab.x + 10.0, tab.y + 10.0);
    ui.input(Input::PointerMove { x, y });
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    report("tab drag (ghost + marker)", moves(&mut ui, &mut dock, (300.0, 300.0), (6.0, 3.0)));
    for a in ui.input(Input::PointerUp { x: 1.0, y: 1.0, button: PointerButton::Primary }) {
        dock.handle(&mut ui, &a); // outside of every area: nothing moves
    }

    // drag the handle left of the side column
    let side = ui.layout(ui.find("side").unwrap()).unwrap().rect;
    let (x, y) = (side.x - 2.0, side.y + 100.0);
    ui.input(Input::PointerMove { x, y });
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    report("handle drag (resize)", moves(&mut ui, &mut dock, (x - 150.0, y), (1.0, 0.0)));
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
}
