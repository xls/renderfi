//! tree-view tests: selection, keys, expand and collapse, the filter,
//! renaming, toggles, drag and drop, and virtual rows.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Action, Input, Key, Modifiers, NodeId, PointerButton};
use rf_widgets::tree_view::{DropPosition, ItemId, Toggle, TreeEvent, TreeModel, TreeMove};

const MARKUP: &str = r#"
<box id="root" style="padding: 10; flex-direction: column; gap: 10">
  <tree-view id="tree" style="width: 300; height: 200" row-height="20" indent="16"
             on-change="sel" on-move="move" on-rename="rename" on-toggle="toggle" on-context-menu="menu"/>
  <input id="other" style="width: 100; height: 20"/>
</box>"#;

const SHIFT: Modifiers = Modifiers { shift: true, ctrl: false, alt: false, logo: false };
const CTRL: Modifiers = Modifiers { shift: false, ctrl: true, alt: false, logo: false };

/// Scene > Camera, Light, Cube > Bevel, Suzanne (Scene and Cube open).
struct Demo {
    scene: ItemId,
    camera: ItemId,
    light: ItemId,
    cube: ItemId,
    bevel: ItemId,
    suzanne: ItemId,
}

fn demo_model() -> (TreeModel, Demo) {
    let mut m = TreeModel::with_toggles(vec![Toggle::visible(), Toggle::lock()]);
    let scene = m.add(None, "Scene");
    let camera = m.add(Some(scene), "Camera");
    let light = m.add(Some(scene), "Light");
    let cube = m.add(Some(scene), "Cube");
    let bevel = m.add(Some(cube), "Bevel");
    let suzanne = m.add(Some(scene), "Suzanne");
    m.set_expanded(scene, true);
    m.set_expanded(cube, true);
    for i in [scene, camera, light, cube, bevel, suzanne] {
        m.set_flag(i, 0, true);
    }
    (m, Demo { scene, camera, light, cube, bevel, suzanne })
}

fn setup() -> (Test, NodeId, Demo) {
    let mut t = Test::open(MARKUP);
    let tree = t.by_id("tree");
    let (m, d) = demo_model();
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    (t, tree, d)
}

fn model(t: &Test, tree: NodeId) -> &TreeModel {
    t.app.tree_model(tree).unwrap()
}

fn labels(t: &Test, tree: NodeId) -> Vec<String> {
    t.app.tree_visible(tree).iter().map(|&i| model(t, tree).item(i).label.clone()).collect()
}

fn selected(t: &Test, tree: NodeId) -> Vec<String> {
    let m = model(t, tree);
    m.selected().iter().map(|&i| m.item(i).label.clone()).collect()
}

fn active(t: &Test, tree: NodeId) -> Option<String> {
    let m = model(t, tree);
    m.active().map(|i| m.item(i).label.clone())
}

/// Screen position inside the row of `item`, `fy` of the way down (0.5:
/// the middle), at `x` px from the row's left.
fn at_row(t: &Test, tree: NodeId, item: ItemId, x: f32, fy: f32) -> (f32, f32) {
    let row = t.app.tree_row(tree, item).expect("the row is on screen");
    let r = t.rect_of(row);
    let sy = t.ui.scroll_offset(tree).1;
    (r.x + x, r.y - sy + r.height * fy)
}

/// The middle of the row's label.
fn on_label(t: &Test, tree: NodeId, item: ItemId) -> (f32, f32) {
    at_row(t, tree, item, 150.0, 0.5)
}

/// The middle of the row's twirl (its second part).
fn on_twirl(t: &Test, tree: NodeId, item: ItemId) -> (f32, f32) {
    let row = t.app.tree_row(tree, item).unwrap();
    let twirl = t.ui.context().node(row).unwrap().children[1];
    let (x, y) = t.center_of(twirl);
    (x, y - t.ui.scroll_offset(tree).1)
}

