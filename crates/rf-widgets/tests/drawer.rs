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

/// A push drawer with text that wraps and many controls, at the start
/// (`first`) or the end of a row or column (`flow`).
fn push_page(side: &str, first: bool, flow: &str) -> String {
    let size = if matches!(side, "top" | "bottom") { "height: 160" } else { "width: 200" };
    let drawer = format!(
        r#"<drawer id="push" mode="push" side="{side}" style="{size}">
      <text id="words">A long line of words that wraps in the drawer, so a drawer that gets narrower moves its words. More words, so that it wraps in a wide drawer at the top or the bottom too.</text>
      {}
    </drawer>"#,
        (0..30).map(|i| format!(r#"<button id="b{i}" style="height: 2"/>"#)).collect::<String>()
    );
    let content = r#"<box id="page" style="flex-grow: 1; min-width: 0; min-height: 0"><text id="body">The page next to the drawer.</text></box>"#;
    let (a, b) = if first { (drawer.as_str(), content) } else { (content, drawer.as_str()) };
    format!(r#"<box id="root" style="width: 100%; height: 100%; flex-direction: column"><box id="row" style="{flow}; flex-grow: 1; overflow: hidden">{a}{b}</box></box>"#)
}

/// Lay out and let the widgets look (as `Test::frame` does), and count
/// the nodes laid out.
fn frame_counted(t: &mut Test) -> usize {
    let mut laid_out = 0;
    for _ in 0..8 {
        laid_out += t.ui.update(common::W, common::H).laid_out;
        if !t.app.frame(&mut t.ui) {
            break;
        }
    }
    laid_out + t.ui.update(common::W, common::H).laid_out
}

/// Open and close a push drawer frame by frame. Its words keep their
/// layout (the same lines and glyphs, the same place in the drawer) in
/// every frame, the drawer keeps its size, the page next to it moves
/// aside, and no frame lays out the drawer's subtree again.
fn slide(side: &str, first: bool, flow: &str) {
    let mut t = Test::open(&push_page(side, first, flow));
    let (push, words, page, row) = (t.by_id("push"), t.by_id("words"), t.by_id("page"), t.by_id("row"));
    let horizontal = matches!(side, "left" | "right");
    let along = |r: renderfi::Rect| if horizontal { r.width } else { r.height };
    let full = along(t.rect_of(row));
    // the layout at rest, open
    t.app.set_drawer_open(&mut t.ui, push, true).unwrap();
    t.update();
    t.ui.set_time(t.ui.now() + 1.0);
    t.update();
    let size = along(t.rect_of(push));
    assert!(size > 100.0, "{side}: {size}");
    let rest = t.ui.layout(words).unwrap().text.clone().unwrap();
    assert!(rest.lines.len() > 1, "the words wrap");
    let offset = |t: &Test| {
        let (d, w) = (t.rect_of(push), t.rect_of(words));
        // (to a hundredth: the drawer's place is a float far from 0)
        let r = |v: f32| (v * 100.0).round() / 100.0;
        (r(w.x - d.x), r(w.y - d.y), w.width, w.height)
    };
    let at_rest = offset(&t);
    assert_eq!(along(t.rect_of(page)), full - size, "{side}: the page made room");
    t.ui.set(push, "open", false).unwrap();
    t.update();
    t.ui.set_time(t.ui.now() + 1.0);
    t.update();
    assert_eq!(along(t.rect_of(page)), full, "{side}: closed");

    for open in [true, false] {
        if open {
            t.app.set_drawer_open(&mut t.ui, push, true).unwrap();
        } else {
            t.ui.set(push, "open", false).unwrap();
        }
        let mut room = Vec::new();
        for k in 0..12 {
            let laid_out = frame_counted(&mut t);
            if k > 0 {
                assert!(laid_out < 12, "{side} open={open} frame {k}: {laid_out} nodes laid out (the drawer has 32 children)");
            }
            if !open && !t.ui.has_class(push, "closing") {
                break; // (closed)
            }
            assert_eq!(along(t.rect_of(push)), size, "{side} open={open} frame {k}: the drawer keeps its size");
            assert_eq!(offset(&t), at_rest, "{side} open={open} frame {k}: the words stay where they are in the drawer");
            assert_eq!(**t.ui.layout(words).unwrap().text.as_ref().unwrap(), *rest, "{side} open={open} frame {k}: the same lines and glyphs");
            room.push(along(t.rect_of(page)));
            t.ui.set_time(t.ui.now() + 0.02);
        }
        assert!(room.len() >= 8, "{side}: the slide takes frames: {room:?}");
        let (start, end) = (room[0], *room.last().unwrap());
        if open {
            assert!(start > full - size * 0.2 && end < full - size * 0.8, "{side}: the page moves aside: {room:?}");
            assert!(room.windows(2).all(|w| w[1] <= w[0]), "{side}: {room:?}");
        } else {
            assert!(start < full - size * 0.8 && end > full - size * 0.2, "{side}: the page gets its room back: {room:?}");
            assert!(room.windows(2).all(|w| w[1] >= w[0]), "{side}: {room:?}");
        }
        t.ui.set_time(t.ui.now() + 1.0);
        t.update();
        let want = if open { full - size } else { full };
        assert_eq!(along(t.rect_of(page)), want, "{side} open={open}: where the page ends");
    }
}

#[test]
fn a_push_drawer_keeps_its_layout_while_it_slides() {
    slide("left", true, "flex-direction: row");
    slide("right", false, "flex-direction: row");
    slide("top", true, "flex-direction: column");
    slide("bottom", false, "flex-direction: column");
}

#[test]
fn a_push_drawer_in_a_right_to_left_row_slides_from_the_edge_it_lies_at() {
    // the first child of a right-to-left row lies at the right
    slide("left", true, "flex-direction: row; direction: rtl");
    let mut t = Test::open(&push_page("left", true, "flex-direction: row; direction: rtl"));
    let push = t.by_id("push");
    open(&mut t, "push");
    assert!(t.ui.has_class(push, "edge-right"));
    settle(&mut t);
    assert_eq!(t.rect_of(push).x + t.rect_of(push).width, common::W);
}

#[test]
fn reduced_motion_opens_a_push_drawer_at_once() {
    let mut t = Test::open(&push_page("left", true, "flex-direction: row"));
    t.ui.set_reduced_motion(true);
    let (push, page) = (t.by_id("push"), t.by_id("page"));
    open(&mut t, "push");
    assert_eq!(t.rect_of(push).x, 0.0);
    assert_eq!(t.rect_of(page).width, common::W - 200.0);
}

#[test]
fn an_overlay_drawer_still_slides_with_a_transform() {
    let mut t = Test::open(PAGE);
    let sheet = t.by_id("sheet");
    open(&mut t, "sheet");
    let r = t.rect_of(sheet);
    assert_eq!((r.y + r.height, r.height), (common::H, 150.0), "its layout is at rest at once");
    let y = t.ui.screen_rect(sheet).unwrap().y;
    assert!(y > r.y, "drawn lower: it slides up ({y} > {})", r.y);
    assert!(!t.ui.has_class(sheet, "edge-bottom"), "only a push drawer is measured");
}
