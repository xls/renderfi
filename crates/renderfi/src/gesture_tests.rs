//! Gesture recognizers, the arena, pinches, pointer capture, `touch-action`
//! and motion values. Headless: times come from `set_time`.

use crate::*;

fn press(ui: &mut Ui, t: f64, x: f32, y: f32) -> Vec<Action> {
    ui.set_time(t);
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() })
}

fn move_to(ui: &mut Ui, t: f64, x: f32, y: f32) -> Vec<Action> {
    ui.set_time(t);
    ui.input(Input::PointerMove { x, y })
}

fn lift(ui: &mut Ui, t: f64, x: f32, y: f32) -> Vec<Action> {
    ui.set_time(t);
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary })
}

/// The events of the actions named `name`.
fn events(acts: &[Action], name: &str) -> Vec<&'static str> {
    acts.iter().filter(|a| &*a.name == name).map(|a| a.event).collect()
}

fn ui_of(markup: &str, w: f32, h: f32) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(w, h);
    ui
}

#[test]
fn a_pan_starts_past_its_threshold_and_ends_with_the_release_speed() {
    let mut ui = ui_of(r#"<box><box id="card" on-pan="card" on-click="open" gesture-threshold="10" style="width: 200; height: 100"/></box>"#, 400.0, 300.0);
    let card = ui.find("card").unwrap();
    press(&mut ui, 0.0, 50.0, 50.0);
    assert!(events(&move_to(&mut ui, 0.01, 56.0, 50.0), "card").is_empty(), "6 px: still a click");
    let a = move_to(&mut ui, 0.02, 62.0, 51.0);
    assert_eq!(events(&a, "card"), ["pan-start"]);
    assert_eq!((a[0].node, a[0].dx, a[0].dy), (card, 12.0, 1.0));
    assert!(ui.input.states.get(&card).is_some_and(|s| s & rf_markup::state::DRAGGING != 0), ":dragging while it pans");
    // later, 10 px every 10 ms: 1000 px/s
    let mut last = Vec::new();
    for i in 1..=5 {
        last = move_to(&mut ui, 0.5 + i as f64 * 0.01, 62.0 + 10.0 * i as f32, 51.0);
        assert_eq!(events(&last, "card"), ["pan"]);
    }
    assert_eq!(last[0].dx, 62.0);
    let a = lift(&mut ui, 0.555, 112.0, 51.0);
    assert_eq!(events(&a, "card"), ["pan-end"]);
    assert!((a[0].vx - 1000.0).abs() < 1.0 && a[0].vy.abs() < 1.0, "release speed {} {}", a[0].vx, a[0].vy);
    assert!(events(&a, "open").is_empty(), "a pan is not a click");
    assert!(ui.input.states.get(&card).is_none_or(|s| s & rf_markup::state::DRAGGING == 0));
    // a press that does not move is still a click
    press(&mut ui, 1.0, 50.0, 50.0);
    assert_eq!(events(&lift(&mut ui, 1.05, 52.0, 50.0), "open"), ["click"]);
}

#[test]
fn a_press_with_no_recognizer_makes_no_arena() {
    let mut ui = ui_of(r#"<box><box id="b" on-click="b" style="width: 50; height: 50"/></box>"#, 100.0, 100.0);
    press(&mut ui, 0.0, 10.0, 10.0);
    assert!(ui.input.gesture.is_none(), "nothing to decide");
    assert_eq!(ui.gesture_wait(), None);
}

#[test]
fn a_swipe_needs_a_fast_release_and_names_the_direction() {
    let mut ui = ui_of(r#"<box><box id="row" on-swipe="row" gesture-axis="x" style="width: 300; height: 60"/></box>"#, 400.0, 200.0);
    press(&mut ui, 0.0, 200.0, 30.0);
    for i in 1..=6 {
        move_to(&mut ui, i as f64 * 0.01, 200.0 - 15.0 * i as f32, 30.0);
    }
    let a = lift(&mut ui, 0.065, 110.0, 30.0);
    let swipe: Vec<_> = a.iter().filter(|a| a.event == "swipe").collect();
    assert_eq!(swipe.len(), 1);
    assert_eq!(swipe[0].payload, Value::from("left"));
    assert!(swipe[0].vx < -1000.0);
    // the same way, slowly: no swipe
    press(&mut ui, 1.0, 200.0, 30.0);
    for i in 1..=6 {
        move_to(&mut ui, 1.0 + i as f64 * 0.1, 200.0 - 15.0 * i as f32, 30.0);
    }
    assert!(lift(&mut ui, 1.65, 110.0, 30.0).iter().all(|a| a.event != "swipe"));
}

#[test]
fn taps_double_taps_and_long_presses() {
    let mut ui = ui_of(r#"<box><box id="p" on-tap="t" on-double-tap="dt" on-long-press="lp" on-click="c" style="width: 100; height: 100"/></box>"#, 200.0, 200.0);
    let p = ui.find("p").unwrap();
    press(&mut ui, 0.0, 20.0, 20.0);
    let a = lift(&mut ui, 0.1, 21.0, 20.0);
    assert_eq!((events(&a, "t"), events(&a, "c"), events(&a, "dt")), (vec!["tap"], vec!["click"], vec![]));
    assert_eq!(a.iter().find(|a| a.event == "tap").unwrap().node, p);
    press(&mut ui, 0.3, 22.0, 20.0);
    let a = lift(&mut ui, 0.35, 22.0, 20.0);
    assert_eq!((events(&a, "t"), events(&a, "dt")), (vec!["tap"], vec!["double-tap"]), "a second tap within 0.4 s");
    // a long press: it fires in an update once 0.5 s passed, then no tap and no click
    press(&mut ui, 2.0, 20.0, 20.0);
    ui.set_time(2.3);
    assert!((ui.next_frame_in().unwrap() - 0.2).abs() < 1e-6, "the loop wakes up for it");
    ui.update(200.0, 200.0);
    assert!(ui.take_actions().is_empty(), "not yet");
    ui.set_time(2.55);
    ui.update(200.0, 200.0);
    assert_eq!(events(&ui.take_actions(), "lp"), ["long-press"]);
    let a = lift(&mut ui, 2.8, 20.0, 20.0);
    assert!(events(&a, "t").is_empty() && events(&a, "c").is_empty(), "the long press won: {a:?}");
    // a press that moves is not a tap and not a long press
    press(&mut ui, 4.0, 20.0, 20.0);
    move_to(&mut ui, 4.1, 40.0, 20.0);
    ui.set_time(4.7);
    ui.update(200.0, 200.0);
    assert!(ui.take_actions().is_empty());
    assert!(events(&lift(&mut ui, 4.8, 40.0, 20.0), "t").is_empty());
}

#[test]
fn nested_recognizers_split_the_axes() {
    // a sheet that pans up and down holds a row that swipes sideways
    let mut ui = ui_of(
        r#"<box><box id="sheet" on-pan="sheet" gesture-axis="y" style="width: 300; height: 300; padding: 50">
             <box id="row" on-pan="row" gesture-axis="x" style="height: 60; width: 200"/>
           </box></box>"#,
        400.0,
        400.0,
    );
    press(&mut ui, 0.0, 100.0, 70.0);
    let a = move_to(&mut ui, 0.01, 120.0, 72.0);
    assert_eq!((events(&a, "row"), events(&a, "sheet")), (vec!["pan-start"], vec![]), "sideways: the row");
    assert_eq!(events(&move_to(&mut ui, 0.02, 120.0, 150.0), "row"), ["pan"], "once it won it keeps the pointer");
    lift(&mut ui, 0.03, 120.0, 150.0);
    press(&mut ui, 1.0, 100.0, 70.0);
    let a = move_to(&mut ui, 1.01, 101.0, 90.0);
    assert_eq!((events(&a, "row"), events(&a, "sheet")), (vec![], vec!["pan-start"]), "down: the sheet around it");
    lift(&mut ui, 1.02, 101.0, 90.0);
    // a pan with both axes around an on-drag node never sees its presses
    let mut ui = ui_of(r#"<box on-pan="outer" style="width: 200; height: 200"><box id="h" on-drag="h" style="width: 50; height: 50"/></box>"#, 200.0, 200.0);
    press(&mut ui, 0.0, 10.0, 10.0);
    let a = move_to(&mut ui, 0.01, 30.0, 10.0);
    assert_eq!((events(&a, "h"), events(&a, "outer")), (vec!["drag-start"], vec![]));
}

/// A vertical list that a mouse drags, with rows that swipe sideways.
fn swipe_list() -> (Ui, NodeId) {
    let mut rows = String::new();
    for i in 0..30 {
        rows.push_str(&format!(r#"<box id="r{i}" on-swipe="row" on-pan="row" gesture-axis="x" on-click="open" style="height: 40; flex-shrink: 0"/>"#));
    }
    let ui = ui_of(&format!(r#"<box><box id="list" style="overflow: scroll; scroll-drag: mouse; width: 300; height: 200; flex-direction: column">{rows}</box></box>"#), 300.0, 200.0);
    let list = ui.find("list").unwrap();
    (ui, list)
}

#[test]
fn a_horizontal_swipe_inside_a_vertical_list() {
    let (mut ui, list) = swipe_list();
    // up: the list scrolls, the row gets nothing
    press(&mut ui, 0.0, 100.0, 150.0);
    let mut seen = Vec::new();
    for i in 1..=5 {
        seen.extend(move_to(&mut ui, i as f64 * 0.01, 101.0, 150.0 - 10.0 * i as f32));
    }
    assert!(events(&seen, "row").is_empty(), "{seen:?}");
    assert!(ui.scroll_offset(list).1 > 40.0, "the list followed: {:?}", ui.scroll_offset(list));
    lift(&mut ui, 0.3, 101.0, 100.0);
    ui.set_time(5.0);
    ui.update(300.0, 200.0);
    let at = ui.scroll_offset(list);
    // sideways: the row pans, the list stays
    press(&mut ui, 6.0, 100.0, 100.0);
    let a = move_to(&mut ui, 6.01, 120.0, 101.0);
    assert_eq!(events(&a, "row"), ["pan-start"]);
    move_to(&mut ui, 6.02, 160.0, 103.0);
    assert_eq!(ui.scroll_offset(list), at, "the list does not move");
    let a = lift(&mut ui, 6.03, 200.0, 103.0);
    assert_eq!(events(&a, "row"), ["pan-end", "swipe"]);
    assert_eq!(a.iter().find(|a| a.event == "swipe").unwrap().payload, Value::from("right"));
}

#[test]
fn touch_action_limits_the_pans_of_scroll_containers() {
    let (mut ui, list) = swipe_list();
    // no recognizer on the row, but touch-action: pan-x: the list may not take a vertical drag
    let row = ui.find("r1").unwrap();
    for p in ["on-pan", "on-swipe"] {
        ui.set(row, p, "").unwrap();
    }
    ui.set_style(row, "touch-action: pan-x").unwrap();
    ui.update(300.0, 200.0);
    press(&mut ui, 0.0, 100.0, 60.0);
    for i in 1..=5 {
        move_to(&mut ui, i as f64 * 0.01, 100.0, 60.0 - 8.0 * i as f32);
    }
    lift(&mut ui, 0.06, 100.0, 20.0);
    assert_eq!(ui.scroll_offset(list), (0.0, 0.0), "touch-action: pan-x keeps the list still");
    // a finger on a touch screen: the same rule
    ui.input(Input::PointerMove { x: 100.0, y: 60.0 });
    ui.input(Input::ScrollPhase(ScrollPhase::Began));
    ui.input(Input::Scroll { dx: 0.0, dy: 30.0, source: ScrollSource::Touch });
    assert_eq!(ui.scroll_offset(list), (0.0, 0.0));
    ui.input(Input::PointerMove { x: 100.0, y: 100.0 });
    ui.input(Input::Scroll { dx: 0.0, dy: 30.0, source: ScrollSource::Touch });
    assert_eq!(ui.scroll_offset(list).1, 30.0, "another row allows it");
    ui.input(Input::ScrollPhase(ScrollPhase::Cancelled));
    assert!(rf_core::style::TouchAction::parse("pan-x pan-y") == Some(rf_core::style::TouchAction::AUTO));
    assert!(rf_core::style::TouchAction::parse("sideways").is_none());
}

#[test]
fn escape_cancels_a_pan() {
    let mut ui = ui_of(r#"<box><box id="c" on-pan="c" style="width: 100; height: 100"/></box>"#, 200.0, 200.0);
    press(&mut ui, 0.0, 10.0, 10.0);
    move_to(&mut ui, 0.01, 40.0, 10.0);
    let a = ui.input(Input::Key { key: Key::Escape, pressed: true, mods: Modifiers::default() });
    assert_eq!(events(&a, "c"), ["pan-cancel"]);
    assert!(events(&move_to(&mut ui, 0.02, 60.0, 10.0), "c").is_empty(), "the press is over");
    assert!(events(&lift(&mut ui, 0.03, 60.0, 10.0), "c").is_empty());
}

#[test]
fn pointer_capture_keeps_the_release_and_the_click() {
    let mut ui = ui_of(
        r#"<box style="flex-direction: row"><box id="knob" on-press="k" on-release="k" on-click="k" style="width: 40; height: 40"/><box id="other" on-release="o" style="width: 100; height: 40"/></box>"#,
        200.0,
        100.0,
    );
    let knob = ui.find("knob").unwrap();
    let a = press(&mut ui, 0.0, 10.0, 10.0);
    assert_eq!(events(&a, "k"), ["press"]);
    ui.set_pointer_capture(Some(knob));
    assert_eq!(ui.pointer_capture(), Some(knob));
    move_to(&mut ui, 0.1, 100.0, 10.0);
    assert_eq!(ui.hovered(), Some(knob), "the capture keeps :hover");
    let a = lift(&mut ui, 0.2, 100.0, 10.0);
    assert_eq!(events(&a, "k"), ["release", "click"]);
    assert!(events(&a, "o").is_empty());
    assert_eq!(ui.pointer_capture(), None, "the release ends it");
    // without a capture the release goes where the pointer is
    press(&mut ui, 1.0, 10.0, 10.0);
    let a = lift(&mut ui, 1.1, 100.0, 10.0);
    assert_eq!((events(&a, "k"), events(&a, "o")), (vec![], vec!["release"]));
}

#[test]
fn pinches_and_turns_go_to_the_node_under_the_fingers() {
    let mut ui = ui_of(r#"<box><box id="photo" on-pinch="zoom" on-rotate="turn" style="width: 200; height: 200"/></box>"#, 300.0, 300.0);
    let pinch = |ui: &mut Ui, scale: f32, rotation: f32, phase: PinchPhase| ui.input(Input::Pinch { x: 100.0, y: 100.0, scale, rotation, phase });
    let a = pinch(&mut ui, 1.0, 0.0, PinchPhase::Begin);
    assert_eq!((events(&a, "zoom"), events(&a, "turn")), (vec!["pinch-start"], vec!["rotate-start"]));
    pinch(&mut ui, 1.5, 0.0, PinchPhase::Change);
    let a = pinch(&mut ui, 2.0, 10.0, PinchPhase::Change);
    let zoom = a.iter().find(|a| a.event == "pinch").unwrap();
    assert_eq!(zoom.payload, Value::Float(3.0), "the scale since the start");
    assert_eq!(a.iter().find(|a| a.event == "rotate").unwrap().payload, Value::Float(10.0));
    let a = pinch(&mut ui, 1.0, 0.0, PinchPhase::End);
    assert_eq!(events(&a, "zoom"), ["pinch-end"]);
    // outside any handler: nothing
    assert!(ui.input(Input::Pinch { x: 290.0, y: 290.0, scale: 1.2, rotation: 0.0, phase: PinchPhase::Change }).is_empty());
}

// ---- motion values ----------------------------------------------------------

#[test]
fn a_spring_moves_the_node_without_a_layout_and_ends_with_an_action() {
    let mut ui = ui_of(r#"<box><box id="card" on-click="card" style="width: 100; height: 100; background-color: #ff0000"/></box>"#, 400.0, 200.0);
    let card = ui.find("card").unwrap();
    assert!(!ui.is_animating());
    ui.set_motion(&MotionInfo { node: card, channel: MotionChannel::TranslateX, kind: MotionKind::Spring, to: 200.0, action: "card.rest", ..Default::default() }).unwrap();
    assert!(ui.is_animating());
    ui.set_time(0.1);
    ui.update(400.0, 200.0);
    assert!(!ui.stats().relayout, "a motion is paint only");
    let (x, moving) = ui.motion_value(card, MotionChannel::TranslateX);
    assert!(x > 20.0 && x < 200.0 && moving, "{x}");
    // drawn and hit where the pose puts it
    let r = ui.screen_rect(card).unwrap();
    assert!((r.x - x).abs() < 0.01, "{r:?}");
    assert_eq!(ui.hit_test(x + 50.0, 50.0), Some(card));
    ui.set_time(2.0);
    ui.update(400.0, 200.0);
    assert_eq!(ui.motion_value(card, MotionChannel::TranslateX), (200.0, false));
    let a = ui.take_actions();
    assert_eq!(events(&a, "card.rest"), ["motion-end"]);
    assert_eq!(a[0].payload, Value::Float(200.0));
    assert!(!ui.is_animating(), "nothing runs: no work per frame");
    assert_eq!(ui.hit_test(250.0, 50.0), Some(card));
    assert_ne!(ui.hit_test(50.0, 50.0), Some(card), "it left its layout place");
    // set jumps; clear puts it back
    ui.set_motion(&MotionInfo { node: card, channel: MotionChannel::Opacity, kind: MotionKind::Set, to: 0.5, ..Default::default() }).unwrap();
    assert_eq!(ui.motion_value(card, MotionChannel::Opacity), (0.5, false));
    ui.clear_motion(card);
    ui.update(400.0, 200.0);
    assert_eq!(ui.screen_rect(card).unwrap().x, 0.0);
}

#[test]
fn snap_rests_on_the_nearest_point_after_a_fling() {
    let mut ui = ui_of(r#"<box><box id="sheet" style="width: 100; height: 100"/></box>"#, 400.0, 400.0);
    let sheet = ui.find("sheet").unwrap();
    let points = [0.0, 150.0, 300.0];
    // from 20 at 500 px/s: a decay would rest at 20 + 175 = 195: the stop at 150
    let info = MotionInfo { node: sheet, channel: MotionChannel::TranslateY, kind: MotionKind::Snap, from: Some(20.0), velocity: 500.0, points: &points, ..Default::default() };
    ui.set_motion(&info).unwrap();
    ui.set_time(3.0);
    ui.update(400.0, 400.0);
    assert_eq!(ui.motion_value(sheet, MotionChannel::TranslateY), (150.0, false));
    // a decay rests where the fling stops
    ui.set_motion(&MotionInfo { node: sheet, channel: MotionChannel::TranslateX, kind: MotionKind::Decay, velocity: -100.0, ..Default::default() }).unwrap();
    ui.set_time(10.0);
    ui.update(400.0, 400.0);
    assert!((ui.motion_value(sheet, MotionChannel::TranslateX).0 + 35.0).abs() < 0.2);
}

#[test]
fn reduced_motion_jumps_to_the_rest() {
    let mut ui = ui_of(r#"<box><box id="b" style="width: 10; height: 10"/></box>"#, 100.0, 100.0);
    let b = ui.find("b").unwrap();
    ui.set_reduced_motion(true);
    ui.set_motion(&MotionInfo { node: b, channel: MotionChannel::Scale, kind: MotionKind::Spring, to: 2.0, action: "done", ..Default::default() }).unwrap();
    assert_eq!(ui.motion_value(b, MotionChannel::Scale), (2.0, false));
    assert!(!ui.is_animating());
    assert_eq!(events(&ui.take_actions(), "done"), ["motion-end"]);
    assert!(ui.set_motion(&MotionInfo { node: NodeId(987_654), ..Default::default() }).is_err());
}

#[test]
fn a_finger_drives_a_card_and_a_fling_throws_it_away() {
    // the swipe-to-dismiss card of the guide, as user code: the pan sets
    // the offset, the release snaps it home or away
    let mut ui = ui_of(r#"<box><box id="card" on-pan="card" gesture-axis="x" style="width: 200; height: 80"/></box>"#, 400.0, 200.0);
    let card = ui.find("card").unwrap();
    let run = |ui: &mut Ui, acts: Vec<Action>| {
        for a in acts.iter().filter(|a| &*a.name == "card") {
            let (kind, to) = match a.event {
                "pan" | "pan-start" => (MotionKind::Set, a.dx),
                _ => (MotionKind::Snap, 0.0),
            };
            let points = [-400.0, 0.0, 400.0];
            ui.set_motion(&MotionInfo { node: a.node, channel: MotionChannel::TranslateX, kind, to, velocity: a.vx, points: &points, ..Default::default() }).unwrap();
        }
    };
    let a = press(&mut ui, 0.0, 100.0, 40.0);
    run(&mut ui, a);
    for i in 1..=4 {
        let a = move_to(&mut ui, i as f64 * 0.01, 100.0 + 30.0 * i as f32, 40.0);
        run(&mut ui, a);
    }
    assert_eq!(ui.motion_value(card, MotionChannel::TranslateX).0, 120.0, "it follows the finger");
    let a = lift(&mut ui, 0.045, 220.0, 40.0);
    run(&mut ui, a);
    ui.set_time(3.0);
    ui.update(400.0, 200.0);
    assert_eq!(ui.motion_value(card, MotionChannel::TranslateX).0, 400.0, "3000 px/s: thrown away");
}

// ---- hover while a node holds the pointer -----------------------------------

/// A drag handle (`on-drag`, like a slider) with a knob, a pan area, a
/// button with a :hover rule (x 160 to 260) and a splitter, in one row.
const HOLDERS: &str = r#"<box style="flex-direction: row">
  <style> .b { background-color: #000000; cursor: pointer } .b:hover { background-color: #ff0000 } </style>
  <box id="drag" on-drag="drag" on-hover="dh" style="width: 60; height: 40; cursor: ew-resize"><box id="knob" style="width: 10; height: 40"/></box>
  <box id="pan" on-pan="pan" style="width: 60; height: 40"/>
  <box id="left" style="width: 40; height: 40"/>
  <box id="btn" class="b" on-hover="bh" on-click="bc" style="width: 100; height: 40"/>
  <splitter id="split" resizes="right" style="width: 6; height: 40"/>
  <box id="right" style="width: 40; height: 40"/>
</box>"#;

fn hovers(ui: &Ui, n: NodeId) -> bool {
    ui.input.states.get(&n).is_some_and(|s| s & rf_markup::state::HOVER != 0)
}

fn red(ui: &mut Ui, n: NodeId) -> bool {
    ui.update(400.0, 100.0);
    ui.layout(n).unwrap().style.paint.background == 0xFFFF_0000
}

/// Press at `from`, move over the button and to and fro, and release over
/// it. The button gets no :hover until the release, and gets it in the
/// frame of the release.
fn hold_and_cross(ui: &mut Ui, from: (f32, f32), holder: NodeId) {
    let btn = ui.find("btn").unwrap();
    press(ui, 1.0, from.0, from.1);
    let mut seen = Vec::new();
    for (i, x) in [from.0 + 20.0, 240.0, 250.0, 200.0, 230.0].into_iter().enumerate() {
        let a = move_to(ui, 1.1 + i as f64 * 0.01, x, 20.0);
        seen.extend(events(&a, "bh"));
        assert!(!hovers(ui, btn), "the button does not hover while {holder:?} holds the pointer");
        assert!(hovers(ui, holder), "the holder keeps :hover");
        let tree = ui.context().tree();
        assert!(ui.input.hover_chain.iter().all(|&n| tree.is_ancestor(n, holder) || tree.is_ancestor(holder, n)), "only the holder, the nodes above it and a node pressed inside it hover");
        assert!(!red(ui, btn), "no :hover style on the button");
    }
    assert!(seen.is_empty(), "no on-hover events for the button: {seen:?}");
    let a = lift(ui, 1.3, 230.0, 20.0);
    assert_eq!(events(&a, "bh"), ["enter"], "the release gives the hover back at once");
    assert_eq!(ui.hovered(), Some(btn));
    assert!(hovers(ui, btn) && !hovers(ui, holder));
    assert!(red(ui, btn), "the :hover style in the frame of the release");
    move_to(ui, 1.4, 390.0, 90.0);
}

#[test]
fn a_drag_holds_the_hover_and_the_cursor() {
    let mut ui = ui_of(HOLDERS, 400.0, 100.0);
    let (drag, knob, btn) = (ui.find("drag").unwrap(), ui.find("knob").unwrap(), ui.find("btn").unwrap());
    // before: the button hovers
    move_to(&mut ui, 0.0, 230.0, 20.0);
    assert!(hovers(&ui, btn) && red(&mut ui, btn));
    move_to(&mut ui, 0.1, 5.0, 20.0);
    assert_eq!(ui.hovered(), Some(knob));
    // a running `on-drag` drag (a slider, a number field, a dock tab)
    press(&mut ui, 1.0, 5.0, 20.0);
    move_to(&mut ui, 1.01, 30.0, 20.0);
    move_to(&mut ui, 1.02, 230.0, 20.0);
    assert_eq!(ui.hovered(), Some(knob), "the pressed knob inside the handle keeps :hover");
    assert!(ui.input.active_chain.contains(&drag) && ui.input.active_chain.contains(&knob), ":active stays too");
    assert_eq!(ui.context().atom_name(ui.cursor()).as_deref(), Some("ew-resize"), "the cursor of the handle, not of the button");
    let a = lift(&mut ui, 1.03, 230.0, 20.0);
    assert_eq!(a.iter().find(|a| a.event == "drag-end").map(|a| a.target), Some(btn), "the drop target is still the node under the pointer");
    assert_eq!(ui.context().atom_name(ui.cursor()).as_deref(), Some("pointer"));
    // the whole run
    move_to(&mut ui, 1.5, 5.0, 20.0);
    hold_and_cross(&mut ui, (5.0, 20.0), drag);
}

#[test]
fn a_drag_that_starts_with_a_long_move_never_hovers_the_button() {
    let mut ui = ui_of(HOLDERS, 400.0, 100.0);
    let btn = ui.find("btn").unwrap();
    move_to(&mut ui, 0.0, 5.0, 20.0);
    press(&mut ui, 1.0, 5.0, 20.0);
    // one move from the handle to the button starts the drag
    let a = move_to(&mut ui, 1.01, 230.0, 20.0);
    assert_eq!(events(&a, "drag"), ["drag-start"]);
    assert!(events(&a, "bh").is_empty() && !hovers(&ui, btn));
}

#[test]
fn a_pan_and_a_splitter_hold_the_hover() {
    let mut ui = ui_of(HOLDERS, 400.0, 100.0);
    let (pan, split) = (ui.find("pan").unwrap(), ui.find("split").unwrap());
    move_to(&mut ui, 0.0, 80.0, 20.0);
    hold_and_cross(&mut ui, (80.0, 20.0), pan);
    let x = ui.layout(split).unwrap().rect.x + 3.0;
    move_to(&mut ui, 2.0, x, 20.0);
    hold_and_cross(&mut ui, (x, 20.0), split);
}

#[test]
fn a_capture_holds_the_hover_and_escape_gives_it_back() {
    let mut ui = ui_of(HOLDERS, 400.0, 100.0);
    let (left, btn) = (ui.find("left").unwrap(), ui.find("btn").unwrap());
    // `set_pointer_capture` (also the C API's) on the node under the press
    move_to(&mut ui, 0.0, 140.0, 20.0);
    press(&mut ui, 0.5, 140.0, 20.0);
    lift(&mut ui, 0.6, 140.0, 20.0);
    let a = press(&mut ui, 1.0, 140.0, 20.0);
    assert!(a.is_empty());
    ui.set_pointer_capture(Some(left));
    for x in [200.0, 250.0] {
        let a = move_to(&mut ui, 1.1, x, 20.0);
        assert!(events(&a, "bh").is_empty() && !hovers(&ui, btn) && hovers(&ui, left));
    }
    let a = lift(&mut ui, 1.2, 250.0, 20.0);
    assert_eq!(events(&a, "bh"), ["enter"]);
    assert!(hovers(&ui, btn) && red(&mut ui, btn));
    // Escape ends a drag: the button under the pointer hovers at once
    move_to(&mut ui, 2.0, 5.0, 20.0);
    press(&mut ui, 2.1, 5.0, 20.0);
    move_to(&mut ui, 2.2, 230.0, 20.0);
    assert!(!hovers(&ui, btn));
    let a = ui.input(Input::Key { key: Key::Escape, pressed: true, mods: Modifiers::default() });
    assert_eq!(events(&a, "drag"), ["drag-cancel"]);
    assert_eq!(events(&a, "bh"), ["enter"]);
    assert!(hovers(&ui, btn));
}

#[test]
fn a_press_that_holds_nothing_hovers_as_the_pointer_goes() {
    // a press on text selects it: no capture, the hover follows the pointer
    let mut ui = ui_of(
        r#"<box style="flex-direction: row; user-select: text"><text id="t" style="width: 100">some words to select</text><box id="btn" on-hover="bh" style="width: 100; height: 40"/></box>"#,
        400.0,
        100.0,
    );
    let btn = ui.find("btn").unwrap();
    move_to(&mut ui, 0.0, 5.0, 8.0);
    press(&mut ui, 1.0, 5.0, 8.0);
    move_to(&mut ui, 1.01, 40.0, 8.0);
    let a = move_to(&mut ui, 1.02, 150.0, 20.0);
    assert!(ui.input.text_sel.is_some_and(|s| s.dragging), "a text selection runs");
    assert_eq!(events(&a, "bh"), ["enter"]);
    assert_eq!(ui.hovered(), Some(btn));
    lift(&mut ui, 1.03, 150.0, 20.0);
}
