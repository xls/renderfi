//! Tests of the second widget pack: toolbar, tabs, accordion, radio,
//! segmented, progress, spinner, breadcrumbs, search and password fields.
//! Headless: load markup, feed input events, look at properties, actions,
//! layout rects and the accessibility dump.

use renderfi::{Key, Modifiers, NodeId, Value};
use rf_widgets::tree::children;
use rf_widgets::{accordion, breadcrumbs, password, progress, radio, search, tabs, toolbar};

mod common;
use common::{Test, WidgetTest};

fn focused(t: &Test) -> Option<NodeId> {
    t.ui.focused()
}

fn flag(t: &Test, node: NodeId, prop: &str) -> bool {
    t.ui.get(node, prop) == Ok(Value::Bool(true))
}

fn shown(t: &Test, node: NodeId) -> bool {
    t.ui.get(node, "display") != Ok(Value::Atom(renderfi::atoms::NONE))
}

fn shift() -> Modifiers {
    Modifiers { shift: true, ..Default::default() }
}

/// Let transitions and animations run to their end.
fn settle(t: &mut Test) {
    t.update(); // the transitions start here
    let now = t.ui.now();
    t.ui.set_time(now + 2.0);
    t.update();
}

// ---- toolbar ------------------------------------------------------------------

const TOOLBAR: &str = r##"
<box style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start">
  <input id="before" style="width: 100; height: 20"/>
  <toolbar id="bar" label="Edit" on-change="mode" style="width: 500">
    <button id="new" on-click="file.new" tooltip="New"><text>New</text></button>
    <button id="open" on-click="file.open"><text>Open</text></button>
    <toolbar-separator id="sep"/>
    <button id="obj" group="mode" checked on-click="mode.object"><text>Object</text></button>
    <button id="edit" group="mode" on-click="mode.edit"><text>Edit</text></button>
    <button id="sculpt" group="mode"><text>Sculpt</text></button>
    <select id="sel" value="a" style="width: 80"><option value="a">Alpha</option><option value="b">Beta</option></select>
  </toolbar>
  <input id="after" style="width: 100; height: 20"/>
  <toolbar id="tools" orientation="vertical" style="height: 200">
    <button id="t1" tooltip="Move" style="width: 30; height: 30"/>
    <button id="t2" tooltip="Rotate" style="width: 30; height: 30"/>
  </toolbar>
</box>"##;

#[test]
fn toolbar_has_one_tab_stop_and_arrow_keys() {
    let mut t = Test::open(TOOLBAR);
    let (before, after, obj, edit, sculpt, sel, new) = (t.by_id("before"), t.by_id("after"), t.by_id("obj"), t.by_id("edit"), t.by_id("sculpt"), t.by_id("sel"), t.by_id("new"));
    t.ui.focus(Some(before));
    t.update();
    // Tab goes to the checked button of the group, not to the first item
    t.key(Key::Tab);
    assert_eq!(focused(&t), Some(obj));
    // arrows move along the row, Home and End to the ends, and wrap around
    t.key(Key::Right);
    assert_eq!(focused(&t), Some(edit));
    t.key(Key::Right);
    t.key(Key::Right);
    assert_eq!(focused(&t), Some(sel), "the select is an item too");
    // the select keeps Up/Down (they choose an option), Left/Right move on
    t.key(Key::Down);
    assert_eq!(rf_widgets::select::value(&t.ui, sel), "b");
    assert_eq!(focused(&t), Some(sel));
    t.key(Key::Right);
    assert_eq!(focused(&t), Some(new), "wraps to the first item");
    t.key(Key::End);
    assert_eq!(focused(&t), Some(sel));
    t.key(Key::Home);
    assert_eq!(focused(&t), Some(new));
    t.key(Key::Up);
    assert_eq!(focused(&t), Some(new), "Up/Down do nothing in a row");
    t.key(Key::Right);
    assert_eq!(focused(&t), Some(t.by_id("open")), "the separator is skipped");
    // Tab leaves the toolbar; Shift+Tab comes back to the item used last
    t.key(Key::Tab);
    assert_eq!(focused(&t), Some(after));
    t.key_with(Key::Tab, shift());
    assert_eq!(focused(&t), Some(t.by_id("open")));
    let _ = sculpt;
}

#[test]
fn toolbar_groups_are_exclusive() {
    let mut t = Test::open(TOOLBAR);
    let (bar, obj, edit, sculpt) = (t.by_id("bar"), t.by_id("obj"), t.by_id("edit"), t.by_id("sculpt"));
    // a click checks one button of the group and sends the toolbar's change
    let acts = t.click(t.at("edit"));
    assert_eq!(Test::names(&acts), ["mode.edit/click", "mode/change"]);
    let change = acts.iter().find(|a| a.event == "change").unwrap();
    assert_eq!((change.node, change.target), (bar, edit));
    assert!(flag(&t, edit, "checked") && !flag(&t, obj, "checked"));
    assert_eq!(toolbar::checked(&t.ui, bar, "mode"), Some(edit));
    assert_eq!(focused(&t), Some(edit), "a click makes the item the Tab stop");
    // again: no change
    assert_eq!(Test::names(&t.click(t.at("edit"))), ["mode.edit/click"]);
    // a button without on-click works too
    assert_eq!(Test::names(&t.click(t.at("sculpt"))), ["mode/change"]);
    assert!(flag(&t, sculpt, "checked") && !flag(&t, edit, "checked"));
    // keys: Space presses the focused button
    t.key(Key::Left);
    assert_eq!(focused(&t), Some(edit));
    assert_eq!(Test::names(&t.key(Key::Char(' '))), ["mode.edit/click", "mode/change"]);
    assert!(flag(&t, edit, "checked"));
    // from code: no action
    toolbar::set_checked(&mut t.ui, obj).unwrap();
    assert_eq!(toolbar::checked(&t.ui, bar, "mode"), Some(obj));
}

