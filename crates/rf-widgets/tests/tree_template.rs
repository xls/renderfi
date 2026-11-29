//! tree-view row templates: widgets with `{item.x}` bindings in every row,
//! rebinding while scrolling, edits written back, focus and Tab, popups.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Input, Key, Modifiers, NodeId, Value};
use rf_widgets::tree_view::{ItemId, TreeEvent, TreeModel};
use rf_widgets::{check, number, select};

const MARKUP: &str = r#"
<box id="root" style="padding: 10; flex-direction: column; gap: 10; align-items: flex-start">
  <input id="before" style="width: 100; height: 20"/>
  <tree-view id="tree" style="width: 420; height: 200" row-height="24" on-change="sel" on-edit="edit">
    <tree-template>
      <tree-indent/><tree-twirl/><tree-label/>
      <checkbox checked={item.visible} on-change="vis"/>
      <select value={item.kind} on-change="kind" style="width: 90">
        <option value="mesh">Mesh</option><option value="light">Light</option>
      </select>
      <number-field value={item.size} step="1" precision="0" style="width: 70"/>
      <text class="echo" text={item.kind} style="width: 40"/>
    </tree-template>
  </tree-view>
  <input id="after" style="width: 100; height: 20"/>
</box>"#;

/// `n` items under one open root; item i has size i, every third is a light and hidden.
fn setup(n: usize) -> (Test, NodeId, Vec<ItemId>) {
    let mut t = Test::open(MARKUP);
    let tree = t.by_id("tree");
    let mut m = TreeModel::new();
    let root = m.add(None, "Scene");
    m.set_expanded(root, true);
    let mut ids = vec![root];
    for i in 1..n {
        let id = m.add(Some(root), format!("Item {i}"));
        m.set_field(id, "visible", i % 3 != 0);
        m.set_field(id, "kind", if i % 3 == 0 { "light" } else { "mesh" });
        m.set_field(id, "size", i as f64);
        ids.push(id);
    }
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    let warnings = t.ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:#?}");
    (t, tree, ids)
}

/// The first node of type `ty` in the row that shows `item`.
fn part(t: &Test, tree: NodeId, item: ItemId, ty: &str) -> NodeId {
    let row = t.app.tree_row(tree, item).expect("the item is on screen");
    let ty = t.ui.context().registry().find(t.ui.context().intern(ty)).unwrap();
    let mut stack = vec![row];
    while let Some(n) = stack.pop() {
        let node = t.ui.context().node(n).unwrap();
        if node.ty == ty && n != row {
            return n;
        }
        stack.extend(node.children.iter().rev());
    }
    panic!("no such part in the row");
}

fn field(t: &Test, tree: NodeId, item: ItemId, name: &str) -> Value {
    t.app.tree_model(tree).unwrap().item(item).field(name).cloned().unwrap_or(Value::Null)
}

fn scroll_to(t: &mut Test, tree: NodeId, y: f32) {
    t.ui.set_scroll_offset(tree, 0.0, y);
    t.update();
}

#[test]
fn rows_show_the_fields_of_their_items() {
    let (t, tree, ids) = setup(8);
    for (i, &id) in ids.iter().enumerate().skip(1) {
        assert_eq!(check::checked(&t.ui, part(&t, tree, id, "checkbox")), i % 3 != 0, "item {i}");
        assert_eq!(select::value(&t.ui, part(&t, tree, id, "select")), if i % 3 == 0 { "light" } else { "mesh" });
        assert_eq!(number::value(&t.ui, part(&t, tree, id, "number-field")), i as f64);
        // the widgets' own parts follow too: the select shows the option's text
        let shown = part(&t, tree, id, "select-text");
        assert_eq!(t.ui.get(shown, "text").unwrap().as_str(), Some(if i % 3 == 0 { "Light" } else { "Mesh" }));
        // the parts the view fills itself
        assert_eq!(t.ui.get(part(&t, tree, id, "tree-label"), "text").unwrap().as_str(), Some(format!("Item {i}").as_str()));
    }
    // an item without the fields shows the widgets' defaults
    assert!(!check::checked(&t.ui, part(&t, tree, ids[0], "checkbox")));
    assert_eq!(number::value(&t.ui, part(&t, tree, ids[0], "number-field")), 0.0);
    // the row knows its item
    let cb = part(&t, tree, ids[3], "checkbox");
    assert_eq!(t.app.tree_item_at(&t.ui, cb), Some((tree, ids[3])));
    assert_eq!(t.app.tree_item_at(&t.ui, t.by_id("after")), None);
}

