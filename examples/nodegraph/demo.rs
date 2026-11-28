//! The node-graph demo (examples/nodegraph/nodegraph.rfml). Shared by the
//! `nodegraph` example (PNGs), the window app (apps/nodegraph) and tests,
//! so there is one copy of this code.
#![allow(dead_code)]

use renderfi::{Action, NodeId, Ui};
use rf_widgets::nodegraph::{self, NodeGraph};

/// Register the widget, load the markup and make it the root.
/// Returns the `node-graph` node. The markup comes from the Ui's assets
/// (the app embeds this folder), else from this folder at build time.
pub fn load(ui: &mut Ui) -> NodeId {
    rf_widgets::install(ui, &rf_widgets::WidgetsInfo::unstyled()).expect("node-graph type");
    let markup = match ui.read_asset("nodegraph.rfml") {
        Some(bytes) => String::from_utf8(bytes).expect("nodegraph.rfml is UTF-8"),
        None => include_str!("nodegraph.rfml").to_string(),
    };
    let root = ui.load_markup(&markup).unwrap_or_else(|e| panic!("nodegraph.rfml: {e:#?}"));
    ui.set_root(root).unwrap();
    show_zoom(ui, 1.0);
    ui.find("graph").expect("the graph node")
}

fn show_zoom(ui: &mut Ui, zoom: f32) {
    ui.set_data("graph.zoom", format!("{:.0}%", zoom * 100.0));
}

/// App logic: buttons act on the widget, the widget's edits are shown in
/// the status bar. Call it with every action `Ui::input` returns.
pub fn handle(ui: &mut Ui, graph: NodeId, a: &Action) {
    match (&*a.name, a.event) {
        ("graph.fit", "click") => {
            ui.with_native::<NodeGraph, _>(graph, |g, cx| g.show_all(cx));
        }
        ("graph.reset", "click") => {
            for (prop, value) in [("zoom", 1.0), ("pan-x", 20.0), ("pan-y", 10.0)] {
                let _ = ui.set(graph, prop, value);
            }
            show_zoom(ui, 1.0);
        }
        ("graph.theme", "click") => {
            if let Some(root) = ui.find("root") {
                let _ = ui.toggle_class(root, "light");
            }
        }
        ("graph.view", "emit") => {
            // "pan-x pan-y zoom": the zoom readout follows the widget
            let zoom = a.payload.as_str().and_then(|p| p.rsplit(' ').next()?.parse().ok());
            show_zoom(ui, zoom.unwrap_or(1.0));
        }
        (name, "emit") if name.starts_with("graph.") => {
            ui.set_data("graph.last", format!("{} {}", &name[6..], a.payload.as_str().unwrap_or("")));
        }
        _ => {}
    }
}