#[test]
fn toolbar_overflow_menu() {
    let mut t = Test::open(TOOLBAR);
    let bar = t.by_id("bar");
    let more = *children(&t.ui, bar).last().unwrap();
    assert!(!shown(&t, more), "all items fit");
    t.ui.set(bar, "width", 200.0).unwrap();
    t.update();
    assert!(shown(&t, more), "the » button shows");
    let hidden: Vec<&str> = ["new", "open", "sep", "obj", "edit", "sculpt", "sel"].into_iter().filter(|id| !shown(&t, t.by_id(id))).collect();
    assert_eq!(hidden, ["edit", "sculpt", "sel"], "items hide from the end");
    let r = t.rect_of(more);
    let b = t.rect_of(bar);
    assert!(r.x + r.width <= b.x + b.width, "the » button is inside the bar");
    // the menu lists the hidden items in order, by their text; the group shows its check
    t.click(t.center_of(more));
    assert_eq!(t.row_texts(), ["Edit", "Sculpt"], "a select cannot work from a menu row: not listed");
    // choosing a row presses the button
    let rows = t.rows();
    let acts = t.click(t.center_of(rows[0]));
    assert_eq!(Test::names(&acts), ["mode.edit/click", "mode/change"]);
    assert!(t.popup().is_none());
    assert!(flag(&t, t.by_id("edit"), "checked"));
    // a separator hides with the item after it: no separator before the » button
    t.ui.set(bar, "width", 150.0).unwrap();
    t.update();
    assert!(!shown(&t, t.by_id("obj")) && !shown(&t, t.by_id("sep")));
    // wide again: everything shows, the » button goes
    t.ui.set(bar, "width", 600.0).unwrap();
    t.update();
    assert!(["new", "open", "sep", "obj", "edit", "sculpt", "sel"].iter().all(|id| shown(&t, t.by_id(id))));
    assert!(!shown(&t, more));
    // the keyboard reaches the » button
    t.ui.set(bar, "width", 200.0).unwrap();
    t.update();
    t.ui.focus(Some(t.by_id("new")));
    t.key(Key::End);
    assert_eq!(focused(&t), Some(more));
    t.key(Key::Enter);
    assert!(t.popup().is_some());
}

#[test]
fn vertical_toolbar_moves_with_up_down_and_tooltips_go_to_the_side() {
    let mut t = Test::open(TOOLBAR);
    let (tools, t1, t2) = (t.by_id("tools"), t.by_id("t1"), t.by_id("t2"));
    assert!(t.ui.has_class(tools, "vertical"));
    assert!(t.rect_of(t2).y > t.rect_of(t1).y, "a column");
    t.ui.focus(Some(t1));
    t.key(Key::Down);
    assert_eq!(focused(&t), Some(t2));
    t.key(Key::Right);
    assert_eq!(focused(&t), Some(t2), "Left/Right do nothing in a column");
    // the tooltip shows right of the button, centered on it
    t.input(renderfi::Input::PointerMove { x: t.center_of(t2).0, y: t.center_of(t2).1 });
    t.ui.set_time(1.0);
    t.update();
    let tip = t.app.tooltip_node().expect("a tooltip");
    let (tr, br) = (t.rect_of(tip), t.rect_of(t2));
    assert!(tr.x >= br.x + br.width, "{tr:?} right of {br:?}");
    assert!((tr.y + tr.height / 2.0 - (br.y + br.height / 2.0)).abs() < 1.0, "centered: {tr:?} {br:?}");
}

#[test]
fn toolbar_accessibility() {
    let t = Test::open(TOOLBAR);
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("  toolbar \"Edit\" "), "{dump}");
    assert!(dump.contains("    button \"Object\" ") && dump.contains("checked (click)"), "{dump}");
    assert!(dump.contains("    separator "), "{dump}");
}

// ---- tabs ----------------------------------------------------------------------

const TABS: &str = r##"
<box style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start">
  <tabs id="tabs" closable on-change="page" on-close="page.close" style="width: 400; height: 120">
    <tab id="p0" title="Scene"><text>Scene page</text></tab>
    <tab id="p1" title="Render"><text>Render page</text></tab>
    <tab id="p2" title="Output" closable><text>Output page</text></tab>
  </tabs>
  <tabs id="many" active="0" style="width: 200; height: 60">
    <tab title="First"/><tab title="Second"/><tab title="Third"/><tab title="Fourth"/><tab title="Fifth"/><tab title="Sixth"/>
  </tabs>
</box>"##;

/// (list, buttons, indicator) of tabs.
fn tab_parts(t: &Test, id: &str) -> (NodeId, Vec<NodeId>, NodeId) {
    let strip = children(&t.ui, t.by_id(id))[0];
    let list = children(&t.ui, strip)[1];
    let kids = children(&t.ui, list).to_vec();
    let (ind, buttons) = kids.split_last().unwrap();
    (list, buttons.to_vec(), *ind)
}

#[test]
fn tabs_switch_by_click_and_keys() {
    let mut t = Test::open(TABS);
    let tabs_node = t.by_id("tabs");
    let (_, buttons, _) = tab_parts(&t, "tabs");
    assert_eq!(buttons.len(), 3);
    assert!(shown(&t, t.by_id("p0")) && !shown(&t, t.by_id("p1")));
    let acts = t.click(t.center_of(buttons[1]));
    assert_eq!(Test::names(&acts), ["page/change"]);
    assert_eq!(tabs::active(&t.ui, tabs_node), 1);
    assert!(!shown(&t, t.by_id("p0")) && shown(&t, t.by_id("p1")));
    assert_eq!(focused(&t), Some(buttons[1]));
    // arrows show the next and previous tab, wrapping; Home/End
    t.key(Key::Right);
    assert_eq!(tabs::active(&t.ui, tabs_node), 2);
    t.key(Key::Right);
    assert_eq!(tabs::active(&t.ui, tabs_node), 0);
    t.key(Key::End);
    assert_eq!((tabs::active(&t.ui, tabs_node), focused(&t)), (2, Some(buttons[2])));
    // Tab stops at the active tab only
    assert!(flag(&t, buttons[2], "focusable") && !flag(&t, buttons[0], "focusable"));
    // from code: no action
    tabs::set_active(&mut t.ui, tabs_node, 0).unwrap();
    t.update();
    assert!(shown(&t, t.by_id("p0")));
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("tablist ") && dump.contains("tab \"Scene\"") && dump.contains("tabpanel "), "{dump}");
    assert!(dump.contains("tab \"Scene\"") && dump.contains("selected"), "{dump}");
}

#[test]
fn closing_tabs() {
    let mut t = Test::open(TABS);
    let (_, buttons, _) = tab_parts(&t, "tabs");
    let close = children(&t.ui, buttons[1])[1];
    let acts = t.click(t.center_of(close));
    assert_eq!(Test::names(&acts), ["page.close/close"]);
    assert_eq!(acts[0].target, t.by_id("p1"), "the page to close");
    // the app removes it; the strip follows
    t.ui.destroy(t.by_id("p1")).unwrap();
    t.update();
    assert_eq!(tab_parts(&t, "tabs").1.len(), 2);
    // Delete closes the focused tab; tabs without closable have no close button
    t.click(t.center_of(tab_parts(&t, "tabs").1[0]));
    assert_eq!(Test::names(&t.key(Key::Delete)), ["page.close/close"]);
    let (_, many, _) = tab_parts(&t, "many");
    assert!(!shown(&t, children(&t.ui, many[0])[1]));
}

