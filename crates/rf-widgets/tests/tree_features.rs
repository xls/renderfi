//! tree-view: slides that always run (keys, clicks, the app, a filter,
//! overlapping slides, the end of a scrolled view), and the newer parts:
//! templates per kind, guides, filter marks, lazy children, `*`, Enter
//! and the expand events.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Key, Modifiers, NodeId, PointerButton, Value};
use rf_widgets::tree_view::{ItemId, TreeEvent, TreeModel};

const MARKUP: &str = r#"
<box id="root" style="padding: 10; flex-direction: column; gap: 10">
  <tree-view id="tree" style="width: 300; height: 200" row-height="20" indent="16"
             on-expand="expand" on-activate="open" on-load="load" on-change="sel"/>
</box>"#;

/// Roots "A" (with `inside` children), "B" (with three) and "C", all closed.
fn setup(inside: usize) -> (Test, NodeId, [ItemId; 3]) {
    let mut t = Test::open(MARKUP);
    let tree = t.by_id("tree");
    let mut m = TreeModel::new();
    let a = m.add(None, "A");
    for i in 0..inside {
        m.add(Some(a), format!("A{i}"));
    }
    let b = m.add(None, "B");
    for i in 0..3 {
        m.add(Some(b), format!("B{i}"));
    }
    let c = m.add(None, "C");
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    t.ui.focus(Some(tree));
    (t, tree, [a, b, c])
}

fn model(t: &Test, tree: NodeId) -> &TreeModel {
    t.app.tree_model(tree).unwrap()
}

/// Where the row of `item` is drawn now (its transform too).
fn y(t: &Test, tree: NodeId, item: ItemId) -> Option<f32> {
    Some(t.ui.screen_rect(t.app.tree_row(tree, item)?)?.y)
}

/// Run `n` frames 1/120 s apart; `look` is asked after each one.
fn frames<T>(t: &mut Test, n: usize, mut look: impl FnMut(&Test) -> T) -> Vec<T> {
    (0..n)
        .map(|_| {
            let now = t.ui.now();
            t.ui.set_time(now + 1.0 / 120.0);
            t.update();
            look(t)
        })
        .collect()
}

/// It moves from `from` to `to` in steps, never back, never by more than `jump`.
fn assert_smooth(ys: &[f32], from: f32, to: f32, jump: f32, what: &str) {
    let dir = (to - from).signum();
    assert!(ys.windows(2).all(|w| (w[1] - w[0]) * dir >= -0.01 && (w[1] - w[0]).abs() <= jump), "{what}: not smooth: {ys:?}");
    assert!((ys[0] - from).abs() <= jump, "{what}: starts at {from}: {ys:?}");
    assert_eq!(*ys.last().unwrap(), to, "{what}: {ys:?}");
    assert!(ys.iter().any(|&y| (y - from).abs() > 1.0 && (y - to).abs() > 1.0), "{what}: it slides: {ys:?}");
}

#[test]
fn the_app_opening_an_item_slides_too() {
    let (mut t, tree, [a, _, c]) = setup(4);
    let top = y(&t, tree, c).unwrap();
    // the app opens A (as the modeler does in its model) while it also
    // changes the selection every frame: the slide runs to its end
    t.app.tree_model_mut(tree).unwrap().set_expanded(a, true);
    let ys = frames(&mut t, 30, |t| y(t, tree, c).unwrap());
    assert_smooth(&ys, top, top + 80.0, 15.0, "C after the app opened A");
    t.app.tree_model_mut(tree).unwrap().set_expanded(a, false);
    let ys = frames(&mut t, 30, |t| {
        y(t, tree, c).unwrap()
    });
    assert_smooth(&ys, top + 80.0, top, 15.0, "C after the app closed A");
    // a model change of another kind in the middle of a slide does not stop it
    t.key(Key::Home);
    t.key(Key::Right);
    let mut ys = frames(&mut t, 4, |t| y(t, tree, c).unwrap());
    t.app.tree_model_mut(tree).unwrap().item_mut(c).label = "C!".into();
    ys.extend(frames(&mut t, 30, |t| y(t, tree, c).unwrap()));
    assert_smooth(&ys, top, top + 80.0, 15.0, "C while the app renames it");
}

