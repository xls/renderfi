//! The checklist of native widgets (`rf_testkit::check_native_widgets`)
//! for every native widget type the showcase registers, with the app's
//! skin: the showcase's own `dot-rating`, and the types of the crates it
//! uses (math, charts, markdown, the node graph, the code editor, the
//! data grid, the carousel). Tab, the focus ring, disabled, `user-select`,
//! copy, the cursor and the screen reader's name: a widget that breaks a
//! rule of the engine fails here.

use renderfi::Ui;
use rf_testkit::{NativeCase, check_native_widgets};
use rf_widgets::skin::Scheme;
use showcase::Showcase;
use std::ops::{Deref, DerefMut};

/// A UI with everything the showcase registers.
struct App {
    ui: Ui,
    _show: Showcase,
}

impl Deref for App {
    type Target = Ui;
    fn deref(&self) -> &Ui {
        &self.ui
    }
}

impl DerefMut for App {
    fn deref_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
}

fn make() -> App {
    let mut ui = showcase::new_ui(Some(1));
    let show = showcase::load_named(&mut ui, "default", Scheme::Dark);
    App { ui, _show: show }
}

const GRAPH: &str = r##"
<node-graph id="G" style="width: 420; height: 260">
  <graph-node id="noise" x="20" y="20">
    <text class="node-title">Noise</text>
    <box class="node-row"><text class="grow">Value</text><node-port id="noise-out" name="out" side="right" kind="float"/></box>
  </graph-node>
  MINIMAP
</node-graph>"##;

#[test]
fn every_native_widget_of_the_showcase_keeps_the_rules() {
    let sized = |ty: &str, attrs: &str| NativeCase::new(ty).markup(&format!(r#"<{ty} id="w" {attrs} style="width: 320; height: 160"/>"#));
    let mut cases = rf_testkit::widget_cases();
    cases.extend([
        NativeCase::new("math").markup(r#"<math id="w" tex="\frac{a}{b}"/>"#),
        sized("chart", r#"kind="line" data="Sales: 3 5 2 8; Costs: 2 2 3 4" label="Sales and costs""#),
        sized("markdown", r##"label="Notes" text="# Title""##),
        NativeCase::new("dot-rating").markup(r#"<dot-rating id="w" value="2" max="5"/>"#),
        NativeCase::new("node-graph").markup(&GRAPH.replace("id=\"G\"", "id=\"w\"").replace("MINIMAP", "")),
        NativeCase::new("graph-minimap").markup(&GRAPH.replace("MINIMAP", r#"<graph-minimap id="w" style="width: 120; height: 80"/>"#)),
    ]);
    let problems = check_native_widgets(&make, &cases);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