#[test]
fn tabs_scroll_and_the_indicator_follows() {
    let mut t = Test::open(TABS);
    let many = t.by_id("many");
    let (list, buttons, ind) = tab_parts(&t, "many");
    let strip = children(&t.ui, many)[0];
    let (left, right) = (children(&t.ui, strip)[0], children(&t.ui, strip)[2]);
    assert!(shown(&t, left) && shown(&t, right), "the tabs do not fit: arrows");
    assert!(t.ui.has_class(left, "off"), "at the start");
    let (_, tabs_buttons, tabs_ind) = tab_parts(&t, "tabs");
    let (wide_strip, _) = (children(&t.ui, t.by_id("tabs"))[0], ());
    assert!(!shown(&t, children(&t.ui, wide_strip)[0]), "they fit: no arrows");
    // the indicator covers the active tab
    settle(&mut t);
    let (ir, br, lr) = (t.rect_of(tabs_ind), t.rect_of(tabs_buttons[0]), t.rect_of(children(&t.ui, wide_strip)[1]));
    assert_eq!((ir.x, ir.width), (br.x, br.width));
    assert_eq!(ir.y + ir.height, lr.y + lr.height, "at the bottom");
    t.click(t.center_of(tabs_buttons[2]));
    settle(&mut t);
    let (ir, br) = (t.rect_of(tabs_ind), t.rect_of(tabs_buttons[2]));
    assert_eq!((ir.x, ir.width), (br.x, br.width), "it moved to the new tab");
    // a click on the right arrow scrolls
    t.click(t.center_of(right));
    assert!(t.ui.scroll_offset(list).0 > 0.0);
    assert!(!t.ui.has_class(left, "off"));
    // a newly active tab scrolls into view
    tabs::set_active(&mut t.ui, many, 5).unwrap();
    t.update();
    let (lr, br) = (t.rect_of(list), t.rect_of(buttons[5]));
    let sx = t.ui.scroll_offset(list).0;
    assert!(sx > 0.0 && br.x - sx + br.width <= lr.x + lr.width + 0.5, "the last tab is in view");
    assert!(t.ui.has_class(right, "off"), "at the end");
    tabs::set_active(&mut t.ui, many, 0).unwrap();
    t.update();
    assert_eq!(t.ui.scroll_offset(list).0, 0.0);
    let _ = ind;
}

// ---- accordion -----------------------------------------------------------------

const ACCORDION: &str = r##"
<box style="flex-direction: column; padding: 10; width: 300">
  <accordion id="acc" on-change="section">
    <accordion-section id="s1" title="Transform" open><box style="height: 40"/></accordion-section>
    <accordion-section id="s2" title="Material"><box style="height: 30"/><box style="height: 30"/></accordion-section>
    <accordion-section id="s3" title="Modifiers"><box style="height: 20"/></accordion-section>
  </accordion>
  <accordion id="multi" multiple>
    <accordion-section id="m1" title="One" open><box style="height: 20"/></accordion-section>
    <accordion-section id="m2" title="Two" open><box style="height: 20"/></accordion-section>
  </accordion>
</box>"##;

fn body(t: &Test, id: &str) -> NodeId {
    children(&t.ui, t.by_id(id))[1]
}

fn header(t: &Test, id: &str) -> NodeId {
    children(&t.ui, t.by_id(id))[0]
}

#[test]
fn accordion_slides_open_and_shut() {
    let mut t = Test::open(ACCORDION);
    settle(&mut t);
    let open_h = t.rect_of(body(&t, "s1")).height;
    assert!(open_h >= 40.0, "{open_h}");
    assert_eq!(t.rect_of(body(&t, "s2")).height, 0.0, "shut");
    assert_eq!(children(&t.ui, body(&t, "s2")).len(), 2, "the content is in the body");
    // a click shuts it: halfway it is between, at the end 0
    let acts = t.click(t.center_of(header(&t, "s1")));
    assert_eq!(Test::names(&acts), ["section/change"]);
    assert_eq!(acts[0].target, t.by_id("s1"));
    assert!(!accordion::is_open(&t.ui, t.by_id("s1")));
    let now = t.ui.now();
    t.ui.set_time(now + 0.1);
    t.update();
    let mid = t.rect_of(body(&t, "s1")).height;
    assert!(mid > 0.0 && mid < open_h, "sliding: {mid}");
    settle(&mut t);
    assert_eq!(t.rect_of(body(&t, "s1")).height, 0.0);
    assert!(t.ui.has_class(t.by_id("s1"), "closed"));
    // open again: back to its content's height
    t.click(t.center_of(header(&t, "s1")));
    settle(&mut t);
    assert_eq!(t.rect_of(body(&t, "s1")).height, open_h);
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("button \"Transform\"") && dump.contains("expanded") && dump.contains("button \"Material\"") && dump.contains("collapsed"), "{dump}");
}

/// A section whose body has text that wraps, and a section inside it.
const DEEP_ACCORDION: &str = r##"
<box style="flex-direction: column; padding: 10; width: 240; height: 260; overflow: scroll">
  <accordion multiple>
    <accordion-section id="top" title="Transform" open><box style="height: 30"/></accordion-section>
    <accordion-section id="deep" title="Material">
      <text>A long text that wraps over a few lines in this narrow panel, so its height depends on the width.</text>
      <box style="height: 20"/>
      <accordion><accordion-section id="inner" title="Inner" open><text>Inside</text><box style="height: 24"/></accordion-section></accordion>
    </accordion-section>
    <accordion-section id="after" title="After"><box style="height: 10"/></accordion-section>
  </accordion>
</box>"##;

/// The height of `node` frame by frame, in even steps of 1/120 s, until it rests.
fn heights(t: &mut Test, node: NodeId, frames: usize) -> Vec<f32> {
    let start = t.ui.now();
    (0..frames)
        .map(|i| {
            t.ui.set_time(start + i as f64 / 120.0);
            t.update();
            t.rect_of(node).height
        })
        .collect()
}

/// One way, step by step, never back, no step much bigger than the others
/// would be on an even curve, and the last frame is where it rests.
fn assert_smooth(curve: &[f32], from: f32, to: f32, what: &str) {
    let dir = (to - from).signum();
    let moving: Vec<f32> = curve.windows(2).map(|w| (w[1] - w[0]) * dir).collect();
    assert!((curve[0] - from).abs() < 0.01, "{what}: starts at {from}: {curve:?}");
    assert!((curve[curve.len() - 1] - to).abs() < 0.01, "{what}: ends at {to}: {curve:?}");
    assert!(moving.iter().all(|&d| d > -0.01), "{what}: goes back: {curve:?}");
    // ease-in-out over 220 ms is 27 frames; its steepest step is under twice the average
    let steps = moving.iter().filter(|&&d| d > 0.01).count().max(1);
    let biggest = moving.iter().fold(0.0f32, |m, &d| m.max(d));
    assert!(biggest <= 2.5 * (to - from).abs() / steps as f32, "{what}: a jump of {biggest} in {steps} steps: {curve:?}");
}

