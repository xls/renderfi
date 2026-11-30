//! How fast is a large node graph? Times the work of the UI thread for a
//! frame (input, update and the display list; no window, no GPU):
//!
//!   cargo run --release -p rf-nodegraph --example graph_bench            (5000 nodes)
//!   cargo run --release -p rf-nodegraph --example graph_bench -- 20000
//!
//! Each line is the median of many frames, in milliseconds.

use renderfi::{Input, Modifiers, NodeId, PointerButton, Ui};
use rf_nodegraph::{ViewInfo, ViewMode};
use renderfi::time::Instant;

const W: f32 = 1600.0;
const H: f32 = 1000.0;

/// One frame as the app loop does it: update, then the display list.
fn frame(ui: &mut Ui) -> usize {
    ui.update(W, H);
    ui.display_list().cmds.len()
}

/// The median time of `run`, which makes one frame, over `times` frames.
fn median(times: usize, mut run: impl FnMut(usize)) -> f64 {
    let mut all: Vec<f64> = (0..times)
        .map(|i| {
            let t = Instant::now();
            run(i);
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    all.sort_by(f64::total_cmp);
    all[all.len() / 2]
}

fn set_view(ui: &mut Ui, graph: NodeId, pan: (f32, f32), zoom: f32) {
    rf_nodegraph::set_view(ui, graph, &ViewInfo { mode: ViewMode::Set, pan_x: pan.0, pan_y: pan.1, zoom, padding: 0.0 });
}

fn main() {
    let count: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(5000);
    let mut ui = Ui::new();
    rf_widgets::Widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).expect("widgets").attach(&mut ui);
    rf_nodegraph::install(&mut ui).expect("node graph");

    let t = Instant::now();
    let markup = format!("<box style=\"width: {W}; height: {H}\">{}</box>", rf_nodegraph::sample_markup(count, &format!("style=\"width: {W}; height: {H}\"")));
    let root = ui.load_markup(&markup).expect("markup");
    ui.set_root(root).unwrap();
    let load = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    frame(&mut ui);
    let first = t.elapsed().as_secs_f64() * 1000.0;
    let graph = ui.find("graph").unwrap();
    let nodes = ui.context().tree().len();
    println!("{count} graph nodes ({nodes} UI nodes), {W} x {H}");
    println!("  load the markup                         {load:8.2} ms");
    println!("  first frame (style, layout, wires)      {first:8.2} ms");

    // nothing changes
    let idle = median(200, |_| {
        frame(&mut ui);
    });
    println!("  idle frame                              {idle:8.3} ms");

    // pan at zoom 1: the nodes in view are real UI
    let mut cmds = 0;
    let pan = median(200, |i| {
        set_view(&mut ui, graph, (-(i as f32) * 7.0, -(i as f32) * 3.0), 1.0);
        cmds = frame(&mut ui);
    });
    println!("  pan at zoom 1                           {pan:8.3} ms   ({cmds} commands in the frame's list)");

    // zoom in and out about a point, at a zoom where nodes are UI
    let zoom = median(200, |i| {
        let z = 0.6 + 0.4 * ((i as f32) * 0.1).sin().abs();
        set_view(&mut ui, graph, (-2000.0 * z, -1500.0 * z), z);
        cmds = frame(&mut ui);
    });
    println!("  zoom between 0.6 and 1                  {zoom:8.3} ms   ({cmds} commands)");

    // drag one node: only it and its wires change
    set_view(&mut ui, graph, (0.0, 0.0), 1.0);
    frame(&mut ui);
    let r = ui.screen_rect(ui.find("n1").unwrap()).unwrap();
    let (x, y) = (r.x + 40.0, r.y + 10.0);
    ui.input(Input::PointerMove { x, y });
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    let drag = median(200, |i| {
        ui.input(Input::PointerMove { x: x + 5.0 + i as f32, y: y + (i % 40) as f32 });
        frame(&mut ui);
    });
    ui.input(Input::PointerUp { x: x + 205.0, y, button: PointerButton::Primary });
    frame(&mut ui);
    println!("  drag one node                           {drag:8.3} ms");

    // a live value in one node changes (a text): that node is laid out again
    let label = ui.select("#n9 .node-title").unwrap()[0];
    let live = median(200, |i| {
        ui.set(label, "text", format!("Value {i}")).unwrap();
        frame(&mut ui);
    });
    println!("  a text in one node changes              {live:8.3} ms");

    // all nodes in view: far away, the graph draws boxes and the wires
    set_view(&mut ui, graph, (0.0, 0.0), 1.0);
    rf_nodegraph::set_view(&mut ui, graph, &ViewInfo { mode: ViewMode::Fit, padding: 20.0, ..ViewInfo::default() });
    frame(&mut ui);
    let far_zoom = rf_nodegraph::view(&mut ui, graph).unwrap();
    let far = median(100, |i| {
        set_view(&mut ui, graph, (far_zoom.pan.0 + (i % 20) as f32, far_zoom.pan.1), far_zoom.zoom);
        cmds = frame(&mut ui);
    });
    println!("  pan with all nodes in view (zoom {:.3})  {far:8.3} ms   ({cmds} commands, {} from the graph)", far_zoom.zoom, ui.native_stats(graph).unwrap().commands);
    let stats = ui.native_stats(graph).unwrap();
    println!("  the graph was laid out {} times and painted {} times", stats.layouts, stats.paints);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}