fn click_with(t: &mut Test, at: (f32, f32), mods: Modifiers) -> Vec<Action> {
    // a later time each click, so two clicks are never a double-click
    let now = t.ui.now();
    t.ui.set_time(now + 1.0);
    t.click_with(at, PointerButton::Primary, mods).0
}

fn click_label(t: &mut Test, tree: NodeId, item: ItemId, mods: Modifiers) -> Vec<Action> {
    let at = on_label(t, tree, item);
    click_with(t, at, mods)
}

fn click_twirl(t: &mut Test, tree: NodeId, item: ItemId, mods: Modifiers) -> Vec<Action> {
    let at = on_twirl(t, tree, item);
    click_with(t, at, mods)
}

fn names(actions: &[Action]) -> Vec<String> {
    actions.iter().map(|a| format!("{}/{}", a.name, a.event)).collect()
}

#[test]
fn shows_rows_with_indent_and_parts() {
    let (t, tree, d) = setup();
    assert_eq!(labels(&t, tree), ["Scene", "Camera", "Light", "Cube", "Bevel", "Suzanne"]);
    // indent grows with the level; the twirl of a leaf is hidden by style
    let row = t.app.tree_row(tree, d.bevel).unwrap();
    let kids = t.ui.context().node(row).unwrap().children.clone();
    assert_eq!(t.rect_of(kids[0]).width, 32.0, "two levels of 16 px");
    assert!(t.ui.has_class(row, "leaf"));
    assert!(t.ui.has_class(t.app.tree_row(tree, d.cube).unwrap(), "open"));
    // rows sit at their index
    let r0 = t.rect_of(t.app.tree_row(tree, d.scene).unwrap());
    let r3 = t.rect_of(t.app.tree_row(tree, d.cube).unwrap());
    assert_eq!(r3.y - r0.y, 60.0);
}

#[test]
fn click_ctrl_click_and_shift_click_select() {
    let (mut t, tree, d) = setup();
    let a = click_label(&mut t, tree, d.camera, Modifiers::default());
    assert_eq!(names(&a), ["sel/change"]);
    assert_eq!(selected(&t, tree), ["Camera"]);
    assert_eq!(active(&t, tree).as_deref(), Some("Camera"));
    // Ctrl adds and removes
    click_label(&mut t, tree, d.cube, CTRL);
    assert_eq!(selected(&t, tree), ["Camera", "Cube"]);
    click_label(&mut t, tree, d.camera, CTRL);
    assert_eq!(selected(&t, tree), ["Cube"]);
    // Shift selects the range from the last clicked item (Camera)
    click_label(&mut t, tree, d.suzanne, SHIFT);
    assert_eq!(selected(&t, tree), ["Camera", "Light", "Cube", "Bevel", "Suzanne"]);
    click_label(&mut t, tree, d.cube, Modifiers::default());
    click_label(&mut t, tree, d.suzanne, SHIFT);
    assert_eq!(selected(&t, tree), ["Cube", "Bevel", "Suzanne"]);
    // a plain click on a selected item selects only it (on release)
    click_label(&mut t, tree, d.bevel, Modifiers::default());
    assert_eq!(selected(&t, tree), ["Bevel"]);
    assert!(t.ui.has_class(t.app.tree_row(tree, d.bevel).unwrap(), "selected"));
    assert!(!t.ui.has_class(t.app.tree_row(tree, d.cube).unwrap(), "selected"));
    // the tree-view has the keyboard focus
    assert_eq!(t.ui.focused(), Some(tree));
    // a click on the empty space below the rows clears the selection
    let r = t.rect_of(tree);
    click_with(&mut t, (r.x + 50.0, r.y + r.height - 10.0), Modifiers::default());
    assert!(selected(&t, tree).is_empty());
}

