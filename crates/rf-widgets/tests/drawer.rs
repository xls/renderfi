//! The drawer: opening and closing from markup and code, the modal focus
//! scope, Escape, the backdrop, swipes, push and overlay modes, roles and
//! parts. Headless.

use renderfi::{Action, Input, Key, Modifiers, PointerButton, Value};
use rf_widgets::{drawer, tree};

mod common;
use common::{Test, WidgetTest};

const PAGE: &str = r#"
<box id="root" style="flex-direction: column; width: 100%; height: 100%">
  <button id="before" on-click="before" style="width: 60; height: 20"/>
  <box id="row" style="flex-direction: row; flex-grow: 1">
    <drawer id="side" mode="push" title="Tools" on-open="side" on-close="side" style="width: 200">
      <button id="tool" style="height: 20"/>
    </drawer>
    <box id="content" on-press="content.press" style="flex-grow: 1"/>
  </box>
  <drawer id="nav" modal title="Navigation" on-open="nav" on-close="nav" style="width: 240">
    <button id="home" on-click="home" style="height: 20"/>
    <button id="about" on-click="about" style="height: 20"/>
  </drawer>
  <drawer id="sheet" side="bottom" handle on-close="sheet" style="height: 150">
    <text>Details</text>
  </drawer>
</box>"#;

fn events(actions: &[Action], name: &str) -> Vec<(String, Value)> {
    actions.iter().filter(|a| &*a.name == name).map(|a| (a.event.to_string(), a.payload.clone())).collect()
}

fn open(t: &mut Test, id: &str) -> Vec<Action> {
    let d = t.by_id(id);
    t.app.set_drawer_open(&mut t.ui, d, true).unwrap();
    let a = t.app.take_actions();
    t.update();
    a
}

/// Let the closing animation end.
fn settle(t: &mut Test) {
    t.ui.set_time(t.ui.now() + 1.0);
    t.update();
}

#[test]
fn a_modal_drawer_traps_the_focus_and_escape_closes_it() {
    let mut t = Test::open(PAGE);
    let (before, nav) = (t.by_id("before"), t.by_id("nav"));
    t.ui.focus(Some(before));
    t.update();
    assert_eq!(t.rect_of(nav).width, 0.0, "hidden until open");
    let a = open(&mut t, "nav");
    assert_eq!(events(&a, "nav"), [("open".to_string(), Value::Null)]);
    assert_eq!(t.app.open_drawers(), [nav]);
    assert!(t.app.open_dialogs().is_empty(), "a drawer is not a dialog");
    assert_eq!(t.ui.modal_scope(), Some(nav));
    // at the left edge of the window, its own width, the full height
    let r = t.rect_of(nav);
    assert_eq!((r.x, r.y, r.width, r.height), (0.0, 0.0, 240.0, common::H));
    assert!(t.ui.in_top_layer(tree::parent(&t.ui, nav).unwrap()), "its backdrop is in the top layer");
    // the page behind is inert; Tab stays inside
    assert!(t.click((700.0, 300.0)).iter().all(|a| &*a.name != "content.press"));
    // (that press on the backdrop closed it: open it again)
    settle(&mut t);
    open(&mut t, "nav");
    assert_eq!(t.ui.focused(), Some(t.by_id("home")), "the first control has the focus");
    let mut seen = Vec::new();
    for _ in 0..3 {
        t.key(Key::Tab);
        seen.push(t.ui.focused().unwrap());
    }
    assert_eq!(seen, [t.by_id("about"), t.by_id("home"), t.by_id("about")]);
    let a = t.key(Key::Escape);
    assert_eq!(events(&a, "nav"), [("close".to_string(), Value::from("escape"))]);
    assert_eq!(t.ui.get(nav, "open"), Ok(Value::Bool(false)));
    assert_eq!(t.ui.focused(), Some(before), "the focus goes back");
    assert!(t.ui.has_class(nav, "closing"));
    settle(&mut t);
    assert!(t.app.open_drawers().is_empty() && t.ui.modal_scope().is_none());
    assert_eq!(tree::parent(&t.ui, nav), Some(t.by_id("root")), "back where it was");
}

#[test]
fn a_press_on_the_backdrop_closes_a_modal_drawer() {
    let mut t = Test::open(PAGE);
    open(&mut t, "nav");
    // a press inside does not close it
    assert!(events(&t.click(t.at("home")), "nav").is_empty());
    let a = t.click((600.0, 300.0));
    assert_eq!(events(&a, "nav"), [("close".to_string(), Value::from("backdrop"))]);
    assert!(a.iter().all(|a| &*a.name != "content.press"), "the press goes no further");
}

