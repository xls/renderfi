//! A widget's `on-change="@name"` inside a component template goes to the
//! instance as its `on-name` action, like a click handler does.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Action, Input, Modifiers, PointerButton};

const PAGE: &str = r#"
<box id="root" style="width: 400; height: 200">
  <component name="pick" scoped actions="toggle">
    <checkbox part="box" on-change="@toggle">Pick</checkbox>
  </component>
  <pick id="p" on-toggle="picked"/>
</box>"#;

#[test]
fn a_checkbox_change_in_a_component_is_the_action_of_the_instance() {
    let mut t = Test::open(PAGE);
    t.update();
    t.update();
    let host = t.by_id("p");
    let check = t.ui.component_part(host, "box").expect("the checkbox");
    let (x, y) = t.center_of(check);
    let mut got: Vec<Action> = t.input(Input::PointerMove { x, y });
    got.extend(t.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }));
    got.extend(t.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    let change: Vec<&Action> = got.iter().filter(|a| a.event == "change").collect();
    assert_eq!(change.len(), 1, "{got:?}");
    assert_eq!(&*change[0].name, "picked");
    assert_eq!(change[0].node, host);
}