#[test]
fn twirl_expands_and_collapses() {
    let (mut t, tree, d) = setup();
    let a = click_twirl(&mut t, tree, d.cube, Modifiers::default());
    assert!(names(&a).is_empty(), "the twirl does not select: {:?}", names(&a));
    assert_eq!(labels(&t, tree), ["Scene", "Camera", "Light", "Cube", "Suzanne"]);
    assert!(!model(&t, tree).item(d.cube).expanded);
    click_twirl(&mut t, tree, d.cube, Modifiers::default());
    assert_eq!(labels(&t, tree), ["Scene", "Camera", "Light", "Cube", "Bevel", "Suzanne"]);
    // Shift: the whole subtree
    click_twirl(&mut t, tree, d.scene, SHIFT);
    assert_eq!(labels(&t, tree), ["Scene"]);
    assert!(!model(&t, tree).item(d.cube).expanded);
    click_twirl(&mut t, tree, d.scene, SHIFT);
    assert_eq!(labels(&t, tree), ["Scene", "Camera", "Light", "Cube", "Bevel", "Suzanne"]);
    // the app changes the model: the view follows at the next frame
    t.app.tree_model_mut(tree).unwrap().set_expanded(d.scene, false);
    t.update();
    assert_eq!(labels(&t, tree), ["Scene"]);
}

#[test]
fn keyboard_moves_selects_and_opens() {
    let (mut t, tree, d) = setup();
    click_label(&mut t, tree, d.scene, Modifiers::default());
    t.key(Key::Down);
    assert_eq!(selected(&t, tree), ["Camera"]);
    t.key(Key::End);
    assert_eq!(selected(&t, tree), ["Suzanne"]);
    t.key(Key::Home);
    assert_eq!(selected(&t, tree), ["Scene"]);
    // Shift extends from the anchor
    t.key_with(Key::Down, SHIFT);
    t.key_with(Key::Down, SHIFT);
    assert_eq!(selected(&t, tree), ["Scene", "Camera", "Light"]);
    // Left on a child goes to the parent; on an open parent it collapses
    t.key(Key::Down);
    t.key(Key::Down);
    assert_eq!(selected(&t, tree), ["Bevel"]);
    t.key(Key::Left);
    assert_eq!(selected(&t, tree), ["Cube"]);
    t.key(Key::Left);
    assert_eq!(labels(&t, tree), ["Scene", "Camera", "Light", "Cube", "Suzanne"]);
    // Right opens, then goes to the first child
    t.key(Key::Right);
    assert!(model(&t, tree).item(d.cube).expanded);
    t.key(Key::Right);
    assert_eq!(selected(&t, tree), ["Bevel"]);
    // Up and PageUp
    t.key(Key::Up);
    assert_eq!(active(&t, tree).as_deref(), Some("Cube"));
    t.key(Key::PageUp);
    assert_eq!(active(&t, tree).as_deref(), Some("Scene"));
    t.key(Key::PageDown);
    assert_eq!(active(&t, tree).as_deref(), Some("Suzanne"));
    // Ctrl+A selects every visible item
    t.key_with(Key::Char('a'), CTRL);
    assert_eq!(selected(&t, tree).len(), 6);
    let _ = d.light;
}

#[test]
fn type_ahead_finds_items() {
    let (mut t, tree, d) = setup();
    click_label(&mut t, tree, d.scene, Modifiers::default());
    t.key(Key::Char('s'));
    assert_eq!(active(&t, tree).as_deref(), Some("Suzanne"), "the next item with s");
    t.key(Key::Char('s'));
    assert_eq!(active(&t, tree).as_deref(), Some("Scene"), "the same letter again: the next one");
    t.ui.set_time(t.ui.now() + 2.0);
    t.key(Key::Char('c'));
    t.key(Key::Char('u'));
    assert_eq!(active(&t, tree).as_deref(), Some("Cube"));
    // menu shortcuts do not take plain letters from a focused tree
    assert!(t.app.wants_key(&t.ui, &Key::Char('x'), Modifiers::default()));
    assert!(!t.app.wants_key(&t.ui, &Key::Char('x'), CTRL));
}

