//! Scroll chaining to gestures (docs/guide/scrolling.md, "Drags, scrolls
//! and pans"): a drag that starts in a scroll container goes to the
//! container when it can scroll that way, else up the tree to the next one
//! that takes it: an outer container or an `on-pan` recognizer. Gap 230 of
//! a React port: a drawer that a finger pulls down from its list at the top.

use rf_testkit::{Actions, TestApp, id};
use rf_widgets::Widgets;

/// The probe of the port (litty-native-app probes/pan-around-scroller):
/// a panel of 300 px at the bottom with `on-pan`, a bar of 40 px and a list
/// of 800 px in 260 px. `list_css` is added to the list.
fn sheet(panel_attrs: &str, list_css: &str) -> TestApp<Widgets> {
    let markup = format!(
        r#"<link rel="preset" href="html">
<body style="margin: 0">
<div id="panel" on-pan="panel.pan" {panel_attrs} style="position: absolute; left: 0; right: 0; bottom: 0; height: 300px; background: #333; display: flex; flex-direction: column">
  <div style="height: 40px; background: #555"></div>
  <div id="list" style="flex: 1; min-height: 0; overflow-y: auto; {list_css}">
    <div style="height: 800px; background: linear-gradient(#a33, #33a)"></div>
  </div>
</div>
</body>"#
    );
    TestApp::markup(&markup, (400.0, 600.0))
}

/// What a drag does not scroll: a finger's slop (the mouse scrolls all of its drag).
fn slop(touch: bool) -> f32 {
    if touch { renderfi::TOUCH_SLOP } else { 0.0 }
}

fn scroll_top(app: &TestApp<Widgets>, sel: &str) -> f32 {
    app.ui.scroll_offset(app.node(&id(sel))).1
}

fn set_scroll_top(app: &mut TestApp<Widgets>, sel: &str, y: f32) {
    let n = app.node(&id(sel));
    app.ui.scroll_to(n, renderfi::ScrollOptions { y: Some(y), behavior: renderfi::ScrollBehavior::Instant, ..Default::default() });
    app.frame();
    assert_eq!(scroll_top(app, sel), y);
}

/// The events of the pan actions of a drag.
fn pans(acts: &Actions) -> Vec<&'static str> {
    acts.0.iter().filter(|a| &*a.name == "panel.pan").map(|a| a.event).collect()
}

/// How far the last pan action says the pointer went down.
fn pan_dy(acts: &Actions) -> f32 {
    acts.0.iter().rev().find(|a| &*a.name == "panel.pan").map_or(0.0, |a| a.dy)
}

/// What a drag does in the probe, with a finger and with the mouse (the
/// mouse drags only a container with `scroll-drag: mouse`).
fn both(panel_attrs: &str, list_css: &str, check: impl Fn(&mut TestApp<Widgets>, bool)) {
    for touch in [true, false] {
        let mouse = if touch { "" } else { "scroll-drag: mouse;" };
        let mut app = sheet(panel_attrs, &format!("{mouse} {list_css}"));
        check(&mut app, touch);
    }
}

fn drag(app: &mut TestApp<Widgets>, touch: bool, sel: &str, dx: f32, dy: f32) -> Actions {
    let a = if touch { app.touch_drag_by(id(sel), dx, dy) } else { app.drag_by(id(sel), dx, dy) };
    app.settle();
    a
}

#[test]
fn a_drag_down_from_a_list_at_its_top_pans_the_panel() {
    both(r#"gesture-axis="y""#, "", |app, touch| {
        let top = app.rect(&id("panel")).y;
        assert_eq!(top, 300.0);
        let a = drag(app, touch, "list", 0.0, 80.0);
        assert_eq!(pans(&a).first(), Some(&"pan-start"), "touch {touch}: {:?}", a.names());
        assert_eq!(pans(&a).last(), Some(&"pan-end"));
        // the app moves the panel by the pan: 300 -> 380, as in Chromium
        assert_eq!(top + pan_dy(&a), 380.0);
        assert_eq!(scroll_top(app, "list"), 0.0, "the list stays");
    });
}

#[test]
fn a_list_that_has_scrolled_takes_the_drag_down() {
    both(r#"gesture-axis="y""#, "", |app, touch| {
        set_scroll_top(app, "list", 200.0);
        let a = drag(app, touch, "list", 0.0, 80.0);
        assert!(pans(&a).is_empty(), "touch {touch}: {:?}", a.names());
        assert_eq!(scroll_top(app, "list"), 120.0 + slop(touch));
    });
}

#[test]
fn a_drag_up_from_a_list_at_its_top_scrolls_it() {
    both(r#"gesture-axis="y""#, "", |app, touch| {
        let a = drag(app, touch, "list", 0.0, -80.0);
        assert!(pans(&a).is_empty(), "touch {touch}: {:?}", a.names());
        assert_eq!(scroll_top(app, "list"), 80.0 - slop(touch));
    });
}

