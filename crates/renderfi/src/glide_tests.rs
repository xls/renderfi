//! Layout glides (`transition: layout ...`, animate.rs): a node that the
//! layout moves is drawn at its old place and glides to the new one, by
//! paint only.

use crate::kept_tests::check;
use crate::*;
use rf_render::{Cmd, Fill};

const CSS: &str = "
    .row { flex-direction: row; width: 300; height: 100; align-items: flex-start }
    .item { width: 40; height: 20; flex-shrink: 0 }
    .dot { width: 4; height: 4; margin: 2 }
    .glide { transition: layout 100ms linear }
    .late { transition: layout 100ms linear 50ms }
    .gone { display: none }
    .out { position: absolute; left: 200; top: 50 }
";

const RED: u32 = 0xFFFF_0000;
const GREEN: u32 = 0xFF00_FF00;
const BLUE: u32 = 0xFF00_00FF;
const WHITE: u32 = 0xFFFF_FFFF;

/// A row of three items (red, green, blue); the green one holds a white
/// dot. `class` goes on the green item and the dot.
fn row(class: &str) -> (Ui, [NodeId; 4]) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("glide", CSS).unwrap();
    let root = ui.add(None, "box", "").unwrap();
    ui.set(root, "class", "row").unwrap();
    let mut item = |parent: NodeId, color: &str, class: &str| {
        let n = ui.add(Some(parent), "box", &format!("background-color: {color}")).unwrap();
        ui.set(n, "class", class).unwrap();
        n
    };
    let a = item(root, "#ff0000", "item");
    let b = item(root, "#00ff00", &format!("item {class}"));
    let c = item(root, "#0000ff", "item");
    let dot = item(b, "#ffffff", &format!("dot {class}"));
    ui.set_root(root).unwrap();
    // small pieces: the kept list is checked against a flat one at its edges
    ui.frame.keep_from(2);
    (ui, [a, b, c, dot])
}

/// Update at time `t` and check that the kept list equals a flat one.
fn at(ui: &mut Ui, t: f64) {
    ui.set_time(t);
    ui.update(400.0, 300.0);
    check(ui, &format!("at {t}"));
}