#[test]
fn scrolling_shows_other_items_in_the_same_rows() {
    let (mut t, tree, ids) = setup(5000);
    let rows = t.app.tree_row_nodes(tree);
    assert!(rows < 30, "{rows} row nodes for 5000 items");
    let nodes = t.ui.context().tree().len();
    let bindings = t.ui.binding_count();
    for y in [24.0 * 1000.0, 24.0 * 4321.0, 24.0 * 17.0, 0.0] {
        scroll_to(&mut t, tree, y);
        let first = (y / 24.0) as usize;
        for (i, &id) in ids.iter().enumerate().skip(first.max(1)).take(8) {
            assert_eq!(check::checked(&t.ui, part(&t, tree, id, "checkbox")), i % 3 != 0, "item {i} at {y}");
            assert_eq!(number::value(&t.ui, part(&t, tree, id, "number-field")), i as f64);
            let shown = part(&t, tree, id, "number-value");
            assert_eq!(t.ui.get(shown, "text").unwrap().as_str(), Some(format!("{i}").as_str()), "the number's text follows at once");
            assert_eq!(t.ui.get(part(&t, tree, id, "text"), "text").unwrap().as_str(), Some(if i % 3 == 0 { "light" } else { "mesh" }));
        }
    }
    // the same nodes and bindings all the time, and no edits were seen
    assert_eq!((t.app.tree_row_nodes(tree), t.ui.context().tree().len(), t.ui.binding_count()), (rows, nodes, bindings));
    assert!(t.app.take_actions().is_empty());
    assert_eq!(field(&t, tree, ids[1000], "visible"), Value::Bool(1000 % 3 != 0));
}

#[test]
fn the_app_changes_a_field_and_the_row_follows() {
    let (mut t, tree, ids) = setup(8);
    let m = t.app.tree_model_mut(tree).unwrap();
    m.set_field(ids[2], "size", 42.0);
    m.set_field(ids[2], "kind", "light");
    m.item_mut(ids[2]).label = "Lamp".into();
    t.update();
    assert_eq!(number::value(&t.ui, part(&t, tree, ids[2], "number-field")), 42.0);
    assert_eq!(select::value(&t.ui, part(&t, tree, ids[2], "select")), "light");
    assert_eq!(t.ui.get(part(&t, tree, ids[2], "tree-label"), "text").unwrap().as_str(), Some("Lamp"));
    assert!(t.app.take_actions().is_empty(), "a change by the app is not an edit");
}

#[test]
fn edits_go_back_to_the_item_with_an_action() {
    let (mut t, tree, ids) = setup(8);
    // a click on the checkbox of item 2
    let cb = part(&t, tree, ids[2], "checkbox");
    let at = t.center_of(cb);
    let actions = t.click(at);
    assert_eq!(Test::names(&actions), ["vis/change", "edit/edit"]);
    assert_eq!(field(&t, tree, ids[2], "visible"), Value::Bool(false));
    // the widget's own action: its node tells the item
    assert_eq!(t.app.tree_item_at(&t.ui, actions[0].node), Some((tree, ids[2])));
    // the tree's action: the item id is the payload, the event has the field
    assert_eq!((actions[1].node, &actions[1].payload), (tree, &Value::Int(ids[2].0 as i64)));
    assert_eq!(t.app.tree_event(tree), Some(&TreeEvent::Edit { item: ids[2], field: "visible".into() }));
    // the press was the checkbox's: the row was not selected
    assert!(t.app.tree_model(tree).unwrap().selection().is_empty());

    // a select: open it, choose "Light"
    let sel = part(&t, tree, ids[4], "select");
    let at = t.center_of(sel);
    t.click(at);
    assert_eq!(t.row_texts(), ["Mesh", "Light"]);
    let row = t.rows()[1];
    let at = t.center_of(row);
    let actions = t.click(at);
    assert_eq!(Test::names(&actions), ["kind/change", "edit/edit"]);
    assert_eq!(field(&t, tree, ids[4], "kind"), Value::from("light"));
    // the other binding of the field in the row follows
    assert_eq!(t.ui.get(part(&t, tree, ids[4], "text"), "text").unwrap().as_str(), Some("light"));

    // a number-field has no on-change here: only the tree's action comes
    let nf = part(&t, tree, ids[5], "number-field");
    t.ui.focus(Some(nf));
    let actions = t.key(Key::Up);
    assert_eq!(Test::names(&actions), ["edit/edit"]);
    assert_eq!(field(&t, tree, ids[5], "size"), Value::Float(6.0));

    // the edits stay when the rows are used for other items and come back
    for id in &ids[1..] {
        t.app.tree_model_mut(tree).unwrap().set_expanded(*id, false);
    }
    scroll_to(&mut t, tree, 0.0);
    assert!(!check::checked(&t.ui, part(&t, tree, ids[2], "checkbox")));
    assert_eq!(number::value(&t.ui, part(&t, tree, ids[5], "number-field")), 6.0);
    // a press on the row itself still selects
    let label = part(&t, tree, ids[3], "tree-label");
    let at = t.center_of(label);
    assert_eq!(Test::names(&t.click(at)), ["sel/change"]);
    assert_eq!(t.app.tree_model(tree).unwrap().selection(), [ids[3]]);
}