#[test]
fn the_owner_keeps_the_drag_until_the_release() {
    both(r#"gesture-axis="y""#, "", |app, touch| {
        // the list reaches its top during the drag: it does not hand the rest on
        set_scroll_top(app, "list", 40.0);
        let a = drag(app, touch, "list", 0.0, 120.0);
        assert!(pans(&a).is_empty(), "touch {touch}: {:?}", a.names());
        assert_eq!(scroll_top(app, "list"), 0.0);
        // the pan keeps it too, also when the drag turns back up
        let (x, y) = { let r = app.rect(&id("list")); (r.x + 50.0, r.y + 50.0) };
        let a = if touch { app.touch_drag_steps((x, y), (x, y - 40.0), 1) } else { app.drag_steps((x, y), (x, y - 40.0), 1) };
        assert!(pans(&a).is_empty(), "a first move up: the list");
        app.settle();
        set_scroll_top(app, "list", 0.0);
        let mut steps = Vec::new();
        for dy in [20.0, 60.0, 10.0, -60.0] {
            steps.push((x, y + dy));
        }
        let a = path(app, touch, (x, y), &steps);
        assert_eq!(pans(&a).last(), Some(&"pan-end"), "touch {touch}: {:?}", a.names());
        assert_eq!(pan_dy(&a), -60.0);
        assert_eq!(scroll_top(app, "list"), 0.0);
    });
}

/// Press at `from`, move through `steps`, release at the last one.
fn path(app: &mut TestApp<Widgets>, touch: bool, from: (f32, f32), steps: &[(f32, f32)]) -> Actions {
    use renderfi::{Input, Modifiers, PointerButton, PointerEvent, PointerKind, PointerPhase};
    let finger = |phase, (x, y): (f32, f32)| Input::Pointer(PointerEvent { phase, x, y, kind: PointerKind::Touch, id: 1, ..Default::default() });
    let mut all = Vec::new();
    let mut send = |app: &mut TestApp<Widgets>, e: Input| all.extend(app.send(e).0);
    let last = *steps.last().unwrap();
    if touch {
        send(app, finger(PointerPhase::Down, from));
        for &s in steps {
            send(app, finger(PointerPhase::Move, s));
        }
        send(app, finger(PointerPhase::Up, last));
    } else {
        send(app, Input::PointerMove { x: from.0, y: from.1 });
        send(app, Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: Modifiers::default() });
        for &(x, y) in steps {
            send(app, Input::PointerMove { x, y });
        }
        send(app, Input::PointerUp { x: last.0, y: last.1, button: PointerButton::Primary });
    }
    app.settle();
    Actions(all)
}

#[test]
fn overscroll_contain_keeps_the_drag_in_the_list() {
    both(r#"gesture-axis="y""#, "overscroll-behavior: contain", |app, touch| {
        let a = drag(app, touch, "list", 0.0, 80.0);
        assert!(pans(&a).is_empty(), "touch {touch}: {:?}", a.names());
        assert_eq!(scroll_top(app, "list"), 0.0);
    });
}

#[test]
fn a_recognizer_with_touch_action_pan_y_leaves_the_drag_to_a_list_that_scrolls() {
    both(r#"gesture-axis="y""#, "", |app, touch| {
        let panel = app.node(&id("panel"));
        app.ui.set_style(panel, "touch-action: pan-y").unwrap();
        app.frame();
        set_scroll_top(app, "list", 100.0);
        let a = drag(app, touch, "list", 0.0, -60.0);
        assert!(pans(&a).is_empty(), "touch {touch}: {:?}", a.names());
        assert_eq!(scroll_top(app, "list"), 160.0 - slop(touch));
        // at the top, down: the recognizer
        set_scroll_top(app, "list", 0.0);
        let a = drag(app, touch, "list", 0.0, 60.0);
        assert_eq!(pans(&a).last(), Some(&"pan-end"), "touch {touch}: {:?}", a.names());
    });
}

#[test]
fn a_horizontal_pan_around_a_vertical_list_takes_the_sideways_drags() {
    both(r#"gesture-axis="x""#, "", |app, touch| {
        let a = drag(app, touch, "list", 80.0, 4.0);
        assert_eq!(pans(&a).last(), Some(&"pan-end"), "sideways: the pan, touch {touch}: {:?}", a.names());
        assert_eq!(scroll_top(app, "list"), 0.0);
        // down from the top: not the pan's axis, the list keeps it (its rubber band)
        let a = drag(app, touch, "list", 2.0, 80.0);
        assert!(pans(&a).is_empty(), "touch {touch}: {:?}", a.names());
        assert_eq!(scroll_top(app, "list"), 0.0);
        let a = drag(app, touch, "list", 2.0, -80.0);
        assert!(pans(&a).is_empty());
        assert!((scroll_top(app, "list") - (80.0 - slop(touch))).abs() < 0.01, "up: the list scrolls");
    });
}