#[test]
fn a_push_drawer_takes_room_and_the_content_gets_narrower() {
    let mut t = Test::open(PAGE);
    let (side, content) = (t.by_id("side"), t.by_id("content"));
    assert_eq!(t.rect_of(content).width, common::W);
    let a = open(&mut t, "side");
    assert_eq!(events(&a, "side"), [("open".to_string(), Value::Null)]);
    settle(&mut t);
    assert_eq!(t.rect_of(side).width, 200.0);
    assert_eq!(t.rect_of(content).width, common::W - 200.0);
    assert_eq!(t.ui.modal_scope(), None, "not modal: the page still works");
    assert!(t.click(t.at("content")).iter().any(|a| &*a.name == "content.press"));
    // the app closes it: on-close says so
    t.ui.set(side, "open", false).unwrap();
    t.update();
    let a = t.app.take_actions();
    assert_eq!(events(&a, "side"), [("close".to_string(), Value::from("app"))]);
    settle(&mut t);
    assert_eq!(t.rect_of(content).width, common::W, "the room is given back");
}

#[test]
fn a_swipe_towards_the_edge_closes_and_a_short_slow_one_slides_back() {
    let mut t = Test::open(PAGE);
    let sheet = t.by_id("sheet");
    open(&mut t, "sheet");
    settle(&mut t);
    let r = t.rect_of(sheet);
    assert_eq!((r.y + r.height, r.width), (common::H, common::W), "at the bottom edge, as wide as the window");
    let mid = (r.x + r.width / 2.0, r.y + 40.0);
    // a short, slow drag down: it follows, then slides back
    let press = |t: &mut Test, at: (f32, f32)| t.input(Input::PointerDown { x: at.0, y: at.1, button: PointerButton::Primary, mods: Modifiers::default() });
    press(&mut t, mid);
    for dy in [10.0, 20.0, 30.0] {
        t.ui.set_time(t.ui.now() + 0.2);
        t.input(Input::PointerMove { x: mid.0, y: mid.1 + dy });
    }
    assert!(t.ui.has_class(sheet, "dragging"));
    // it follows the pointer (a motion value: no style or layout work)
    t.update();
    assert_eq!(t.ui.screen_rect(sheet).unwrap().y, r.y + 30.0, "drawn 30 px down");
    t.ui.set_time(t.ui.now() + 0.2);
    let a = t.input(Input::PointerUp { x: mid.0, y: mid.1 + 30.0, button: PointerButton::Primary });
    assert!(events(&a, "sheet").is_empty(), "still open");
    assert!(!t.ui.has_class(sheet, "dragging"));
    assert!(matches!(t.ui.get(sheet, "transform"), Ok(Value::Null) | Ok(Value::String(_))) && t.ui.get(sheet, "transform").unwrap().as_str().unwrap_or("").is_empty());
    // a drag upwards does not move it
    // a fling down: closes
    press(&mut t, mid);
    t.ui.set_time(t.ui.now() + 0.01);
    t.input(Input::PointerMove { x: mid.0, y: mid.1 + 10.0 });
    t.ui.set_time(t.ui.now() + 0.01);
    t.input(Input::PointerMove { x: mid.0, y: mid.1 + 30.0 });
    let a = t.input(Input::PointerUp { x: mid.0, y: mid.1 + 30.0, button: PointerButton::Primary });
    assert_eq!(events(&a, "sheet"), [("close".to_string(), Value::from("swipe"))]);
}

#[test]
fn roles_names_and_parts() {
    let mut t = Test::open(PAGE);
    open(&mut t, "nav");
    open(&mut t, "side");
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("dialog \"Navigation\""), "{dump}");
    let (sheet, nav) = (t.by_id("sheet"), t.by_id("nav"));
    // the handle of the sheet is its first part
    let grip = tree::children(&t.ui, sheet)[0];
    assert_eq!(t.ui.get(grip, "part"), Ok(Value::from("handle")));
    let backdrop = tree::parent(&t.ui, nav).unwrap();
    assert!(t.ui.has_class(backdrop, "drawer-backdrop"));
    assert_eq!(t.ui.get(backdrop, "part"), Ok(Value::from("backdrop")));
    assert_eq!(drawer::side(&t.ui, sheet), drawer::Side::Bottom);
    t.key(Key::Escape);
    settle(&mut t);
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("complementary \"Tools\""), "{dump}");
}

#[test]
fn reduced_motion_closes_at_once() {
    let mut t = Test::open(PAGE);
    t.ui.set_reduced_motion(true);
    open(&mut t, "nav");
    t.key(Key::Escape);
    t.update();
    assert!(t.app.open_drawers().is_empty());
    assert_eq!(tree::parent(&t.ui, t.by_id("nav")), Some(t.by_id("root")), "no closing animation to wait for");
}