#[test]
fn filter_shows_matches_with_their_parents() {
    let (mut t, tree, d) = setup();
    t.ui.set(tree, "filter", "bev").unwrap();
    t.update();
    assert_eq!(labels(&t, tree), ["Scene", "Cube", "Bevel"]);
    // collapsing while filtering hides the match; it does not change the model
    click_twirl(&mut t, tree, d.cube, Modifiers::default());
    assert_eq!(labels(&t, tree), ["Scene", "Cube"]);
    assert!(model(&t, tree).item(d.cube).expanded);
    t.ui.set(tree, "filter", "A").unwrap();
    t.update();
    assert_eq!(labels(&t, tree), ["Scene", "Camera", "Suzanne"], "any case");
    t.ui.set(tree, "filter", "").unwrap();
    t.update();
    assert_eq!(labels(&t, tree).len(), 6);
    // items hidden in closed parents are found too
    t.app.tree_model_mut(tree).unwrap().set_expanded(d.cube, false);
    t.ui.set(tree, "filter", "bevel").unwrap();
    t.update();
    assert_eq!(labels(&t, tree), ["Scene", "Cube", "Bevel"]);
}

#[test]
fn rename_with_f2_and_double_click() {
    let (mut t, tree, d) = setup();
    click_label(&mut t, tree, d.light, Modifiers::default());
    t.key(Key::F(2));
    let editor = t.ui.editing().expect("a text field is edited");
    assert_eq!(t.ui.get(editor, "text").unwrap().as_str(), Some("Light"));
    t.input(Input::Text("Sun".into()));
    let a = t.key(Key::Enter);
    assert_eq!(names(&a), ["rename/rename"]);
    assert_eq!(model(&t, tree).item(d.light).label, "Sun");
    assert_eq!(t.app.tree_event(tree), Some(&TreeEvent::Rename { item: d.light, old: "Light".into() }));
    assert_eq!(t.ui.focused(), Some(tree), "the keyboard goes back to the tree");
    assert!(labels(&t, tree).contains(&"Sun".to_string()));
    // double-click, then Escape keeps the old name
    let at = on_label(&t, tree, d.camera);
    t.double_click(at);
    assert!(t.ui.editing().is_some());
    t.input(Input::Text("Nope".into()));
    let a = t.key(Key::Escape);
    assert!(names(&a).is_empty());
    assert_eq!(model(&t, tree).item(d.camera).label, "Camera");
    assert!(t.ui.editing().is_none());
}

#[test]
fn toggles_and_context_menu() {
    let (mut t, tree, d) = setup();
    let row = t.app.tree_row(tree, d.cube).unwrap();
    let eye = t.ui.context().node(row).unwrap().children[4];
    let at = t.center_of(eye);
    let a = click_with(&mut t, at, Modifiers::default());
    assert_eq!(names(&a), ["toggle/toggle"]);
    assert_eq!(t.app.tree_event(tree), Some(&TreeEvent::Toggle { item: d.cube, toggle: 0, on: false }));
    assert!(!model(&t, tree).flag(d.cube, 0));
    assert!(t.ui.has_class(eye, "off"));
    assert!(selected(&t, tree).is_empty(), "a toggle does not select");
    // right-click selects the item and asks for a menu at the pointer
    let at = on_label(&t, tree, d.suzanne);
    let a = t.mouse_down_with(at, PointerButton::Secondary, Modifiers::default());
    assert_eq!(names(&a), ["sel/change", "menu/context-menu"]);
    assert_eq!(t.app.tree_event(tree), Some(&TreeEvent::ContextMenu { item: Some(d.suzanne) }));
    let menu = a.iter().find(|a| a.event == "context-menu").unwrap();
    assert_eq!((menu.x, menu.y), at);
    assert_eq!(selected(&t, tree), ["Suzanne"]);
}

/// Drag from the label of `from` to `fy` of the way down the row of `to`.
fn drag_to(t: &mut Test, tree: NodeId, from: ItemId, to: ItemId, fy: f32) -> Vec<Action> {
    let start = on_label(t, tree, from);
    let end = at_row(t, tree, to, 150.0, fy);
    t.drag_mods(start, end, Modifiers::default())
}

