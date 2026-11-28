//! The carousel: swipes and flings that snap, looping, autoplay and its
//! pauses, keys, arrows and dots, screen readers, the four effects, lazy
//! slides, and what a moving slide costs.

mod common;

use common::*;
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, Value};
use rf_render::{Cmd, Fill};
use rf_testkit::{Golden, css, id};
use rf_widgets::carousel::{self, Effect};

const COLORS: [&str; 6] = ["#c0392b", "#2980b9", "#27ae60", "#8e44ad", "#d35400", "#16a085"];

/// A 400 x 200 carousel with `slides` slides at the top left of the window.
fn markup(attrs: &str, slides: usize, inside: impl Fn(usize) -> String) -> String {
    let mut m = format!(r#"<box style="width: 800; height: 600; background-color: #101418"><carousel id="c" {attrs} style="width: 400; height: 200">"#);
    for i in 0..slides {
        m += &format!(r#"<box id="s{i}" style="background-color: {}; align-items: center; justify-content: center">{}</box>"#, COLORS[i % COLORS.len()], inside(i));
    }
    m + "</carousel></box>"
}

fn open(attrs: &str, slides: usize) -> Test {
    Test::open(&markup(attrs, slides, |i| format!(r#"<text text="Slide {}" style="color: #ffffff; font-size: 24"/>"#, i + 1)))
}

/// Frames for `seconds` at 60 a second. A frame is drawn each time, as in
/// an app: widgets tick once per frame shown.
fn run(t: &mut Test, seconds: f64) {
    let frames = (seconds * 60.0).round() as usize;
    for _ in 0..frames {
        t.ui.display_list();
        t.advance(1.0 / 60.0);
    }
    t.ui.display_list();
    t.frame();
}

fn index(t: &mut Test) -> usize {
    let c = t.by_id("c");
    let i = carousel::index(&mut t.ui, c).unwrap();
    assert_eq!(t.ui.get(c, "index"), Ok(Value::Int(i as i64)), "the property follows");
    i
}

fn position(t: &mut Test) -> (f32, bool) {
    let c = t.by_id("c");
    carousel::position(&mut t.ui, c).unwrap()
}

/// Where a slide is on screen: left edge and width. None: it is not
/// drawn (its colour is not in the display list) or out of view.
fn on_screen(t: &mut Test, slide: &str) -> Option<(f32, f32)> {
    let node = t.ui.find(slide)?;
    let i: usize = slide[1..].parse().unwrap();
    let color = u32::from_str_radix(&COLORS[i % COLORS.len()][1..], 16).unwrap();
    let drawn = t.ui.display_list().flatten().cmds.iter().any(|c| matches!(c, Cmd::Rect { fill: Fill::Solid(c), .. } if c & 0xFF_FFFF == color));
    let r = t.ui.screen_rect(node)?;
    (drawn && r.x < 400.0 && r.x + r.width > 0.0).then_some((r.x, r.width))
}

/// A swipe with the clock running: from `from` by `dx` in `seconds`.
fn swipe(t: &mut Test, from: (f32, f32), dx: f32, seconds: f64) {
    let steps = 6;
    t.send(Input::PointerMove { x: from.0, y: from.1 });
    t.send(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: Modifiers::default() });
    for i in 1..=steps {
        t.ui.display_list();
        t.ui.set_time(t.now() + seconds / steps as f64);
        t.send(Input::PointerMove { x: from.0 + dx * i as f32 / steps as f32, y: from.1 });
    }
    t.send(Input::PointerUp { x: from.0 + dx, y: from.1, button: PointerButton::Primary });
}

#[test]
fn the_parts_are_made_and_far_slides_have_no_place() {
    let mut t = open("", 5);
    t.expect(css("carousel-arrow")).count(2);
    t.expect(css("carousel-dot")).count(5);
    t.expect(css("carousel-dot.selected")).count(1);
    let dots: Vec<NodeId> = t.resolve(&css("carousel-dot")).iter().map(|f| f.node).collect();
    assert_eq!(t.resolve(&css("carousel-dot.selected"))[0].node, dots[0]);
    // the current slide fills the carousel; the next one has a place (it
    // is not drawn) and the ones further away have an empty box
    assert_eq!(on_screen(&mut t, "s0"), Some((0.0, 400.0)));
    let s1 = t.by_id("s1");
    assert!(t.ui.layout(s1).unwrap().rect.width == 400.0 && on_screen(&mut t, "s1").is_none());
    for far in ["s2", "s3", "s4"] {
        let node = t.by_id(far);
        assert_eq!(t.ui.layout(node).unwrap().rect.width, 0.0, "{far} is hidden");
    }
    // the arrows sit at the middle of the sides, the dots at the bottom, over the slides
    let (prev, next, row) = (t.rect(&css("carousel-arrow.prev")), t.rect(&css("carousel-arrow.next")), t.rect(&css("carousel-dots")));
    assert!(prev.x == 8.0 && next.x + next.width == 392.0 && (prev.y + prev.height / 2.0 - 100.0).abs() <= 1.0, "{prev:?} {next:?}");
    assert!((row.x + row.width / 2.0 - 200.0).abs() <= 1.0 && row.y + row.height == 192.0, "{row:?}");
    assert_eq!(t.ui.hit_test(next.x + 2.0, next.y + next.height / 2.0), Some(t.node(&css("carousel-arrow.next"))));

    // parts can be turned off
    let c = t.by_id("c");
    t.ui.set(c, "arrows", false).unwrap();
    t.ui.set(c, "dots", false).unwrap();
    t.frame();
    assert!(!t.is_visible(&css("carousel-arrow").first()) && !t.is_visible(&css("carousel-dots")));
    // one slide: nothing to go to, no parts
    let t = open("", 1);
    t.expect(css("carousel-arrow")).count(0);
    t.expect(css("carousel-dots")).count(0);
}

#[test]
fn a_drag_follows_the_pointer_and_snaps_to_a_slide() {
    let mut t = open(r#"on-change="moved""#, 4);
    // a short drag: the slide follows, then springs back
    t.send(Input::PointerMove { x: 300.0, y: 100.0 });
    t.send(Input::PointerDown { x: 300.0, y: 100.0, button: PointerButton::Primary, mods: Modifiers::default() });
    t.send(Input::PointerMove { x: 200.0, y: 100.0 });
    assert_eq!(position(&mut t), (0.25, true));
    let shown = (on_screen(&mut t, "s0"), on_screen(&mut t, "s1"));
    assert_eq!(shown, (Some((-100.0, 400.0)), Some((300.0, 400.0))));
    t.send(Input::PointerUp { x: 200.0, y: 100.0, button: PointerButton::Primary });
    run(&mut t, 1.0);
    assert_eq!((position(&mut t), index(&mut t)), ((0.0, false), 0));
    assert!(t.take_log().iter().all(|a| &*a.name != "moved"), "it did not change");

    // more than half way: on to the next slide, and the app hears of it
    t.drag_steps((350.0, 100.0), (100.0, 100.0), 5);
    assert!(position(&mut t).1, "it glides on");
    run(&mut t, 1.0);
    assert_eq!((position(&mut t), index(&mut t)), ((1.0, false), 1));
    let log = t.take_log();
    let moved: Vec<&Value> = log.iter().filter(|a| &*a.name == "moved").map(|a| &a.payload).collect();
    assert_eq!(moved, [&Value::Int(1)]);
    let s1 = on_screen(&mut t, "s1");
    assert_eq!(s1, Some((0.0, 400.0)));
    t.expect(css("carousel-dot.selected")).count(1);
    let dots: Vec<NodeId> = t.resolve(&css("carousel-dot")).iter().map(|f| f.node).collect();
    assert_eq!(t.resolve(&css("carousel-dot.selected"))[0].node, dots[1]);

    // past the first slide the track gives way only half, and comes back
    t.drag_steps((100.0, 100.0), (350.0, 100.0), 5); // back to slide 0
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 0);
    t.send(Input::PointerMove { x: 100.0, y: 100.0 });
    t.send(Input::PointerDown { x: 100.0, y: 100.0, button: PointerButton::Primary, mods: Modifiers::default() });
    t.send(Input::PointerMove { x: 300.0, y: 100.0 });
    assert_eq!(position(&mut t).0, -0.25);
    t.send(Input::PointerUp { x: 300.0, y: 100.0, button: PointerButton::Primary });
    run(&mut t, 1.0);
    assert_eq!((position(&mut t), index(&mut t)), ((0.0, false), 0));
}

#[test]
fn a_fling_goes_on_and_rests_on_a_slide() {
    let mut t = open("", 6);
    // a short, fast swipe: less than half a slide, but it goes on
    swipe(&mut t, (300.0, 100.0), -90.0, 0.06);
    let (pos, moving) = position(&mut t);
    assert!(moving && pos < 0.5, "{pos}");
    run(&mut t, 3.0);
    let (pos, moving) = position(&mut t);
    assert!(!moving && pos >= 1.0 && pos.fract() == 0.0, "rests on a slide further on: {pos}");
    assert_eq!(index(&mut t), pos as usize);
    // a slow swipe of the same length springs back
    let before = index(&mut t);
    swipe(&mut t, (300.0, 100.0), -90.0, 3.0);
    run(&mut t, 2.0);
    assert_eq!(index(&mut t), before);
    // a press holds a slide that glides
    swipe(&mut t, (300.0, 100.0), 120.0, 0.05);
    run(&mut t, 0.05);
    assert!(position(&mut t).1);
    t.send(Input::PointerDown { x: 200.0, y: 100.0, button: PointerButton::Primary, mods: Modifiers::default() });
    let held = position(&mut t).0;
    run(&mut t, 0.2);
    assert_eq!(position(&mut t).0, held, "held while the button is down");
    t.send(Input::PointerUp { x: 200.0, y: 100.0, button: PointerButton::Primary });
    run(&mut t, 3.0);
    assert!(!position(&mut t).1 && position(&mut t).0.fract() == 0.0);

    // less motion: no glide, the slide is there at once
    let mut t = open("", 4);
    t.ui.set_reduced_motion(true);
    t.drag_steps((350.0, 100.0), (100.0, 100.0), 5);
    assert_eq!((position(&mut t), index(&mut t)), ((1.0, false), 1));
}

#[test]
fn keys_arrows_and_dots() {
    let mut t = open("", 4);
    t.focus(&id("c"));
    t.key(Key::Right);
    t.key(Key::Right); // a second press while it glides adds up
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 2);
    t.key(Key::Left);
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 1);
    t.key(Key::End);
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 3);
    // no loop: the last slide is the end
    t.key(Key::Right);
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 3);
    t.key(Key::Home);
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 0);
    t.key(Key::PageDown);
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 1);

    // the arrows
    t.click(css("carousel-arrow.next"));
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 2);
    t.click(css("carousel-arrow.prev"));
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 1);
    // a dot
    t.click(css("carousel-dot").nth(3));
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 3);
    // from code, and through the property (a binding)
    let c = t.by_id("c");
    assert!(carousel::go_to(&mut t.ui, c, 0));
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 0);
    t.ui.set(c, "index", 2i64).unwrap();
    t.frame();
    assert!(position(&mut t).1, "it glides there");
    run(&mut t, 1.0);
    assert_eq!((position(&mut t), index(&mut t)), ((2.0, false), 2));
    assert!(carousel::previous(&mut t.ui, c) && carousel::next(&mut t.ui, c));
}