/// A page that scrolls, with a list in it: a drag that the list cannot
/// take goes to the page, one neither can take goes to the panel.
#[test]
fn nested_scrollers_chain_to_the_outer_one_then_to_the_pan() {
    for touch in [true, false] {
        let mouse = if touch { "" } else { "scroll-drag: mouse;" };
        let markup = format!(
            r#"<link rel="preset" href="html">
<body style="margin: 0">
<div id="panel" on-pan="panel.pan" gesture-axis="y" style="position: absolute; left: 0; right: 0; bottom: 0; height: 400px">
  <div id="page" style="height: 400px; overflow-y: auto; {mouse}">
    <div style="height: 100px"></div>
    <div id="list" style="height: 200px; overflow-y: auto; {mouse}"><div style="height: 600px"></div></div>
    <div style="height: 500px"></div>
  </div>
</div>
</body>"#
        );
        let mut app = TestApp::markup(&markup, (400.0, 600.0));
        set_scroll_top(&mut app, "page", 50.0);
        // the list at its top, down: the page scrolls back
        let a = drag(&mut app, touch, "list", 0.0, 30.0);
        assert!(pans(&a).is_empty(), "touch {touch}: {:?}", a.names());
        let page = 20.0 + slop(touch);
        assert_eq!((scroll_top(&app, "list"), scroll_top(&app, "page")), (0.0, page));
        // up: the list first
        let a = drag(&mut app, touch, "list", 0.0, -30.0);
        assert!(pans(&a).is_empty());
        assert_eq!((scroll_top(&app, "list"), scroll_top(&app, "page")), (30.0 - slop(touch), page));
        // both at their top, down: the panel
        set_scroll_top(&mut app, "list", 0.0);
        set_scroll_top(&mut app, "page", 0.0);
        let a = drag(&mut app, touch, "list", 0.0, 60.0);
        assert_eq!(pans(&a).last(), Some(&"pan-end"), "touch {touch}: {:?}", a.names());
        assert_eq!((scroll_top(&app, "list"), scroll_top(&app, "page")), (0.0, 0.0));
    }
}

/// The wheel chains from the list to the page at its end and never pans.
#[test]
fn the_wheel_chains_to_the_outer_scroller_and_never_pans() {
    for contain in [false, true] {
        let list_css = if contain { "overscroll-behavior: contain" } else { "" };
        let markup = format!(
            r#"<link rel="preset" href="html">
<body style="margin: 0">
<div id="panel" on-pan="panel.pan" style="position: absolute; left: 0; right: 0; bottom: 0; height: 400px">
  <div id="page" style="height: 400px; overflow-y: auto">
    <div id="list" style="height: 200px; overflow-y: auto; {list_css}"><div style="height: 300px"></div></div>
    <div style="height: 500px"></div>
  </div>
</div>
</body>"#
        );
        let mut app = TestApp::markup(&markup, (400.0, 600.0));
        let mut seen = Vec::new();
        for _ in 0..3 {
            seen.extend(app.wheel(id("list"), 0.0, 80.0).0);
            app.settle();
        }
        assert!(pans(&Actions(seen)).is_empty());
        let page = if contain { 0.0 } else { 80.0 };
        assert_eq!((scroll_top(&app, "list"), scroll_top(&app, "page")), (100.0, page), "contain {contain}");
    }
}

// ---- gesture-claim (gap 605) ----------------------------------------------------------

/// Gap 605 of the port: a drawer below its top stop takes a push up on
/// its list, though the list could scroll that way (the web: the page's
/// `preventDefault` in its touchmove). Chromium: the panel grows 80 px,
/// the list stays at 0.
#[test]
fn a_recognizer_that_claims_up_takes_the_drag_from_a_list_that_could_scroll() {
    both(r#"gesture-axis="y" gesture-claim="up""#, "", |app, touch| {
        // the list at its top, up: the panel, all 80 px
        let a = drag(app, touch, "list", 0.0, -80.0);
        assert_eq!(pans(&a).first(), Some(&"pan-start"), "touch {touch}: {:?}", a.names());
        assert_eq!(pans(&a).last(), Some(&"pan-end"));
        assert_eq!(pan_dy(&a), -80.0);
        assert_eq!(scroll_top(app, "list"), 0.0, "the list stays");
        // the list has scrolled, down: not claimed, the list scrolls
        set_scroll_top(app, "list", 200.0);
        let a = drag(app, touch, "list", 0.0, 80.0);
        assert!(pans(&a).is_empty(), "touch {touch}: {:?}", a.names());
        assert_eq!(scroll_top(app, "list"), 120.0 + slop(touch));
        // the drawer is at its top stop: the app takes the claim away, and up scrolls the list
        let panel = app.node(&id("panel"));
        app.ui.set(panel, "gesture-claim", "").unwrap();
        set_scroll_top(app, "list", 0.0);
        let a = drag(app, touch, "list", 0.0, -80.0);
        assert!(pans(&a).is_empty(), "touch {touch}: {:?}", a.names());
        assert_eq!(scroll_top(app, "list"), 80.0 - slop(touch));
    });
}