#[test]
fn drag_moves_above_below_and_into() {
    let (mut t, tree, d) = setup();
    // into Suzanne
    let a = drag_to(&mut t, tree, d.light, d.suzanne, 0.5);
    assert_eq!(names(&a), ["sel/change", "move/move"]);
    let m = match t.app.tree_event(tree) {
        Some(TreeEvent::Move(m)) => m.clone(),
        e => panic!("{e:?}"),
    };
    assert_eq!(m, TreeMove { items: vec![d.light], target: d.suzanne, position: DropPosition::Into });
    // nothing changed until the app applies it
    assert_eq!(labels(&t, tree), ["Scene", "Camera", "Light", "Cube", "Bevel", "Suzanne"]);
    assert!(t.app.tree_model_mut(tree).unwrap().apply_move(&m));
    t.app.tree_model_mut(tree).unwrap().set_expanded(d.suzanne, true);
    t.update();
    assert_eq!(labels(&t, tree), ["Scene", "Camera", "Cube", "Bevel", "Suzanne", "Light"]);
    // above Camera (the top quarter of its row)
    drag_to(&mut t, tree, d.bevel, d.camera, 0.1);
    let Some(TreeEvent::Move(m)) = t.app.tree_event(tree).cloned() else { panic!() };
    assert_eq!((m.target, m.position), (d.camera, DropPosition::Before));
    t.app.tree_model_mut(tree).unwrap().apply_move(&m);
    t.update();
    assert_eq!(labels(&t, tree), ["Scene", "Bevel", "Camera", "Cube", "Suzanne", "Light"]);
    // below an open item: before its first child
    let (_, _) = (d.scene, d.cube);
    drag_to(&mut t, tree, d.cube, d.suzanne, 0.9);
    let Some(TreeEvent::Move(m)) = t.app.tree_event(tree).cloned() else { panic!() };
    assert_eq!((m.target, m.position), (d.light, DropPosition::Before));
    // never into itself or its own child
    let a = drag_to(&mut t, tree, d.scene, d.camera, 0.5);
    assert!(!names(&a).contains(&"move/move".to_string()), "{:?}", names(&a));
}

#[test]
fn drag_shows_the_line_and_highlight() {
    let (mut t, tree, d) = setup();
    let start = on_label(&t, tree, d.camera);
    t.mouse_down_with(start, PointerButton::Primary, Modifiers::default());
    // move into Cube: the row is highlighted
    let into = at_row(&t, tree, d.cube, 150.0, 0.5);
    t.input(Input::PointerMove { x: start.0, y: start.1 + 8.0 });
    t.input(Input::PointerMove { x: into.0, y: into.1 });
    assert!(t.ui.has_class(t.app.tree_row(tree, d.cube).unwrap(), "drop-into"));
    // to the top edge of Suzanne: an insertion line at the row's top
    let above = at_row(&t, tree, d.suzanne, 150.0, 0.1);
    t.input(Input::PointerMove { x: above.0, y: above.1 });
    assert!(!t.ui.has_class(t.app.tree_row(tree, d.cube).unwrap(), "drop-into"));
    let body = t.ui.context().node(tree).unwrap().children[0];
    let line = *t.ui.context().node(body).unwrap().children.last().unwrap();
    let suzanne = t.rect_of(t.app.tree_row(tree, d.suzanne).unwrap());
    let l = t.rect_of(line);
    assert_eq!((l.y + 1.0, l.height), (suzanne.y, 2.0));
    assert_eq!(l.x - suzanne.x, 16.0, "indented like the target");
    // Escape cancels: no move, no line
    let a = t.key(Key::Escape);
    assert!(!names(&a).contains(&"move/move".to_string()));
    t.mouse_up(above);
    assert_eq!(t.rect_of(line).height, 0.0, "hidden");
}