#[test]
fn a_looping_carousel_goes_around() {
    let mut t = open(r#"loop="true""#, 4);
    t.focus(&id("c"));
    // back from the first slide: the last one comes in from the left
    t.key(Key::Left);
    run(&mut t, 0.05);
    let (pos, moving) = position(&mut t);
    assert!(moving && pos < 0.0, "{pos}");
    let s3 = on_screen(&mut t, "s3").expect("the last slide comes in");
    let s0 = on_screen(&mut t, "s0").unwrap();
    assert!(s3.0 < 0.0 && s0.0 > 0.0 && (s0.0 - s3.0 - 400.0).abs() < 0.01, "{s3:?} {s0:?}");
    run(&mut t, 1.0);
    assert_eq!((position(&mut t), index(&mut t)), ((3.0, false), 3));
    // and on from the last one to the first
    t.key(Key::Right);
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 0);
    // a dot takes the short way around: from 0 to 3 is one step back
    t.click(css("carousel-dot").nth(3));
    run(&mut t, 0.05);
    assert!(position(&mut t).0 < 0.0);
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 3);
    // a drag goes around too
    t.drag_steps((350.0, 100.0), (100.0, 100.0), 5);
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 0);
}

#[test]
fn autoplay_goes_on_by_itself_and_waits_for_the_user() {
    let mut t = Test::open(&markup(r#"autoplay="2" loop="true""#, 3, |i| format!(r#"<button id="b{i}"><text text="Open {i}"/></button>"#)));
    t.move_to((600.0, 500.0));
    // nothing moves, and the app can sleep until the timer
    assert!(!t.ui.is_animating());
    let wait = t.ui.next_frame_in().expect("a timer");
    assert!((wait - 2.0).abs() < 0.01, "{wait}");
    run(&mut t, 1.9);
    assert_eq!(index(&mut t), 0);
    run(&mut t, 0.8);
    assert_eq!(index(&mut t), 1);
    run(&mut t, 2.2);
    assert_eq!(index(&mut t), 2);
    run(&mut t, 2.2);
    assert_eq!(index(&mut t), 0, "around");

    // the pointer over it (also over a slide): it waits
    t.move_to((200.0, 20.0));
    run(&mut t, 5.0);
    assert_eq!(index(&mut t), 0);
    // the pointer leaves: on after a full interval
    t.move_to((600.0, 500.0));
    run(&mut t, 1.5);
    assert_eq!(index(&mut t), 0);
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 1);

    // the focus inside it (a button in a slide): it waits
    t.focus(&id("b1"));
    run(&mut t, 5.0);
    assert_eq!(index(&mut t), 1);
    // the focus on the carousel itself: it waits too; Space pauses for good
    t.focus(&id("c"));
    run(&mut t, 5.0);
    assert_eq!(index(&mut t), 1);
    t.key(Key::Char(' '));
    t.ui.focus(None);
    t.frame();
    run(&mut t, 5.0);
    assert_eq!(index(&mut t), 1, "paused");
    t.focus(&id("c"));
    t.key(Key::Char(' '));
    t.ui.focus(None);
    t.frame();
    run(&mut t, 2.5);
    assert_eq!(index(&mut t), 2, "resumed");

    // the user asked for less motion: no autoplay
    t.ui.set_reduced_motion(true);
    run(&mut t, 6.0);
    assert_eq!(index(&mut t), 2);
}

#[test]
fn screen_readers_find_the_buttons_the_tabs_and_the_slides() {
    let mut t = open("", 3);
    t.focus(&id("c"));
    t.key(Key::Right);
    run(&mut t, 1.0);
    let tree = t.ui.dump_accessibility();
    for line in [
        "group \"Carousel\"",
        "button \"Previous slide\"",
        "button \"Next slide\"",
        "tablist \"Slides\"",
        "tab \"Slide 1 of 3\"",
        "tab \"Slide 2 of 3\"",
        "group \"Slide 2 of 3\"",
    ] {
        assert!(tree.contains(line), "no {line:?} in\n{tree}");
    }
    // the current tab is selected; the arrow and dot nodes are not there twice
    let selected: Vec<&str> = tree.lines().filter(|l| l.contains("selected")).collect();
    assert!(selected.len() == 1 && selected[0].contains("Slide 2 of 3"), "{tree}");
    assert_eq!(tree.matches("Next slide").count(), 1, "{tree}");
    // the actions work
    let c = t.by_id("c");
    let root = t.ui.accessibility_tree().unwrap();
    // (a part of the widget, not the slide node of the same name)
    fn find(n: &renderfi::AccessNode, name: &str) -> Option<u64> {
        if n.name == name && n.virtual_id != 0 { Some(n.virtual_id) } else { n.children.iter().find_map(|c| find(c, name)) }
    }
    let virtual_id = |name: &str| find(&root, name).unwrap_or_else(|| panic!("{name}"));
    assert!(t.ui.access_action(c, virtual_id("Next slide"), "click"));
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 2);
    assert!(t.ui.access_action(c, virtual_id("Slide 1 of 3"), "click"));
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 0);
}

