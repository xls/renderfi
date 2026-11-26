//! Cookbook recipe: an outliner with the tree-view widget (docs/guide/widgets.md, cookbook.md).
//!
//!   cargo run --release -p renderfi --example guide_tree   # -> out/guide/tree-view.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, Input, Key, Modifiers, NodeId, Ui};
use rf_widgets::tree_view::{DropPosition, ItemId, Toggle, TreeEvent, TreeModel};
use rf_widgets::Widgets;

pub fn main() {
    outliner();
}

// region: tree-view
const OUTLINER: &str = r##"
<box class="app">
  <input id="filter" class="field" placeholder="Filter..." on-change="tree.filter"/>
  <tree-view id="outliner" class="card grow" row-height="22" indent="16"
             on-change="tree.select" on-move="tree.move" on-rename="tree.rename"
             on-toggle="tree.toggle" on-context-menu="tree.menu"/>
  <context-menu id="tree-menu">
    <menu-item on-click="tree.delete">Delete</menu-item>
  </context-menu>
  <text class="muted" text={tree.status}/>
</box>"##;

/// The items live in a model that you own. Rows have labels, icons, an open
/// state, two toggle icons (the eye and the lock) and a `data` number of
/// your own, for example an index into your scene.
pub fn scene_model() -> TreeModel {
    let mut model = TreeModel::with_toggles(vec![Toggle::visible(), Toggle::lock()]);
    let scene = model.add(None, "Scene");
    model.add(Some(scene), "Camera");
    model.add(Some(scene), "Light");
    let cube = model.add(Some(scene), "Cube");
    model.add(Some(cube), "Bevel");
    model.add(Some(scene), "Suzanne");
    model.set_expanded(scene, true);
    model.set_expanded(cube, true);
    for id in model.preorder() {
        model.set_flag(id, 0, true); // everything is visible
    }
    model
}

/// Call it for every action. The tree changes its own model for selection,
/// open state, toggles and renaming. A move it only asks for: you apply it.
pub fn tree_action(ui: &mut Ui, widgets: &mut Widgets, tree: NodeId, a: &Action) {
    match &*a.name {
        "tree.filter" => {
            let text = ui.get(a.node, renderfi::atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            ui.set(tree, "filter", text).unwrap(); // only matching items and their parents show
        }
        "tree.move" => {
            if let Some(TreeEvent::Move(m)) = widgets.tree_event(tree).cloned() {
                widgets.tree_model_mut(tree).unwrap().apply_move(&m); // false: not allowed (into itself)
            }
        }
        "tree.menu" => {
            let menu = ui.find("tree-menu").unwrap();
            widgets.open_context_menu(ui, menu, a.x, a.y).unwrap();
        }
        "tree.delete" => {
            let model = widgets.tree_model_mut(tree).unwrap();
            for id in model.selected() {
                if model.contains(id) {
                    model.remove(id); // and everything inside it
                }
            }
        }
        _ => {}
    }
    // after any action: show what is selected
    let model = widgets.tree_model(tree).unwrap();
    let names: Vec<&str> = model.selected().iter().map(|&i| model.item(i).label.as_str()).collect();
    ui.set_data("tree.status", format!("selected: {}", names.join(", ")));
}
// endregion

fn row_center(h: &Harness, tree: NodeId, item: ItemId, fy: f32) -> (f32, f32) {
    let row = h.widgets.tree_row(tree, item).expect("the row is on screen");
    let r = h.ui.layout(row).unwrap().rect;
    (r.x + 80.0, r.y + r.height * fy)
}

fn outliner() {
    let mut h = Harness::new(base_ui(), OUTLINER, (520.0, 330.0));
    let tree = h.ui.find("outliner").unwrap();
    h.widgets.set_tree_model(&mut h.ui, tree, scene_model()).unwrap();
    h.frame();
    let model = h.widgets.tree_model(tree).unwrap();
    let find = |label: &str| model.preorder().into_iter().find(|&i| model.item(i).label == label).unwrap();
    let (camera, suzanne, cube) = (find("Camera"), find("Suzanne"), find("Cube"));

    // click a row: it is selected, and the app gets "tree.select"
    let at = row_center(&h, tree, camera, 0.5);
    let actions = h.click_at(at, renderfi::PointerButton::Primary);
    assert_eq!(actions.iter().map(|a| &*a.name).collect::<Vec<_>>(), ["tree.select"]);
    for a in &actions {
        tree_action(&mut h.ui, &mut h.widgets, tree, a);
    }
    assert_eq!(h.ui.data("tree.status"), Some(&renderfi::Value::from("selected: Camera")));

    // drag Suzanne into the middle of Cube: the tree asks for a move, and we apply it
    let (from, to) = (row_center(&h, tree, suzanne, 0.5), row_center(&h, tree, cube, 0.5));
    let actions = h.drag(from, to);
    let moves: Vec<&Action> = actions.iter().filter(|a| &*a.name == "tree.move").collect();
    assert_eq!(moves.len(), 1);
    for a in &moves {
        assert!(matches!(h.widgets.tree_event(tree), Some(TreeEvent::Move(m)) if m.position == DropPosition::Into));
        tree_action(&mut h.ui, &mut h.widgets, tree, a);
    }
    h.frame();
    let model = h.widgets.tree_model(tree).unwrap();
    assert_eq!(model.parent(suzanne), Some(cube));

    // the filter, from the search field
    for a in h.type_into("filter", "su") {
        tree_action(&mut h.ui, &mut h.widgets, tree, &a);
    }
    h.frame();
    let shown: Vec<String> = h.widgets.tree_visible(tree).iter().map(|&i| h.widgets.tree_model(tree).unwrap().item(i).label.clone()).collect();
    assert_eq!(shown, ["Scene", "Cube", "Suzanne"]);
    h.png("tree-view");

    // F2 renames the active item; Enter keeps the new name
    h.ui.set(h.ui.find("filter").unwrap(), "text", "").unwrap();
    h.ui.set(tree, "filter", "").unwrap();
    h.frame();
    h.ui.focus(Some(tree));
    let none = Modifiers::default();
    h.press(Key::F(2), none);
    h.input(Input::Text("Monkey".into()));
    let actions = h.press(Key::Enter, none);
    assert!(actions.iter().any(|a| &*a.name == "tree.rename"));
    let model = h.widgets.tree_model(tree).unwrap();
    assert_eq!(model.item(suzanne).label, "Monkey");
}