#[test]
fn accordion_slides_without_a_jump() {
    let mut t = Test::open(DEEP_ACCORDION);
    settle(&mut t);
    let deep = t.by_id("deep");
    // open: from 0 to the height it rests at, with wrapped text and a section inside
    accordion::set_open(&mut t.ui, deep, true).unwrap();
    let deep_body = body(&t, "deep");
    let open = heights(&mut t, deep_body, 40);
    settle(&mut t);
    let full = t.rect_of(body(&t, "deep")).height;
    assert!(full > 90.0, "the body holds the text, a box and a section: {full}");
    assert_smooth(&open, 0.0, full, "open");
    // the section below follows it
    assert_eq!(t.rect_of(t.by_id("after")).y, t.rect_of(deep).y + t.rect_of(deep).height + 4.0);
    // shut
    accordion::set_open(&mut t.ui, deep, false).unwrap();
    let shut = heights(&mut t, deep_body, 40);
    assert_smooth(&shut, full, 0.0, "shut");
    // the section inside opens and shuts the same way
    accordion::set_open(&mut t.ui, deep, true).unwrap();
    settle(&mut t);
    let inner = t.by_id("inner");
    let inner_body = body(&t, "inner");
    let inner_full = t.rect_of(inner_body).height;
    accordion::set_open(&mut t.ui, inner, false).unwrap();
    assert_smooth(&heights(&mut t, inner_body, 40), inner_full, 0.0, "inner shut");
    accordion::set_open(&mut t.ui, inner, true).unwrap();
    assert_smooth(&heights(&mut t, inner_body, 40), 0.0, inner_full, "inner open");
    // shut half way, then open again: it turns where it is
    accordion::set_open(&mut t.ui, deep, false).unwrap();
    let half = heights(&mut t, deep_body, 14);
    let at = half[half.len() - 1];
    assert!(at > 0.0 && at < full, "{half:?}");
    accordion::set_open(&mut t.ui, deep, true).unwrap();
    let back = heights(&mut t, deep_body, 40);
    assert!((back[0] - at).abs() < 0.01, "turns from where it was: {at} then {back:?}");
    assert_smooth(&back, at, full, "open again");
}

/// The body's height and how far the next section is from the body's
/// bottom, frame by frame (1/120 s) from now.
fn frames(t: &mut Test, section: &str, next: &str, n: usize) -> Vec<(f32, f32)> {
    let (b, next) = (body(t, section), t.by_id(next));
    let start = t.ui.now();
    (0..n)
        .map(|i| {
            t.ui.set_time(start + i as f64 / 120.0);
            t.update();
            let (r, after) = (t.rect_of(b), t.rect_of(next));
            (r.height, after.y - (r.y + r.height))
        })
        .collect()
}

/// A real click on the header of a section (press and release, no wait).
fn press_header(t: &mut Test, section: &str) {
    let (x, y) = t.center_of(header(t, section));
    t.input(renderfi::Input::PointerMove { x, y });
    t.input(renderfi::Input::PointerDown { x, y, button: renderfi::PointerButton::Primary, mods: Modifiers::default() });
    t.input(renderfi::Input::PointerUp { x, y, button: renderfi::PointerButton::Primary });
}

/// Heights in one transition: one way, never back, no step bigger than
/// the steepest step of the curve at the full height allows.
fn assert_one_way(h: &[f32], max_step: f32, what: &str) {
    let dir = (h[h.len() - 1] - h[0]).signum();
    for w in h.windows(2) {
        let d = (w[1] - w[0]) * dir;
        assert!(d > -0.01, "{what}: goes back: {h:?}");
        assert!(d <= max_step, "{what}: a jump of {d} (at most {max_step}): {h:?}");
    }
}

/// The steepest step of a 220 ms ease-in-out slide over `full` px, at 120
/// frames a second (the curve is at most about 2 times as steep as a line).
fn max_step(full: f32) -> f32 {
    2.0 * full / (0.22 * 120.0) + 0.5
}

/// Shut or opened again at any point of its slide, the body turns where it
/// is, goes back one way, and takes the part of the time it had done (as
/// in CSS). The section below follows it in every frame.
#[test]
fn accordion_turns_back_at_any_point() {
    for opening in [true, false] {
        for went in [2, 6, 13, 20, 25] {
            let mut t = Test::open(DEEP_ACCORDION);
            let deep = t.by_id("deep");
            accordion::set_open(&mut t.ui, deep, true).unwrap();
            settle(&mut t);
            let full = t.rect_of(body(&t, "deep")).height;
            let gap = t.rect_of(t.by_id("after")).y - (t.rect_of(t.by_id("deep")).y + t.rect_of(t.by_id("deep")).height);
            let start = if opening { 0.0 } else { full };
            if opening {
                accordion::set_open(&mut t.ui, deep, false).unwrap();
                settle(&mut t);
            }
            let what = format!("opening {opening}, turned after {went} frames");
            accordion::set_open(&mut t.ui, deep, opening).unwrap();
            let go = frames(&mut t, "deep", "after", went + 1);
            let at = go[went].0;
            assert!(at > 0.0 && at < full, "{what}: {go:?}");
            accordion::set_open(&mut t.ui, deep, !opening).unwrap();
            let back = frames(&mut t, "deep", "after", 40);
            assert!((back[0].0 - at).abs() < 0.01, "{what}: turns where it is: {at} then {back:?}");
            let heights: Vec<f32> = go.iter().chain(&back[1..]).map(|f| f.0).collect();
            assert_one_way(&heights[..=went], max_step(full), &what);
            assert_one_way(&heights[went..], max_step(full), &what);
            assert!(go.iter().chain(&back).all(|f| (f.1 - gap).abs() < 0.01), "{what}: the next section follows: {back:?}");
            // back in the part of the full time (26.4 frames) that the way it went is of the whole
            let rests = back.iter().position(|f| (f.0 - start).abs() < 0.01).unwrap_or_else(|| panic!("{what}: never back: {back:?}"));
            let part = (at - start).abs() / full;
            assert!(rests as f32 <= (part * 26.4).ceil() + 1.0, "{what}: back in {rests} frames, {part} of the way: {back:?}");
        }
    }
}

/// Quick clicks on a header while it slides: every slide goes one way and
/// with no jump, the section below follows, and it rests open or shut as
/// the last click said.
#[test]
fn accordion_quick_clicks_stay_smooth() {
    for (i, gaps) in [[3usize, 3, 3, 3, 3, 3, 3], [1, 2, 1, 2, 1, 2, 1], [5, 9, 2, 14, 4, 7, 3]].iter().enumerate() {
        let mut t = Test::open(DEEP_ACCORDION);
        let deep = t.by_id("deep");
        accordion::set_open(&mut t.ui, deep, true).unwrap();
        settle(&mut t);
        let full = t.rect_of(body(&t, "deep")).height;
        let gap = t.rect_of(t.by_id("after")).y - (t.rect_of(deep).y + t.rect_of(deep).height);
        accordion::set_open(&mut t.ui, deep, false).unwrap();
        settle(&mut t);
        let mut slides: Vec<Vec<(f32, f32)>> = Vec::new();
        for (k, &n) in gaps.iter().enumerate() {
            press_header(&mut t, "deep");
            assert_eq!(accordion::is_open(&t.ui, deep), k % 2 == 0);
            // (the last frame of a slide is the first of the next)
            slides.push(frames(&mut t, "deep", "after", n + 1));
        }
        slides.push(frames(&mut t, "deep", "after", 40));
        let what = format!("clicks {i}: {gaps:?}");
        for (k, s) in slides.iter().enumerate() {
            let h: Vec<f32> = s.iter().map(|f| f.0).collect();
            assert_one_way(&h, max_step(full), &format!("{what}, slide {k}"));
            assert!(s.iter().all(|f| (f.1 - gap).abs() < 0.01), "{what}, slide {k}: the next section follows: {s:?}");
            if k > 0 {
                assert!((slides[k - 1].last().unwrap().0 - s[0].0).abs() < 0.01, "{what}: slide {k} starts where {} ended", k - 1);
            }
        }
        let rest = slides.last().unwrap().last().unwrap().0;
        assert_eq!(rest, if gaps.len() % 2 == 1 { full } else { 0.0 }, "{what}");
    }
}

