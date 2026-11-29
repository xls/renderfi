//! The checklist of native widgets (`rf_testkit::check_native_widgets`)
//! for the node graph and its minimap: Tab, the focus ring, disabled,
//! `user-select`, copy, the cursor and the screen reader's name. A widget
//! that breaks a rule of the engine fails here.

use renderfi::Ui;
use rf_testkit::{NativeCase, check_native_widgets};

const GRAPH: &str = r##"
<node-graph id="G" style="width: 420; height: 260">
  <graph-node id="noise" x="20" y="20">
    <text class="node-title">Noise</text>
    <box class="node-row"><text class="grow">Value</text><node-port id="noise-out" name="out" side="right" kind="float"/></box>
  </graph-node>
  <graph-node id="mix" x="220" y="60">
    <text class="node-title">Mix</text>
    <box class="node-row"><node-port id="mix-a" name="a" side="left" kind="float"/><text>A</text></box>
  </graph-node>
  <graph-edge id="e1" from="noise.out" to="mix.a"/>
  MINIMAP
</node-graph>"##;

#[test]
fn the_node_graph_keeps_the_rules_of_native_widgets() {
    let make = || {
        let mut ui = Ui::with_threads(1);
        rf_nodegraph::install(&mut ui).unwrap();
        Box::new(ui)
    };
    let cases = [
        NativeCase::new("node-graph").markup(&GRAPH.replace("id=\"G\"", "id=\"w\"").replace("MINIMAP", "")),
        // the minimap lives inside a graph
        NativeCase::new("graph-minimap").markup(&GRAPH.replace("MINIMAP", r#"<graph-minimap id="w" style="width: 120; height: 80"/>"#)),
    ];
    let problems = check_native_widgets(&make, &cases);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