#[test]
fn drag_opens_closed_items_and_scrolls_at_the_edges() {
    let mut t = Test::open(MARKUP);
    let tree = t.by_id("tree");
    let mut m = TreeModel::new();
    let mut items = Vec::new();
    for i in 0..40 {
        items.push(m.add(None, format!("Item {i}")));
    }
    let child = m.add(Some(items[2]), "Child");
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    // rest on the closed Item 2: it opens after a while
    let start = on_label(&t, tree, items[0]);
    let over = at_row(&t, tree, items[2], 150.0, 0.5);
    t.mouse_down_with(start, PointerButton::Primary, Modifiers::default());
    t.input(Input::PointerMove { x: over.0, y: over.1 });
    assert!(t.app.wake_at().is_some(), "a frame is needed to open it");
    assert!(!t.app.tree_visible(tree).contains(&child));
    t.ui.set_time(t.ui.now() + 1.0);
    t.update();
    assert!(t.app.tree_visible(tree).contains(&child), "opened");
    // near the bottom edge the view scrolls
    let r = t.rect_of(tree);
    t.input(Input::PointerMove { x: over.0, y: r.y + r.height - 3.0 });
    for _ in 0..10 {
        t.ui.set_time(t.ui.now() + 0.03);
        t.update();
    }
    assert!(t.ui.scroll_offset(tree).1 > 50.0, "scrolled: {}", t.ui.scroll_offset(tree).1);
    t.mouse_up((over.0, r.y + r.height - 3.0));
    assert_eq!(t.app.wake_at(), None);
}

#[test]
fn only_rows_on_screen_are_nodes() {
    let mut t = Test::open(MARKUP);
    let tree = t.by_id("tree");
    // 100,000 items, ten levels deep, all open
    let mut m = TreeModel::new();
    let mut parents: Vec<Option<ItemId>> = vec![None];
    for i in 0..100_000 {
        let p = parents[i % parents.len()];
        let id = m.add(p, format!("Item {i}"));
        m.set_expanded(id, true);
        if parents.len() < 10 {
            parents.push(Some(id));
        }
    }
    let nodes_before = t.ui.context().tree().len();
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    assert_eq!(t.app.tree_visible(tree).len(), 100_000);
    let rows = t.app.tree_row_nodes(tree);
    assert!(rows <= 20, "{rows} row nodes for a 200 px view");
    let made = t.ui.context().tree().len() - nodes_before;
    assert!(made < 200, "{made} nodes");
    // scroll to the end: the same nodes show the last rows
    t.ui.set_scroll_offset(tree, 0.0, 2_000_000.0);
    t.update();
    let last = *t.app.tree_visible(tree).last().unwrap();
    assert!(t.app.tree_row(tree, last).is_some(), "the last row is on screen");
    assert_eq!(t.app.tree_row_nodes(tree), rows);
    assert_eq!(t.ui.context().tree().len() - nodes_before, made);
    // End key from the top selects and shows the last item
    t.ui.set_scroll_offset(tree, 0.0, 0.0);
    t.update();
    t.ui.focus(Some(tree));
    t.key(Key::End);
    assert_eq!(t.app.tree_model(tree).unwrap().active(), Some(last));
    assert!(t.app.tree_row(tree, last).is_some());
}

#[test]
fn accessibility_tree_and_items() {
    let (mut t, tree, d) = setup();
    click_label(&mut t, tree, d.cube, Modifiers::default());
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("\n  tree ") || dump.contains("tree ["), "{dump}");
    let cube = dump.lines().find(|l| l.contains("\"Cube\"")).unwrap_or_else(|| panic!("{dump}"));
    assert!(cube.trim_start().starts_with("treeitem"), "{cube}");
    assert!(cube.contains("level=2") && cube.contains(" expanded") && cube.contains(" selected"), "{cube}");
    let bevel = dump.lines().find(|l| l.contains("\"Bevel\"")).unwrap();
    assert!(bevel.contains("level=3") && !bevel.contains("expanded") && !bevel.contains("collapsed"), "{bevel}");
}

// ---- expand and collapse slide ---------------------------------------------------