/// Sections inside sections: a click on the inner one while the outer one
/// slides, and on the outer one while the inner one slides. Every body
/// moves one way per slide with no jump, and each ends at its size.
#[test]
fn nested_accordions_slide_without_a_jump() {
    let mut t = Test::open(DEEP_ACCORDION);
    let (deep, inner) = (t.by_id("deep"), t.by_id("inner"));
    accordion::set_open(&mut t.ui, deep, true).unwrap();
    settle(&mut t);
    let (full, inner_full) = (t.rect_of(body(&t, "deep")).height, t.rect_of(body(&t, "inner")).height);
    accordion::set_open(&mut t.ui, deep, false).unwrap();
    settle(&mut t);
    let (outer_body, inner_body) = (body(&t, "deep"), body(&t, "inner"));
    let sample = |t: &mut Test, n: usize| -> Vec<(f32, f32)> {
        let start = t.ui.now();
        (0..n)
            .map(|i| {
                t.ui.set_time(start + i as f64 / 120.0);
                t.update();
                (t.rect_of(outer_body).height, t.rect_of(inner_body).height)
            })
            .collect()
    };
    let check = |s: &[(f32, f32)], what: &str| {
        assert_one_way(&s.iter().map(|f| f.0).collect::<Vec<_>>(), max_step(full), &format!("{what}: outer"));
        assert_one_way(&s.iter().map(|f| f.1).collect::<Vec<_>>(), max_step(inner_full), &format!("{what}: inner"));
    };
    // the outer one opens; the inner one shuts half way through
    accordion::set_open(&mut t.ui, deep, true).unwrap();
    let a = sample(&mut t, 13);
    check(&a, "outer opens");
    accordion::set_open(&mut t.ui, inner, false).unwrap();
    let b = sample(&mut t, 40);
    assert!((b[0].0 - a[12].0).abs() < 0.01 && (b[0].1 - a[12].1).abs() < 0.01, "{a:?} then {b:?}");
    let outer: Vec<f32> = b.iter().map(|f| f.0).collect();
    // (the outer body follows its content as it shrinks: no step is a jump)
    for w in outer.windows(2) {
        assert!((w[1] - w[0]).abs() <= max_step(full), "outer: a jump: {outer:?}");
    }
    assert!(b.iter().map(|f| f.1).collect::<Vec<_>>().windows(2).all(|w| w[1] <= w[0] + 0.01), "inner shuts: {b:?}");
    settle(&mut t);
    let shut_inner = t.rect_of(outer_body).height;
    assert!((shut_inner - (full - inner_full)).abs() < 0.01, "the outer body without the inner one: {shut_inner}");
    assert_eq!(t.rect_of(inner_body).height, 0.0);
    // the inner one opens; the outer one shuts while it slides
    accordion::set_open(&mut t.ui, inner, true).unwrap();
    let c = sample(&mut t, 10);
    accordion::set_open(&mut t.ui, deep, false).unwrap();
    let d = sample(&mut t, 40);
    assert!((d[0].0 - c[9].0).abs() < 0.01, "{c:?} then {d:?}");
    assert_one_way(&d.iter().map(|f| f.0).collect::<Vec<_>>(), max_step(full), "outer shuts");
    assert_eq!(d[39].0, 0.0);
    settle(&mut t);
    assert_eq!(t.rect_of(inner_body).height, inner_full, "the inner one is open inside");
}

#[test]
fn accordion_one_or_many_open() {
    let mut t = Test::open(ACCORDION);
    // one at a time: opening Material shuts Transform
    t.click(t.center_of(header(&t, "s2")));
    assert!(accordion::is_open(&t.ui, t.by_id("s2")) && !accordion::is_open(&t.ui, t.by_id("s1")));
    settle(&mut t);
    assert!(t.rect_of(body(&t, "s2")).height >= 60.0);
    assert_eq!(t.rect_of(body(&t, "s1")).height, 0.0);
    // multiple: both stay
    t.click(t.center_of(header(&t, "m1")));
    t.click(t.center_of(header(&t, "m1")));
    assert!(accordion::is_open(&t.ui, t.by_id("m1")) && accordion::is_open(&t.ui, t.by_id("m2")));
    // from code
    let m2 = t.by_id("m2");
    accordion::set_open(&mut t.ui, m2, false).unwrap();
    assert!(!accordion::is_open(&t.ui, t.by_id("m2")));
}

#[test]
fn accordion_keys() {
    let mut t = Test::open(ACCORDION);
    t.ui.focus(Some(header(&t, "s1")));
    t.key(Key::Down);
    assert_eq!(focused(&t), Some(header(&t, "s2")));
    t.key(Key::End);
    assert_eq!(focused(&t), Some(header(&t, "s3")));
    assert_eq!(Test::names(&t.key(Key::Enter)), ["section/change"]);
    assert!(accordion::is_open(&t.ui, t.by_id("s3")));
    t.key(Key::Char(' '));
    assert!(!accordion::is_open(&t.ui, t.by_id("s3")));
    t.key(Key::Home);
    assert_eq!(focused(&t), Some(header(&t, "s1")));
}

// ---- radio and segmented -------------------------------------------------------

const CHOICE: &str = r##"
<box style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start">
  <input id="before" style="width: 100; height: 20"/>
  <radio-group id="group" value="b" on-change="pick">
    <radio id="ra" value="a">Alpha</radio>
    <radio id="rb" value="b">Beta</radio>
    <radio id="rc" value="c" disabled>Gamma</radio>
    <box style="flex-direction: row"><radio id="rd">Delta</radio></box>
  </radio-group>
  <segmented id="seg" value="grid" on-change="view">
    <segment id="list" value="list"><text>List</text></segment>
    <segment id="grid" value="grid"><text>Grid</text></segment>
    <segment id="cols" value="columns"><text>Columns</text></segment>
  </segmented>
  <radio id="alone" on-change="alone">Alone</radio>
</box>"##;

