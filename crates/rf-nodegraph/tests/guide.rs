//! Runs the code of docs/guide/node-graph.md (examples/guide_nodegraph.rs).

#[allow(dead_code)]
#[path = "../examples/guide_nodegraph.rs"]
mod guide;

#[test]
fn the_user_edits_and_the_app_follows() {
    assert_eq!(guide::user_edits(), vec!["noise is at 60 80", "noise.out feeds mix.b"]);
}

#[test]
fn a_controlled_graph_changes_when_the_app_says() {
    // the node moved because the app set x; no edge was added
    assert_eq!(guide::controlled(), (60.0, 4));
}

#[test]
fn the_view_from_code() {
    let (zoom, at) = guide::view();
    assert!(zoom > 0.5 && zoom <= 1.0, "{zoom}");
    assert_eq!(at, (320.0, 180.0), "the new node is where the pointer was");
}

#[test]
fn rules_and_paths_of_your_own() {
    let (mut ui, graph) = guide::setup();
    guide::rules(&mut ui, graph);
    ui.update(640.0, 360.0);
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn a_widget_of_your_own_from_the_same_blocks() {
    let (before, after) = guide::link_board();
    assert_eq!(before, (240.0, 120.0), "the card is where data-x and data-y say");
    assert_eq!((after.0 - before.0, after.1 - before.1), (30.0, 10.0));
}
