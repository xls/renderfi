//! The sortable: reorder in a list, move between lists of a group, the
//! items that glide aside, Escape, and reordering with the keys.

mod common;

use common::*;
use renderfi::{Input, Key, Modifiers, MotionChannel, NodeId, PointerButton, Value};

const BOARD: &str = r#"
<box style="flex-direction: row; gap: 20; padding: 10">
  <sortable id="todo" group="cards" on-reorder="todo" style="width: 200; flex-direction: column; gap: 10">
    <box id="a" style="height: 40"/>
    <box id="b" style="height: 40"/>
    <box id="c" style="height: 40"/>
  </sortable>
  <sortable id="done" group="cards" on-reorder="done" style="width: 200; height: 300; flex-direction: column; gap: 10">
    <box id="d" style="height: 40"/>
  </sortable>
  <sortable id="alone" on-reorder="alone" style="width: 100; height: 300; flex-direction: column">
    <box id="e" style="height: 40"/>
  </sortable>
</box>"#;

fn ids(t: &Test, list: &str) -> Vec<String> {
    let l = t.by_id(list);
    rf_widgets::tree::children(&t.ui, l).iter().map(|&c| t.ui.get(c, "id").unwrap().as_str().unwrap().to_string()).collect()
}

fn reorders(t: &mut Test) -> Vec<(String, NodeId, Value)> {
    t.take_log().into_iter().filter(|a| a.event == "reorder").map(|a| (a.name.to_string(), a.target, a.payload)).collect()
}

fn press(t: &mut Test, at: (f32, f32)) {
    t.send(Input::PointerMove { x: at.0, y: at.1 });
    t.send(Input::PointerDown { x: at.0, y: at.1, button: PointerButton::Primary, mods: Modifiers::default() });
}

fn move_to(t: &mut Test, at: (f32, f32)) {
    t.send(Input::PointerMove { x: at.0, y: at.1 });
}

fn release(t: &mut Test, at: (f32, f32)) {
    t.send(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Primary });
}

fn offset_y(t: &Test, id: &str) -> f32 {
    t.ui.motion_value(t.by_id(id), MotionChannel::TranslateY).0
}

#[test]
fn an_item_is_dropped_further_down_its_list() {
    let mut t = Test::open(BOARD);
    // a (y 10..50) goes below c (y 110..150)
    press(&mut t, (100.0, 30.0));
    move_to(&mut t, (100.0, 40.0));
    move_to(&mut t, (100.0, 140.0));
    // b and c glide up by one place (50 px) to open the gap at the end
    t.settle();
    assert_eq!((offset_y(&t, "b"), offset_y(&t, "c")), (-50.0, -50.0));
    assert_eq!(offset_y(&t, "a"), 100.0, "the item itself shows where it goes");
    release(&mut t, (100.0, 140.0));
    assert_eq!(ids(&t, "todo"), ["b", "c", "a"]);
    let a = t.by_id("a");
    assert_eq!(reorders(&mut t), [("todo".to_string(), a, Value::from("0 2"))]);
    // the layout has the new places: no offsets left
    t.settle();
    assert_eq!((offset_y(&t, "a"), offset_y(&t, "b")), (0.0, 0.0));
}

#[test]
fn an_item_moves_to_another_list_of_its_group() {
    let mut t = Test::open(BOARD);
    // b into done, above d
    press(&mut t, (100.0, 80.0));
    move_to(&mut t, (100.0, 90.0));
    move_to(&mut t, (320.0, 15.0));
    t.settle();
    assert_eq!(offset_y(&t, "c"), -50.0, "its old list closes the gap");
    assert_eq!(offset_y(&t, "d"), 50.0, "the new list opens one");
    assert_eq!(t.ui.motion_value(t.by_id("b"), MotionChannel::Opacity).0, 0.0, "only its picture shows");
    release(&mut t, (320.0, 15.0));
    assert_eq!(ids(&t, "todo"), ["a", "c"]);
    assert_eq!(ids(&t, "done"), ["b", "d"]);
    let b = t.by_id("b");
    assert_eq!(reorders(&mut t), [("done".to_string(), b, Value::from("1 0 todo"))]);
    assert_eq!(t.ui.motion_value(b, MotionChannel::Opacity).0, 1.0);
    // a list without a group takes nothing from others
    press(&mut t, (100.0, 30.0));
    move_to(&mut t, (100.0, 40.0));
    move_to(&mut t, (500.0, 30.0));
    assert_eq!(t.ui.drop_target(), None);
    release(&mut t, (500.0, 30.0));
    assert_eq!(ids(&t, "alone"), ["e"]);
    assert!(reorders(&mut t).is_empty());
    t.settle();
    assert_eq!(offset_y(&t, "c"), 0.0, "all glide back");
}

#[test]
fn escape_puts_everything_back() {
    let mut t = Test::open(BOARD);
    press(&mut t, (100.0, 30.0));
    move_to(&mut t, (100.0, 40.0));
    move_to(&mut t, (100.0, 140.0));
    t.key(Key::Escape);
    release(&mut t, (100.0, 140.0));
    t.settle();
    assert_eq!(ids(&t, "todo"), ["a", "b", "c"]);
    assert_eq!((offset_y(&t, "b"), offset_y(&t, "c")), (0.0, 0.0));
    assert!(reorders(&mut t).is_empty());
}

#[test]
fn the_keys_lift_move_and_drop_an_item() {
    let mut t = Test::open(BOARD);
    let a = t.by_id("a");
    t.ui.focus(Some(a));
    t.update();
    t.key(Key::Char(' '));
    t.key(Key::Down);
    t.key(Key::Down);
    assert_eq!(ids(&t, "todo"), ["b", "c", "a"]);
    assert_eq!(t.ui.focused(), Some(a), "the focus stays on it");
    // to the next list of the group
    t.key(Key::Right);
    assert_eq!(ids(&t, "done"), ["d", "a"]);
    t.key(Key::Enter);
    assert_eq!(reorders(&mut t), [("done".to_string(), a, Value::from("0 1 todo"))]);
    // Escape puts it back where it was lifted
    t.key(Key::Char(' '));
    t.key(Key::Up);
    assert_eq!(ids(&t, "done"), ["a", "d"]);
    t.key(Key::Escape);
    assert_eq!(ids(&t, "done"), ["d", "a"]);
    assert!(reorders(&mut t).is_empty());
}