#[test]
fn tab_goes_through_the_widgets_of_the_active_row() {
    let (mut t, tree, ids) = setup(8);
    t.ui.focus(Some(tree));
    t.key(Key::Down);
    t.key(Key::Down);
    t.key(Key::Down);
    let active = t.app.tree_model(tree).unwrap().active().unwrap();
    assert_eq!(active, ids[2]);
    let (cb, sel, nf) = (part(&t, tree, active, "checkbox"), part(&t, tree, active, "select"), part(&t, tree, active, "number-field"));
    t.key(Key::Tab);
    assert_eq!(t.ui.focused(), Some(cb));
    // keys go to the widget, not to the rows: Space checks, letters do not search
    t.key(Key::Char(' '));
    assert_eq!(field(&t, tree, active, "visible"), Value::Bool(false));
    t.key(Key::Char('s'));
    t.key(Key::Down);
    assert_eq!(t.app.tree_model(tree).unwrap().active(), Some(active));
    t.key(Key::Tab);
    assert_eq!(t.ui.focused(), Some(sel));
    t.key_with(Key::Tab, Modifiers { shift: true, ..Default::default() });
    assert_eq!(t.ui.focused(), Some(cb));
    t.key(Key::Tab);
    t.key(Key::Tab);
    // the number is typed in at once
    assert_eq!(t.ui.focused().and_then(|f| t.ui.tab_stop(f)), Some(nf));
    assert_eq!(number::editor_text(&t.ui, nf).as_deref(), Some("2"));
    // Shift+Tab from the number: the widget before it, not the field itself
    t.key_with(Key::Tab, Modifiers { shift: true, ..Default::default() });
    assert_eq!(t.ui.focused(), Some(sel));
    t.key(Key::Tab);
    // Escape ends the typing, the next one goes back to the rows
    t.key(Key::Escape);
    assert_eq!(t.ui.focused(), Some(nf));
    t.key(Key::Escape);
    assert_eq!(t.ui.focused(), Some(tree));
    t.key(Key::Down);
    assert_eq!(t.app.tree_model(tree).unwrap().active(), Some(ids[3]));
    // Tab past the last widget of the row leaves the tree
    t.key(Key::Tab);
    t.key(Key::Tab);
    t.key(Key::Tab);
    assert_eq!(t.ui.focused().and_then(|f| t.ui.tab_stop(f)), Some(part(&t, tree, ids[3], "number-field")));
    t.key(Key::Tab);
    assert_eq!(t.ui.focused(), Some(t.by_id("after")));
    // Shift+Tab comes back to the tree-view, not into some row
    t.key_with(Key::Tab, Modifiers { shift: true, ..Default::default() });
    assert_eq!(t.ui.focused(), Some(tree));
    // Shift+Tab from the first widget of a row: the tree-view; again: before it
    t.key(Key::Tab);
    t.key_with(Key::Tab, Modifiers { shift: true, ..Default::default() });
    assert_eq!(t.ui.focused(), Some(tree));
    t.key_with(Key::Tab, Modifiers { shift: true, ..Default::default() });
    assert_eq!(t.ui.focused(), Some(t.by_id("before")));
    // and Tab from before the tree stops at the tree-view
    t.key(Key::Tab);
    assert_eq!(t.ui.focused(), Some(tree));
}