/// A carousel with `effect` from CSS, dragged half way to the next slide.
fn half_way(effect: &str) -> Test {
    let mut ui = Test::widgets_ui();
    ui.set_stylesheet("page", &format!("#c {{ --carousel-effect: {effect} }}")).unwrap();
    let mut t = Test::with_widgets(ui, &markup("", 5, |_| String::new()), (W, H));
    t.expect_no_problems();
    t.send(Input::PointerMove { x: 300.0, y: 100.0 });
    t.send(Input::PointerDown { x: 300.0, y: 100.0, button: PointerButton::Primary, mods: Modifiers::default() });
    t
}

#[test]
fn the_effect_comes_from_css() {
    // slide: both slides move
    let mut t = half_way("slide");
    t.send(Input::PointerMove { x: 100.0, y: 100.0 });
    let shown = (on_screen(&mut t, "s0"), on_screen(&mut t, "s1"));
    assert_eq!(shown, (Some((-200.0, 400.0)), Some((200.0, 400.0))));

    // fade: nothing moves; the next slide comes in over the current one
    let mut t = half_way("fade");
    t.send(Input::PointerMove { x: 100.0, y: 100.0 });
    let shown = (on_screen(&mut t, "s0"), on_screen(&mut t, "s1"));
    assert_eq!(shown, (Some((0.0, 400.0)), Some((0.0, 400.0))));
    // slide 1 (red) as it is, slide 2 (blue) at half strength over it:
    // while they move each is a kept picture with its opacity
    let list = t.ui.display_list().clone();
    let fades: Vec<f32> = list.cmds.iter().filter_map(|c| if let Cmd::PushLayer(l) = c { Some(l.opacity) } else { None }).collect();
    assert_eq!(fades, [1.0, 0.5]);
    let fills: Vec<u32> = list.flatten().cmds.iter().filter_map(|c| if let Cmd::Rect { fill: Fill::Solid(c), rect, .. } = c { (rect.width == 400.0).then_some(*c) } else { None }).collect();
    assert_eq!(fills, [0xFFC0_392B, 0xFF29_80B9], "{fills:x?}");
    let s1 = t.by_id("s1");
    assert_eq!(t.ui.hit_test(200.0, 100.0), Some(s1), "the one on top gets the pointer");

    // coverflow: narrower slides; the one in front is in the middle, the
    // next one stands at its right, turned, so it looks narrower
    let mut t = half_way("coverflow");
    let front = on_screen(&mut t, "s0").unwrap();
    let side = on_screen(&mut t, "s1").unwrap();
    assert_eq!(front, (80.0, 240.0));
    assert!(side.0 > front.0 + 120.0 && side.1 < 200.0, "{side:?}");
    assert!(on_screen(&mut t, "s2").is_some(), "two slides show on each side");
    // the front one is painted last of the slides, and gets the pointer where they overlap
    let (s0, s1) = (t.by_id("s0"), t.by_id("s1"));
    assert_eq!(t.ui.hit_test(300.0, 100.0), Some(s0));
    assert_eq!(t.ui.hit_test((side.0 + side.1).min(400.0) - 4.0, 100.0), Some(s1));
    let list = t.ui.display_list();
    let spaces = list.cmds.iter().filter(|c| matches!(c, Cmd::PushTransform3d { .. })).count();
    assert_eq!(spaces, 2, "the two side slides are in 3D");

    // cube: half way, the two sides meet at the middle edge
    let mut t = half_way("cube");
    t.send(Input::PointerMove { x: 100.0, y: 100.0 });
    let a = on_screen(&mut t, "s0").unwrap();
    let b = on_screen(&mut t, "s1").unwrap();
    // (the edge between them is nearer to the eye than the carousel's plane: it looks bigger, and the carousel cuts what sticks out)
    assert!((a.0 + a.1 - 200.0).abs() < 1.0 && (b.0 - 200.0).abs() < 1.0, "{a:?} {b:?}");
    assert!((a.1 - b.1).abs() < 1.0 && a.1 > 150.0, "both a side seen at 45 degrees: {a:?} {b:?}");
    assert!(t.ui.display_list().cmds.iter().any(|c| matches!(c, Cmd::PushTransform3d { backface_hidden: true, .. })));
    // CSS perspective on the carousel sets the eye: nearer makes the sides differ more
    let mut near = Test::widgets_ui();
    near.set_stylesheet("page", "#c { --carousel-effect: cube; perspective: 300 }").unwrap();
    let mut n = Test::with_widgets(near, &markup("", 5, |_| String::new()), (W, H));
    n.send(Input::PointerMove { x: 300.0, y: 100.0 });
    n.send(Input::PointerDown { x: 300.0, y: 100.0, button: PointerButton::Primary, mods: Modifiers::default() });
    n.send(Input::PointerMove { x: 250.0, y: 100.0 });
    t.send(Input::PointerMove { x: 250.0, y: 100.0 });
    let (near, far) = (on_screen(&mut n, "s1"), on_screen(&mut t, "s1"));
    assert_ne!(near, far);
    assert_eq!(Effect::Cube, Effect::Cube);
}

