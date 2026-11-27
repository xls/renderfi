//! G. app: the start of an editor-like shell of about 1,000 nodes.

use crate::Scenario;
use renderfi::{NodeId, Ui, atoms};

pub const TREE_ROWS: usize = 300;
pub const PROPS: usize = 100;

#[derive(Default)]
pub struct AppShell {
    rows: Vec<NodeId>,
    props: Vec<NodeId>,
}

impl Scenario for AppShell {
    const NAME: &'static str = "app";
    const FRAMES: usize = 300;
    const WIDGETS: bool = true;

    fn markup(&self) -> String {
        let menus: String = ["File", "Edit", "View", "Object", "Window", "Help"].iter().map(|m| format!(r#"<text class="menu">{m}</text>"#)).collect();
        let tools: String = (1..=24).map(|i| format!(r#"<box class="tool"><text>T{i}</text></box>"#)).collect();
        let rows: String = (0..TREE_ROWS).map(|i| format!(r#"<box class="node i{}"><text>Node {i}</text></box>"#, i % 4)).collect();
        let tabs: String = ["Scene", "Graph", "Script", "Render"].iter().map(|t| format!(r#"<text class="tab">{t}</text>"#)).collect();
        let views: String = (1..=4).map(|n| format!(r#"<box class="view"><text class="muted">View {n}</text></box>"#)).collect();
        let props: String = (0..PROPS)
            .map(|i| format!(r#"<box class="prop"><text class="pname">Property {i}</text><input class="field pfield" text="{:.1}"/></box>"#, i as f64 * 1.5))
            .collect();
        format!(
            r#"<box class="app">
  <style>
    .bar {{ flex-direction: row; align-items: center; background-color: var(--header) }}
    .menu {{ padding: 4 10 }}
    .tool {{ width: 28; height: 28; border-radius: 4; justify-content: center; align-items: center; background-color: var(--button) }}
    .tool:hover {{ background-color: var(--button-hover) }}
    .side {{ flex-direction: column; background-color: var(--panel); overflow: scroll; min-height: 0 }}
    .node {{ height: 22; flex-direction: row; align-items: center; flex-shrink: 0 }}
    .i0 {{ padding: 0 6 }} .i1 {{ padding: 0 6 0 22 }} .i2 {{ padding: 0 6 0 38 }} .i3 {{ padding: 0 6 0 54 }}
    .tools {{ height: 36; gap: 4; padding: 0 6 }}
    .node.sel {{ background-color: var(--accent); color: var(--accent-fg) }}
    .tab {{ padding: 6 14 }}
    .views {{ display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); grid-template-rows: repeat(2, minmax(0, 1fr)); gap: 4; flex-grow: 1; padding: 4; min-height: 0 }}
    .view {{ background-color: #15171a; padding: 6 }}
    .muted {{ color: var(--muted) }}
    .prop {{ flex-direction: row; align-items: center; height: 28; gap: 8; padding: 0 8; flex-shrink: 0 }}
    .pname {{ width: 110 }}
    .pfield {{ flex-grow: 1 }}
  </style>
  <box class="bar" style="height: 26">{menus}</box>
  <box class="bar tools">{tools}</box>
  <box class="row grow" style="align-items: stretch; min-height: 0">
    <box class="side" style="width: 260">{rows}</box>
    <box class="grow" style="flex-direction: column"><box class="bar">{tabs}</box><box class="views">{views}</box></box>
    <box class="side" style="width: 300">{props}</box>
  </box>
  <box class="bar" style="height: 24; gap: 24; padding: 0 10"><text>Ready</text><text>300 nodes</text><text>100 properties</text></box>
</box>"#
        )
    }

    fn setup(&mut self, ui: &mut Ui) {
        self.rows = ui.find_by_class("node");
        self.props = ui.find_by_class("pfield");
    }

    fn step(&mut self, ui: &mut Ui, k: usize) {
        if k > 0 {
            ui.remove_class(self.rows[(k - 1) % TREE_ROWS], "sel").unwrap();
        }
        ui.add_class(self.rows[k % TREE_ROWS], "sel").unwrap();
        ui.set(self.props[k % PROPS], atoms::TEXT, k.to_string()).unwrap();
    }
}
