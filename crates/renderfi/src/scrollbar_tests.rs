//! The scroll bars of scroll containers with the pointer (scrollbar.rs).
//! The clock is set by each test: nothing sleeps.
//!
//! The containers are 100 x 100 at the top left with 300 px of content:
//! the vertical bar's strip is x 86..100 (`--rf-scrollbar-size` 5, hover
//! size 8, a gap of 3 at both sides), its thumb is 33.3 px long, and
//! 66.7 px of track move 200 px of content (3 px of content per px).

use crate::scrollbar::{ACCESS_HORIZONTAL, ACCESS_VERTICAL};
use crate::*;

const PRIMARY: PointerButton = PointerButton::Primary;

/// A 100 x 100 scroll container holding 10 items of 30 px, in a column
/// (or a row with `row`). `css` goes on the container.
fn scroller(ui: &mut Ui, row: bool, css: &str) -> (NodeId, Vec<NodeId>) {
    let root = ui.add(None, "box", "").unwrap();
    let dir = if row { "row" } else { "column" };
    let list = ui.add(Some(root), "box", &format!("flex-direction: {dir}; width: 100; height: 100; overflow: scroll; {css}")).unwrap();
    let item = if row { "width: 30; flex-shrink: 0" } else { "height: 30; flex-shrink: 0" };
    let items = (0..10).map(|_| ui.add(Some(list), "box", item).unwrap()).collect();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 200.0);
    (list, items)
}

fn down(ui: &mut Ui, x: f32, y: f32) -> Vec<Action> {
    ui.input(Input::PointerDown { x, y, button: PRIMARY, mods: Modifiers::default() })
}

fn shift_down(ui: &mut Ui, x: f32, y: f32) -> Vec<Action> {
    ui.input(Input::PointerDown { x, y, button: PRIMARY, mods: Modifiers { shift: true, ..Default::default() } })
}

fn up(ui: &mut Ui, x: f32, y: f32) -> Vec<Action> {
    ui.input(Input::PointerUp { x, y, button: PRIMARY })
}

fn mv(ui: &mut Ui, x: f32, y: f32) {
    ui.input(Input::PointerMove { x, y });
}

/// Update at time `t`; the scroll offset of `node` then.
fn at(ui: &mut Ui, t: f64, node: NodeId) -> (f32, f32) {
    ui.set_time(t);
    ui.update(200.0, 200.0);
    ui.scroll_offset(node)
}

fn near(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05
}

#[test]
fn dragging_the_thumb_moves_the_content_with_the_grab_kept() {
    let mut ui = Ui::with_threads(1);
    let (l, items) = scroller(&mut ui, false, "");
    for &i in &items[..2] {
        ui.set(i, "on-click", "row").unwrap();
        ui.set(i, "on-press", "row-press").unwrap();
    }
    ui.update(200.0, 200.0);
    // grabbed 10 px below its top; the rows under the bar get nothing
    assert!(down(&mut ui, 95.0, 10.0).is_empty());
    mv(&mut ui, 95.0, 30.0);
    assert!(near(ui.scroll_offset(l), (0.0, 60.0)), "1:1, no glide: {:?}", ui.scroll_offset(l));
    assert!(!ui.is_animating());
    // the pointer may leave the bar: the bar keeps it
    mv(&mut ui, 20.0, 10.0 + 200.0 / 3.0);
    assert!(near(ui.scroll_offset(l), (0.0, 200.0)));
    mv(&mut ui, 20.0, -50.0);
    assert_eq!(ui.scroll_offset(l), (0.0, 0.0), "clamped at the start");
    mv(&mut ui, 95.0, 20.0);
    let acts = up(&mut ui, 95.0, 20.0);
    assert!(acts.is_empty(), "no click: {acts:?}");
    assert!(near(ui.scroll_offset(l), (0.0, 30.0)));
    // the next press is for the content again
    // (the second row is at 0..30 now)
    let acts = down(&mut ui, 20.0, 5.0);
    assert!(acts.iter().any(|a| a.event == "press"));
}

