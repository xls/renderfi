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

fn finish_closing(t: &mut Test) {
    t.advance(TOAST_CLOSE_TIME + 0.01);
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
