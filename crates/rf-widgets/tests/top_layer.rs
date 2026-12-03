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
    .scoped { --rf-accent: #ff0000; color: #00ff00 }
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
    assert_eq!(t.ui.css_var(modal, "--rf-accent"), Some("#ff0000"), "the scoped variables reach it");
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

/// Every kind of popup, each from a widget in a scoped part of the page
/// that clips (`overflow: hidden`, 26 pixels high).
const KINDS: &str = r##"
<box id="root" style="flex-direction: column; width: 100%; height: 100%; padding: 10; gap: 8; align-items: flex-start">
  <style>
    .scoped { --rf-accent: #ff0000; color: #00ff00 }
    .scoped popup { background-color: #0000ff; padding: 6; border-width: 0; border-radius: 0; box-shadow: none }
    .scoped tooltip { background-color: #ff00ff }
    .scoped drawer { background-color: #00ffff }
  </style>
  <box id="scope" class="scoped" style="flex-direction: row; gap: 6; width: 780; height: 26; overflow: hidden; align-items: flex-start">
    <select id="select" value="a" style="width: 90; height: 22"><option value="a">Apple</option><option value="b">Banana</option></select>
    <combo-box id="combo" value="a" style="width: 110; height: 22"><option value="a">Apple</option><option value="b">Banana</option></combo-box>
    <date-picker id="date" value="2026-11-27" style="width: 130; height: 22"/>
    <color-picker id="color" value="#ff0000" style="width: 40; height: 22"/>
    <menu-bar style="height: 22"><menu id="menu" title="File"><menu-item on-click="new">New</menu-item><menu-item on-click="open">Open</menu-item></menu></menu-bar>
    <input id="field" text="abc" style="width: 80; height: 22"/>
    <box id="area" style="width: 40; height: 22"/>
    <context-menu id="context"><menu-item on-click="one">One</menu-item><menu-item on-click="two">Two</menu-item></context-menu>
    <drawer id="drawer" modal title="Drawer" style="width: 200"><button id="inside" style="height: 20"/></drawer>
  </box>
  <box id="cover" style="width: 780; height: 500; z-index: 5; background-color: #888888"/>
</box>"##;

/// The first node of type `ty` below `root`.
fn descendant(t: &Test, root: NodeId, ty: &str) -> NodeId {
    let ctx = t.ui.context();
    let want = ctx.registry().find(ctx.intern(ty)).unwrap_or_else(|| panic!("no type {ty}"));
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        let node = ctx.node(n).unwrap();
        if node.ty == want {
            return n;
        }
        stack.extend(node.children.iter().rev());
    }
    panic!("no {ty} below the node");
}

/// The open popup has the scoped styles, lies in the top layer, reaches
/// out of the clipping scope, is hit first and is drawn over the cover.
fn check_popup(t: &mut Test, what: &str) {
    let scope = t.by_id("scope");
    t.update();
    let popup = t.popup().unwrap_or_else(|| panic!("{what}: no popup is open"));
    assert!(tree::inside(&t.ui, popup, scope), "{what}: the popup is in the scoped part of the page");
    assert!(t.ui.in_top_layer(popup), "{what}: in the top layer");
    assert_eq!(color(t, popup, "background-color"), BLUE, "{what}: the scoped rule matches");
    assert_eq!(color(t, popup, "color"), GREEN, "{what}: the scoped color is inherited");
    assert_eq!(t.ui.css_var(popup, "--rf-accent"), Some("#ff0000"), "{what}: the scoped variable reaches it");
    let (p, c) = (t.rect_of(popup), t.rect_of(scope));
    assert!(p.y + p.height > c.y + c.height + 10.0, "{what}: it reaches out of the clip: {p:?} {c:?}");
    // a point in its padding, below the scope's box
    let (x, y) = (p.x + 3.0, p.y + p.height - 3.0);
    assert!(y > c.y + c.height, "{what}: the point is outside the scope");
    let hit = t.ui.hit_test(x, y).unwrap_or_else(|| panic!("{what}: nothing hit"));
    assert!(tree::inside(&t.ui, hit, popup), "{what}: the popup is hit first");
    t.advance(1.0); // (popups fade in)
    let shot = t.screenshot();
    assert_eq!(shot.pixel(x as u32, y as u32) & 0xFF_FFFF, 0x00_00FF, "{what}: drawn over the cover, outside the clip");
    t.app.close_popup(&mut t.ui);
    t.update();
    assert!(t.popup().is_none());
}

#[test]
fn every_kind_of_popup_takes_the_scoped_styles_and_draws_outside_a_clipping_owner() {
    let mut t = Test::open(KINDS);
    // lists and panels that open with a click on the widget
    for id in ["select", "color", "menu"] {
        t.click(t.at(id));
        check_popup(&mut t, id);
    }
    // ... or on a part of it
    for (id, part) in [("combo", "combo-arrow"), ("date", "date-button")] {
        let button = descendant(&t, t.by_id(id), part);
        t.click(t.center_of(button));
        check_popup(&mut t, id);
    }
    // a context menu of the app
    let (ctx, at) = (t.by_id("context"), t.at("area"));
    t.app.open_context_menu(&mut t.ui, ctx, at.0, at.1).unwrap();
    check_popup(&mut t, "context menu");
    // the edit menu of a text field (made by the widgets)
    t.right_click(t.at("field"));
    check_popup(&mut t, "edit menu");
    // a tooltip
    let select = t.by_id("select");
    t.ui.set(select, "tooltip", "Pick one").unwrap();
    t.update();
    let (x, y) = t.at("select");
    t.input(Input::PointerMove { x, y });
    t.advance(1.0);
    let tip = t.app.tooltip_node().expect("the tooltip shows");
    assert!(tree::inside(&t.ui, tip, t.by_id("scope")) && t.ui.in_top_layer(tip));
    assert_eq!(color(&t, tip, "background-color"), Value::Color(0xFFFF_00FF));
    // a modal drawer: at the window's edge, over the cover, the focus scope
    let drawer = t.by_id("drawer");
    t.app.set_drawer_open(&mut t.ui, drawer, true).unwrap();
    t.update();
    t.advance(1.0); // (it slides in)
    assert!(tree::inside(&t.ui, drawer, t.by_id("scope")));
    assert_eq!(color(&t, drawer, "background-color"), Value::Color(0xFF00_FFFF));
    assert_eq!(t.ui.modal_scope(), Some(drawer));
    let r = t.rect_of(drawer);
    assert!(r.x.abs() < 1.0 && r.height > 500.0, "the drawer fills the window's left edge: {r:?}");
    let (x, y) = (r.x + r.width - 4.0, 400.0);
    assert!(tree::inside(&t.ui, t.ui.hit_test(x, y).unwrap(), drawer), "the drawer is hit first");
    assert_eq!(t.screenshot().pixel(x as u32, y as u32) & 0xFF_FFFF, 0x00_FFFF, "the drawer is drawn over the cover");
}