/// Where the box with this background color is drawn (its left edge).
fn drawn_x(ui: &mut Ui, color: u32) -> f32 {
    let list = ui.display_list().flatten();
    list.cmds
        .iter()
        .find_map(|c| match c {
            Cmd::Rect { rect, fill: Fill::Solid(f), .. } if *f == color => Some(rect.x),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no box of color {color:08x}"))
}

#[track_caller]
fn near(got: f32, want: f32) {
    assert!((got - want).abs() < 0.01, "drawn at {got}, want {want}");
}

#[test]
fn a_node_glides_from_its_old_place_to_the_new_one() {
    let (mut ui, [a, b, _, dot]) = row("glide");
    at(&mut ui, 0.0);
    at(&mut ui, 0.5);
    near(drawn_x(&mut ui, GREEN), 40.0);
    assert!(!ui.is_animating());

    // the red item goes: the green one has its new place at once, but is
    // drawn at the old one
    ui.toggle_class(a, "gone").unwrap();
    at(&mut ui, 1.0);
    assert_eq!(ui.layout(b).unwrap().rect.x, 0.0, "the layout is done once, at the new place");
    near(drawn_x(&mut ui, GREEN), 40.0);
    // the dot goes with its parent; its own place in the parent did not change
    near(drawn_x(&mut ui, WHITE), 42.0);
    assert!(ui.is_animating());
    let blue = drawn_x(&mut ui, BLUE);
    near(blue, 40.0);

    // it glides: paint only, nothing is laid out
    at(&mut ui, 1.05);
    near(drawn_x(&mut ui, GREEN), 20.0);
    near(drawn_x(&mut ui, WHITE), 22.0);
    assert!(!ui.stats().relayout, "a glide never lays out");
    near(drawn_x(&mut ui, BLUE), 40.0);

    // it lands exactly, and stops
    at(&mut ui, 1.1);
    near(drawn_x(&mut ui, GREEN), 0.0);
    near(drawn_x(&mut ui, WHITE), 2.0);
    at(&mut ui, 1.2);
    near(drawn_x(&mut ui, GREEN), 0.0);
    assert!(!ui.is_animating());
    assert!(ui.layout(dot).is_some());
}

#[test]
fn a_move_during_a_glide_goes_on_from_where_the_node_is_drawn() {
    let (mut ui, [a, ..]) = row("late");
    at(&mut ui, 0.0);
    ui.toggle_class(a, "gone").unwrap();
    at(&mut ui, 1.0);
    // the delay: it waits at its old place
    at(&mut ui, 1.05);
    near(drawn_x(&mut ui, GREEN), 40.0);
    at(&mut ui, 1.1);
    near(drawn_x(&mut ui, GREEN), 20.0);

    // the red item comes back half way: the green one turns around from
    // where it is drawn, with no second delay
    ui.toggle_class(a, "gone").unwrap();
    at(&mut ui, 1.1);
    near(drawn_x(&mut ui, GREEN), 20.0);
    // (the red item had no size: it does not glide in from anywhere)
    near(drawn_x(&mut ui, RED), 0.0);
    at(&mut ui, 1.15);
    near(drawn_x(&mut ui, GREEN), 30.0);
    at(&mut ui, 1.2);
    near(drawn_x(&mut ui, GREEN), 40.0);
    at(&mut ui, 1.3);
    assert!(!ui.is_animating());
    near(drawn_x(&mut ui, GREEN), 40.0);
}

#[test]
fn without_the_transition_or_with_reduced_motion_a_node_jumps() {
    for reduced in [false, true] {
        let (mut ui, [a, ..]) = row(if reduced { "glide" } else { "" });
        ui.set_reduced_motion(reduced);
        at(&mut ui, 0.0);
        ui.toggle_class(a, "gone").unwrap();
        at(&mut ui, 1.0);
        near(drawn_x(&mut ui, GREEN), 0.0);
        assert!(!ui.is_animating(), "reduced motion: {reduced}");
    }
}

#[test]
fn a_glide_stops_when_the_transition_goes() {
    let (mut ui, [a, b, ..]) = row("glide");
    at(&mut ui, 0.0);
    ui.toggle_class(a, "gone").unwrap();
    at(&mut ui, 1.0);
    at(&mut ui, 1.05);
    near(drawn_x(&mut ui, GREEN), 20.0);
    ui.set(b, "class", "item").unwrap();
    at(&mut ui, 1.06);
    near(drawn_x(&mut ui, GREEN), 0.0);
    assert!(!ui.is_animating());
}

#[test]
fn layout_is_not_part_of_all_and_reads_with_others() {
    let mut e = Vec::new();
    let t = crate::animate::parse("opacity 1s, layout 250ms ease 20ms", &mut e);
    assert!(e.is_empty(), "{e:?}");
    assert!(crate::animate::layout_glide(&t).is_some());
    assert!(crate::animate::layout_glide(&crate::animate::parse("all 1s", &mut e)).is_none());
}

/// A filter takes an item out: it leaves the flow (`position: absolute`)
/// and fades out where it was, while the others close up. It never goes
/// back to an old place, and its layout box (left 200, top 50) is not
/// where it is drawn.
#[test]
fn a_node_that_leaves_the_flow_stays_where_it_was_drawn() {
    let (mut ui, [a, b, ..]) = row("glide");
    at(&mut ui, 0.0);
    ui.toggle_class(b, "out").unwrap();
    at(&mut ui, 1.0);
    assert_eq!(ui.layout(b).unwrap().rect.x, 200.0, "the layout puts it out of the flow");
    near(drawn_x(&mut ui, GREEN), 40.0);
    near(drawn_x(&mut ui, WHITE), 42.0);
    // the others close up (blue has no glide: it jumps), the green one stays
    near(drawn_x(&mut ui, BLUE), 40.0);
    at(&mut ui, 1.5);
    near(drawn_x(&mut ui, GREEN), 40.0);
    // another change of the flow: it still stays
    ui.toggle_class(a, "gone").unwrap();
    at(&mut ui, 2.0);
    near(drawn_x(&mut ui, GREEN), 40.0);
    assert!(!ui.is_animating(), "staying is no animation");

    // it comes back long after it left: it appears at its new place
    ui.toggle_class(b, "out").unwrap();
    at(&mut ui, 3.0);
    near(drawn_x(&mut ui, GREEN), 0.0);
    assert!(!ui.is_animating());
}

/// A quick change back: the item glides from where it stays to its new
/// place, from where it is drawn and with no jump.
#[test]
fn a_node_that_comes_back_at_once_glides_from_where_it_stayed() {
    let (mut ui, [a, b, ..]) = row("glide");
    at(&mut ui, 0.0);
    ui.toggle_class(b, "out").unwrap();
    at(&mut ui, 1.0);
    ui.toggle_class(a, "gone").unwrap();
    at(&mut ui, 1.02);
    near(drawn_x(&mut ui, GREEN), 40.0);
    ui.toggle_class(b, "out").unwrap();
    at(&mut ui, 1.04);
    near(drawn_x(&mut ui, GREEN), 40.0);
    at(&mut ui, 1.09);
    near(drawn_x(&mut ui, GREEN), 20.0);
    at(&mut ui, 1.2);
    near(drawn_x(&mut ui, GREEN), 0.0);
    assert!(!ui.is_animating());

    // with reduced motion it stays while out, and appears at its place
    let (mut ui, [a, b, ..]) = row("glide");
    ui.set_reduced_motion(true);
    at(&mut ui, 0.0);
    ui.toggle_class(b, "out").unwrap();
    at(&mut ui, 1.0);
    near(drawn_x(&mut ui, GREEN), 40.0);
    ui.toggle_class(a, "gone").unwrap();
    ui.toggle_class(b, "out").unwrap();
    at(&mut ui, 1.02);
    near(drawn_x(&mut ui, GREEN), 0.0);
}

/// A node that the layout moves to where its glide draws it now glides on
/// from there: from no distance, for the rest of the time. When that glide
/// ends, the node is drawn at the same place, but what is known of where
/// it draws (its ink bounds) must be made again. (Found by the random test
/// of kept pieces, seed 22.)
#[test]
fn a_glide_that_ends_where_it_is_drawn_lets_its_bounds_go() {
    let (mut ui, [a, ..]) = row("glide");
    at(&mut ui, 0.0);
    ui.toggle_class(a, "gone").unwrap();
    at(&mut ui, 1.0);
    at(&mut ui, 1.05);
    near(drawn_x(&mut ui, GREEN), 20.0);
    // the red item comes back half as wide: the green item's place is where it is drawn
    ui.set_style(a, "background-color: #ff0000; width: 20").unwrap();
    ui.toggle_class(a, "gone").unwrap();
    at(&mut ui, 1.05);
    near(drawn_x(&mut ui, GREEN), 20.0);
    at(&mut ui, 1.1);
    at(&mut ui, 1.3);
    assert!(!ui.is_animating());
    near(drawn_x(&mut ui, GREEN), 20.0);
}

/// `Ui::node_to_screen` and `Ui::screen_rect` give the place where a
/// gliding node is drawn (the layout box stays at the new place).
#[test]
fn node_to_screen_follows_a_glide() {
    let (mut ui, [a, b, _, dot]) = row("glide");
    at(&mut ui, 0.0);
    ui.toggle_class(a, "gone").unwrap();
    at(&mut ui, 1.0);
    at(&mut ui, 1.05);
    near(drawn_x(&mut ui, GREEN), 20.0);
    assert_eq!(ui.layout(b).unwrap().rect.x, 0.0, "the layout box is at the new place");
    near(ui.screen_rect(b).unwrap().x, 20.0);
    near(ui.screen_rect(dot).unwrap().x, 22.0);
    let t = ui.node_to_screen(b).unwrap();
    near(rf_render::map_point(&t, 0.0, 0.0).0, 20.0);
    at(&mut ui, 1.2);
    near(ui.screen_rect(b).unwrap().x, 0.0);
}

/// A stack held at the bottom (absolute, `bottom: 0`) grows at its top
/// when an item comes at its end: the items in it move up on screen,
/// though their place from the stack's top stays. They glide up. An item
/// that comes at its start moves no item on screen: none glides.
#[test]
fn the_items_of_a_stack_held_at_the_bottom_glide_when_it_grows() {
    let mut ui = Ui::with_threads(1);
    let css = ".stack { position: absolute; left: 0; bottom: 0; width: 100; flex-direction: column }
               .toast { height: 20; flex-shrink: 0; transition: layout 100ms linear }
               .gone { display: none }";
    ui.set_stylesheet("glide", css).unwrap();
    let root = ui.add(None, "box", "width: 400; height: 300").unwrap();
    let stack = ui.add(Some(root), "box", "").unwrap();
    ui.set(stack, "class", "stack").unwrap();
    let toast = |ui: &mut Ui, color: &str, class: &str| {
        let n = ui.add(Some(stack), "box", &format!("background-color: {color}")).unwrap();
        ui.set(n, "class", class).unwrap();
        n
    };
    let top = toast(&mut ui, "#0000ff", "toast gone");
    let red = toast(&mut ui, "#ff0000", "toast");
    let end = toast(&mut ui, "#00ff00", "toast gone");
    ui.set_root(root).unwrap();
    at(&mut ui, 0.0);
    assert_eq!(ui.screen_rect(red).unwrap().y, 280.0);
    // a toast comes at the end: the red one moves up 20 px on screen and glides there
    ui.toggle_class(end, "gone").unwrap();
    at(&mut ui, 1.0);
    assert_eq!(ui.layout(red).unwrap().rect.y, 260.0);
    near(ui.screen_rect(red).unwrap().y, 280.0);
    at(&mut ui, 1.05);
    near(ui.screen_rect(red).unwrap().y, 270.0);
    at(&mut ui, 1.2);
    near(ui.screen_rect(red).unwrap().y, 260.0);
    assert!(!ui.is_animating());
    // a toast at the start: the stack grows at its top, the others stay on screen
    ui.toggle_class(top, "gone").unwrap();
    at(&mut ui, 2.0);
    assert_eq!(ui.layout(red).unwrap().rect.y, 260.0);
    near(ui.screen_rect(red).unwrap().y, 260.0);
    near(ui.screen_rect(end).unwrap().y, 280.0);
    assert!(!ui.is_animating(), "nothing moved on screen");
}