#[test]
fn images_of_far_slides_load_when_they_come_near() {
    // no image is registered: a slide that gets a place asks for its
    // image, and the UI warns once that there is none
    let mut ui = Test::widgets_ui();
    ui.set_stylesheet("page", "image { width: 100; height: 100 }").unwrap();
    let mut t = Test::with_widgets(ui, &markup("", 6, |i| format!(r#"<image src="photo-{i}"/>"#)), (W, H));
    let asked = |t: &mut Test| -> Vec<String> {
        let mut names: Vec<String> = t.ui.take_warnings().iter().filter_map(|w| w.split('\'').nth(1).map(str::to_string)).filter(|n| n.starts_with("photo-")).collect();
        names.sort();
        names
    };
    assert_eq!(asked(&mut t), ["photo-0", "photo-1"], "the current slide and the next one");
    t.focus(&id("c"));
    t.key(Key::Right);
    run(&mut t, 1.0);
    assert_eq!(asked(&mut t), ["photo-2"], "one more comes near");
    t.key(Key::End);
    run(&mut t, 1.0);
    assert_eq!(asked(&mut t), ["photo-3", "photo-4", "photo-5"]);

    // `lazy`: more slides ahead
    let mut ui = Test::widgets_ui();
    ui.set_stylesheet("page", "image { width: 100; height: 100 }").unwrap();
    let mut t = Test::with_widgets(ui, &markup(r#"lazy="3""#, 6, |i| format!(r#"<image src="photo-{i}"/>"#)), (W, H));
    assert_eq!(asked(&mut t), ["photo-0", "photo-1", "photo-2", "photo-3"]);
}

#[test]
fn a_gliding_slide_is_not_styled_laid_out_or_recorded_again() {
    let mut t = open("", 4);
    t.focus(&id("c"));
    t.key(Key::Right);
    // the first frames: slide 2 gets its place, the pictures are recorded
    run(&mut t, 0.04);
    assert!(position(&mut t).1);
    let chunks = |t: &mut Test| -> Vec<*const renderfi::DisplayList> {
        let list = t.ui.display_list();
        let mut out = Vec::new();
        for (i, c) in list.cmds.iter().enumerate() {
            if let (Cmd::PushLayer(_), Some(Cmd::List { list, .. })) = (c, list.cmds.get(i + 1)) {
                out.push(std::sync::Arc::as_ptr(list));
            }
        }
        out
    };
    let mut kept = chunks(&mut t);
    kept.sort();
    assert_eq!(kept.len(), 2, "the two slides in view are kept pictures");
    let c = t.by_id("c");
    let before = t.ui.native_stats(c).unwrap();
    let mut frames = 0;
    while position(&mut t).1 && frames < 5 {
        t.ui.set_time(t.now() + 1.0 / 60.0);
        t.ui.update(W, H);
        let stats = t.ui.stats();
        assert!(!stats.relayout && stats.styled == 0, "frame {frames}: {stats:?}");
        let mut now = chunks(&mut t);
        now.sort();
        assert_eq!(now, kept, "frame {frames}: the same pictures, moved");
        frames += 1;
    }
    assert_eq!(frames, 5, "the glide takes longer than five frames");
    let after = t.ui.native_stats(c).unwrap();
    assert_eq!((after.layouts, after.paints), (before.layouts, before.paints));
    // at rest the slide is drawn in place again: no layer, sharp text
    run(&mut t, 1.0);
    assert_eq!(index(&mut t), 1);
    assert!(chunks(&mut t).is_empty());
    assert!(!t.ui.is_animating());
}

#[test]
fn slides_that_cross_in_the_coverflow_do_not_jump_over_each_other() {
    // Half way between two slides, the one that leaves and the one that
    // comes go through each other: each is in front on its own side of
    // the line where they meet. A drag through that pose, pixel by pixel,
    // never puts one whole slide over the other from one frame to the next.
    let mut t = half_way("coverflow");
    let (red, blue) = (0xC0_392B, 0x29_80B9);
    let rgb = |s: &rf_render::Surface, x: u32, y: u32| s.pixel(x, y) & 0xFF_FFFF;
    let (s0, s1) = (t.by_id("s0"), t.by_id("s1"));
    let mut before: Option<rf_render::Surface> = None;
    let mut most = 0;
    // (the slides are 240 wide: 120 pixels of drag is half way)
    for dx in 100..=140 {
        t.send(Input::PointerMove { x: 300.0 - dx as f32, y: 100.0 });
        let now = t.ui.render(420, 220, 1.0);
        if (112..=128).contains(&dx) {
            // left of the line the slide that leaves is in front, right of it the next one
            assert_eq!((rgb(&now, 175, 100), rgb(&now, 225, 100)), (red, blue), "dragged by {dx}");
            assert_eq!((t.ui.hit_test(175.0, 100.0), t.ui.hit_test(225.0, 100.0)), (Some(s0), Some(s1)), "dragged by {dx}");
        }
        if dx == 120 {
            // right in the pose half way: up to the line in the middle
            assert_eq!((rgb(&now, 194, 100), rgb(&now, 206, 100)), (red, blue));
            assert_eq!((t.ui.hit_test(194.0, 100.0), t.ui.hit_test(206.0, 100.0)), (Some(s0), Some(s1)));
            let cut = t.ui.display_list().flatten().cmds.iter().filter(|c| matches!(c, Cmd::PushTransform3d { cut: Some(_), .. })).count();
            assert_eq!(cut, 2, "one of the two slides is drawn in two parts");
        }
        if let Some(before) = &before {
            // the pixels that changed a lot: thin bands at the edges of the
            // slides and at the line where they meet, never a whole slide
            let channel = |p: u32, q: u32, shift: u32| ((p >> shift) & 0xFF).abs_diff((q >> shift) & 0xFF);
            let changed = before.rows().zip(now.rows()).flat_map(|(a, b)| a.iter().zip(b)).filter(|(p, q)| (0..3).any(|c| channel(**p, **q, c * 8) > 48)).count();
            most = most.max(changed);
            assert!(changed < COVERFLOW_STEP, "dragged by {dx}: {changed} pixels changed in one step");
        }
        before = Some(now);
    }
    eprintln!("coverflow: at most {most} pixels changed in a step of one pixel");
}

/// The most pixels that may change a lot when the coverflow is dragged by
/// one pixel. The part where two crossing slides overlap is more than
/// 10000 pixels: a slide that jumps over the other one changes them all.
const COVERFLOW_STEP: usize = 1500;

fn golden() -> Golden {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    Golden::new(here.join("tests/golden"), here.join("../../out/golden"))
}

#[test]
fn golden_slide() {
    // slide: half way between the first two slides, with arrows and dots
    let mut t = open("", 5);
    t.send(Input::PointerMove { x: 300.0, y: 100.0 });
    t.send(Input::PointerDown { x: 300.0, y: 100.0, button: PointerButton::Primary, mods: Modifiers::default() });
    t.send(Input::PointerMove { x: 140.0, y: 100.0 });
    golden().check("carousel-slide").hash(&t.ui.render(420, 220, 1.0)).finish();
}

#[test]
fn golden_coverflow() {
    // coverflow at rest on the third slide: two turned slides on each side
    let mut ui = Test::widgets_ui();
    ui.set_stylesheet("page", "#c { --carousel-effect: coverflow }").unwrap();
    let mut t = Test::with_widgets(ui, &markup(r#"index="2""#, 5, |i| format!(r#"<text text="Slide {}" style="color: #ffffff; font-size: 24"/>"#, i + 1)), (W, H));
    t.move_to((600.0, 500.0));
    golden().check("carousel-coverflow").hash(&t.ui.render(420, 220, 1.0)).finish();
}