#[test]
fn dragging_a_horizontal_thumb() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = scroller(&mut ui, true, "");
    // the bar runs at the bottom: y 86..100
    down(&mut ui, 5.0, 95.0);
    mv(&mut ui, 35.0, 95.0);
    assert!(near(ui.scroll_offset(l), (90.0, 0.0)), "{:?}", ui.scroll_offset(l));
    up(&mut ui, 35.0, 95.0);
    let a = ui.dump_accessibility();
    assert!(a.contains("scrollbar range=0..200 at 89.9") && a.contains("[0 86 100x14]"), "{a}");
}

#[test]
fn the_bar_takes_the_pointer_and_shows_the_arrow() {
    let mut ui = Ui::with_threads(1);
    let (l, items) = scroller(&mut ui, false, "cursor: pointer");
    mv(&mut ui, 50.0, 10.0);
    assert_eq!(ui.hovered(), Some(items[0]));
    assert_eq!(ui.cursor(), atoms::POINTER);
    let before = ui.display_list().clone();
    mv(&mut ui, 95.0, 50.0);
    assert_eq!(ui.hovered(), Some(l), "the bar is on top of the row under it");
    assert_eq!(ui.cursor(), atoms::DEFAULT);
    // under the pointer the thumb is thicker and a track shows
    ui.update(200.0, 200.0);
    assert_ne!(*ui.display_list(), before);
    ui.input(Input::PointerLeave);
    ui.update(200.0, 200.0);
    assert_eq!(*ui.display_list(), before, "back to the look at rest");
}

#[test]
fn no_overflow_no_bar() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    let s = ui.add(Some(root), "box", "flex-direction: column; width: 100; height: 100; overflow: scroll").unwrap();
    let child = ui.add(Some(s), "box", "height: 50; flex-shrink: 0").unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.hit_test(95.0, 10.0), Some(child));
}

#[test]
fn a_press_on_the_track_pages_and_repeats_until_the_thumb_reaches_the_pointer() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = scroller(&mut ui, false, "");
    ui.set_time(1.0);
    down(&mut ui, 95.0, 90.0);
    // a page (87.5% of the view), gliding
    assert_eq!(ui.scroll_target(l), (0.0, 87.5));
    assert!(ui.is_animating());
    assert_eq!(at(&mut ui, 1.3, l), (0.0, 87.5));
    // the next page waits for the repeat delay
    let wait = ui.next_frame_in().unwrap();
    assert!((wait - (scrollbar::REPEAT_DELAY - 0.3)).abs() < 1e-6, "{wait}");
    at(&mut ui, 1.0 + scrollbar::REPEAT_DELAY, l);
    assert_eq!(ui.scroll_target(l), (0.0, 175.0));
    // at 175 the thumb covers the pointer: no more pages
    assert_eq!(at(&mut ui, 2.0, l), (0.0, 175.0));
    at(&mut ui, 3.0, l);
    assert_eq!(ui.scroll_target(l), (0.0, 175.0));
    up(&mut ui, 95.0, 90.0);
    assert_eq!(ui.next_frame_in(), None, "nothing waits after the release");
    // and up again, instant with reduced motion
    ui.set_reduced_motion(true);
    down(&mut ui, 95.0, 5.0);
    assert_eq!(ui.scroll_offset(l), (0.0, 87.5));
    up(&mut ui, 95.0, 5.0);
}