#[test]
fn radio_groups_choose_by_click_and_arrows() {
    let mut t = Test::open(CHOICE);
    let (group, ra, rb, rd) = (t.by_id("group"), t.by_id("ra"), t.by_id("rb"), t.by_id("rd"));
    assert!(flag(&t, rb, "checked") && !flag(&t, ra, "checked"));
    // Tab stops at the chosen radio only
    t.ui.focus(Some(t.by_id("before")));
    t.key(Key::Tab);
    assert_eq!(focused(&t), Some(rb));
    t.key(Key::Tab);
    assert_eq!(focused(&t), Some(t.by_id("grid")), "on to the segmented control");
    // a click chooses and sends the group's change
    let acts = t.click(t.at("ra"));
    assert_eq!(Test::names(&acts), ["pick/change"]);
    assert_eq!(acts[0].node, group);
    assert_eq!(radio::value(&t.ui, group), "a");
    assert!(flag(&t, ra, "checked") && !flag(&t, rb, "checked"));
    // arrows choose the next, skip disabled ones, find radios in rows, wrap
    t.key(Key::Down);
    assert_eq!((radio::value(&t.ui, group), focused(&t)), ("b".to_string(), Some(rb)));
    assert_eq!(Test::names(&t.key(Key::Right)), ["pick/change"]);
    assert_eq!(radio::value(&t.ui, group), "Delta", "no value: its text; Gamma is disabled");
    assert_eq!(focused(&t), Some(rd));
    t.key(Key::Down);
    assert_eq!(radio::value(&t.ui, group), "a", "wraps");
    t.key(Key::Up);
    assert_eq!(radio::value(&t.ui, group), "Delta");
    // from code: no action
    radio::set_value(&mut t.ui, group, "b").unwrap();
    assert!(flag(&t, rb, "checked"));
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("radiogroup ") && dump.contains("radio \"Beta\"") && dump.contains("checked") && dump.contains("radio \"Alpha\"") && dump.contains("unchecked"), "{dump}");
}

#[test]
fn a_radio_alone_checks_itself() {
    let mut t = Test::open(CHOICE);
    let alone = t.by_id("alone");
    assert_eq!(Test::names(&t.click(t.at("alone"))), ["alone/change"]);
    assert!(flag(&t, alone, "checked"));
    assert!(t.click(t.at("alone")).is_empty(), "a click does not uncheck it");
}

#[test]
fn segmented_control_and_its_thumb() {
    let mut t = Test::open(CHOICE);
    let seg = t.by_id("seg");
    let thumb = children(&t.ui, seg)[0];
    settle(&mut t);
    let (tr, gr) = (t.rect_of(thumb), t.rect_of(t.by_id("grid")));
    assert_eq!((tr.x, tr.width), (gr.x, gr.width), "the thumb covers the chosen segment");
    let acts = t.click(t.at("cols"));
    assert_eq!(Test::names(&acts), ["view/change"]);
    assert_eq!(radio::value(&t.ui, seg), "columns");
    // the thumb slides: halfway between, then there
    let now = t.ui.now();
    t.ui.set_time(now + 0.09);
    t.update();
    let mid = t.rect_of(thumb).x;
    let cr = t.rect_of(t.by_id("cols"));
    assert!(mid > gr.x && mid < cr.x, "{mid}");
    settle(&mut t);
    assert_eq!((t.rect_of(thumb).x, t.rect_of(thumb).width), (cr.x, cr.width));
    t.key(Key::Left);
    assert_eq!(radio::value(&t.ui, seg), "grid");
    assert_eq!(radio::items(&t.ui, seg).len(), 3);
}

/// The lens of a segmented control (as the selection of an iOS 26 tab
/// bar): a press lifts the thumb and moves it to the pressed segment; a
/// drag along the control holds it under the pointer, with the segment
/// under it marked; the release chooses the segment under it and the thumb
/// settles there. A move to the right gives the class `forward`, one to
/// the left `backward`. With a finger the same.
#[test]
fn a_press_lifts_the_thumb_and_a_drag_moves_it() {
    let mut t = Test::open(CHOICE);
    let seg = t.by_id("seg");
    let thumb = children(&t.ui, seg)[0];
    let (list, grid, cols) = (t.by_id("list"), t.by_id("grid"), t.by_id("cols"));
    settle(&mut t);
    // a press on List: the thumb lifts and goes there; nothing is chosen yet
    assert!(t.mouse_down(t.at("list")).iter().all(|a| a.event != "change"));
    settle(&mut t);
    assert!(t.ui.has_class(thumb, "lifted") && !t.ui.has_class(thumb, "dragging"));
    assert!(t.ui.has_class(thumb, "backward"), "it went left");
    assert!(t.ui.has_class(list, "lensed"));
    assert_eq!(span(&t, thumb), span(&t, list));
    assert_eq!(radio::value(&t.ui, seg), "grid");
    // a drag to the right: the thumb follows the pointer, wider between
    // List and Columns, and the segment under its middle is marked
    let (lx, y) = t.at("list");
    let (cx, _) = t.at("cols");
    let mid = (lx + cx) / 2.0;
    t.send(renderfi::Input::PointerMove { x: lx + 8.0, y });
    t.send(renderfi::Input::PointerMove { x: mid, y });
    t.update();
    assert!(t.ui.has_class(thumb, "dragging") && t.ui.has_class(thumb, "lifted"));
    assert!(t.ui.has_class(thumb, "forward"), "it went right");
    let now = t.ui.now();
    t.ui.set_time(now + 0.5);
    t.update();
    let (x, w) = span(&t, thumb);
    assert!((x + w / 2.0 - mid).abs() < 1.0, "its middle is under the pointer: {x} + {w}/2, {mid}");
    assert!(t.ui.has_class(grid, "lensed") && !t.ui.has_class(list, "lensed"));
    // on to Columns and let go: Columns is chosen, the thumb settles on it
    t.send(renderfi::Input::PointerMove { x: cx, y });
    let acts = t.mouse_up((cx, y));
    assert_eq!(Test::names(&acts).iter().filter(|n| n.as_str() == "view/change").count(), 1, "{:?}", Test::names(&acts));
    assert_eq!(radio::value(&t.ui, seg), "columns");
    settle(&mut t);
    assert!(!t.ui.has_class(thumb, "lifted") && !t.ui.has_class(thumb, "dragging"));
    assert!(!t.ui.has_class(cols, "lensed"));
    assert_eq!(span(&t, thumb), span(&t, cols));
    // a finger drags it back to List
    let acts = t.touch_drag_steps(t.at("cols"), t.at("list"), 6);
    assert!(Test::names(&acts).contains(&"view/change".to_string()), "{:?}", Test::names(&acts));
    assert_eq!(radio::value(&t.ui, seg), "list");
    settle(&mut t);
    assert_eq!(span(&t, thumb), span(&t, list));
}