#[test]
fn typing_in_a_row_is_not_type_ahead() {
    let (mut t, tree, ids) = setup(8);
    t.ui.focus(Some(tree));
    t.key(Key::Down);
    let nf = part(&t, tree, ids[0], "number-field");
    // a click on the number starts typing
    let at = t.center_of(nf);
    t.click(at);
    assert!(t.ui.editing().is_some());
    assert!(t.app.wants_key(&t.ui, &Key::Char('i'), Modifiers::default()));
    t.input(Input::Text("7".into()));
    let actions = t.key(Key::Enter);
    assert_eq!(Test::names(&actions), ["edit/edit"]);
    assert_eq!(field(&t, tree, ids[0], "size"), Value::Float(7.0));
    assert_eq!(t.app.tree_model(tree).unwrap().active(), Some(ids[0]), "no item was searched");
}

#[test]
fn a_popup_from_a_row_closes_when_the_view_scrolls() {
    let (mut t, tree, ids) = setup(200);
    let sel = part(&t, tree, ids[3], "select");
    let at = t.center_of(sel);
    t.click(at);
    assert!(t.popup().is_some());
    // a small scroll: the row is still there, but not under the popup
    t.input(Input::PointerMove { x: at.0, y: at.1 });
    scroll_to(&mut t, tree, 30.0);
    assert_eq!(t.popup(), None);
    assert_eq!(t.app.tree_item_at(&t.ui, sel), Some((tree, ids[3])), "the row still shows the item");
    // the focus went back to the select; a far scroll gives its row to
    // another item, and the tree-view takes the focus
    assert_eq!(t.ui.focused(), Some(sel));
    scroll_to(&mut t, tree, 24.0 * 100.0);
    assert_eq!(t.ui.focused(), Some(tree));
    assert_eq!(field(&t, tree, ids[3], "kind"), Value::from("light"), "nothing was written by the way");
}

// ---- columns ------------------------------------------------------------------

const TABLE: &str = r#"
<box id="root" style="padding: 10; flex-direction: column; align-items: flex-start">
  <tree-view id="tree" style="width: 420; height: 200" row-height="24" on-sort="sort" on-edit="edit">
    <tree-columns>
      <tree-column id="c-name" sort="label">Name</tree-column>
      <tree-column id="c-vis" width="60">Visible</tree-column>
      <tree-column id="c-size" width="100" sort="size">Size</tree-column>
    </tree-columns>
    <tree-template>
      <tree-cell><tree-indent/><tree-twirl/><tree-label/></tree-cell>
      <tree-cell><checkbox checked={item.visible}/></tree-cell>
      <tree-cell><number-field value={item.size} step="1" precision="0" style="flex-grow: 1"/></tree-cell>
    </tree-template>
  </tree-view>
</box>"#;

fn table(n: usize) -> (Test, NodeId, Vec<ItemId>) {
    let mut t = Test::open(TABLE);
    let tree = t.by_id("tree");
    let mut m = TreeModel::new();
    let ids: Vec<ItemId> = (0..n)
        .map(|i| {
            let id = m.add(None, format!("Item {:03}", (i * 7) % n));
            m.set_field(id, "size", ((i * 13) % n) as f64);
            id
        })
        .collect();
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    let warnings = t.ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:#?}");
    (t, tree, ids)
}

/// The cells of the row that shows `item`.
fn cells(t: &Test, tree: NodeId, item: ItemId) -> Vec<NodeId> {
    let row = t.app.tree_row(tree, item).unwrap();
    t.ui.context().node(row).unwrap().children.clone()
}

