//! The node-graph demo rendered to PNGs: as loaded, while a wire is being
//! pulled, and zoomed out in the light theme.
//!
//!   cargo run --release -p rf-widgets --example nodegraph
//!
//! The same UI runs in a window with `cargo run --release -p nodegraph`.

#[path = "../../../examples/nodegraph/demo.rs"]
mod demo;

use renderfi::{Input, Modifiers, PointerButton, Ui};

fn feed(ui: &mut Ui, graph: renderfi::NodeId, event: Input) {
    for a in ui.input(event) {
        demo::handle(ui, graph, &a);
    }
}

fn main() {
    std::fs::create_dir_all("out").ok();
    let (w, h) = (960u32, 560u32);
    let mut ui = Ui::new();
    let graph = demo::load(&mut ui);
    let shot = |ui: &mut Ui, name: &str| {
        let path = format!("out/nodegraph-{name}.png");
        let s = ui.render_to_image(&path, &renderfi::ImageOptions::new(w, h)).expect("write png");
        let n = ui.native_stats(graph).unwrap();
        println!("{path}: {} commands from the widget ({} paints so far), display list {} us, render {} us", n.commands, n.paints, s.display_list_micros, s.render_micros);
    };
    shot(&mut ui, "start");

    // the widget's content box
    let r = ui.layout(graph).unwrap().content;
    let at = |gx: f32, gy: f32| (r.x + 20.0 + gx, r.y + 10.0 + gy); // pan 20, 10; zoom 1
    let left = PointerButton::Primary;
    let mods = Modifiers::default();

    // move "Mix" down, then pull a wire from "Image" towards "Bump"
    let (x, y) = at(470.0 + 60.0, 110.0 + 12.0);
    feed(&mut ui, graph, Input::PointerMove { x, y });
    feed(&mut ui, graph, Input::PointerDown { x, y, button: left, mods });
    feed(&mut ui, graph, Input::PointerMove { x: x + 10.0, y: y + 90.0 });
    feed(&mut ui, graph, Input::PointerUp { x: x + 10.0, y: y + 90.0, button: left });
    let (x, y) = at(30.0 + 150.0, 170.0 + 24.0 + 12.0);
    feed(&mut ui, graph, Input::PointerMove { x, y });
    feed(&mut ui, graph, Input::PointerDown { x, y, button: left, mods });
    let (tx, ty) = at(250.0 - 18.0, 230.0 + 24.0 + 20.0 + 4.0);
    feed(&mut ui, graph, Input::PointerMove { x: tx, y: ty });
    shot(&mut ui, "wire");
    // drop it on "Bump: strength"
    let (tx, ty) = at(250.0, 230.0 + 24.0 + 20.0 + 12.0);
    feed(&mut ui, graph, Input::PointerMove { x: tx, y: ty });
    feed(&mut ui, graph, Input::PointerUp { x: tx, y: ty, button: left });

    // light theme, zoomed out about the middle
    let theme = ui.find_by_class("button")[2];
    let b = ui.layout(theme).unwrap().rect;
    feed(&mut ui, graph, Input::PointerMove { x: b.x + 5.0, y: b.y + 5.0 });
    feed(&mut ui, graph, Input::PointerDown { x: b.x + 5.0, y: b.y + 5.0, button: left, mods });
    feed(&mut ui, graph, Input::PointerUp { x: b.x + 5.0, y: b.y + 5.0, button: left });
    feed(&mut ui, graph, Input::PointerMove { x: r.x + r.width * 0.5, y: r.y + r.height * 0.5 });
    feed(&mut ui, graph, Input::Wheel { dx: 0.0, dy: 160.0 });
    shot(&mut ui, "light");

    println!("{}", ui.dump_accessibility());
    for w in ui.take_warnings() {
        eprintln!("warning: {w}");
    }
}