/// The indicator of tabs moves with its `left` and `right`: the edge in
/// front leads, so with a shorter transition on it the indicator gets
/// longer as it moves, then settles over the new tab.
#[test]
fn the_tab_indicator_stretches_toward_where_it_goes() {
    let css = "tab-indicator { transition: left 400ms linear, right 400ms linear }
               tab-indicator.forward { transition: left 400ms linear, right 100ms linear }";
    let mut t = Test::open(&TABS.replace("<tabs", &format!("<style>{css}</style><tabs")));
    let tabs_node = t.by_id("tabs");
    settle(&mut t);
    let list = children(&t.ui, children(&t.ui, tabs_node)[0])[1];
    let kids = children(&t.ui, list).to_vec();
    let (ind, buttons) = kids.split_last().unwrap();
    let rest = span(&t, *ind);
    assert_eq!(rest, span(&t, buttons[0]));
    t.click(t.center_of(buttons[2]));
    t.update();
    let now = t.ui.now();
    t.ui.set_time(now + 0.15);
    t.update();
    assert!(t.ui.has_class(*ind, "forward"));
    let (x, w) = span(&t, *ind);
    let (bx, bw) = span(&t, buttons[2]);
    assert!(w > rest.1 + 10.0, "longer while it moves: {w}");
    assert!((x + w - (bx + bw)).abs() < 0.5, "the front edge is there first");
    settle(&mut t);
    assert_eq!(span(&t, *ind), (bx, bw));
}

/// (x, width) of a node.
fn span(t: &Test, node: NodeId) -> (f32, f32) {
    let r = t.rect_of(node);
    (r.x, r.width)
}

#[test]
fn indicators_show_at_their_place_in_the_first_frame() {
    // no settle: this is the first frame, and the thumb is on the chosen
    // segment (the second one), not on its way there from the left edge
    let mut t = Test::open(CHOICE);
    let (seg, grid, cols) = (t.by_id("seg"), t.by_id("grid"), t.by_id("cols"));
    let thumb = children(&t.ui, seg)[0];
    assert_eq!(span(&t, thumb), span(&t, grid), "the first frame");
    assert!(!t.ui.is_animating(), "nothing slides or fades: {:?}", t.ui.animations());
    // an indicator at rest costs nothing: the widgets have no change to
    // report, so the app does not update again
    assert!(!t.app.frame(&mut t.ui), "the widgets are at rest");
    // a later change glides
    radio::set_value(&mut t.ui, seg, "columns").unwrap();
    t.update();
    let now = t.ui.now();
    t.ui.set_time(now + 0.09);
    t.update();
    let mid = t.rect_of(thumb).x;
    assert!(mid > t.rect_of(grid).x && mid < t.rect_of(cols).x, "{mid}");
    settle(&mut t);
    assert_eq!(span(&t, thumb), span(&t, cols));
    // no value: no thumb. The next value shows at once: there is no place it could come from
    radio::set_value(&mut t.ui, seg, "").unwrap();
    settle(&mut t);
    assert!(!shown(&t, thumb));
    radio::set_value(&mut t.ui, seg, "list").unwrap();
    t.update();
    assert_eq!(span(&t, thumb), span(&t, t.by_id("list")), "shown again: in place");
    assert!(t.ui.animations().iter().all(|a| a.node != thumb), "the thumb does not move: {:?}", t.ui.animations());
}

#[test]
fn an_indicator_that_was_hidden_shows_at_its_new_place() {
    let mut t = Test::open(
        r##"<box id="page" style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start">
          <segmented id="seg" value="a"><segment id="a" value="a"><text>One</text></segment><segment id="b" value="b"><text>Two</text></segment></segmented>
          <tabs id="tabs" active="1" style="width: 300; height: 80"><tab title="First"/><tab title="Second"/><tab title="Third"/></tabs>
        </box>"##,
    );
    let (page, seg, tabs_node) = (t.by_id("page"), t.by_id("seg"), t.by_id("tabs"));
    let thumb = children(&t.ui, seg)[0];
    let (_, buttons, ind) = tab_parts(&t, "tabs");
    // the tab indicator too: on the active tab in the first frame
    assert_eq!(span(&t, ind), span(&t, buttons[1]));
    assert!(!t.ui.is_animating(), "{:?}", t.ui.animations());
    // a later change glides
    tabs::set_active(&mut t.ui, tabs_node, 2).unwrap();
    t.update();
    let now = t.ui.now();
    t.ui.set_time(now + 0.1);
    t.update();
    let mid = t.rect_of(ind).x;
    assert!(mid > t.rect_of(buttons[1]).x && mid < t.rect_of(buttons[2]).x, "{mid}");
    settle(&mut t);
    // the page hides (a demo that is not open), the values change, it shows again
    t.ui.set_style(page, "display: none").unwrap();
    t.update();
    radio::set_value(&mut t.ui, seg, "b").unwrap();
    tabs::set_active(&mut t.ui, tabs_node, 0).unwrap();
    t.update();
    t.ui.set_style(page, "display: flex").unwrap();
    t.update();
    assert_eq!(span(&t, thumb), span(&t, t.by_id("b")), "the thumb is there at once");
    assert_eq!(span(&t, ind), span(&t, buttons[0]), "the tab indicator too");
    assert!(t.ui.animations().iter().all(|a| a.node != thumb && a.node != ind), "the indicators do not move: {:?}", t.ui.animations());
}

// ---- progress and spinner --------------------------------------------------------

#[test]
fn progress_values() {
    let mut t = Test::open(
        r##"<box style="flex-direction: column; padding: 10; gap: 8; width: 200">
          <progress id="p" value="0.25"/><progress id="q" value="30" max="60"/><progress id="busy" indeterminate/><spinner id="spin"/>
        </box>"##,
    );
    let (p, q, busy) = (t.by_id("p"), t.by_id("q"), t.by_id("busy"));
    settle(&mut t);
    let fill = |t: &Test, n| t.rect_of(children(&t.ui, n)[0]);
    assert_eq!(fill(&t, p).width, 45.0, "a quarter of 180");
    assert_eq!(fill(&t, q).width, 90.0, "30 of 60");
    assert_eq!(progress::fraction(&t.ui, q), 0.5);
    progress::set_value(&mut t.ui, p, 2.0).unwrap();
    settle(&mut t);
    assert_eq!(fill(&t, p).width, 180.0, "kept inside the bar");
    assert_eq!(t.ui.get(p, "value-text"), Ok(Value::from("100%")));
    // indeterminate: the fill runs along the bar
    assert!(t.ui.has_class(busy, "indeterminate"));
    let x0 = fill(&t, busy).x;
    let now = t.ui.now();
    t.ui.set_time(now + 0.4);
    t.update();
    assert_ne!(fill(&t, busy).x, x0, "it moves");
    assert!(t.ui.is_animating());
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("progressbar value=\"100%\"") && dump.contains("progressbar \"Busy\""), "{dump}");
    assert_eq!(t.ui.get(t.by_id("spin"), "src"), Ok(Value::from("rf-spinner")));
}

// ---- breadcrumbs --------------------------------------------------------------