/// The claim is read when the press passes the threshold: the app can
/// make it in its "press" action, drag by drag.
#[test]
fn a_claim_made_in_the_press_action_takes_that_drag() {
    use renderfi::{Input, PointerEvent, PointerKind, PointerPhase};
    for claim in [true, false] {
        let mut app = sheet(r#"gesture-axis="y" on-press="panel.press""#, "");
        let panel = app.node(&id("panel"));
        let finger = |phase, y: f32| Input::Pointer(PointerEvent { phase, x: 200.0, y, kind: PointerKind::Touch, id: 1, ..Default::default() });
        let mut seen = app.send(finger(PointerPhase::Down, 450.0)).0;
        assert!(seen.iter().any(|a| &*a.name == "panel.press"), "the press action comes first");
        if claim {
            app.ui.set(panel, "gesture-claim", "up").unwrap();
        }
        for i in 1..=4 {
            seen.extend(app.send(finger(PointerPhase::Move, 450.0 - 20.0 * i as f32)).0);
        }
        seen.extend(app.send(finger(PointerPhase::Up, 370.0)).0);
        app.settle();
        let seen = Actions(seen);
        if claim {
            assert_eq!((pans(&seen).last(), pan_dy(&seen)), (Some(&"pan-end"), -80.0));
            assert_eq!(scroll_top(&app, "list"), 0.0);
        } else {
            assert!(pans(&seen).is_empty());
            assert_eq!(scroll_top(&app, "list"), 70.0);
        }
    }
}

/// A sideways recognizer in a page that scrolls up and down, around a
/// list of cards that scrolls sideways: with `gesture-claim="x"` the
/// sideways drags are the recognizer's, and the page still scrolls.
#[test]
fn a_claim_on_a_sideways_pan_takes_the_drag_from_a_sideways_list() {
    for (claim, touch) in [("x", true), ("x", false), ("left", true), ("", true)] {
        let mouse = if touch { "" } else { "scroll-drag: mouse;" };
        let markup = format!(
            r#"<link rel="preset" href="html">
<body style="margin: 0">
<div id="page" style="position: absolute; inset: 0; overflow-y: auto; {mouse}">
  <div id="swipe" on-pan="panel.pan" gesture-axis="x" gesture-claim="{claim}" style="height: 200px">
    <div id="rail" style="display: flex; height: 200px; overflow-x: auto; {mouse}"><div style="flex: none; width: 1200px; height: 200px"></div></div>
  </div>
  <div style="height: 2000px"></div>
</div>
</body>"#
        );
        let mut app = TestApp::markup(&markup, (400.0, 600.0));
        let left = |app: &TestApp<Widgets>| app.ui.scroll_offset(app.node(&id("rail"))).0;
        // to the left: claimed, or the list of cards scrolls
        let a = drag(&mut app, touch, "rail", -80.0, 0.0);
        if claim.is_empty() {
            assert!(pans(&a).is_empty(), "no claim: {:?}", a.names());
            assert_eq!(left(&app), 80.0 - slop(touch));
        } else {
            assert_eq!(pans(&a).last(), Some(&"pan-end"), "claim {claim}, touch {touch}: {:?}", a.names());
            assert_eq!((left(&app), scroll_top(&app, "page")), (0.0, 0.0), "claim {claim}: nothing scrolls");
        }
        // to the right from a list that has scrolled: `left` does not claim it
        let rail = app.node(&id("rail"));
        app.ui.scroll_to(rail, renderfi::ScrollOptions { x: Some(300.0), behavior: renderfi::ScrollBehavior::Instant, ..Default::default() });
        app.frame();
        let a = drag(&mut app, touch, "rail", 80.0, 0.0);
        if claim == "x" {
            assert_eq!(pans(&a).last(), Some(&"pan-end"), "x claims both ways");
            assert_eq!(left(&app), 300.0);
        } else {
            assert!(pans(&a).is_empty(), "claim {claim:?}: {:?}", a.names());
            assert_eq!(left(&app), 220.0 + slop(touch));
        }
        // up: the page scrolls, whatever the claim
        let a = drag(&mut app, touch, "rail", 0.0, -80.0);
        assert!(pans(&a).is_empty());
        assert_eq!(scroll_top(&app, "page"), 80.0 - slop(touch), "claim {claim:?}, touch {touch}");
    }
}
