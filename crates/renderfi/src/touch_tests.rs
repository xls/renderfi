//! Fingers and pens (touch.rs): scroll by drag, fling, tap, long press,
//! hover, two fingers, focus and `touch-action`. Headless: times come
//! from `set_time`.

use crate::*;
use rf_markup::state;

const W: f32 = 300.0;
const H: f32 = 300.0;

fn ui_of(markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(W, H);
    ui
}

/// A 100 x 100 list at (0, 0) with 20 rows of 30 px; each row is a button
/// (`on-click="row"`). `css` goes on each row.
fn list(css: &str) -> (Ui, NodeId) {
    let rows: String = (0..20).map(|i| format!(r#"<box id="r{i}" on-click="row" on-hover="hover" style="height: 30; flex-shrink: 0; {css}"/>"#)).collect();
    let ui = ui_of(&format!(r#"<box><box id="list" style="flex-direction: column; width: 100; height: 100; overflow: scroll">{rows}</box></box>"#));
    let l = ui.find("list").unwrap();
    (ui, l)
}

fn finger(ui: &mut Ui, t: f64, phase: PointerPhase, id: u32, x: f32, y: f32) -> Vec<Action> {
    ui.set_time(t);
    ui.input(Input::Pointer(PointerEvent { phase, x, y, kind: PointerKind::Touch, id, ..Default::default() }))
}

/// One finger down at (x, y0), moved to y1 in `steps` moves 10 ms apart,
/// then up 10 ms later. Returns the actions and the time of the lift.
fn drag(ui: &mut Ui, t0: f64, x: f32, y0: f32, y1: f32, steps: usize) -> (Vec<Action>, f64) {
    let mut acts = finger(ui, t0, PointerPhase::Down, 1, x, y0);
    let mut t = t0;
    for i in 1..=steps {
        t += 0.01;
        acts.extend(finger(ui, t, PointerPhase::Move, 1, x, y0 + (y1 - y0) * i as f32 / steps as f32));
    }
    t += 0.01;
    acts.extend(finger(ui, t, PointerPhase::Up, 1, x, y1));
    (acts, t)
}

fn events(acts: &[Action], name: &str) -> Vec<&'static str> {
    acts.iter().filter(|a| &*a.name == name).map(|a| a.event).collect()
}

fn has(ui: &Ui, n: NodeId, bit: u32) -> bool {
    ui.input.states.get(&n).is_some_and(|s| s & bit != 0)
}

fn at(ui: &mut Ui, t: f64, node: NodeId) -> f32 {
    ui.set_time(t);
    ui.update(W, H);
    ui.scroll_offset(node).1
}

#[test]
fn a_finger_drag_scrolls_a_list_and_is_not_a_click() {
    let (mut ui, l) = list("");
    let r1 = ui.find("r1").unwrap();
    finger(&mut ui, 0.0, PointerPhase::Down, 1, 50.0, 40.0);
    assert!(has(&ui, r1, state::ACTIVE), ":active while the finger is down");
    // 8 px: within the slop, nothing scrolls yet
    finger(&mut ui, 0.01, PointerPhase::Move, 1, 50.0, 32.0);
    assert_eq!(ui.scroll_offset(l).1, 0.0, "a small move is still a tap");
    // past the slop: the content follows the finger
    let a = finger(&mut ui, 0.02, PointerPhase::Move, 1, 50.0, 20.0);
    assert!(events(&a, "row").iter().all(|e| *e != "click"));
    assert!(!has(&ui, r1, state::ACTIVE), "the press became a scroll: nothing looks pressed");
    finger(&mut ui, 0.03, PointerPhase::Move, 1, 50.0, 10.0);
    assert_eq!(ui.scroll_offset(l).1, 20.0, "the content moved with the finger (40 to 10), less the slop");
    let a = finger(&mut ui, 0.04, PointerPhase::Up, 1, 50.0, 10.0);
    assert!(!events(&a, "row").contains(&"click"), "a scroll is not a click: {a:?}");
    // the mouse does not drag a plain scroll container
    let mut ui2 = list("").0;
    ui2.input(Input::PointerDown { x: 50.0, y: 40.0, button: PointerButton::Primary, mods: Modifiers::default() });
    ui2.input(Input::PointerMove { x: 50.0, y: 10.0 });
    assert_eq!(ui2.scroll_offset(l).1, 0.0, "a mouse drag does not scroll (only scroll-drag: mouse)");
}

#[test]
fn a_quick_flick_flings_on_and_a_touch_stops_it() {
    let (mut ui, l) = list("");
    let (_, t) = drag(&mut ui, 0.0, 50.0, 90.0, 30.0, 6);
    let lifted = ui.scroll_offset(l).1;
    assert_eq!(lifted, 50.0, "60 px, less the slop");
    assert!(ui.is_animating(), "it flings on");
    let later = at(&mut ui, t + 0.2, l);
    assert!(later > lifted + 20.0, "the fling went on: {lifted} then {later}");
    // a touch stops the fling, and that touch is not a click
    let a = finger(&mut ui, t + 0.21, PointerPhase::Down, 1, 50.0, 50.0);
    let stopped = ui.scroll_offset(l).1;
    let a2 = finger(&mut ui, t + 0.25, PointerPhase::Up, 1, 50.0, 50.0);
    assert!(!events(&a, "row").contains(&"click") && !events(&a2, "row").contains(&"click"), "the touch caught the fling: no click");
    assert!((at(&mut ui, t + 1.0, l) - stopped).abs() < 0.5, "it stays where the touch caught it");
    // the end clamps: a fling never rests past the content
    let (_, t) = drag(&mut ui, 2.0, 50.0, 95.0, 5.0, 3);
    let end = at(&mut ui, t + 5.0, l);
    assert_eq!(end, 500.0, "20 rows of 30 px in a 100 px view: at most 500");
}

#[test]
fn a_tap_clicks_at_once_and_leaves_no_hover() {
    let (mut ui, _) = list("");
    let r0 = ui.find("r0").unwrap();
    let a = finger(&mut ui, 0.0, PointerPhase::Down, 7, 50.0, 10.0);
    assert_eq!(events(&a, "hover"), ["enter"], "the finger hovers while it is down");
    assert_eq!(ui.hovered(), Some(r0));
    assert!(has(&ui, r0, state::HOVER | state::ACTIVE));
    let a = finger(&mut ui, 0.05, PointerPhase::Up, 7, 52.0, 12.0);
    assert_eq!(events(&a, "row"), ["click"], "a tap is a click, with no delay");
    assert_eq!(events(&a, "hover"), ["leave"]);
    assert_eq!(ui.hovered(), None, ":hover does not stick after a tap");
    assert!(!has(&ui, r0, state::HOVER) && !has(&ui, r0, state::ACTIVE));
    // what the page sends after a touch: a leave of that pointer (nothing happens)
    assert!(finger(&mut ui, 0.06, PointerPhase::Leave, 7, 0.0, 0.0).is_empty());
}

#[test]
fn a_long_press_is_a_right_click_with_no_click_after_it() {
    let (mut ui, _) = list("");
    let ui_markup = r#"<box style="flex-direction: column"><box id="b" on-press="p" on-release="p" on-click="c" style="width: 100; height: 40"/><box id="lp" on-long-press="lp" on-click="c2" style="width: 100; height: 40"/></box>"#;
    let mut ui2 = ui_of(ui_markup);
    finger(&mut ui2, 0.0, PointerPhase::Down, 1, 20.0, 20.0);
    ui2.set_time(0.3);
    ui2.update(W, H);
    assert!(ui2.take_actions().is_empty(), "not yet");
    assert!(ui2.next_frame_in().is_some_and(|s| s <= 0.21), "the loop wakes when the long press is due");
    ui2.set_time(0.55);
    ui2.update(W, H);
    let a = ui2.take_actions();
    let right: Vec<_> = a.iter().filter(|a| &*a.name == "p" && a.button == PointerButton::Secondary).map(|a| a.event).collect();
    assert_eq!(right, ["press", "release"], "the context menu's right click: {a:?}");
    // the menus that open from no action ask the core (`take_context_menu`)
    let b = ui2.find("b").unwrap();
    let asked = ui2.take_context_menu().expect("a context menu is asked for");
    assert_eq!((asked.node, asked.x, asked.y, asked.long_press, asked.answered), (b, 20.0, 20.0, true, true));
    assert_eq!(ui2.take_context_menu(), None, "taken once");
    // a right click of the mouse asks the same way; the next event ends it
    ui2.input(Input::PointerDown { x: 20.0, y: 60.0, button: PointerButton::Secondary, mods: Modifiers::default() });
    let lp = ui2.find("lp").unwrap();
    assert_eq!(ui2.context_menu().map(|m| (m.node, m.long_press, m.answered)), Some((lp, false, false)));
    ui2.input(Input::PointerUp { x: 20.0, y: 60.0, button: PointerButton::Secondary });
    assert_eq!(ui2.take_context_menu(), None, "not taken: gone with the next event");
    let up = finger(&mut ui2, 0.8, PointerPhase::Up, 1, 20.0, 20.0);
    assert!(events(&up, "c").is_empty(), "no click after a long press");
    // a node with on-long-press gets its own action instead
    finger(&mut ui2, 1.0, PointerPhase::Down, 2, 20.0, 60.0);
    ui2.set_time(1.6);
    ui2.update(W, H);
    assert_eq!(events(&ui2.take_actions(), "lp"), ["long-press"]);
    assert!(events(&finger(&mut ui2, 1.7, PointerPhase::Up, 2, 20.0, 60.0), "c2").is_empty());
    // a finger that moves is a scroll, not a long press
    finger(&mut ui, 0.0, PointerPhase::Down, 1, 50.0, 90.0);
    finger(&mut ui, 0.05, PointerPhase::Move, 1, 50.0, 40.0);
    ui.set_time(0.8);
    ui.update(W, H);
    assert!(ui.take_actions().iter().all(|a| a.button != PointerButton::Secondary));
}

#[test]
fn two_fingers_pinch_a_node_that_pinches_and_never_click() {
    let mut ui = ui_of(r#"<box><box id="map" on-pinch="zoom" on-rotate="turn" on-click="c" style="width: 200; height: 200"/></box>"#);
    finger(&mut ui, 0.0, PointerPhase::Down, 1, 80.0, 100.0);
    let a = finger(&mut ui, 0.01, PointerPhase::Down, 2, 120.0, 100.0);
    assert_eq!(events(&a, "zoom"), ["pinch-start"]);
    assert_eq!(events(&a, "turn"), ["rotate-start"]);
    // the fingers go apart to twice the distance
    finger(&mut ui, 0.02, PointerPhase::Move, 1, 60.0, 100.0);
    let a = finger(&mut ui, 0.03, PointerPhase::Move, 2, 140.0, 100.0);
    let pinch = a.iter().find(|a| a.event == "pinch").expect("a pinch");
    assert!((pinch.payload.as_f32().unwrap() - 2.0).abs() < 0.01, "40 px apart, then 80: scale 2 ({:?})", pinch.payload);
    assert!(((pinch.x, pinch.y) == (100.0, 100.0)), "at the middle of the fingers");
    // a quarter turn of the second finger around the first
    let a = finger(&mut ui, 0.04, PointerPhase::Move, 2, 60.0, 180.0);
    let turn = a.iter().find(|a| a.event == "rotate").expect("a turn");
    assert!((turn.payload.as_f32().unwrap() - 90.0).abs() < 0.5, "clockwise 90 degrees: {:?}", turn.payload);
    let a = finger(&mut ui, 0.05, PointerPhase::Up, 2, 60.0, 180.0);
    assert_eq!(events(&a, "zoom"), ["pinch-end"]);
    // the finger that is left moves nothing, and its lift is not a click
    assert!(finger(&mut ui, 0.06, PointerPhase::Move, 1, 90.0, 120.0).is_empty());
    assert!(events(&finger(&mut ui, 0.07, PointerPhase::Up, 1, 90.0, 120.0), "c").is_empty());
}

#[test]
fn two_fingers_elsewhere_scroll_together_and_are_not_a_click() {
    let (mut ui, l) = list("");
    finger(&mut ui, 0.0, PointerPhase::Down, 1, 30.0, 80.0);
    finger(&mut ui, 0.01, PointerPhase::Down, 2, 70.0, 80.0);
    // both go up 40 px: the middle moves 40 px, the list follows
    finger(&mut ui, 0.02, PointerPhase::Move, 1, 30.0, 40.0);
    finger(&mut ui, 0.03, PointerPhase::Move, 2, 70.0, 40.0);
    assert_eq!(ui.scroll_offset(l).1, 30.0, "the middle moved 20 px, then 20 px more (the slop is not scrolled)");
    // one finger leaves: the press keeps its place, the other one goes on
    finger(&mut ui, 0.04, PointerPhase::Up, 2, 70.0, 40.0);
    finger(&mut ui, 0.05, PointerPhase::Move, 1, 30.0, 30.0);
    assert_eq!(ui.scroll_offset(l).1, 40.0);
    let a = finger(&mut ui, 0.06, PointerPhase::Up, 1, 30.0, 30.0);
    assert!(!events(&a, "row").contains(&"click"));
    // two fingers that did not move: no click either
    let (mut ui, _) = list("");
    finger(&mut ui, 0.0, PointerPhase::Down, 1, 30.0, 10.0);
    finger(&mut ui, 0.01, PointerPhase::Down, 2, 60.0, 10.0);
    finger(&mut ui, 0.02, PointerPhase::Up, 2, 60.0, 10.0);
    assert!(!events(&finger(&mut ui, 0.03, PointerPhase::Up, 1, 30.0, 10.0), "row").contains(&"click"));
    // a lift of a finger that is not down is ignored
    assert!(finger(&mut ui, 0.04, PointerPhase::Up, 9, 30.0, 10.0).is_empty());
}

#[test]
fn a_tap_gives_the_focus_and_a_scroll_keeps_it() {
    let fields: String = (0..6).map(|i| format!(r#"<input id="f{i}" style="height: 30; flex-shrink: 0"/>"#)).collect();
    let mut ui = ui_of(&format!(r#"<box><box id="form" style="flex-direction: column; width: 200; height: 100; overflow: scroll">{fields}</box></box>"#));
    let (form, f0, f1) = (ui.find("form").unwrap(), ui.find("f0").unwrap(), ui.find("f1").unwrap());
    finger(&mut ui, 0.0, PointerPhase::Down, 1, 50.0, 15.0);
    assert_eq!(ui.focused(), None, "a touch does not take the focus yet");
    finger(&mut ui, 0.05, PointerPhase::Up, 1, 50.0, 15.0);
    assert_eq!(ui.focused(), Some(f0), "the tap gives it");
    assert!(ui.takes_text(), "the field is edited: the platform shows the on-screen keyboard");
    // a drag that starts on another field scrolls the form; the focus stays
    let (_, _) = drag(&mut ui, 1.0, 50.0, 45.0, 5.0, 4);
    assert_eq!(ui.scroll_offset(form).1, 30.0, "a drag on a field scrolls (40 px, less the slop)");
    assert_eq!(ui.focused(), Some(f0), "a scroll does not move the focus");
    assert!(ui.selection().is_some_and(|(n, a, b)| n == f0 && a == b), "and selects nothing");
    let _ = f1;
}

#[test]
fn touch_action_limits_what_a_finger_scrolls() {
    let (mut ui, l) = list("touch-action: pan-x");
    drag(&mut ui, 0.0, 50.0, 80.0, 20.0, 4);
    assert_eq!(ui.scroll_offset(l).1, 0.0, "pan-x: a vertical drag does not scroll");
    let (mut ui, l) = list("touch-action: none");
    drag(&mut ui, 0.0, 50.0, 80.0, 20.0, 4);
    assert_eq!(ui.scroll_offset(l).1, 0.0, "none: nothing");
    let (mut ui, l) = list("touch-action: manipulation");
    drag(&mut ui, 0.0, 50.0, 80.0, 20.0, 4);
    assert_eq!(ui.scroll_offset(l).1, 50.0, "manipulation: pans as auto");
    let (mut ui, l) = list("touch-action: pan-y pinch-zoom");
    drag(&mut ui, 0.0, 50.0, 80.0, 20.0, 4);
    assert_eq!(ui.scroll_offset(l).1, 50.0, "pan-y pinch-zoom: vertical pans");
}

#[test]
fn a_pen_hovers_like_a_mouse_and_scrolls_like_a_finger() {
    let (mut ui, l) = list("");
    let r0 = ui.find("r0").unwrap();
    let pen = |ui: &mut Ui, t: f64, phase: PointerPhase, x: f32, y: f32| {
        ui.set_time(t);
        ui.input(Input::Pointer(PointerEvent { phase, x, y, kind: PointerKind::Pen, id: 3, ..Default::default() }))
    };
    pen(&mut ui, 0.0, PointerPhase::Move, 50.0, 10.0);
    assert_eq!(ui.hovered(), Some(r0), "a pen over the screen hovers");
    pen(&mut ui, 0.01, PointerPhase::Down, 50.0, 80.0);
    pen(&mut ui, 0.02, PointerPhase::Move, 50.0, 40.0);
    pen(&mut ui, 0.03, PointerPhase::Up, 50.0, 40.0);
    assert_eq!(ui.scroll_offset(l).1, 30.0, "40 px, less the slop");
    assert!(ui.hovered().is_some(), "and still hovers after it lifts");
    pen(&mut ui, 0.04, PointerPhase::Leave, 0.0, 0.0);
    assert_eq!(ui.hovered(), None, "until it goes out of range");
    assert_eq!(ui.press_kind(), PointerKind::Pen);
    // a mouse press after it is a mouse press again
    ui.input(Input::PointerDown { x: 50.0, y: 10.0, button: PointerButton::Primary, mods: Modifiers::default() });
    assert_eq!(ui.press_kind(), PointerKind::Mouse);
}

#[test]
fn a_cancelled_touch_ends_the_press_without_a_click() {
    let (mut ui, _) = list("");
    finger(&mut ui, 0.0, PointerPhase::Down, 1, 50.0, 10.0);
    let a = finger(&mut ui, 0.02, PointerPhase::Cancel, 1, 50.0, 10.0);
    assert!(!events(&a, "row").contains(&"click"));
    assert_eq!((ui.hovered(), ui.touch_count()), (None, 0));
}

#[test]
fn a_pointer_event_of_the_mouse_is_a_plain_event() {
    let (mut ui, _) = list("");
    let mouse = |ui: &mut Ui, phase| ui.input(Input::Pointer(PointerEvent { phase, x: 50.0, y: 10.0, kind: PointerKind::Mouse, ..Default::default() }));
    mouse(&mut ui, PointerPhase::Move);
    mouse(&mut ui, PointerPhase::Down);
    let a = mouse(&mut ui, PointerPhase::Up);
    assert_eq!(events(&a, "row"), ["click"]);
    assert!(ui.hovered().is_some(), "the mouse keeps its hover");
}

/// A finger that scrolls a feed does no hit test per move, and the hover
/// stays where the finger came down. The hit test of a press skips the
/// subtrees far from the point, also when a `preserve-3d` box is
/// elsewhere on the page, and the walk to a badge with a `z-index` stops
/// at its card: one step per card (the port's News: 0.3 ms of input per
/// scroll event, a hit test of every node).
#[test]
fn a_finger_that_scrolls_does_no_hit_test_per_move() {
    let cards: String = (0..200)
        .map(|i| format!(r#"<box id="c{i}" style="height: 60; flex-shrink: 0; overflow: hidden; position: relative"><box style="position: absolute; z-index: 2; width: 20; height: 20"/><box style="height: 30"/></box>"#))
        .collect();
    let mut ui = ui_of(&format!(r#"<box style="flex-direction: column"><box style="width: 20; height: 20; transform-style: preserve-3d; transform: rotateY(20deg)"/><box id="list" style="flex-direction: column; width: 200; height: 250; overflow: scroll">{cards}</box></box>"#));
    let list = ui.find("list").unwrap();
    // (a frame: the display list keeps the ink bounds the hit test prunes with)
    ui.display_list();
    ui.frame.hit_visits.set(0);
    finger(&mut ui, 0.0, PointerPhase::Down, 1, 50.0, 200.0);
    let press = ui.frame.hit_visits.get();
    assert!(press < 260, "a press visits {press} nodes of {}", ui.ctx.tree().len());
    let c3 = ui.find("c3").unwrap();
    assert!(has(&ui, c3, state::HOVER), "the finger hovers the card it came down on");
    // the drag starts, then each move scrolls with no hit test
    let mut t = 0.0;
    for k in 1..=3 {
        t += 0.01;
        finger(&mut ui, t, PointerPhase::Move, 1, 50.0, 200.0 - 10.0 * k as f32);
    }
    ui.update(W, H);
    ui.frame.hit_visits.set(0);
    for k in 4..=20 {
        t += 0.01;
        finger(&mut ui, t, PointerPhase::Move, 1, 50.0, 200.0 - 10.0 * k as f32);
        ui.update(W, H);
        ui.display_list();
    }
    assert_eq!(ui.frame.hit_visits.get(), 0, "moves of a scroll");
    assert!(ui.scroll_offset(list).1 > 150.0, "it scrolled: {}", ui.scroll_offset(list).1);
    assert!(has(&ui, c3, state::HOVER), "the hover stays");
    finger(&mut ui, t + 0.01, PointerPhase::Up, 1, 50.0, 0.0);
    ui.update(W, H);
    ui.display_list();
    // the pruned hit test finds what a walk over every node finds
    for y in [5.0, 30.0, 100.0, 180.0, 240.0] {
        let pruned = ui.hit_test(60.0, y);
        ui.frame.hit_all = true;
        let all = ui.hit_test(60.0, y);
        ui.frame.hit_all = false;
        assert_eq!(pruned, all, "at {y}");
    }
}
