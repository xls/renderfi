//! Cookbook recipe: an outliner with the tree-view widget (docs/guide/widgets.md, cookbook.md).
//!
//!   cargo run --release -p renderfi --example guide_tree   # -> out/guide/tree-view.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, Input, Key, Modifiers, NodeId, Ui, Value};
use rf_widgets::tree_view::{DropPosition, ItemId, Toggle, TreeEvent, TreeModel};
use rf_widgets::Widgets;

pub fn main() {
    outliner();
    let said = layers();
    assert_eq!(said, ["Title: visible = false", "Title: blend = add", "sort by opacity, descending: false"]);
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

// region: tree-table
/// A layer panel: every row is built from the template. `{item.x}` shows
/// field `x` of the row's item; the k-th `tree-cell` is under the k-th column.
const LAYERS: &str = r##"
<box class="app">
  <tree-view id="layers" class="card grow" row-height="26" on-edit="layer.edit" on-sort="layer.sort">
    <tree-columns>
      <tree-column sort="label">Layer</tree-column>
      <tree-column width="34">On</tree-column>
      <tree-column width="96">Blend</tree-column>
      <tree-column id="by-opacity" width="84" sort="opacity">Opacity</tree-column>
    </tree-columns>
    <tree-template>
      <tree-cell><tree-indent/><tree-twirl/><tree-icon/><tree-label/></tree-cell>
      <tree-cell><checkbox checked={item.visible}/></tree-cell>
      <tree-cell><select class="grow" value={item.blend}>
        <option value="normal">Normal</option><option value="add">Add</option><option value="multiply">Multiply</option>
      </select></tree-cell>
      <tree-cell><number-field class="grow" value={item.opacity} min="0" max="100" step="5" precision="0" unit=" %"/></tree-cell>
    </tree-template>
  </tree-view>
</box>"##;

/// The fields of an item are what the bindings of its row show.
pub fn layer_model() -> TreeModel {
    let mut model = TreeModel::new();
    let comp = model.add(None, "Comp 1");
    model.set_expanded(comp, true);
    for (name, blend, opacity) in [("Comp 1", "normal", 100.0), ("Title", "normal", 100.0), ("Glow", "add", 60.0), ("Footage", "normal", 100.0), ("Shadow", "multiply", 35.0)] {
        let id = if name == "Comp 1" { comp } else { model.add(Some(comp), name) };
        model.set_field(id, "visible", true);
        model.set_field(id, "blend", blend);
        model.set_field(id, "opacity", opacity);
    }
    model
}

/// The view writes an edit into the item's field before the app sees the
/// action. The action's payload is the item id; the event has the field.
pub fn layer_action(widgets: &mut Widgets, tree: NodeId, a: &Action) -> Option<String> {
    match (&*a.name, widgets.tree_event(tree).cloned()) {
        ("layer.edit", Some(TreeEvent::Edit { item, field })) => {
            let item = widgets.tree_model(tree)?.item(item);
            let value = match item.field(&field)? {
                Value::Bool(b) => b.to_string(),
                Value::Float(f) => f.to_string(),
                other => other.as_str()?.to_string(),
            };
            Some(format!("{}: {field} = {value}", item.label))
        }
        ("layer.sort", Some(TreeEvent::Sort { key, descending, .. })) => {
            // the view only asks: sort the model the way your data needs
            let number = |i: &rf_widgets::tree_view::Item| i.field(&key).and_then(Value::as_f32).unwrap_or(0.0);
            widgets.tree_model_mut(tree)?.sort_by(|a, b| {
                let order = if &*key == "label" { a.label.cmp(&b.label) } else { number(a).total_cmp(&number(b)) };
                if descending { order.reverse() } else { order }
            });
            Some(format!("sort by {key}, descending: {descending}"))
        }
        _ => None,
    }
}
// endregion

/// The first node of type `ty` in the row of `item`.
fn in_row(h: &Harness, tree: NodeId, item: ItemId, ty: &str) -> NodeId {
    let ctx = h.ui.context();
    let ty = ctx.registry().find(ctx.intern(ty)).unwrap();
    let mut stack = vec![h.widgets.tree_row(tree, item).expect("the row is on screen")];
    while let Some(n) = stack.pop() {
        let node = ctx.node(n).unwrap();
        if node.ty == ty {
            return n;
        }
        stack.extend(node.children.iter().rev());
    }
    panic!("no {ty:?} in the row");
}

fn layers() -> Vec<String> {
    let mut h = Harness::new(base_ui(), LAYERS, (520.0, 220.0));
    let tree = h.ui.find("layers").unwrap();
    h.widgets.set_tree_model(&mut h.ui, tree, layer_model()).unwrap();
    h.frame();
    let model = h.widgets.tree_model(tree).unwrap();
    let title = model.preorder().into_iter().find(|&i| model.item(i).label == "Title").unwrap();
    let mut said = Vec::new();
    let primary = renderfi::PointerButton::Primary;

    // uncheck the box in the row of "Title"
    let at = h.center_of(in_row(&h, tree, title, "checkbox"));
    for a in h.click_at(at, primary) {
        assert_eq!(h.widgets.tree_item_at(&h.ui, a.node), None, "the tree's own action: its node is the tree");
        said.extend(layer_action(&mut h.widgets, tree, &a));
    }
    // choose "Add" in its select
    let at = h.center_of(in_row(&h, tree, title, "select"));
    h.click_at(at, primary);
    let popup = h.widgets.popup_node().expect("the list is open");
    let add = h.center_of(h.ui.context().node(popup).unwrap().children[1]);
    for a in h.click_at(add, primary) {
        said.extend(layer_action(&mut h.widgets, tree, &a));
    }
    // a click on the Opacity column: the app sorts
    for a in h.click("by-opacity") {
        said.extend(layer_action(&mut h.widgets, tree, &a));
    }
    h.frame();
    let model = h.widgets.tree_model(tree).unwrap();
    let order: Vec<&str> = h.widgets.tree_visible(tree).iter().map(|&i| model.item(i).label.as_str()).collect();
    assert_eq!(order, ["Comp 1", "Shadow", "Glow", "Title", "Footage"]);
    h.png("tree-table");
    said
}
