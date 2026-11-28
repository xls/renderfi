//! Popups, tooltips and dialogs in the top layer: they stay near their
//! owner in the tree, so a skin or theme scoped to a part of the page
//! (rules, variables, inherited colors) styles them as if they were in
//! place; and they are drawn above everything, outside an owner that
//! clips, and hit first. Headless.

use renderfi::{Input, NodeId, Value};
use rf_widgets::tree;

mod common;
use common::{Test, WidgetTest};

const PAGE: &str = r##"
<box id="root" style="flex-direction: column; width: 100%; height: 100%; padding: 10; gap: 8; align-items: flex-start">
  <style>
    .scoped { --accent: #ff0000; color: #00ff00 }
    .scoped popup { background-color: #0000ff }
    .scoped popup-item { background-color: #0000ff }
    .scoped tooltip { background-color: #ff00ff }
    .scoped dialog { background-color: #00ffff }
  </style>
  <box id="scope" class="scoped" style="flex-direction: column; gap: 8">
    <box id="clip" style="width: 140; height: 30; overflow: hidden; transform: translateX(5px)">
      <select id="sel" value="a" tooltip="Pick one" style="width: 120; height: 22">
        <option value="a">Apple</option><option value="b">Banana</option><option value="c">Cherry</option><option value="d">Date</option>
      </select>
    </box>
    <button id="open" on-click="open" style="width: 40; height: 20"/>
    <dialog id="float" title="Floating">
      <text>Over everything</text>
    </dialog>
    <dialog id="modal" title="Modal" modal>
      <select id="inner" value="a"><option value="a">One</option><option value="b">Two</option></select>
    </dialog>
  </box>
  <box id="cover" on-press="cover.press" style="width: 400; height: 400; z-index: 5; background-color: #888888"/>
</box>"##;

fn color(t: &Test, node: NodeId, prop: &str) -> Value {
    t.ui.computed(node, prop).unwrap_or(Value::Null)
}

const BLUE: Value = Value::Color(0xFF00_00FF);
const GREEN: Value = Value::Color(0xFF00_FF00);

#[test]
fn a_select_list_takes_the_scoped_styles_and_draws_over_a_z_index_outside_its_clip() {
    let mut t = Test::open(PAGE);
    let (sel, clip, scope) = (t.by_id("sel"), t.by_id("clip"), t.by_id("scope"));
    t.click(t.center_of(sel));
    t.update();
    let popup = t.popup().expect("the list is open");
    // near its owner in the tree: styled from there
    assert!(tree::inside(&t.ui, popup, scope), "the list is in the scoped part of the page");
    assert!(t.ui.in_top_layer(popup));
    assert_eq!(color(&t, popup, "color"), GREEN, "it inherits the scoped color");
    assert_eq!(color(&t, popup, "background-color"), BLUE, "the scoped rule matches it");
    let rows = t.rows();
    assert_eq!(color(&t, rows[0], "background-color"), BLUE);
    // not clipped by the owner's box, not moved by its transform: under the select
    let (p, s, c) = (t.rect_of(popup), t.ui.screen_rect(sel).unwrap(), t.rect_of(clip));
    assert!(p.y + p.height > c.y + c.height + 20.0, "it reaches out of the clip: {p:?} {c:?}");
    assert!((p.x - s.x).abs() < 1.0, "it lines up with the select on screen: {p:?} {s:?}");
    // drawn above the z-index 5 box and hit first
    let last = *rows.last().unwrap();
    let (x, y) = t.center_of(last);
    let cover = t.rect_of(t.by_id("cover"));
    assert!(y > cover.y && y < cover.y + cover.height, "the last row lies over the cover box");
    let hit = t.ui.hit_test(x, y).unwrap();
    assert!(tree::inside(&t.ui, hit, popup), "the list is hit first");
    t.advance(1.0); // (the list fades in)
    let shot = t.screenshot();
    assert_eq!(shot.pixel(x as u32 - 20, y as u32) & 0xFF_FFFF, 0x00_00FF, "the list is drawn over the cover box");
    // a click on a row picks it, and does not open the select again
    let a = t.click((x, y));
    assert!(a.iter().all(|a| &*a.name != "cover.press"));
    assert!(t.popup().is_none());
    assert_eq!(t.ui.get(sel, "value"), Ok(Value::from("d")));
}

#[test]
fn a_tooltip_takes_the_scoped_styles() {
    let mut t = Test::open(PAGE);
    let (sel, scope) = (t.by_id("sel"), t.by_id("scope"));
    let (x, y) = t.center_of(sel);
    t.input(Input::PointerMove { x, y });
    t.advance(1.0);
    let tip = t.app.tooltip_node().expect("the tooltip shows");
    assert!(tree::inside(&t.ui, tip, scope));
    assert!(t.ui.in_top_layer(tip));
    assert_eq!(color(&t, tip, "background-color"), Value::Color(0xFFFF_00FF));
}

#[test]
fn dialogs_stay_in_place_in_the_tree_and_show_in_the_top_layer() {
    let mut t = Test::open(PAGE);
    let (float, modal, scope) = (t.by_id("float"), t.by_id("modal"), t.by_id("scope"));
    t.ui.set(float, "open", true).unwrap();
    t.update();
    assert!(tree::inside(&t.ui, float, scope) && t.ui.in_top_layer(float));
    assert_eq!(color(&t, float, "background-color"), Value::Color(0xFF00_FFFF));
    let (x, y) = t.center_of(float);
    assert!(tree::inside(&t.ui, t.ui.hit_test(x, y).unwrap(), float), "hit first");
    // a modal dialog opened later is on top of it, and is the focus scope
    t.ui.set(modal, "open", true).unwrap();
    t.update();
    let backdrop = tree::parent(&t.ui, modal).unwrap();
    assert!(tree::inside(&t.ui, backdrop, scope) && t.ui.in_top_layer(backdrop));
    assert_eq!(t.ui.modal_scope(), Some(modal));
    assert_eq!(t.ui.css_var(modal, "--accent"), Some("#ff0000"), "the scoped variables reach it");
    // a list opened inside the modal dialog: in it, styled by the scope, on top of it
    let inner = t.by_id("inner");
    t.click(t.center_of(inner));
    t.update();
    let popup = t.popup().expect("the list is open");
    assert!(tree::inside(&t.ui, popup, modal), "inside the focus scope");
    assert_eq!(color(&t, popup, "background-color"), BLUE);
    let row = t.rows()[1];
    let (x, y) = t.center_of(row);
    assert!(tree::inside(&t.ui, t.ui.hit_test(x, y).unwrap(), popup));
    t.click((x, y));
    assert_eq!(t.ui.get(inner, "value"), Ok(Value::from("b")));
}
