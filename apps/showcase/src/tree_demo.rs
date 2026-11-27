//! The data behind the tree demo (`assets/demos/layout/tree.rfml`): every
//! `tree-view` of the demo gets a small file system. Folders are lazy:
//! their files come a moment after they open, like from a disk or the
//! network, so the loading row shows. Drops move the items; the filter
//! field filters the tree next to it.

use renderfi::{Action, NodeId, Ui, Value};
use rf_widgets::Widgets;
use rf_widgets::tree_view::{ItemId, TreeEvent, TreeModel};

/// Seconds a lazy folder takes to "load".
const LOAD_TIME: f64 = 0.6;

/// Loads that are under way: the tree, the folder, and when they end.
#[derive(Default)]
pub struct TreeDemo {
    loads: Vec<(NodeId, ItemId, f64)>,
}

/// One file: name, kind, size in kB, how much is uploaded (0 to 1).
const FILES: &[(&str, &str, u32, f64)] = &[
    ("main.rs", "rust", 12, 1.0),
    ("lib.rs", "rust", 48, 1.0),
    ("tree_view.rs", "rust", 96, 0.6),
    ("README.md", "text", 4, 1.0),
    ("logo.svg", "image", 9, 0.25),
];

fn add_file(m: &mut TreeModel, parent: ItemId, (name, kind, size, up): (&str, &str, u32, f64)) {
    let id = m.add_kind(Some(parent), name, kind);
    // (a file icon: an arrow would look like the button that opens a folder)
    m.item_mut(id).icon = if kind == "image" { "rf-image" } else { "rf-file" }.into();
    m.set_field(id, "size", format!("{size} kB"));
    m.set_field(id, "upload", up);
}

fn add_folder(m: &mut TreeModel, parent: Option<ItemId>, name: &str, lazy: bool) -> ItemId {
    let id = m.add_kind(parent, name, "folder");
    m.item_mut(id).lazy = lazy;
    m.set_field(id, "synced", !lazy);
    id
}

/// The file system of the demo.
pub fn model() -> TreeModel {
    let mut m = TreeModel::new();
    let project = add_folder(&mut m, None, "renderfi", false);
    let src = add_folder(&mut m, Some(project), "src", false);
    for &f in &FILES[..3] {
        add_file(&mut m, src, f);
    }
    let widgets = add_folder(&mut m, Some(src), "widgets", false);
    for k in 0..12 {
        add_file(&mut m, widgets, (["button.rs", "slider.rs", "select.rs", "menu.rs"][k % 4], "rust", 10 + k as u32 * 3, 1.0));
    }
    add_folder(&mut m, Some(project), "assets", true);
    add_folder(&mut m, Some(project), "docs", true);
    for &f in &FILES[3..] {
        add_file(&mut m, project, f);
    }
    add_folder(&mut m, None, "Network drive", true);
    m.set_expanded(project, true);
    m.set_expanded(src, true);
    m
}

impl TreeDemo {
    /// Give every tree-view below `root` the demo's model.
    pub fn fill(&mut self, ui: &mut Ui, widgets: &mut Widgets, root: NodeId) {
        self.loads.clear();
        let ty = ui.context().registry().find(ui.context().intern("tree-view"));
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            let Some(node) = ui.context().node(n) else { continue };
            stack.extend(node.children.iter().copied());
            if Some(node.ty) == ty {
                let _ = widgets.set_tree_model(ui, n, model());
            }
        }
    }

    /// The demo's actions (`tree.*`). True when it was one.
    pub fn handle(&mut self, ui: &mut Ui, widgets: &mut Widgets, a: &Action) -> bool {
        let Some(name) = a.name.strip_prefix("tree.") else { return false };
        match name {
            "filter" => {
                // the tree-view after the field
                let text = ui.get(a.node, renderfi::atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                let parent = ui.context().node(a.node).and_then(|n| n.parent);
                let tree = parent.and_then(|p| ui.context().node(p)).and_then(|p| p.children.iter().copied().find(|&c| widgets.tree_model(c).is_some()));
                if let Some(tree) = tree {
                    let _ = ui.set(tree, "filter", text);
                }
            }
            "move" => {
                if let Some(TreeEvent::Move(m)) = widgets.tree_event(a.node).cloned()
                    && let Some(model) = widgets.tree_model_mut(a.node)
                {
                    model.apply_move(&m);
                }
            }
            "load" => {
                if let Value::Int(i) = a.payload {
                    self.loads.push((a.node, ItemId(i as u32), ui.now() + LOAD_TIME));
                }
            }
            "sort" => {
                if let Some(model) = widgets.tree_model_mut(a.node) {
                    model.sort_by_label(false, true);
                }
            }
            _ => {}
        }
        true
    }

    /// Folders whose time has come get their files. True if any did.
    pub fn frame(&mut self, ui: &mut Ui, widgets: &mut Widgets) -> bool {
        let now = ui.now();
        let (done, wait): (Vec<_>, Vec<_>) = self.loads.drain(..).partition(|l| l.2 <= now);
        self.loads = wait;
        for (tree, item, _) in &done {
            let Some(m) = widgets.tree_model_mut(*tree).filter(|m| m.contains(*item)) else { continue };
            let name = m.item(*item).label.clone();
            if name != "docs" {
                add_folder(m, Some(*item), "archive", true);
            }
            for (k, &f) in FILES.iter().enumerate().skip(name.len() % 3) {
                add_file(m, *item, (f.0, f.1, f.2 + k as u32, if k % 2 == 0 { 1.0 } else { 0.4 }));
            }
            m.set_loaded(*item);
        }
        !done.is_empty()
    }

    /// When the next load ends.
    pub fn wake_at(&self) -> Option<f64> {
        self.loads.iter().map(|l| l.2).reduce(f64::min)
    }
}