#[test]
fn shift_click_jumps_to_the_spot_and_holds_the_thumb() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = scroller(&mut ui, false, "");
    shift_down(&mut ui, 95.0, 50.0);
    // the thumb's middle at the pointer: its start at 33.3 of 66.7 px
    assert!(near(ui.scroll_offset(l), (0.0, 100.0)), "{:?}", ui.scroll_offset(l));
    mv(&mut ui, 95.0, 60.0);
    assert!(near(ui.scroll_offset(l), (0.0, 130.0)));
    up(&mut ui, 95.0, 60.0);
    // the platform setting turns it around: a plain click jumps
    ui.set_scroll_config(ScrollConfig { jump_to_click: true, ..ui.scroll_config() });
    down(&mut ui, 95.0, 20.0);
    assert!(near(ui.scroll_offset(l), (0.0, 10.0)), "{:?}", ui.scroll_offset(l));
    up(&mut ui, 95.0, 20.0);
}

#[test]
fn a_snapping_container_snaps_when_the_thumb_is_let_go() {
    let mut ui = Ui::with_threads(1);
    let (l, items) = scroller(&mut ui, false, "scroll-snap-type: y mandatory");
    for i in items {
        ui.set_style(i, "height: 30; flex-shrink: 0; scroll-snap-align: start").unwrap();
    }
    ui.update(200.0, 200.0);
    down(&mut ui, 95.0, 10.0);
    mv(&mut ui, 95.0, 44.0);
    assert!(near(ui.scroll_offset(l), (0.0, 102.0)), "no snap while held: {:?}", ui.scroll_offset(l));
    assert!(!ui.is_scrolling());
    up(&mut ui, 95.0, 44.0);
    at(&mut ui, 5.0, l);
    assert_eq!(at(&mut ui, 6.0, l), (0.0, 90.0), "the nearest row lines up");
}

#[test]
fn nested_containers_each_have_their_bar() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    let outer = ui.add(Some(root), "box", "flex-direction: column; width: 100; height: 100; overflow: scroll").unwrap();
    ui.add(Some(outer), "box", "height: 50; flex-shrink: 0").unwrap();
    let inner = ui.add(Some(outer), "box", "flex-direction: column; width: 60; height: 100; flex-shrink: 0; overflow: scroll").unwrap();
    for _ in 0..10 {
        ui.add(Some(inner), "box", "height: 30; flex-shrink: 0").unwrap();
    }
    ui.add(Some(outer), "box", "height: 200; flex-shrink: 0").unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    ui.set_scroll_offset(outer, 0.0, 50.0);
    ui.update(200.0, 200.0);
    // the inner bar (x 46..60) sits where the outer scroll put it
    down(&mut ui, 55.0, 10.0);
    mv(&mut ui, 55.0, 20.0);
    assert!(near(ui.scroll_offset(inner), (0.0, 30.0)), "{:?}", ui.scroll_offset(inner));
    assert_eq!(ui.scroll_offset(outer), (0.0, 50.0));
    up(&mut ui, 55.0, 20.0);
    // the outer bar: content 350 in a 100 px view; its thumb starts at 14.3
    down(&mut ui, 95.0, 20.0);
    mv(&mut ui, 95.0, 30.0);
    assert!(near(ui.scroll_offset(outer), (0.0, 85.0)), "{:?}", ui.scroll_offset(outer));
    up(&mut ui, 95.0, 30.0);
}

#[test]
fn a_bar_inside_a_transform_follows_the_picture() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    // a scrolled page, and in it a container drawn twice as big
    let page = ui.add(Some(root), "box", "flex-direction: column; width: 400; height: 300; overflow: scroll").unwrap();
    ui.add(Some(page), "box", "height: 40; flex-shrink: 0").unwrap();
    let wrap = ui.add(Some(page), "box", "width: 100; height: 100; flex-shrink: 0; transform: scale(2); transform-origin: top left").unwrap();
    let l = ui.add(Some(wrap), "box", "flex-direction: column; width: 100; height: 100; overflow: scroll").unwrap();
    for _ in 0..10 {
        ui.add(Some(l), "box", "height: 30; flex-shrink: 0").unwrap();
    }
    ui.add(Some(page), "box", "height: 400; flex-shrink: 0").unwrap();
    ui.set_root(root).unwrap();
    ui.update(500.0, 400.0);
    ui.set_scroll_offset(page, 0.0, 20.0);
    ui.update(500.0, 400.0);
    // the bar's strip x 86..100 is drawn at 172..200; the top at 40 - 20
    down(&mut ui, 190.0, 20.0 + 20.0);
    mv(&mut ui, 190.0, 20.0 + 40.0);
    // 20 px on screen are 10 px in the container: 30 px of content
    assert!(near(ui.scroll_offset(l), (0.0, 30.0)), "{:?}", ui.scroll_offset(l));
    up(&mut ui, 190.0, 60.0);
}

