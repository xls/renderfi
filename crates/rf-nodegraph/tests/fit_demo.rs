//! The Fit button of the node graph demo (`graph.fit`, examples/nodegraph):
//! after the first layout, and before it. (A fit before the first layout,
//! as a headless run sends it, once did nothing: the graph had no size
//! and no boxes of its nodes yet.)

#[path = "../../../examples/nodegraph/demo.rs"]
mod demo;

use renderfi::{Action, NodeId, Ui};

const W: f32 = 1100.0;
const H: f32 = 700.0;

fn fit(ui: &mut Ui, graph: NodeId) {
    let a = Action { name: "graph.fit".into(), event: "click", ..Default::default() };
    demo::handle(ui, graph, &a);
}

/// Every node is inside the graph's box, and the nodes are in the middle.
fn check_fitted(ui: &Ui, graph: NodeId) {
    let g = ui.screen_rect(graph).unwrap();
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for id in ["noise", "ramp", "image", "mix", "out"] {
        let r = ui.screen_rect(ui.find(id).unwrap()).unwrap();
        assert!(r.x >= g.x && r.y >= g.y && r.x + r.width <= g.x + g.width && r.y + r.height <= g.y + g.height, "{id} {r:?} is not inside {g:?}");
        (x0, y0, x1, y1) = (x0.min(r.x), y0.min(r.y), x1.max(r.x + r.width), y1.max(r.y + r.height));
    }
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    assert!((cx - (g.x + g.width / 2.0)).abs() < 2.0 && (cy - (g.y + g.height / 2.0)).abs() < 2.0, "the nodes are not in the middle: {cx} {cy} in {g:?}");
}

#[test]
fn fit_after_the_first_layout() {
    let mut ui = Ui::with_threads(1);
    let graph = demo::load(&mut ui);
    ui.update(W, H);
    let before = rf_nodegraph::view(&mut ui, graph).unwrap();
    fit(&mut ui, graph);
    ui.update(W, H);
    assert_ne!(rf_nodegraph::view(&mut ui, graph).unwrap(), before);
    check_fitted(&ui, graph);
}

#[test]
fn fit_before_the_first_layout_waits_for_it() {
    let mut ui = Ui::with_threads(1);
    let graph = demo::load(&mut ui);
    let before = rf_nodegraph::view(&mut ui, graph).unwrap();
    fit(&mut ui, graph);
    ui.update(W, H);
    assert_ne!(rf_nodegraph::view(&mut ui, graph).unwrap(), before, "the fit happened at the first update");
    ui.update(W, H);
    check_fitted(&ui, graph);
    // the zoom readout followed (the graph sent graph.view)
    let mut actions = ui.take_actions();
    actions.retain(|a| &*a.name == "graph.view");
    assert!(!actions.is_empty(), "graph.view was sent");
}