#[test]
fn cells_are_as_wide_as_their_columns() {
    let (mut t, tree, ids) = table(50);
    let cols = [t.by_id("c-name"), t.by_id("c-vis"), t.by_id("c-size")];
    let check = |t: &Test| {
        for &id in &ids[..5] {
            for (cell, col) in cells(t, tree, id).iter().zip(cols) {
                let (a, b) = (t.rect_of(*cell), t.rect_of(col));
                assert!((a.x - b.x).abs() < 0.5 && (a.width - b.width).abs() < 0.5, "cell {a:?} under column {b:?}");
            }
        }
    };
    check(&t);
    assert_eq!((t.rect_of(cols[1]).width, t.rect_of(cols[2]).width), (60.0, 100.0));
    assert!(t.rect_of(cols[0]).width > 200.0, "the column without a width takes the rest");
    // the rows start below the header, and the header stays while they scroll
    let header = t.ui.context().node(cols[0]).unwrap().parent.unwrap();
    let top = t.rect_of(tree).y;
    assert_eq!(t.rect_of(t.app.tree_row(tree, ids[0]).unwrap()).y, top + t.rect_of(header).height);
    t.input(Input::PointerMove { x: 100.0, y: 100.0 });
    t.input(Input::Wheel { dx: 0.0, dy: 120.0 });
    let (_, sy) = t.ui.scroll_offset(tree);
    assert!(sy > 0.0);
    // a transform holds the header at the top of the view: no layout while scrolling
    assert_eq!(t.rect_of(header).y, top);
    assert_eq!(t.ui.get(header, "transform").unwrap().as_str(), Some(format!("translate(0, {sy}px)").as_str()));
    assert_eq!(t.ui.hit_test(100.0, top + 5.0), Some(cols[0]), "the header is over the rows");

    // drag the right edge of the Visible column 30 px to the right
    t.ui.set_scroll_offset(tree, 0.0, 0.0);
    t.update();
    let r = t.rect_of(cols[1]);
    let grip = (r.x + r.width - 2.0, r.y + r.height / 2.0);
    let actions = t.drag_mods(grip, (grip.0 + 30.0, grip.1), Modifiers::default());
    assert!(actions.is_empty(), "resizing sorts nothing: {:?}", Test::names(&actions));
    assert_eq!(t.rect_of(cols[1]).width, 90.0);
    check(&t);
    // rows that come while scrolling have the widths too
    t.ui.set_scroll_offset(tree, 0.0, 24.0 * 30.0);
    t.update();
    let far = cells(&t, tree, ids[35]);
    assert_eq!(t.rect_of(far[1]).width, 90.0);
    // a column stays wide enough to find its edge again
    t.ui.set_scroll_offset(tree, 0.0, 0.0);
    t.update();
    let r = t.rect_of(cols[1]);
    let grip = (r.x + r.width - 2.0, r.y + r.height / 2.0);
    t.drag_mods(grip, (grip.0 - 300.0, grip.1), Modifiers::default());
    assert_eq!(t.rect_of(cols[1]).width, 24.0);
}

#[test]
fn a_click_on_a_column_sorts_the_rows() {
    let (mut t, tree, _) = table(20);
    let (name, vis, size) = (t.by_id("c-name"), t.by_id("c-vis"), t.by_id("c-size"));
    let order = |t: &Test, n: NodeId| t.ui.get(n, "order").unwrap().as_str().unwrap().to_string();
    let sizes = |t: &Test| -> Vec<f64> { t.app.tree_visible(tree).iter().take(5).map(|&i| number::value(&t.ui, part(t, tree, i, "number-field"))).collect() };
    let at = t.center_of(size);
    let actions = t.click(at);
    assert_eq!(Test::names(&actions), ["sort/sort"]);
    assert_eq!(actions[0].payload, Value::from("size"));
    assert_eq!(t.app.tree_event(tree), Some(&TreeEvent::Sort { column: 2, key: "size".into(), descending: false }));
    assert_eq!((order(&t, name).as_str(), order(&t, size).as_str()), ("", "asc"));
    // the view sorted the model by the field, as numbers
    assert_eq!(sizes(&t), [0.0, 1.0, 2.0, 3.0, 4.0]);
    // again: descending, and again: ascending; every click works
    for (k, want) in [(1, [19.0, 18.0, 17.0, 16.0, 15.0]), (2, [0.0, 1.0, 2.0, 3.0, 4.0]), (3, [19.0, 18.0, 17.0, 16.0, 15.0])] {
        t.click(at);
        let descending = k % 2 == 1;
        assert_eq!(t.app.tree_event(tree), Some(&TreeEvent::Sort { column: 2, key: "size".into(), descending }));
        assert_eq!(order(&t, size), if descending { "desc" } else { "asc" });
        assert_eq!(sizes(&t), want, "click {k}");
    }
    // another column: ascending, and the first loses its arrow
    let at = t.center_of(name);
    t.click(at);
    assert_eq!((order(&t, name).as_str(), order(&t, size).as_str()), ("asc", ""));
    let model = t.app.tree_model(tree).unwrap();
    let labels: Vec<&str> = t.app.tree_visible(tree).iter().map(|&i| model.item(i).label.as_str()).collect();
    assert_eq!(labels[..3], ["Item 000", "Item 001", "Item 002"], "{labels:?}");
    // a column without a sort key does nothing
    let at = t.center_of(vis);
    assert!(t.click(at).is_empty());
    assert_eq!(order(&t, name), "asc");
}
