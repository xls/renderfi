//! A. hello: a title, a button and a label.

use crate::Scenario;
use renderfi::Ui;

pub struct Hello;

impl Scenario for Hello {
    const NAME: &'static str = "hello";
    const FRAMES: usize = 300;

    fn markup(&self) -> String {
        r#"<box class="app" style="padding: 24; gap: 12">
  <text style="font-size: 24; font-weight: bold">Hello, world</text>
  <box class="btn" style="align-self: flex-start" on-click="hello"><text>Click me</text></box>
  <text text={label}>Clicked 0 times</text>
</box>"#
            .into()
    }

    fn step(&mut self, ui: &mut Ui, k: usize) {
        // what the button's handler does
        ui.set_data("label", format!("Clicked {k} times"));
    }
}
