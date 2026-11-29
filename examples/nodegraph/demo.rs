//! The node-graph demo (examples/nodegraph/nodegraph.rfml). Shared by the
//! `nodegraph` example (PNGs), the window app (apps/nodegraph) and tests,
//! so there is one copy of this code.
#![allow(dead_code)]

use renderfi::{Action, NodeId, Ui};
use rf_nodegraph::{ViewInfo, ViewMode};

/// Install the widgets and the node graph, load the markup and make it
/// the root. Returns the `node-graph` node. The markup comes from the
/// Ui's assets (the app embeds this folder), else from this folder at
/// build time.
pub fn load(ui: &mut Ui) -> NodeId {
    // the widgets inside the nodes (a slider, a select) run in the UI
    rf_widgets::Widgets::install(ui, &rf_widgets::WidgetsInfo::default()).expect("widgets").attach(ui);
    rf_nodegraph::install(ui).expect("the node graph types");
    let markup = match ui.read_asset("nodegraph.rfml") {
        Some(bytes) => String::from_utf8(bytes).expect("nodegraph.rfml is UTF-8"),
        None => include_str!("nodegraph.rfml").to_string(),
    };
    let root = ui.load_markup(&markup).unwrap_or_else(|e| panic!("nodegraph.rfml: {e:#?}"));
    ui.set_root(root).unwrap();
    show_zoom(ui, 1.0);
    show_noise(ui, 4.0);
    ui.find("graph").expect("the graph node")
}

/// Put a large graph in place of the demo's nodes: `count` nodes in rows.
pub fn load_sample(ui: &mut Ui, graph: NodeId, count: usize) -> NodeId {
    let parent = ui.context().node(graph).and_then(|n| n.parent).expect("the graph has a parent");
    let index = ui.context().node(parent).and_then(|n| n.children.iter().position(|c| *c == graph)).unwrap_or(0);
    ui.destroy(graph).expect("the old graph");
    let new = ui.load_markup(&rf_nodegraph::sample_markup(count, "grid=\"dots\" snap=\"10\"")).unwrap_or_else(|e| panic!("the sample graph: {e:#?}"));
    for part in ["<graph-minimap place=\"bottom-right\"/>", "<graph-controls place=\"bottom-left\"/>"] {
        let node = ui.load_markup(part).expect("a part of the graph");
        ui.append_child(new, node).expect("add the part");
    }
    ui.insert_child(parent, index, new).expect("put the graph in");
    new
}

fn show_zoom(ui: &mut Ui, zoom: f32) {
    ui.set_data("graph.zoom", format!("{:.0}%", zoom * 100.0));
}

/// The live value in the Noise node: it follows the node's slider.
fn show_noise(ui: &mut Ui, scale: f64) {
    ui.set_data("graph.noise", format!("{:.2}", (scale * 0.37).sin() * 0.5 + 0.5));
}

/// App logic: buttons act on the graph, the graph's edits are shown in
/// the status bar. Call it with every action `Ui::input` returns.
pub fn handle(ui: &mut Ui, graph: NodeId, a: &Action) {
    match (&*a.name, a.event) {
        ("graph.fit", "click") => {
            rf_nodegraph::set_view(ui, graph, &ViewInfo { mode: ViewMode::Fit, padding: 40.0, ..ViewInfo::default() });
        }
        ("graph.reset", "click") => {
            rf_nodegraph::set_view(ui, graph, &ViewInfo { mode: ViewMode::Set, pan_x: 20.0, pan_y: 10.0, zoom: 1.0, padding: 0.0 });
        }
        ("graph.theme", "click") => {
            if let Some(root) = ui.find("root") {
                let _ = ui.toggle_class(root, "light");
            }
        }
        ("graph.scale", "change") => {
            let scale = ui.find("scale").and_then(|s| ui.get(s, "value").ok()).and_then(|v| v.as_f32()).unwrap_or(0.0) as f64;
            show_noise(ui, scale);
        }
        ("graph.view", "emit") => {
            // "pan-x pan-y zoom": the zoom readout follows the graph
            let zoom = a.payload.as_str().and_then(|p| p.rsplit(' ').next()?.parse().ok());
            show_zoom(ui, zoom.unwrap_or(1.0));
        }
        (name, "emit") if name.starts_with("graph.") => {
            ui.set_data("graph.last", format!("{} {}", &name[6..], a.payload.as_str().unwrap_or("")));
        }
        _ => {}
    }
}