/// Roots "A" with `inside` children (closed) and "B" after it.
fn two_roots(inside: usize) -> (Test, NodeId, ItemId, ItemId) {
    let mut t = Test::open(MARKUP);
    let tree = t.by_id("tree");
    let mut m = TreeModel::new();
    let a = m.add(None, "A");
    for i in 0..inside {
        m.add(Some(a), format!("A{i}"));
    }
    let b = m.add(None, "B");
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    t.ui.focus(Some(tree));
    (t, tree, a, b)
}

/// Where the row of `item` is drawn now (its transform too), and its opacity.
fn drawn(t: &Test, tree: NodeId, item: ItemId) -> Option<(f32, f32)> {
    let row = t.app.tree_row(tree, item)?;
    Some((t.ui.screen_rect(row)?.y, t.ui.layout(row)?.style.paint.opacity))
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

/// Never back, it slides, and it ends where it rests.
fn assert_glides(ys: &[f32], from: f32, to: f32, what: &str) {
    let dir = (to - from).signum();
    assert!(ys.windows(2).all(|w| (w[1] - w[0]) * dir >= -0.01), "{what}: goes back: {ys:?}");
    assert!((ys[0] - from).abs() < (to - from).abs() * 0.5, "{what}: starts near {from}: {ys:?}");
    assert_eq!(*ys.last().unwrap(), to, "{what}: {ys:?}");
    assert!(ys.iter().any(|&y| (y - from).abs() > 1.0 && (y - to).abs() > 1.0), "{what}: it slides: {ys:?}");
}

#[test]
fn expand_and_collapse_slide_the_rows_below() {
    let (mut t, tree, a, b) = two_roots(5);
    let y = |t: &Test| drawn(t, tree, b).unwrap().0;
    let top = y(&t);
    // Right opens: B slides down five rows, the new rows fade in from under A
    t.key(Key::Home);
    t.key(Key::Right);
    let first = t.app.tree_visible(tree)[1];
    let seen = frames(&mut t, 30, |t| (y(t), drawn(t, tree, first).map_or(0.0, |d| d.1)));
    assert_glides(&seen.iter().map(|s| s.0).collect::<Vec<_>>(), top, top + 100.0, "B on open");
    let fade: Vec<f32> = seen.iter().map(|s| s.1).collect();
    assert!(fade.windows(2).all(|w| w[1] >= w[0]) && fade[0] < 1.0 && *fade.last().unwrap() == 1.0, "A0 fades in: {fade:?}");
    assert_eq!(t.app.tree_visible(tree).len(), 7, "the rows are there at once");
    // Left closes: the rows leave the visible list at once, and slide away
    t.key(Key::Left);
    assert_eq!(t.app.tree_visible(tree).len(), 2);
    assert!(t.app.tree_row(tree, first).is_none(), "a closing row is not an item's row");
    let ys = frames(&mut t, 30, y);
    assert_glides(&ys, top + 100.0, top, "B on close");
    // a click on the twirl slides too
    let at = on_twirl(&t, tree, a);
    t.click_with(at, PointerButton::Primary, Modifiers::default());
    let ys = frames(&mut t, 30, y);
    assert_glides(&ys, top, top + 100.0, "B on a click");
}

#[test]
fn a_slide_turns_where_it_is() {
    let (mut t, tree, _, b) = two_roots(5);
    let y = |t: &Test| drawn(t, tree, b).unwrap().0;
    let top = y(&t);
    t.key(Key::Home);
    t.key(Key::Right);
    let open = frames(&mut t, 8, y);
    let mid = *open.last().unwrap();
    assert!(mid > top && mid < top + 100.0, "{open:?}");
    // closed again half way: back from where it is, without a jump
    t.key(Key::Left);
    let back = frames(&mut t, 30, y);
    assert!((back[0] - mid).abs() < 15.0, "turns at {mid}: {back:?}");
    assert_glides(&back, mid, top, "back");
    // open, close, open quickly: it ends open
    for key in [Key::Right, Key::Left, Key::Right] {
        t.key(key);
        frames(&mut t, 3, y);
    }
    let end = frames(&mut t, 30, y);
    assert_eq!(*end.last().unwrap(), top + 100.0);
}

#[test]
fn no_slide_with_reduced_motion_or_a_zero_time() {
    for how in ["reduced", "css"] {
        let (mut t, tree, _, b) = two_roots(5);
        if how == "reduced" {
            t.ui.set_reduced_motion(true);
        } else {
            t.ui.set_stylesheet("no-slide", "tree-view { --rf-tree-expand-time: 0 }").unwrap();
            t.update();
        }
        let top = drawn(&t, tree, b).unwrap().0;
        t.key(Key::Home);
        t.key(Key::Right);
        let ys = frames(&mut t, 2, |t| drawn(t, tree, b).unwrap().0);
        assert_eq!(ys, [top + 100.0, top + 100.0], "{how}: at once");
    }
}

#[test]
fn opening_ten_thousand_children_moves_only_the_rows_on_screen() {
    let (mut t, tree, _, b) = two_roots(10_000);
    let nodes = t.ui.context().tree().len();
    t.key(Key::Home);
    t.key(Key::Right);
    assert_eq!(t.app.tree_visible(tree).len(), 10_002);
    let mut worst = 0;
    let ys = frames(&mut t, 30, |t| {
        worst = worst.max(t.ui.stats().styled);
        drawn(t, tree, b).map(|d| d.0)
    });
    // B slides down out of the view, then it is 10,000 rows down
    let shown: Vec<f32> = ys.iter().map_while(|y| *y).collect();
    assert!(shown.len() >= 3 && shown.windows(2).all(|w| w[1] >= w[0]), "{ys:?}");
    assert!(t.app.tree_row(tree, b).is_none(), "B is far below now");
    assert!(t.app.tree_row_nodes(tree) <= 30, "{} row nodes", t.app.tree_row_nodes(tree));
    assert!(t.ui.context().tree().len() - nodes < 200, "few new nodes");
    // each frame styles only the rows on screen (a row is about six nodes)
    assert!(worst < 250, "{worst} nodes styled in a frame");
    // and it closes the same way
    t.key(Key::Left);
    frames(&mut t, 30, |_| ());
    assert_eq!(t.app.tree_visible(tree).len(), 2);
    assert!(drawn(&t, tree, b).is_some_and(|d| d.1 == 1.0), "B is back, as it was");
}

/// A tall tree with a scroll bar: the toggles are never under the bar
/// (the bar strip is 14 px), at any width, and a click on one reaches it.
#[test]
fn toggles_are_not_under_the_scroll_bar() {
    for width in [120.0, 180.0, 300.0] {
        let mut t = Test::open(&format!(
            r#"<box id="root" style="padding: 10"><tree-view id="tree" style="width: {width}; height: 200" row-height="20" indent="16" on-toggle="toggle"/></box>"#
        ));
        let tree = t.by_id("tree");
        let mut m = TreeModel::with_toggles(vec![Toggle::visible(), Toggle::lock()]);
        let items: Vec<ItemId> = (0..40).map(|i| m.add(None, format!("Item {i}"))).collect();
        for &i in &items {
            m.set_flag(i, 0, true);
        }
        t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
        t.update();
        let view = t.rect_of(tree);
        let bar_left = view.x + view.width - 14.0;
        let mut seen = 0;
        for &item in &items {
            let Some(row) = t.app.tree_row(tree, item) else { continue };
            let kids = t.ui.context().node(row).unwrap().children.clone();
            for &k in &kids[4..] {
                let r = t.rect_of(k);
                assert!(r.x + r.width <= bar_left + 0.01, "width {width}: a toggle at {} reaches the bar at {bar_left}", r.x + r.width);
                seen += 1;
            }
        }
        assert!(seen >= 2, "rows with toggles are on screen");
        // the lock of the first row: a click on it switches it
        let row = t.app.tree_row(tree, items[0]).unwrap();
        let lock = t.ui.context().node(row).unwrap().children[5];
        let at = t.center_of(lock);
        let a = click_with(&mut t, at, Modifiers::default());
        assert_eq!(names(&a), ["toggle/toggle"], "width {width}");
    }
}