#[test]
fn a_right_to_left_container_has_its_bar_on_the_left() {
    let mut ui = Ui::with_threads(1);
    let (l, items) = scroller(&mut ui, false, "");
    ui.set(l, "direction", "rtl").unwrap();
    ui.update(200.0, 200.0);
    mv(&mut ui, 95.0, 10.0);
    assert_eq!(ui.hovered(), Some(items[0]), "no bar at the right");
    down(&mut ui, 5.0, 10.0);
    mv(&mut ui, 5.0, 20.0);
    assert!(near(ui.scroll_offset(l), (0.0, 30.0)), "{:?}", ui.scroll_offset(l));
    up(&mut ui, 5.0, 20.0);
}

#[test]
fn screen_readers_see_and_set_the_bars() {
    let mut ui = Ui::with_threads(1);
    let (l, _) = scroller(&mut ui, false, "");
    ui.set_scroll_offset(l, 0.0, 40.0);
    ui.update(200.0, 200.0);
    let tree = ui.accessibility_tree().unwrap();
    let bar = tree.children.iter().find(|n| n.role == "scrollbar").expect("a scroll bar");
    assert_eq!((bar.node, bar.virtual_id, bar.vertical), (l, ACCESS_VERTICAL, true));
    let r = bar.range.unwrap();
    assert_eq!((r.value, r.min, r.max, r.step), (40.0, 0.0, 200.0, 87.5));
    assert!(ui.access_set_value(l, ACCESS_VERTICAL, 150.0));
    assert_eq!(ui.scroll_offset(l), (0.0, 150.0));
    assert!(!ui.access_set_value(l, ACCESS_HORIZONTAL, 10.0), "no horizontal bar");
}

#[test]
fn a_hidden_bar_takes_nothing() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("skin", ":root { --rf-scrollbar-size: 0 }").unwrap();
    let (l, items) = scroller(&mut ui, false, "");
    mv(&mut ui, 95.0, 10.0);
    assert_eq!(ui.hovered(), Some(items[0]));
    down(&mut ui, 95.0, 10.0);
    mv(&mut ui, 95.0, 40.0);
    assert_eq!(ui.scroll_offset(l), (0.0, 0.0));
    assert!(ui.accessibility_tree().unwrap().children.iter().all(|n| n.role != "scrollbar"));
}

/// The scroll bar is drawn above a sticky header of its own container
/// (the header used to be drawn after the whole container, over the bar).
#[test]
fn the_scroll_bar_is_drawn_above_a_sticky_header() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("bar", "box { --rf-scrollbar-color: #00ff00 }").unwrap();
    let (l, items) = scroller(&mut ui, false, "");
    ui.set_style(items[0], "position: sticky; top: 0; background-color: #ff0000").unwrap();
    let thumb = |ui: &mut Ui| {
        let s = ui.render(200, 200, 1.0);
        let (px, stride) = s.pixels();
        (0..100).flat_map(|x| (0..30).map(move |y| (x, y))).any(|(x, y)| px[(y * stride + x) as usize] & 0xFF_FFFF == 0x00_FF00)
    };
    assert!(thumb(&mut ui), "the thumb shows over the header");
    // scrolled: the header sticks at the top, still under the thumb
    ui.scroll_to(l, ScrollOptions { y: Some(30.0), behavior: ScrollBehavior::Instant, ..Default::default() });
    ui.update(200.0, 200.0);
    assert!(thumb(&mut ui));
}
