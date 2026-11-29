//! The node-graph demo rendered to PNGs: as loaded, while a wire is being
//! pulled, and zoomed out in the light theme.
//!
//!   cargo run --release -p rf-nodegraph --example nodegraph
//!
//! The same UI runs in a window with `cargo run --release -p nodegraph`.

#[path = "../../../examples/nodegraph/demo.rs"]
mod demo;

use renderfi::{Input, Modifiers, PointerButton, Ui};

fn feed(ui: &mut Ui, graph: renderfi::NodeId, event: Input) {
    let mut actions = ui.input(event);
    while !actions.is_empty() {
        for a in &actions {
            demo::handle(ui, graph, a);
        }
        actions = ui.take_actions();
    }
}

fn middle(ui: &Ui, node: renderfi::NodeId) -> (f32, f32) {
    let r = ui.screen_rect(node).expect("the node has a box");
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// The port `name` of the graph node with id `node`.
fn port(ui: &mut Ui, node: &str, name: &str) -> (f32, f32) {
    let found = ui.select(&format!("#{node} node-port[name={name}]")).expect("a selector");
    middle(ui, *found.first().expect("the port"))
}

fn main() {
    std::fs::create_dir_all("out").ok();
    let (w, h) = (1000u32, 560u32);
    let mut ui = Ui::new();
    let graph = demo::load(&mut ui);
    ui.set_time(0.0);
    let shot = |ui: &mut Ui, name: &str| {
        let path = format!("out/nodegraph-{name}.png");
        let s = ui.render_to_image(&path, &renderfi::ImageOptions::new(w, h)).expect("write png");
        let n = ui.native_stats(graph).unwrap();
        println!("{path}: {} commands from the graph ({} paints, {} layouts so far), display list {} us, render {} us", n.commands, n.paints, n.layouts, s.display_list_micros, s.render_micros);
    };
    shot(&mut ui, "start");

    let left = PointerButton::Primary;
    let mods = Modifiers::default();
    // move "Mix" down by its title, then pull a wire from "Image" towards "Material"
    let mix = ui.screen_rect(ui.find("mix").unwrap()).unwrap();
    let (x, y) = (mix.x + 60.0, mix.y + 12.0);
    feed(&mut ui, graph, Input::PointerMove { x, y });
    feed(&mut ui, graph, Input::PointerDown { x, y, button: left, mods });
    feed(&mut ui, graph, Input::PointerMove { x: x + 10.0, y: y + 70.0 });
    feed(&mut ui, graph, Input::PointerUp { x: x + 10.0, y: y + 70.0, button: left });
    ui.update(w as f32, h as f32);
    let (x, y) = port(&mut ui, "image", "color");
    let to = port(&mut ui, "out", "color");
    feed(&mut ui, graph, Input::PointerMove { x, y });
    feed(&mut ui, graph, Input::PointerDown { x, y, button: left, mods });
    feed(&mut ui, graph, Input::PointerMove { x: (x + to.0) / 2.0, y: (y + to.1) / 2.0 + 60.0 });
    feed(&mut ui, graph, Input::PointerMove { x: to.0 - 8.0, y: to.1 + 6.0 });
    shot(&mut ui, "drag");
    feed(&mut ui, graph, Input::PointerUp { x: to.0, y: to.1, button: left });

    // zoomed in, in the light theme
    let fit = ui.select(".button").expect("a selector");
    let theme = middle(&ui, fit[2]);
    feed(&mut ui, graph, Input::PointerMove { x: theme.0, y: theme.1 });
    feed(&mut ui, graph, Input::PointerDown { x: theme.0, y: theme.1, button: left, mods });
    feed(&mut ui, graph, Input::PointerUp { x: theme.0, y: theme.1, button: left });
    rf_nodegraph::set_view(&mut ui, graph, &rf_nodegraph::ViewInfo { mode: rf_nodegraph::ViewMode::Set, pan_x: -120.0, pan_y: -40.0, zoom: 1.4, padding: 0.0 });
    shot(&mut ui, "light");

    // a large graph, far away: boxes for the nodes, one path for the wires
    let graph = demo::load_sample(&mut ui, graph, 2000);
    ui.update(w as f32, h as f32);
    rf_nodegraph::set_view(&mut ui, graph, &rf_nodegraph::ViewInfo { mode: rf_nodegraph::ViewMode::Fit, padding: 20.0, ..Default::default() });
    let path = "out/nodegraph-large.png";
    let s = ui.render_to_image(path, &renderfi::ImageOptions::new(w, h)).expect("write png");
    println!("{path}: display list {} us, render {} us", s.display_list_micros, s.render_micros);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}
