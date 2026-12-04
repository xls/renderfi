//! Tests of toasts: piles of one group, the close button, Escape, the
//! placements (also from a skin and a media query), timers that pause,
//! swipes with a finger, and every skin dark and light (pictures in
//! out/toasts for a look).

use renderfi::{Action, Input, Key, Modifiers, NodeId, Value};
use rf_testkit::TestApp;
use rf_widgets::Widgets;
use rf_widgets::skin::{self, Scheme, Skin};
use rf_widgets::toast::{TOAST_CLOSE_TIME, ToastKind, ToastPlacement, ToastSpec};
use rf_widgets::tree;
use std::path::PathBuf;

type Test = TestApp<Widgets>;

const PAGE: &str = r#"<box id="root" style="flex-direction: column; padding: 10; background-color: var(--rf-bg, #1e1f22); color: var(--rf-fg, #d8dbe0)"><text>Page</text></box>"#;

fn open(size: (f32, f32)) -> Test {
    let mut t = TestApp::markup(PAGE, size);
    t.expect_no_problems();
    t
}

/// A toast of the group `mail`, with a title, that sends `mail` events.
fn mail(t: &mut Test, text: &str) -> NodeId {
    let spec = ToastSpec { title: "Mail", text, group: "mail", timeout: 5.0, on_event: "mail", ..Default::default() };
    let n = t.app.show_toast(&mut t.ui, &spec).unwrap();
    t.frame();
    n
}

/// The (event, payload) of the actions named `name`.
fn events(actions: &[Action], name: &str) -> Vec<(String, Value)> {
    actions.iter().filter(|a| &*a.name == name).map(|a| (a.event.to_string(), a.payload.clone())).collect()
}

