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
fn a_vertical_drag_scrolls_the_list_around_the_carousel() {
    // a carousel in a list that a mouse drags: the carousel swipes
    // sideways (a pan locked to x), the list takes up and down
    // (touch-action: pan-y on the carousel)
    let mut m = String::from(r#"<box style="width: 800; height: 600"><box id="list" style="overflow: scroll; scroll-drag: mouse; width: 400; height: 300; flex-direction: column"><carousel id="c" style="width: 400; height: 200; flex-shrink: 0">"#);
    for (i, color) in COLORS.iter().take(3).enumerate() {
        m += &format!(r#"<box id="s{i}" style="background-color: {color}"/>"#);
    }
    m += r#"</carousel><box style="height: 600; flex-shrink: 0"/></box></box>"#;
    let mut t = Test::open(&m);
    let list = t.by_id("list");
    t.send(Input::PointerMove { x: 200.0, y: 150.0 });
    t.send(Input::PointerDown { x: 200.0, y: 150.0, button: PointerButton::Primary, mods: Modifiers::default() });
    for dy in [10.0, 30.0, 60.0] {
        t.send(Input::PointerMove { x: 201.0, y: 150.0 - dy });
    }
    t.send(Input::PointerUp { x: 201.0, y: 90.0, button: PointerButton::Primary });
    assert_eq!(position(&mut t), (0.0, false), "the slides stay");
    assert!(t.ui.scroll_offset(list).1 >= 50.0, "the list follows: {:?}", t.ui.scroll_offset(list));
    run(&mut t, 2.0);
    let at = t.ui.scroll_offset(list);
    // sideways: the carousel moves, the list stays
    t.send(Input::PointerMove { x: 300.0, y: 100.0 });
    t.send(Input::PointerDown { x: 300.0, y: 100.0, button: PointerButton::Primary, mods: Modifiers::default() });
    t.send(Input::PointerMove { x: 200.0, y: 102.0 });
    assert_eq!(position(&mut t), (0.25, true));
    assert_eq!(t.ui.scroll_offset(list), at);
    t.send(Input::PointerUp { x: 200.0, y: 102.0, button: PointerButton::Primary });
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
    ui.set_stylesheet("page", &format!("#c {{ --rf-carousel-effect: {effect} }}")).unwrap();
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
    // (then the two blobs of the lit dot, half way from one dot to the next)
    assert_eq!(fades, [1.0, 0.5, 0.5, 0.5]);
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
    near.set_stylesheet("page", "#c { --rf-carousel-effect: cube; perspective: 300 }").unwrap();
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
    assert_eq!(kept.len(), 4, "the two slides in view and the two lit dots are kept pictures");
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
    ui.set_stylesheet("page", "#c { --rf-carousel-effect: coverflow }").unwrap();
    let mut t = Test::with_widgets(ui, &markup(r#"index="2""#, 5, |i| format!(r#"<text text="Slide {}" style="color: #ffffff; font-size: 24"/>"#, i + 1)), (W, H));
    t.move_to((600.0, 500.0));
    golden().check("carousel-coverflow").hash(&t.ui.render(420, 220, 1.0)).finish();
}

// The lit dot (the page indicator).

type Lit = (f32, [(renderfi::Rect, f32); 3]);

/// The lit dot as the carousel sees it: progress and the tail, bridge and
/// head (local rectangles, opacity).
fn lit(t: &mut Test) -> Lit {
    let c = t.by_id("c");
    carousel::indicator(&mut t.ui, c).expect("the carousel has dots")
}

/// The blob nodes: tail, bridge, head.
fn blobs(t: &Test) -> [NodeId; 3] {
    ["tail", "bridge", "head"].map(|k| t.node(&css(&format!("carousel-blob.{k}"))))
}

/// The rectangles of the dot nodes.
fn dot_rects(t: &Test) -> Vec<renderfi::Rect> {
    t.resolve(&css("carousel-dot")).iter().map(|f| t.rect_of(f.node)).collect()
}

fn middle(r: &renderfi::Rect) -> (f32, f32) {
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// Draw a frame and check that the lit dot agrees with the track now: its
/// progress is the track's place, its shape is the one for that place, and
/// the blob nodes are drawn where the shape says (the carousel is at 0, 0).
fn lit_follows(t: &mut Test, kind: carousel::Indicator, looping: bool, count: usize) -> Lit {
    t.ui.display_list();
    let (pos, _) = position(t);
    let now = lit(t);
    assert_eq!(now.0, carousel::dot_progress(pos, count, looping), "the progress is the track's place");
    let want = carousel::indicator_shape(kind, pos, count, looping, false, 8.0, 14.0);
    for (k, node) in blobs(t).into_iter().enumerate() {
        let (r, opacity) = now.1[k];
        assert_eq!(opacity, want[k].opacity, "blob {k} at {pos}");
        assert!((r.width - want[k].width).abs() < 1e-3 && (r.height - want[k].height).abs() < 1e-3, "blob {k} at {pos}: {r:?} {:?}", want[k]);
        if opacity > 0.0 {
            let drawn = t.ui.screen_rect(node).unwrap();
            let near = |a: f32, b: f32| (a - b).abs() < 0.01;
            assert!(near(drawn.x, r.x) && near(drawn.y, r.y) && near(drawn.width, r.width) && near(drawn.height, r.height), "blob {k} at {pos}: drawn {drawn:?}, wanted {r:?}");
        }
    }
    now
}

#[test]
fn the_lit_dot_sits_on_the_dots() {
    let mut t = open(r#"indicator="worm""#, 5);
    let dots = dot_rects(&t);
    assert_eq!(dots.len(), 5);
    let (progress, shape) = lit_follows(&mut t, carousel::Indicator::Worm, false, 5);
    assert_eq!(progress, 0.0);
    assert_eq!(middle(&shape[0].0), middle(&dots[0]), "on the first dot");
    assert_eq!(shape[0].0.width, dots[0].width);
    assert_eq!((shape[1].1, shape[2].1), (0.0, 0.0), "one blob at rest");
    // the dots and the lit dot follow the CSS variables
    let c = t.by_id("c");
    t.ui.set_stylesheet("page", "#c { --rf-carousel-dot-size: 12; --rf-carousel-dot-gap: 10 }").unwrap();
    t.frame();
    let dot3 = dot_rects(&t)[3];
    assert_eq!(dot3.width, 12.0);
    assert!(carousel::go_to(&mut t.ui, c, 3));
    run(&mut t, 1.0);
    let (progress, shape) = lit(&mut t);
    assert_eq!(progress, 3.0);
    assert_eq!((middle(&shape[0].0), shape[0].0.width), (middle(&dot3), 12.0));
    // the parts for tools
    let parts = t.ui.regions(c).unwrap();
    let ind = renderfi::Region::find(&parts, "indicator:0").expect("an indicator part");
    assert_eq!(ind.prop("progress").unwrap().value, Value::Float(3.0));
    assert_eq!(ind.prop("indicator").unwrap().value, Value::from("worm"));
    assert_eq!(ind.children.len(), 3);
    assert_eq!(ind.children[0].nodes, vec![t.node(&css("carousel-blob.tail"))]);
    assert_eq!(middle(&ind.rect), middle(&dot3));
}

#[test]
fn the_lit_dot_follows_a_drag_and_a_glide_in_the_same_frame() {
    let mut t = open(r#"indicator="worm""#, 4);
    let dots = dot_rects(&t);
    // a drag (above the arrows): each move shows at once, before any time passes
    t.send(Input::PointerMove { x: 380.0, y: 60.0 });
    t.send(Input::PointerDown { x: 380.0, y: 60.0, button: PointerButton::Primary, mods: Modifiers::default() });
    for step in 1..=12 {
        t.send(Input::PointerMove { x: 380.0 - step as f32 * 20.0, y: 60.0 });
        let (progress, shape) = lit_follows(&mut t, carousel::Indicator::Worm, false, 4);
        assert!((progress - step as f32 * 20.0 / 400.0).abs() < 1e-5, "step {step}: {progress}");
        // the head leads: half way the worm reaches the next dot
        if progress >= 0.5 {
            assert!((middle(&shape[2].0).0 - middle(&dots[1]).0).abs() < 1e-3, "step {step}: {shape:?}");
        }
    }
    assert_eq!(index(&mut t), 0, "still on the first slide");
    // let go at 0.6: it glides on to slide 1, and the worm moves every frame
    t.send(Input::PointerUp { x: 140.0, y: 60.0, button: PointerButton::Primary });
    let mut last = lit_follows(&mut t, carousel::Indicator::Worm, false, 4).0;
    let mut frames = 0;
    while position(&mut t).1 {
        t.advance(1.0 / 60.0);
        let (progress, _) = lit_follows(&mut t, carousel::Indicator::Worm, false, 4);
        assert!(progress >= last, "it goes one way: {last} then {progress}");
        last = progress;
        frames += 1;
        assert!(frames < 120, "it comes to rest");
    }
    assert!(frames > 3, "a glide of some frames");
    let (progress, shape) = lit_follows(&mut t, carousel::Indicator::Worm, false, 4);
    assert_eq!((progress, index(&mut t)), (1.0, 1));
    assert_eq!(middle(&shape[0].0), middle(&dots[1]));

    // keys, with the dots kind
    let c = t.by_id("c");
    t.ui.set(c, "indicator", "dots").unwrap();
    t.frame();
    lit_follows(&mut t, carousel::Indicator::Dots, false, 4);
    t.focus(&id("c"));
    t.key(Key::Right);
    for _ in 0..40 {
        t.advance(1.0 / 60.0);
        lit_follows(&mut t, carousel::Indicator::Dots, false, 4);
    }
    assert_eq!(index(&mut t), 2);
}

#[test]
fn a_looping_lit_dot_fades_from_the_last_dot_to_the_first() {
    let mut t = open(r#"indicator="worm" loop="true""#, 4);
    t.focus(&id("c"));
    t.key(Key::Left);
    let mut seen = false;
    for _ in 0..40 {
        t.advance(1.0 / 60.0);
        let (progress, shape) = lit_follows(&mut t, carousel::Indicator::Worm, true, 4);
        if progress > 3.0 {
            // between the last dot and the first one: no worm across the row
            seen = true;
            assert_eq!(shape[1].1, 0.0);
            assert!((shape[0].1 + shape[2].1 - 1.0).abs() < 1e-5, "{shape:?}");
            assert!(shape[2].0.x < shape[0].0.x, "the head is on the first dot");
        }
    }
    assert!(seen);
    assert_eq!(index(&mut t), 3);
}

#[test]
fn less_motion_lights_the_nearest_dot_without_a_stretch() {
    let mut t = open(r#"indicator="worm""#, 4);
    t.ui.set_reduced_motion(true);
    let dots = dot_rects(&t);
    t.send(Input::PointerMove { x: 380.0, y: 60.0 });
    t.send(Input::PointerDown { x: 380.0, y: 60.0, button: PointerButton::Primary, mods: Modifiers::default() });
    for (x, dot) in [(260.0, 0), (170.0, 1), (140.0, 1)] {
        t.send(Input::PointerMove { x, y: 60.0 });
        t.ui.display_list();
        let (_, shape) = lit(&mut t);
        assert_eq!((shape[0].1, shape[1].1, shape[2].1), (1.0, 0.0, 0.0), "one blob, no stretch at {x}");
        assert_eq!(middle(&shape[0].0), middle(&dots[dot]), "on dot {dot} at {x}");
        let drawn = t.ui.screen_rect(blobs(&t)[0]).unwrap();
        assert_eq!(middle(&drawn), middle(&dots[dot]));
    }
    // the shape: a step, never a stretch
    for p in [0.1, 0.3, 0.49, 0.51, 0.75] {
        let s = carousel::indicator_shape(carousel::Indicator::Worm, p, 4, false, true, 8.0, 14.0);
        assert_eq!((s[0].x, s[0].width, s[1].opacity, s[2].opacity), (if p < 0.5 { 0.0 } else { 14.0 }, 8.0, 0.0, 0.0), "{p}");
    }
}

#[test]
fn moving_the_lit_dot_costs_no_layout() {
    // every slide has a place (lazy), so a frame only moves kept pictures
    let mut t = open(r#"indicator="worm" lazy="4""#, 4);
    run(&mut t, 0.1);
    let c = t.by_id("c");
    let before = t.ui.native_stats(c).unwrap();
    let check = |t: &mut Test, what: &str| {
        t.ui.update(W, H);
        let stats = t.ui.stats();
        assert!(!stats.relayout && stats.styled == 0, "{what}: {stats:?}");
        t.ui.display_list();
    };
    // a drag over half a slide
    t.send(Input::PointerMove { x: 380.0, y: 60.0 });
    t.send(Input::PointerDown { x: 380.0, y: 60.0, button: PointerButton::Primary, mods: Modifiers::default() });
    check(&mut t, "press");
    for step in 1..=10 {
        t.send(Input::PointerMove { x: 380.0 - step as f32 * 25.0, y: 60.0 });
        check(&mut t, &format!("drag {step}"));
    }
    t.send(Input::PointerUp { x: 130.0, y: 60.0, button: PointerButton::Primary });
    let mut frames = 0;
    while position(&mut t).1 {
        t.ui.set_time(t.now() + 1.0 / 60.0);
        check(&mut t, &format!("glide {frames}"));
        frames += 1;
        assert!(frames < 120);
    }
    assert!(frames > 3);
    let after = t.ui.native_stats(c).unwrap();
    assert_eq!(after.layouts, before.layouts, "the carousel was not laid out again");
    assert_eq!(lit(&mut t).0, 1.0);
}

#[test]
fn golden_lit_dot_shapes() {
    // the worm and the dots at 0, a quarter, half way, three quarters and
    // on the next dot: the blobs as drawn (window coordinates)
    let mut out = String::new();
    for kind in ["worm", "dots"] {
        for p in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
            let mut t = open(&format!(r#"indicator="{kind}""#), 4);
            let from = 390.0;
            t.send(Input::PointerMove { x: from, y: 60.0 });
            t.send(Input::PointerDown { x: from, y: 60.0, button: PointerButton::Primary, mods: Modifiers::default() });
            if p > 0.0 {
                t.send(Input::PointerMove { x: from - p * 400.0, y: 60.0 });
            }
            t.ui.display_list();
            let (progress, shape) = lit(&mut t);
            out += &format!("{kind} {progress}\n");
            for (k, node) in blobs(&t).into_iter().enumerate() {
                let name = ["tail", "bridge", "head"][k];
                if shape[k].1 > 0.0 {
                    let r = t.ui.screen_rect(node).unwrap();
                    out += &format!("  {name} [{:.2} {:.2} {:.2}x{:.2}] opacity {:.2}\n", r.x, r.y, r.width, r.height, shape[k].1);
                } else {
                    out += &format!("  {name} hidden\n");
                }
            }
        }
    }
    golden().check("carousel-lit-dot").text("txt", &out).finish();
}

/// The cover flow demo of the showcase, as it is.
fn coverflow_demo() -> (Test, NodeId) {
    let mut ui = Test::widgets_ui();
    ui.set_stylesheet("page", include_str!("../../../apps/showcase/assets/demos/effects/coverflow.css")).unwrap();
    let mut t = Test::with_widgets(ui, include_str!("../../../apps/showcase/assets/demos/effects/coverflow.rfml"), (W, H));
    t.expect_no_problems();
    let c = t.node(&css("carousel"));
    (t, c)
}

/// The lit dot of the demo after a drawn frame: progress, and whether the
/// worm is stretched.
fn demo_lit(t: &mut Test, c: NodeId) -> (f32, bool) {
    t.ui.display_list();
    let (progress, shape) = carousel::indicator(&mut t.ui, c).unwrap();
    let (pos, _) = carousel::position(&mut t.ui, c).unwrap();
    assert_eq!(progress, carousel::dot_progress(pos, 7, true), "the progress is the track's place");
    (progress, shape[1].1 > 0.0 && shape[1].0.width > 1.0)
}

#[test]
fn the_cover_flow_demo_morphs_its_lit_dot_while_it_moves() {
    let (mut t, c) = coverflow_demo();
    // the demo uses the worm
    let parts = t.ui.regions(c).unwrap();
    let ind = renderfi::Region::find(&parts, "indicator:0").unwrap();
    assert_eq!(ind.prop("indicator").unwrap().value, Value::from("worm"));
    assert_eq!(demo_lit(&mut t, c).0, 3.0);

    // from code: the lit dot moves in many small steps, stretched on the way
    assert!(carousel::next(&mut t.ui, c));
    let mut seen = vec![demo_lit(&mut t, c)];
    while carousel::position(&mut t.ui, c).unwrap().1 {
        t.advance(1.0 / 60.0);
        seen.push(demo_lit(&mut t, c));
        assert!(seen.len() < 120);
    }
    let between = seen.iter().filter(|(p, _)| *p > 3.0 && *p < 4.0).count();
    let stretched = seen.iter().filter(|(_, s)| *s).count();
    assert!(between >= 5 && stretched >= 3, "{seen:?}");
    assert!(seen.windows(2).all(|w| w[1].0 >= w[0].0), "one way: {seen:?}");
    assert_eq!(seen.last().unwrap().0, 4.0);

    // a drag: every move moves the lit dot at once, long before it lands
    let r = t.rect_of(c);
    let (x, y) = (r.x + r.width - 30.0, r.y + 30.0);
    t.send(Input::PointerMove { x, y });
    t.send(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    let mut drag = Vec::new();
    for step in 1..=10 {
        t.send(Input::PointerMove { x: x - step as f32 * 25.0, y });
        drag.push(demo_lit(&mut t, c));
    }
    assert!(drag.windows(2).all(|w| w[1].0 > w[0].0), "each move moves it: {drag:?}");
    assert!(drag.iter().filter(|(_, s)| *s).count() >= 5, "stretched while dragged: {drag:?}");
    t.send(Input::PointerUp { x: x - 250.0, y, button: PointerButton::Primary });
    run(&mut t, 1.0);
    assert_eq!(demo_lit(&mut t, c), (5.0, false));
}

// ---- the glide's time and curve, and pause-on-hover ------------------------

#[test]
fn the_glide_takes_its_time_and_its_curve_from_css() {
    // the built-in sheet: 300 ms, ease-out
    let mut t = open("", 4);
    t.focus(&id("c"));
    t.key(Key::Right);
    run(&mut t, 0.1);
    let (early, moving) = position(&mut t);
    assert!(moving && early > 0.5 && early < 1.0, "ease-out: more than half of the way in a third of the time: {early}");
    run(&mut t, 0.15);
    assert!(position(&mut t).1, "250 ms: still on its way");
    run(&mut t, 0.1);
    assert_eq!(position(&mut t), (1.0, false), "there after 300 ms");

    // a skin: one second, at an even speed. Keys, dots, code and autoplay use it
    t.ui.set_stylesheet("page", "#c { transition-duration: 1s; transition-timing-function: linear }").unwrap();
    t.frame();
    t.key(Key::Right);
    run(&mut t, 0.5);
    let (half, moving) = position(&mut t);
    assert!(moving && (half - 1.5).abs() < 0.03, "linear: half way at half time: {half}");
    run(&mut t, 0.55);
    assert_eq!(position(&mut t), (2.0, false));
    let c = t.by_id("c");
    t.ui.set(c, "index", 3i64).unwrap();
    t.frame();
    run(&mut t, 0.25);
    let (quarter, _) = position(&mut t);
    assert!((quarter - 2.25).abs() < 0.03, "the index from code glides the same way: {quarter}");
    run(&mut t, 0.8);
    assert_eq!(index(&mut t), 3);

    // a swipe does not use it: a short pull springs back in far less than a second
    t.ui.focus(None);
    t.drag_steps((300.0, 100.0), (260.0, 100.0), 4);
    run(&mut t, 0.6);
    assert_eq!(position(&mut t), (3.0, false), "the spring of a swipe has its own time");

    // no transition at all: the glide of scroll containers
    t.ui.set_stylesheet("page", "#c { transition: none }").unwrap();
    t.frame();
    t.focus(&id("c"));
    t.key(Key::Left);
    run(&mut t, 0.4);
    assert_eq!(position(&mut t), (2.0, false));
}

#[test]
fn autoplay_glides_with_the_css_time_and_keeps_its_interval() {
    let mut t = open(r#"autoplay="2" loop="true""#, 3);
    t.ui.set_stylesheet("page", "#c { transition-duration: 1s; transition-timing-function: linear }").unwrap();
    t.move_to((600.0, 500.0));
    run(&mut t, 2.5);
    let (pos, moving) = position(&mut t);
    assert!(moving && (pos - 0.5).abs() < 0.05, "two seconds of rest, then a one second glide: {pos}");
    run(&mut t, 0.6);
    assert_eq!(index(&mut t), 1);
    // the next interval starts when the slide has come to rest
    run(&mut t, 1.8);
    assert_eq!(position(&mut t), (1.0, false));
    run(&mut t, 0.7);
    assert!(position(&mut t).1, "on its way to the third slide");
}

#[test]
fn pause_on_hover_can_be_turned_off() {
    // on by default: the pointer over the carousel stops autoplay
    let mut t = open(r#"autoplay="1" loop="true""#, 3);
    let c = t.by_id("c");
    assert_eq!(t.ui.get(c, "pause-on-hover"), Ok(Value::Bool(true)));
    t.move_to((200.0, 20.0));
    run(&mut t, 3.5);
    assert_eq!(index(&mut t), 0, "it waits under the pointer");
    // off: it goes on under the pointer
    t.ui.set(c, "pause-on-hover", false).unwrap();
    t.frame();
    run(&mut t, 1.6);
    assert_eq!(index(&mut t), 1, "the pointer does not stop it");
    // the keyboard focus still does
    t.focus(&id("c"));
    run(&mut t, 3.5);
    assert_eq!(index(&mut t), 1, "the focus in it: it waits");
    t.ui.focus(None);
    t.frame();
    run(&mut t, 1.6);
    assert_eq!(index(&mut t), 2);
}