#[test]
fn overlapping_slides_add_up_without_a_jump() {
    let (mut t, tree, [_, b, c]) = setup(4);
    let top = y(&t, tree, c).unwrap();
    // open A, and B while A still slides: C moves down 4 rows, then 3 more
    t.key(Key::Home);
    t.key(Key::Right);
    let mut ys = frames(&mut t, 5, |t| y(t, tree, c).unwrap());
    let at = t.ui.screen_rect(t.app.tree_row(tree, b).unwrap()).unwrap();
    t.click_with((at.x + 10.0, at.y + 10.0), PointerButton::Primary, Modifiers::default());
    assert!(model(&t, tree).item(b).expanded, "the twirl of B opens it");
    ys.extend(frames(&mut t, 40, |t| y(t, tree, c).unwrap()));
    assert_smooth(&ys, top, top + 140.0, 15.0, "C under two slides");
    // close both quickly: back up without a jump
    t.key(Key::Home);
    t.key(Key::Left);
    let mut ys = frames(&mut t, 3, |t| y(t, tree, c).unwrap());
    t.app.tree_model_mut(tree).unwrap().set_expanded(b, false);
    ys.extend(frames(&mut t, 40, |t| y(t, tree, c).unwrap()));
    assert_smooth(&ys, top + 140.0, top, 15.0, "C under two closing slides");
}

#[test]
fn a_toggle_after_a_scroll_and_under_a_filter_slides() {
    let (mut t, tree, [a, b, c]) = setup(30);
    t.key(Key::Home);
    t.key(Key::Right);
    frames(&mut t, 40, |_| ());
    // scrolled to the end, B opens: C slides down
    t.ui.set_scroll_offset(tree, 0.0, 1.0e6);
    t.update();
    let top = y(&t, tree, c).unwrap();
    let r = t.ui.screen_rect(t.app.tree_row(tree, b).unwrap()).unwrap();
    t.click_with((r.x + 10.0, r.y + 10.0), PointerButton::Primary, Modifiers::default());
    let ys = frames(&mut t, 30, |t| y(t, tree, c).unwrap());
    assert!(ys.iter().any(|&v| v > top + 1.0 && v < top + 59.0), "C slides after a scroll: {ys:?}");
    // and closing it at the very end of the view
    frames(&mut t, 40, |_| ());
    t.ui.set_scroll_offset(tree, 0.0, 1.0e6);
    t.update();
    let (before, c_at) = (y(&t, tree, b).unwrap(), y(&t, tree, c).unwrap());
    let r = t.ui.screen_rect(t.app.tree_row(tree, b).unwrap()).unwrap();
    // (a press and a release: `click_with` moves the clock)
    t.mouse_down((r.x + 10.0, r.y + 10.0));
    t.mouse_up((r.x + 10.0, r.y + 10.0));
    let ys = frames(&mut t, 30, |t| (y(t, tree, b).unwrap(), y(t, tree, c).unwrap()));
    // the view gets shorter with the gap: it scrolls back as the gap shuts
    // (B comes down, C stays), no jump when the scroll position must clamp
    assert!(ys.iter().all(|v| (v.1 - c_at).abs() < 0.5), "C stays: {ys:?}");
    assert_smooth(&ys.iter().map(|v| v.0).collect::<Vec<_>>(), before, before + 60.0, 30.0, "B at the end of the view");
    // under a filter an item the user closes stays closed when the model changes
    t.ui.set(tree, "filter", "A1").unwrap();
    t.update();
    assert!(t.app.tree_visible(tree).contains(&model(&t, tree).item(a).children()[1]));
    t.ui.set_scroll_offset(tree, 0.0, 0.0);
    t.key(Key::Home);
    t.key(Key::Left);
    let shown = t.app.tree_visible(tree).len();
    t.app.tree_model_mut(tree).unwrap().item_mut(c).label = "C2".into();
    t.update();
    assert_eq!(t.app.tree_visible(tree).len(), shown, "A stays closed under the filter");
}