const CRUMBS: &str = r##"
<box style="flex-direction: column; padding: 10; align-items: flex-start">
  <breadcrumbs id="path" style="width: 600">
    <crumb id="c0" on-click="go" value="/">Home</crumb>
    <crumb id="c1" on-click="go" value="/projects">Projects</crumb>
    <crumb id="c2" on-click="go" value="/projects/renderfi">renderfi</crumb>
    <crumb id="c3" on-click="go" value="/projects/renderfi/crates">crates</crumb>
    <crumb id="c4">widgets.css</crumb>
  </breadcrumbs>
</box>"##;

#[test]
fn breadcrumbs_click_and_collapse() {
    let mut t = Test::open(CRUMBS);
    let path = t.by_id("path");
    let kids = children(&t.ui, path).to_vec();
    // c0, the more button with its separator, then separator and crumb pairs
    assert_eq!(kids.len(), 3 + 2 * 4);
    assert_eq!((kids[0], kids[4], kids[10]), (t.by_id("c0"), t.by_id("c1"), t.by_id("c4")));
    let more = kids[2];
    assert!(!shown(&t, more) && !shown(&t, kids[1]));
    assert!(t.ui.has_class(t.by_id("c4"), "current"));
    assert_eq!(breadcrumbs::crumbs(&t.ui, path).len(), 5);
    let acts = t.click(t.at("c2"));
    assert_eq!(Test::names(&acts), ["go/click"]);
    // narrow: the crumbs after the first collapse into the … menu
    t.ui.set(path, "width", 220.0).unwrap();
    t.update();
    assert!(shown(&t, more));
    let hidden: Vec<&str> = ["c0", "c1", "c2", "c3", "c4"].into_iter().filter(|id| !shown(&t, t.by_id(id))).collect();
    assert_eq!(hidden[0], "c1", "the first one after Home goes first: {hidden:?}");
    assert!(shown(&t, t.by_id("c0")) && shown(&t, t.by_id("c4")), "the ends stay");
    let last = t.rect_of(t.by_id("c4"));
    assert!(last.x + last.width <= t.rect_of(path).x + 220.0 + 0.5, "it fits");
    t.click(t.center_of(more));
    let texts = t.row_texts();
    assert_eq!(texts[0], "Projects");
    let rows = t.rows();
    let acts = t.click(t.center_of(rows[0]));
    assert_eq!(Test::names(&acts), ["go/click"]);
    assert_eq!(acts[0].node, t.by_id("c1"));
    // keys: Enter clicks the focused crumb, Left/Right move along the path
    t.ui.set(path, "width", 600.0).unwrap();
    t.update();
    assert!(!shown(&t, more));
    t.ui.focus(Some(t.by_id("c1")));
    t.key(Key::Right);
    assert_eq!(focused(&t), Some(t.by_id("c2")));
    assert_eq!(Test::names(&t.key(Key::Enter)), ["go/click"]);
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("navigation ") && dump.contains("link \"Home\""), "{dump}");
}

// ---- search and password fields -----------------------------------------------

const FIELDS: &str = r##"
<box style="flex-direction: column; padding: 10; gap: 8; width: 300">
  <search-field id="find" placeholder="Search…" delay="0.3" on-change="find" on-submit="find.go"/>
  <password-field id="pw" placeholder="Password" text="secret" on-change="pw" on-submit="login"/>
</box>"##;

fn input_of(t: &Test, id: &str) -> NodeId {
    let field = t.by_id(id);
    // the input child: only inputs have `password`
    children(&t.ui, field).iter().copied().find(|&c| t.ui.get(c, "password").is_ok()).unwrap()
}

#[test]
fn search_field_debounces() {
    let mut t = Test::open(FIELDS);
    let find = t.by_id("find");
    let clear = children(&t.ui, find)[2];
    assert!(!shown(&t, clear));
    t.click(t.at("find"));
    assert_eq!(t.ui.editing(), Some(input_of(&t, "find")), "a click on the field types in it");
    // typing sends nothing until the pause is over
    assert!(t.input(renderfi::Input::Text("cu".into())).is_empty());
    t.ui.set_time(0.2);
    assert!(t.input(renderfi::Input::Text("be".into())).is_empty());
    assert_eq!(search::text(&t.ui, find), "cube", "the value follows every edit");
    assert!(shown(&t, clear));
    assert_eq!(t.app.wake_at(), Some(0.5));
    t.ui.set_time(0.45);
    t.update();
    assert!(t.app.take_actions().is_empty(), "0.25 s after the last key: still waiting");
    t.ui.set_time(0.5);
    t.update();
    let acts = t.app.take_actions();
    assert_eq!(Test::names(&acts), ["find/change"]);
    assert_eq!(acts[0].node, find);
    assert_eq!(t.app.wake_at(), None);
    // Enter sends a waiting change at once, then submit
    t.input(renderfi::Input::Text("s".into()));
    assert_eq!(Test::names(&t.key(Key::Enter)), ["find/change", "find.go/submit"]);
    // the clear button empties it and sends the change at once
    let acts = t.click(t.center_of(clear));
    assert_eq!(Test::names(&acts), ["find/change"]);
    assert_eq!(search::text(&t.ui, find), "");
    assert!(!shown(&t, clear));
    assert_eq!(t.ui.editing(), Some(input_of(&t, "find")), "typing goes on");
    // from code: no action
    search::set_text(&mut t.ui, find, "lamp").unwrap();
    assert_eq!(t.ui.get(input_of(&t, "find"), "text"), Ok(Value::from("lamp")));
    assert!(t.ui.dump_accessibility().contains("searchbox \"Search…\" value=\"lamp\""), "{}", t.ui.dump_accessibility());
}

#[test]
fn password_field_masks() {
    let mut t = Test::open(FIELDS);
    let pw = t.by_id("pw");
    let input = input_of(&t, "pw");
    let toggle = children(&t.ui, pw)[1];
    assert_eq!(t.ui.get(input, "text"), Ok(Value::from("secret")));
    assert!(flag(&t, input, "password"), "dots");
    t.click(t.center_of(input));
    t.key_with(Key::Char('a'), Modifiers { ctrl: true, ..Default::default() });
    assert_eq!(t.ui.selected_text(), None, "a password is not copied");
    assert!(t.ui.dump_accessibility().contains("value=\"\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\""));
    // every edit sends a change
    assert_eq!(Test::names(&t.input(renderfi::Input::Text("hunter2".into()))), ["pw/change"]);
    assert_eq!(password::text(&t.ui, pw), "hunter2");
    assert_eq!(Test::names(&t.key(Key::Enter)), ["login/submit"]);
    // the eye shows the text; typing goes on in the field
    t.click(t.center_of(toggle));
    assert!(!flag(&t, input, "password") && flag(&t, toggle, "checked"));
    assert_eq!(t.ui.editing(), Some(input));
    assert!(t.ui.dump_accessibility().contains("button \"Hide password\""));
    // Space on the focused eye hides it again
    t.ui.focus(Some(toggle));
    t.key(Key::Char(' '));
    assert!(flag(&t, input, "password"));
    password::set_revealed(&mut t.ui, pw, true).unwrap();
    assert!(!flag(&t, input, "password"));
}