fn center(t: &Test, n: NodeId) -> (f32, f32) {
    let r = t.ui.screen_rect(n).unwrap();
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// The first child of `node` of type `ty`.
fn child(t: &Test, node: NodeId, ty: &str) -> NodeId {
    let want = tree::type_id(&t.ui, ty).unwrap();
    *tree::children(&t.ui, node).iter().find(|&&c| tree::is(&t.ui, c, want)).unwrap_or_else(|| panic!("no {ty}"))
}

/// Run frames for `seconds` (a toast with a time stamp waits for the next
/// minute, so `settle` would not end).
fn run(t: &mut Test, seconds: f64) {
    for _ in 0..(seconds / 0.05) as usize {
        t.advance(0.05);
    }
}

/// The slide out of every closing toast ends (a pile that is cleared
/// staggers its toasts).
fn finish_closing(t: &mut Test) {
    t.advance(TOAST_CLOSE_TIME + 4.0 * rf_widgets::toast::CLEAR_STAGGER);
    t.frame();
}

#[test]
fn toasts_of_one_group_make_a_pile_that_opens_and_clears() {
    let mut t = open((800.0, 600.0));
    let ids: Vec<NodeId> = ["one", "two", "three"].iter().map(|s| mail(&mut t, s)).collect();
    // one pile with a count of 3; the newest on top
    let pile = t.app.toast_group_of(ids[0]).expect("in a pile");
    assert!(ids.iter().all(|&n| t.app.toast_group_of(n) == Some(pile)));
    assert_eq!(t.ui.get(pile, "group"), Ok(Value::from("mail")));
    assert!(t.ui.has_class(pile, "stacked") && t.ui.has_class(pile, "deep"));
    let count = child(&t, pile, "toast-count");
    assert_eq!(t.ui.get(count, "text"), Ok(Value::from("3")));
    assert!(!t.ui.has_class(ids[2], "behind"));
    assert!(t.ui.has_class(ids[1], "behind") && t.ui.has_class(ids[0], "behind-2"));
    // a toast without a group is not in a pile
    let lone = t.app.toast(&mut t.ui, "Saved", ToastKind::Success, 0.0).unwrap();
    t.frame();
    assert_eq!(t.app.toast_group_of(lone), None);
    // a click opens the pile into a list, newest first
    let a = t.click(center(&t, ids[2]));
    assert!(events(&a.0, "mail").is_empty(), "the click opened the pile: {:?}", a.names());
    assert!(t.ui.has_class(pile, "expanded") && !t.ui.has_class(pile, "stacked"));
    assert_eq!(t.ui.get(pile, "expanded"), Ok(Value::Bool(true)));
    run(&mut t, 0.6); // (the toasts slide to their places)
    let ys: Vec<f32> = ids.iter().map(|&n| t.ui.screen_rect(n).unwrap().y).collect();
    assert!(ys[2] < ys[1] && ys[1] < ys[0], "a list, newest at the top: {ys:?}");
    // a click on a toast of the open pile is the app's
    let a = t.click(center(&t, ids[1]));
    assert_eq!(events(&a.0, "mail"), [("click".to_string(), Value::Null)]);
    // Show less closes the pile again
    let head = child(&t, pile, "toast-group-head");
    let less = child(&t, head, "toast-less");
    assert_eq!(t.ui.get(less, "text"), Ok(Value::from("Show less")));
    t.click(center(&t, less));
    assert!(t.ui.has_class(pile, "stacked"));
    // open it again; Clear all closes the three
    t.click(center(&t, ids[2]));
    let clear = child(&t, head, "toast-clear");
    assert_eq!(t.ui.get(clear, "text"), Ok(Value::from("Clear all")));
    let a = t.click(center(&t, clear));
    assert_eq!(events(&a.0, "mail"), vec![("close".to_string(), Value::from("clear")); 3]);
    assert_eq!(t.app.toasts(), [lone]);
    finish_closing(&mut t);
    assert!(ids.iter().all(|&n| t.ui.context().node(n).is_none()), "the toasts are gone");
    assert!(t.ui.context().node(pile).is_none(), "and the pile");
    // clear_toasts by group key, and a new pile for the same key later
    let again = mail(&mut t, "four");
    assert_ne!(t.app.toast_group_of(again), Some(pile));
    t.app.clear_toasts(&mut t.ui, Some("mail"));
    assert_eq!(t.app.toasts(), [lone]);
}

#[test]
fn the_title_is_the_group_key_and_toasts_have_a_time_stamp() {
    let mut t = open((800.0, 600.0));
    let spec = ToastSpec { title: "Calendar", text: "Meeting at 10", timeout: 0.0, ..Default::default() };
    let a = t.app.show_toast(&mut t.ui, &spec).unwrap();
    let b = t.app.show_toast(&mut t.ui, &ToastSpec { text: "Lunch at 12", ..spec }).unwrap();
    t.frame();
    assert_eq!(t.app.toast_group_of(a), t.app.toast_group_of(b));
    let pile = t.app.toast_group_of(a).unwrap();
    assert_eq!(t.ui.get(pile, "group"), Ok(Value::from("Calendar")));
    // the time stamp: now, then 2m ago, then 1h ago; the app wakes up for it
    let body = child(&t, b, "toast-body");
    let stamp = child(&t, child(&t, body, "toast-head"), "toast-time");
    assert_eq!(t.ui.get(stamp, "text"), Ok(Value::from("now")));
    assert_eq!(t.app.wake_at(), Some(t.ui.now() + 60.0));
    t.advance(125.0);
    assert_eq!(t.ui.get(stamp, "text-key"), Ok(Value::from("rf.toast.minutes")));
    assert_eq!(t.ui.get(stamp, "text-args"), Ok(Value::from("n=2")));
    t.advance(3600.0);
    assert_eq!(t.ui.get(stamp, "text-key"), Ok(Value::from("rf.toast.hours")));
    assert_eq!(t.ui.get(stamp, "text-args"), Ok(Value::from("n=1")));
    // sticky: no timer whatever the timeout
    let s = t.app.show_toast(&mut t.ui, &ToastSpec { text: "Sticky", timeout: 1.0, sticky: true, ..Default::default() }).unwrap();
    t.advance(10.0);
    assert!(t.app.toasts().contains(&s));
}

#[test]
fn the_close_button_and_escape_close_a_toast() {
    let mut t = open((800.0, 600.0));
    let spec = ToastSpec { text: "Saved", on_event: "saved", ..Default::default() };
    let a = t.app.show_toast(&mut t.ui, &spec).unwrap();
    t.frame();
    let close = child(&t, a, "toast-close");
    let acts = t.click(center(&t, close));
    assert_eq!(events(&acts.0, "saved"), [("close".to_string(), Value::from("close"))]);
    assert!(t.app.toasts().is_empty());
    // Escape on a focused toast
    let b = t.app.show_toast(&mut t.ui, &spec).unwrap();
    t.frame();
    t.ui.focus(Some(b));
    let acts = t.send(Input::Key { key: Key::Escape, pressed: true, mods: Modifiers::default() });
    assert_eq!(events(&acts.0, "saved"), [("close".to_string(), Value::from("escape"))]);
    assert!(t.app.toasts().is_empty());
    // Enter on a focused toast is a click
    let c = t.app.show_toast(&mut t.ui, &spec).unwrap();
    t.frame();
    t.ui.focus(Some(c));
    let acts = t.send(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
    assert_eq!(events(&acts.0, "saved"), [("click".to_string(), Value::Null)]);
    // the close button of a closed pile clears the pile
    let ids: Vec<NodeId> = ["one", "two"].iter().map(|s| mail(&mut t, s)).collect();
    let close = child(&t, ids[1], "toast-close");
    let acts = t.click(center(&t, close));
    assert_eq!(events(&acts.0, "mail"), vec![("close".to_string(), Value::from("clear")); 2]);
    // the app closes one
    t.app.dismiss_toast(&mut t.ui, c);
    assert_eq!(events(&t.app.take_actions(), "saved"), [("close".to_string(), Value::from("app"))]);
}

#[test]
fn timers_pause_under_the_pointer_and_while_a_pile_is_open() {
    let mut t = open((800.0, 600.0));
    let spec = ToastSpec { text: "Saved", timeout: 3.0, on_event: "saved", ..Default::default() };
    let a = t.app.show_toast(&mut t.ui, &spec).unwrap();
    t.frame();
    t.ui.set_time(1.0);
    t.hover(center(&t, a));
    t.advance(20.0);
    assert_eq!(t.app.toasts(), [a], "paused while the pointer is on it");
    t.leave();
    t.advance(1.9);
    assert_eq!(t.app.toasts(), [a], "2 seconds were left");
    t.advance(0.2);
    assert!(t.app.toasts().is_empty());
    assert_eq!(events(&t.app.take_actions(), "saved"), [("close".to_string(), Value::from("timeout"))]);
    // an open pile keeps its toasts
    let ids: Vec<NodeId> = ["one", "two"].iter().map(|s| mail(&mut t, s)).collect();
    t.click(center(&t, ids[1]));
    t.leave();
    t.advance(30.0);
    assert_eq!(t.app.toasts(), ids, "paused while open");
    assert!(t.app.expand_toast_group(&mut t.ui, "mail", false));
    t.advance(5.1);
    assert!(t.app.toasts().is_empty(), "closed again: the timers ran on");
}

#[test]
fn a_swipe_with_a_finger_closes_a_toast_and_a_short_one_springs_back() {
    let mut t = open((800.0, 600.0));
    let spec = ToastSpec { text: "Saved", on_event: "saved", ..Default::default() };
    let a = t.app.show_toast(&mut t.ui, &spec).unwrap();
    t.settle();
    let at = t.ui.screen_rect(a).unwrap();
    let (x, y) = center(&t, a);
    // a short drag towards the edge: it springs back
    let acts = t.touch_drag_steps((x, y), (x + 30.0, y), 4);
    assert!(events(&acts.0, "saved").is_empty());
    t.settle();
    assert_eq!(t.ui.screen_rect(a).unwrap().x, at.x, "back in its place");
    // away from the edge: nothing moves
    let acts = t.touch_drag_steps((x, y), (x - 200.0, y), 4);
    assert!(events(&acts.0, "saved").is_empty());
    // far towards the edge (bottom-right: to the right): it closes
    let acts = t.touch_drag_steps((x, y), (x + 200.0, y), 4);
    assert_eq!(events(&acts.0, "saved"), [("close".to_string(), Value::from("swipe"))]);
    assert!(t.ui.has_class(a, "swiped"));
    finish_closing(&mut t);
    assert!(t.ui.context().node(a).is_none());
    // at the top center (a phone) a swipe up closes it
    t.app.set_toast_placement(&mut t.ui, Some(ToastPlacement::TopCenter)).unwrap();
    let b = t.app.show_toast(&mut t.ui, &spec).unwrap();
    t.settle();
    let (x, y) = center(&t, b);
    let acts = t.touch_drag_steps((x, y), (x + 200.0, y), 4);
    assert!(events(&acts.0, "saved").is_empty(), "sideways does not close it");
    let acts = t.touch_drag_steps((x, y), (x, y - 100.0), 4);
    assert_eq!(events(&acts.0, "saved"), [("close".to_string(), Value::from("swipe"))]);
    // a closed pile goes as one
    t.app.set_toast_placement(&mut t.ui, Some(ToastPlacement::TopRight)).unwrap();
    let ids: Vec<NodeId> = ["one", "two", "three"].iter().map(|s| mail(&mut t, s)).collect();
    run(&mut t, 0.5);
    let (x, y) = center(&t, ids[2]);
    let acts = t.touch_drag_steps((x, y), (x + 250.0, y), 4);
    assert_eq!(events(&acts.0, "mail"), vec![("close".to_string(), Value::from("swipe")); 3]);
}

fn stack_rect(t: &Test, toast: NodeId) -> renderfi::Rect {
    t.ui.screen_rect(toast).unwrap()
}

#[test]
fn placements_from_the_toaster_a_skin_and_the_window_width() {
    // the default: bottom right
    let mut t = open((800.0, 600.0));
    let a = t.app.toast(&mut t.ui, "Saved", ToastKind::Info, 0.0).unwrap();
    t.settle();
    assert_eq!(t.app.toast_placement(), ToastPlacement::BottomRight);
    let r = stack_rect(&t, a);
    assert!(r.x + r.width > 760.0 && r.y + r.height > 560.0, "{r:?}");
    // every placement through the toaster's attribute
    let stack = t.app.toast_stack(&mut t.ui).unwrap();
    for p in ToastPlacement::ALL {
        t.ui.set(stack, "placement", p.name()).unwrap();
        t.settle();
        assert_eq!(t.app.toast_placement(), p);
        let r = stack_rect(&t, a);
        let mid = r.x + r.width / 2.0;
        let (top, left, center) = (p.name().starts_with("top"), p.name().ends_with("left"), p.name().ends_with("center"));
        assert_eq!(r.y < 300.0, top, "{}: {r:?}", p.name());
        if center {
            assert!((mid - 400.0).abs() < 1.0, "{}: {r:?}", p.name());
        } else {
            assert_eq!(mid < 400.0, left, "{}: {r:?}", p.name());
        }
    }
    // a toaster in the markup
    let mut t = TestApp::markup(r#"<box><toast-stack id="toaster" placement="top-left"/></box>"#, (800.0, 600.0));
    let a = t.app.toast(&mut t.ui, "Saved", ToastKind::Info, 0.0).unwrap();
    t.settle();
    assert_eq!(t.app.toast_stack(&mut t.ui).unwrap(), t.ui.find("toaster").unwrap());
    let r = stack_rect(&t, a);
    assert!(r.x < 30.0 && r.y < 30.0, "{r:?}");
}

#[test]
fn harbor_shows_toasts_at_the_top_right_and_across_the_top_of_a_phone() {
    // a wide window: top right
    let mut t = open((1200.0, 800.0));
    skin::set(&mut t.ui, Skin::Harbor).unwrap();
    t.settle();
    let a = t.app.toast(&mut t.ui, "Saved", ToastKind::Info, 0.0).unwrap();
    t.settle();
    assert_eq!(t.app.toast_placement(), ToastPlacement::TopRight);
    let r = stack_rect(&t, a);
    assert!(r.x + r.width > 1170.0 && r.y < 30.0, "{r:?}");
    assert!((340.0..=360.0).contains(&r.width), "about 350 wide: {r:?}");
    // a phone, 390 px wide: across the top, as wide as the window less the margins
    let mut t = open((390.0, 844.0));
    skin::set(&mut t.ui, Skin::Harbor).unwrap();
    t.settle();
    let a = t.app.toast(&mut t.ui, "Saved", ToastKind::Info, 0.0).unwrap();
    t.settle();
    assert_eq!(t.app.toast_placement(), ToastPlacement::TopCenter);
    let r = stack_rect(&t, a);
    assert!(r.y < 30.0 && r.x > 4.0 && r.x < 20.0 && (r.x + r.width - (390.0 - r.x)).abs() < 1.0, "{r:?}");
    // the window grows: top right again
    t.set_size(1000.0, 700.0);
    t.settle();
    assert_eq!(t.app.toast_placement(), ToastPlacement::TopRight);
    // other skins keep the bottom right on a wide window
    let mut t = open((1200.0, 800.0));
    skin::set(&mut t.ui, Skin::Slate).unwrap();
    t.settle();
    t.app.toast(&mut t.ui, "Saved", ToastKind::Info, 0.0).unwrap();
    t.settle();
    assert_eq!(t.app.toast_placement(), ToastPlacement::BottomRight);
}

/// Show a pile, a toast with a title and an app icon, and plain toasts.
fn show_all(t: &mut Test) -> NodeId {
    let pile: Vec<NodeId> = ["Lunch with Ana at 12", "Your order is on its way", "3 new photos"]
        .iter()
        .map(|s| t.app.show_toast(&mut t.ui, &ToastSpec { title: "Messages", text: s, ..Default::default() }).unwrap())
        .collect();
    let app = ToastSpec { title: "Calendar", text: "Design review in 10 minutes", icon: "rf-calendar", action_label: "Join", action: "join", ..Default::default() };
    t.app.show_toast(&mut t.ui, &app).unwrap();
    t.app.toast(&mut t.ui, "Saved scene.blend", ToastKind::Success, 0.0).unwrap();
    t.app.toast(&mut t.ui, "Render failed: no camera", ToastKind::Error, 0.0).unwrap();
    pile[2]
}

fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/toasts")
}

/// Every skin, dark and light, draws the toaster without a warning: a
/// closed pile, an open one, and a phone. The pictures go to out/toasts.
#[test]
fn every_skin_draws_the_toaster_dark_and_light() {
    for s in Skin::ALL {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let what = format!("{}-{}", s.name(), scheme.class());
            for (size, phone) in [((1100.0, 700.0), false), ((390.0, 844.0), true)] {
                let mut t = open(size);
                skin::set(&mut t.ui, s).unwrap();
                skin::set_scheme(&mut t.ui, scheme);
                let top = show_all(&mut t);
                run(&mut t, 1.0);
                let _ = t.ui.take_warnings();
                let name = if phone { format!("{what}-phone") } else { what.clone() };
                t.save_screenshot(&out_dir().join(format!("{name}.png")));
                let warnings = t.ui.take_warnings();
                assert!(warnings.is_empty(), "{name}: {warnings:#?}");
                if !phone {
                    t.click(center(&t, top));
                    run(&mut t, 1.0);
                    t.save_screenshot(&out_dir().join(format!("{name}-open.png")));
                    let warnings = t.ui.take_warnings();
                    assert!(warnings.is_empty(), "{name} open: {warnings:#?}");
                }
            }
        }
    }
}

// ---- motion -----------------------------------------------------------------------

/// Where `n` is drawn now (glides, motion values and transforms count).
fn drawn_y(t: &Test, n: NodeId) -> f32 {
    renderfi::map_rect(&t.ui.node_to_screen(n).unwrap(), &t.ui.layout(n).unwrap().rect).y
}

/// Frames of 16 ms for `seconds`; `f` sees each frame.
fn frames(t: &mut Test, seconds: f64, mut f: impl FnMut(&Test)) {
    for _ in 0..(seconds / 0.016) as usize {
        t.advance(0.016);
        f(t);
    }
}

/// The values only grow (`up`), or only shrink, with a little room for rounding.
fn monotonic(values: &[f32], up: bool) -> bool {
    values.windows(2).all(|w| if up { w[1] >= w[0] - 0.5 } else { w[1] <= w[0] + 0.5 })
}

fn opacity(t: &Test, n: NodeId) -> f32 {
    t.ui.computed(n, "opacity").and_then(|v| v.as_f32()).unwrap()
}

#[test]
fn a_pile_slides_open_and_closed() {
    let mut t = open((800.0, 600.0));
    let ids: Vec<NodeId> = ["one", "two", "three"].iter().map(|s| mail(&mut t, s)).collect();
    run(&mut t, 1.0);
    let pile = t.app.toast_group_of(ids[0]).unwrap();
    let head = child(&t, pile, "toast-group-head");
    // open: the oldest slides down from under the newest; the order stays; the header fades in
    t.click(center(&t, ids[2]));
    let mut rel = vec![drawn_y(&t, ids[0]) - drawn_y(&t, ids[2])];
    let mut fade = vec![opacity(&t, head)];
    frames(&mut t, 0.8, |t| {
        let (a, b, c) = (drawn_y(t, ids[0]), drawn_y(t, ids[1]), drawn_y(t, ids[2]));
        assert!(c <= b + 0.5 && b <= a + 0.5, "the order of the list holds in every frame: {a} {b} {c}");
        rel.push(a - c);
        fade.push(opacity(t, head));
    });
    assert!(rel.len() > 10 && rel[1] < rel[rel.len() - 1] - 20.0, "it moves over frames: {rel:?}");
    assert!(monotonic(&rel, true), "down only: {rel:?}");
    let still = t.ui.screen_rect(ids[0]).unwrap().y - t.ui.screen_rect(ids[2]).unwrap().y;
    assert!((rel[rel.len() - 1] - still).abs() < 0.5, "it ends at its place in the list: {rel:?} {still}");
    assert!(monotonic(&fade, true) && fade[0] < 0.5 && fade[fade.len() - 1] == 1.0, "the header fades in: {fade:?}");
    // close: back under the newest; the header fades out
    let less = child(&t, head, "toast-less");
    t.click(center(&t, less));
    let mut rel = vec![drawn_y(&t, ids[0]) - drawn_y(&t, ids[2])];
    let mut fade = vec![];
    frames(&mut t, 0.8, |t| {
        rel.push(drawn_y(t, ids[0]) - drawn_y(t, ids[2]));
        fade.push(opacity(t, head));
    });
    assert!(rel[1] > rel[rel.len() - 1] + 20.0, "it moves over frames: {rel:?}");
    assert!(monotonic(&rel, false), "up only: {rel:?}");
    assert!(rel[rel.len() - 1] < 16.0, "it ends under the newest, peeking out: {rel:?}");
    assert!(monotonic(&fade, false) && fade[fade.len() - 1] == 0.0, "the header fades out: {fade:?}");
}

#[test]
fn toasts_glide_into_the_gap_and_make_room() {
    let mut t = open((800.0, 600.0));
    let spec = ToastSpec { text: "Saved", on_event: "saved", ..Default::default() };
    let a = t.app.show_toast(&mut t.ui, &spec).unwrap();
    run(&mut t, 0.6);
    // a new toast: the one there moves up to make room (bottom right: the newest at the bottom)
    let b = t.app.show_toast(&mut t.ui, &spec).unwrap();
    let mut ys = vec![drawn_y(&t, a)];
    frames(&mut t, 0.6, |t| ys.push(drawn_y(t, a)));
    assert!(ys[1] > ys[ys.len() - 1] + 10.0 && monotonic(&ys, false), "up only, over frames: {ys:?}");
    assert!((ys[ys.len() - 1] - t.ui.screen_rect(a).unwrap().y).abs() < 0.5);
    // the new one closes: the other moves down into its place; the close event comes once
    t.take_log();
    t.click(center(&t, child(&t, b, "toast-close")));
    assert_eq!(t.ui.get(b, "inert"), Ok(Value::Bool(true)), "a closing toast takes no input");
    let mut ys = vec![drawn_y(&t, a)];
    frames(&mut t, 0.6, |t| ys.push(drawn_y(t, a)));
    assert!(ys[1] < ys[ys.len() - 1] - 10.0 && monotonic(&ys, true), "down only, over frames: {ys:?}");
    assert!((ys[ys.len() - 1] - t.ui.screen_rect(a).unwrap().y).abs() < 0.5);
    assert!(t.ui.context().node(b).is_none());
    let closes = t.take_log().iter().filter(|x| &*x.name == "saved" && x.event == "close").count();
    assert_eq!(closes, 1, "one close event");
    // Clear all: the cards leave one after the other, the newest first; the first toast moves back
    let ids: Vec<NodeId> = ["one", "two", "three"].iter().map(|s| mail(&mut t, s)).collect();
    assert!(t.app.expand_toast_group(&mut t.ui, "mail", true));
    run(&mut t, 0.6);
    let pile = t.app.toast_group_of(ids[0]).unwrap();
    let head = child(&t, pile, "toast-group-head");
    t.click(center(&t, child(&t, head, "toast-clear")));
    let delays: Vec<Value> = ids.iter().map(|&n| t.ui.get(n, "animation-delay").unwrap_or(Value::Null)).collect();
    assert!(delays[2] != delays[1] && delays[1] != delays[0], "staggered: {delays:?}");
    let mut ys = vec![drawn_y(&t, a)];
    frames(&mut t, 0.8, |t| ys.push(drawn_y(t, a)));
    assert!(monotonic(&ys, true), "the first toast moves back down without a jump: {ys:?}");
    assert_eq!(t.app.toasts(), [a]);
    assert!(ids.iter().all(|&n| t.ui.context().node(n).is_none()) && t.ui.context().node(pile).is_none());
}

#[test]
fn less_motion_puts_toasts_in_place_at_once() {
    let mut t = open((800.0, 600.0));
    t.ui.set_reduced_motion(true);
    let ids: Vec<NodeId> = ["one", "two", "three"].iter().map(|s| mail(&mut t, s)).collect();
    t.frame();
    t.click(center(&t, ids[2]));
    t.advance(0.016);
    let rel = drawn_y(&t, ids[0]) - drawn_y(&t, ids[2]);
    let still = t.ui.screen_rect(ids[0]).unwrap().y - t.ui.screen_rect(ids[2]).unwrap().y;
    assert!((rel - still).abs() < 0.5 && still > 100.0, "open at once: {rel} {still}");
    // a toast that closes goes at once
    t.app.dismiss_toast(&mut t.ui, ids[1]);
    t.advance(0.016);
    assert!(t.ui.context().node(ids[1]).is_none());
}

/// Every skin, dark and light, over a busy background: an open pile shows
/// its header as pills with a backing, and its close button does not
/// cover them. The pictures go to out/toasts.
#[test]
fn the_header_of_an_open_pile_is_readable_in_every_skin() {
    let busy = r#"<box id="root" style="flex-direction: column; padding: 10; gap: 4; background-color: var(--rf-bg, #1e1f22)">
        <box style="flex-direction: row; gap: 6; justify-content: flex-end"><button>Default</button><button>Harbor</button><button>Liquid Glass</button><button>Platform</button><checkbox checked="true">Dark</checkbox></box>
        <text style="font-size: 28; align-self: flex-end">Busy header text under the toasts</text></box>"#;
    for s in Skin::ALL {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let mut t = TestApp::markup(busy, (900.0, 600.0));
            skin::set(&mut t.ui, s).unwrap();
            skin::set_scheme(&mut t.ui, scheme);
            t.app.set_toast_placement(&mut t.ui, Some(ToastPlacement::TopRight)).unwrap();
            let ids: Vec<NodeId> = ["one", "two", "three"].iter().map(|s| mail(&mut t, s)).collect();
            run(&mut t, 0.5);
            t.click(center(&t, ids[2]));
            run(&mut t, 0.8);
            let pile = t.app.toast_group_of(ids[0]).unwrap();
            let head = child(&t, pile, "toast-group-head");
            let title_node = child(&t, head, "toast-group-title");
            let title = t.ui.screen_rect(title_node).unwrap();
            let close = t.ui.screen_rect(child(&t, ids[2], "toast-close")).unwrap();
            let apart = close.y >= title.y + title.height || close.x >= title.x + title.width || close.y + close.height <= title.y;
            assert!(apart, "{} {}: the close button covers the title: {close:?} {title:?}", s.name(), scheme.class());
            let bg = t.ui.computed(title_node, "background-color").unwrap();
            assert!(matches!(bg, Value::Color(c) if c & 0xff != 0), "{} {}: the title has a backing: {bg:?}", s.name(), scheme.class());
            t.save_screenshot(&out_dir().join(format!("pile-header-{}-{}.png", s.name(), scheme.class())));
            let w = t.ui.take_warnings();
            assert!(w.is_empty(), "{}: {w:#?}", s.name());
        }
    }
}