#[test]
fn star_opens_the_siblings_and_enter_activates() {
    let (mut t, tree, [a, b, c]) = setup(2);
    t.key(Key::Home);
    t.take_log();
    t.key(Key::Char('*'));
    assert!(model(&t, tree).item(a).expanded && model(&t, tree).item(b).expanded);
    let names: Vec<String> = t.take_log().iter().map(|a| format!("{}/{}", a.name, a.event)).collect();
    assert_eq!(names, ["expand/expand", "expand/expand"]);
    t.key(Key::End);
    t.take_log();
    t.key(Key::Enter);
    let log = t.take_log();
    assert_eq!(log.iter().map(|a| a.name.to_string()).collect::<Vec<_>>(), ["open"]);
    assert_eq!(log[0].payload, Value::Int(c.0 as i64));
    assert_eq!(t.app.tree_event(tree), Some(&TreeEvent::Activate { item: c }));
    // Left on a child goes to the parent, then closes it: collapse
    t.key(Key::Up);
    t.key(Key::Left);
    t.take_log();
    t.key(Key::Left);
    assert_eq!(t.app.tree_event(tree), Some(&TreeEvent::Expand { item: b, open: false }));
}

#[test]
fn lazy_items_show_a_loading_row_and_ask_once() {
    let mut t = Test::open(MARKUP);
    let tree = t.by_id("tree");
    let mut m = TreeModel::new();
    let disk = m.add_lazy(None, "Disk");
    m.add(None, "After");
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    t.ui.focus(Some(tree));
    t.key(Key::Home);
    t.take_log();
    t.key(Key::Right);
    let log = t.take_log();
    assert!(log.iter().any(|a| &*a.name == "load" && a.payload == Value::Int(disk.0 as i64)), "{log:?}");
    assert_eq!(t.app.tree_visible(tree).len(), 2, "a loading row is not an item");
    frames(&mut t, 30, |_| ());
    let loading = t.ui.find_by_class("loading");
    assert_eq!(loading.len(), 1);
    assert!(t.take_log().iter().all(|a| &*a.name != "load"), "asked once");
    // Down skips the loading row
    t.key(Key::Down);
    assert_eq!(model(&t, tree).item(model(&t, tree).active().unwrap()).label, "After");
    // the children come: they replace the loading row
    let m = t.app.tree_model_mut(tree).unwrap();
    m.add(Some(disk), "file.txt");
    m.set_loaded(disk);
    frames(&mut t, 30, |_| ());
    assert_eq!(t.app.tree_visible(tree).len(), 3);
    assert!(t.ui.find_by_class("loading").iter().all(|&n| t.ui.get(n, "display") == Ok(Value::Atom(renderfi::atoms::NONE))));
    // with a loader the children come at once
    let mut m = TreeModel::new();
    let lazy = m.add_lazy(None, "Lazy");
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.app.set_tree_loader(tree, |m, item| {
        for i in 0..3 {
            m.add(Some(item), format!("child {i}"));
        }
        m.set_loaded(item);
    });
    t.app.tree_expand(&mut t.ui, tree, lazy, true, false).unwrap();
    t.update();
    assert_eq!(t.app.tree_visible(tree).len(), 4);
}

#[test]
fn a_lazy_item_with_nobody_to_load_it_warns_and_shows_as_empty() {
    // no `on-load` and no loader
    let mut t = Test::open(r#"<box style="padding: 10"><tree-view id="files" style="width: 300; height: 200" row-height="20"/></box>"#);
    let tree = t.by_id("files");
    let mut m = TreeModel::new();
    let disk = m.add_lazy(None, "Disk");
    m.add(None, "After");
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    assert!(t.ui.take_warnings().is_empty(), "closed: nothing to say yet");
    t.app.tree_expand(&mut t.ui, tree, disk, true, false).unwrap();
    frames(&mut t, 30, |_| ());
    let warnings = t.ui.take_warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let w = &warnings[0];
    assert!(w.contains("tree-view #files") && w.contains("'Disk'") && w.contains(&format!("item {}", disk.0)), "it names the tree and the item: {w}");
    assert!(w.contains("set_tree_loader") && w.contains("on-load"), "it says what is missing: {w}");
    // no loading row: the item is open and empty
    let shown = |t: &Test| t.ui.find_by_class("loading").iter().filter(|&&n| t.ui.layout(n).is_some() && t.ui.get(n, "display") != Ok(Value::Atom(renderfi::atoms::NONE))).count();
    assert_eq!(shown(&t), 0, "no loading row stays");
    assert_eq!(t.app.tree_visible(tree).len(), 2);
    assert!(!model(&t, tree).item(disk).lazy, "it counts as loaded, with no children");
    // closed and opened again: nothing more to say
    t.app.tree_expand(&mut t.ui, tree, disk, false, false).unwrap();
    t.app.tree_expand(&mut t.ui, tree, disk, true, false).unwrap();
    frames(&mut t, 30, |_| ());
    assert!(t.ui.take_warnings().is_empty());
    assert_eq!(shown(&t), 0);
}

#[test]
fn templates_per_kind_guides_and_filter_marks() {
    let markup = r#"
<box id="root" style="padding: 10">
  <tree-view id="tree" style="width: 300; height: 200" guides="true">
    <tree-template><tree-indent/><tree-twirl/><tree-label/><text class="size" text={item.size}/></tree-template>
    <tree-template kind="folder"><tree-indent/><tree-twirl/><tree-label/><checkbox checked={item.on}/></tree-template>
  </tree-view>
</box>"#;
    let mut t = Test::open(markup);
    let tree = t.by_id("tree");
    let mut m = TreeModel::new();
    let docs = m.add_kind(None, "Documents", "folder");
    m.set_field(docs, "on", true);
    let sub = m.add_kind(Some(docs), "Letters", "folder");
    let note = m.add(Some(sub), "Note to Bob");
    m.set_field(note, "size", "4 kB");
    m.set_expanded_all(docs, true);
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    let types_in = |t: &Test, item: ItemId| -> Vec<String> {
        let row = t.app.tree_row(tree, item).unwrap();
        let ctx = t.ui.context();
        let mut out = Vec::new();
        let mut stack = vec![row];
        while let Some(n) = stack.pop() {
            let node = ctx.node(n).unwrap();
            if ctx.get_set(n, renderfi::atoms::DISPLAY) != Some(&Value::Atom(renderfi::atoms::NONE)) {
                out.push(ctx.type_info(n).and_then(|ti| ctx.atom_name(ti.name)).unwrap_or_default().to_string());
                stack.extend(node.children.iter().copied());
            }
        }
        out
    };
    // folders have the checkbox, the file has the size text
    assert!(types_in(&t, docs).contains(&"checkbox".to_string()));
    assert!(!types_in(&t, note).contains(&"checkbox".to_string()));
    assert!(t.ui.has_class(t.app.tree_row(tree, docs).unwrap(), "folder"));
    // guides: one per level
    let guides = |t: &Test, item: ItemId| types_in(t, item).iter().filter(|n| *n == "tree-guide").count();
    assert_eq!((guides(&t, docs), guides(&t, sub), guides(&t, note)), (0, 1, 2));
    // the filter marks the matching part of the label
    t.ui.set(tree, "filter", "bob").unwrap();
    t.update();
    let marks = of_type(&t, "tree-match");
    let texts: Vec<String> = marks.iter().filter_map(|&n| t.ui.get(n, "text").ok()?.as_str().map(str::to_string)).collect();
    assert_eq!(texts, ["Bob"]);
    t.ui.set(tree, "filter", "").unwrap();
    t.update();
    assert!(of_type(&t, "tree-match").is_empty(), "no marks without a filter");
}

/// Every node of type `ty` under the root.
fn of_type(t: &Test, ty: &str) -> Vec<NodeId> {
    let ctx = t.ui.context();
    let Some(want) = ctx.registry().find(ctx.intern(ty)) else { return Vec::new() };
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = vec![t.by_id("root")];
    while let Some(n) = stack.pop() {
        let node = ctx.node(n).unwrap();
        if node.ty == want {
            out.push(n);
        }
        stack.extend(node.children.iter().copied());
    }
    out
}

/// A pooled row that gets an item whose field a property cannot take (a
/// text for a check box) shows the property's default, not the value of
/// the item it showed before.
#[test]
fn a_field_a_widget_cannot_take_does_not_keep_the_last_rows_value() {
    let markup = r#"
<box id="root" style="padding: 10">
  <tree-view id="tree" style="width: 300; height: 100" row-height="20">
    <tree-template><tree-label/><checkbox checked={item.on}/><image src={item.thumb} style="width: 16; height: 16"/></tree-template>
  </tree-view>
</box>"#;
    let mut t = Test::open(markup);
    let tree = t.by_id("tree");
    let mut m = TreeModel::new();
    let ids: Vec<ItemId> = (0..200).map(|i| m.add(None, format!("Item {i}"))).collect();
    for (i, &id) in ids.iter().enumerate() {
        if i % 2 == 0 {
            m.set_field(id, "on", true);
            m.set_field(id, "thumb", "pic");
        } else {
            m.set_field(id, "on", "maybe");
        }
    }
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    for y in [400.0, 1220.0, 20.0, 2000.0] {
        t.ui.set_scroll_offset(tree, 0.0, y);
        t.update();
        for (i, &id) in ids.iter().enumerate() {
            let Some(row) = t.app.tree_row(tree, id) else { continue };
            let kids = t.ui.context().node(row).unwrap().children.clone();
            let checked = rf_widgets::check::checked(&t.ui, kids[1]);
            let src = t.ui.get(kids[2], "src").unwrap();
            assert_eq!(checked, i % 2 == 0, "item {i} at {y}");
            assert_eq!(src.as_str().unwrap_or(""), if i % 2 == 0 { "pic" } else { "" }, "item {i} at {y}");
        }
    }
}

/// A tree-view with a template keeps the fields of its rows in data paths
/// of its own (`rf-tree.*`). When the tree goes away they go too: a screen
/// with a tree that is built again and again leaves no signals behind.
#[test]
fn a_tree_that_goes_away_takes_its_row_data_with_it() {
    let markup = r#"
<box id="root" style="padding: 10">
  <tree-view id="tree" style="width: 300; height: 200">
    <tree-template><tree-label/><text text={item.size}/></tree-template>
  </tree-view>
</box>"#;
    let mut t = Test::open(markup);
    let tree_paths = |t: &Test| t.ui.data_paths().into_iter().filter(|p| p.starts_with("rf-tree.")).count();
    let tree = t.by_id("tree");
    let mut m = TreeModel::new();
    for i in 0..5 {
        let item = m.add(None, format!("item {i}"));
        m.set_field(item, "size", format!("{i} kB"));
    }
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    assert!(tree_paths(&t) > 0, "the rows show their fields through data paths");
    t.ui.destroy(tree).unwrap();
    t.update();
    t.update();
    assert_eq!(tree_paths(&t), 0, "{:?}", t.ui.data_paths());
}
