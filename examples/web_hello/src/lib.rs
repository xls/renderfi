//! Hello world for the web (see `main.rs`). The UI and what a click does
//! are here, so the test reference (`examples/reference.rs`) builds the
//! same UI as the app.

use renderfi::{Action, Ui};

/// The size the tests give the window (logical pixels).
pub const TEST_SIZE: (u32, u32) = (640, 400);
/// Where the tests click: inside the button.
pub const TEST_CLICK: (f32, f32) = (60.0, 110.0);

const HELLO: &str = r##"
<box style="flex-direction: column; gap: 10; padding: 20; width: 100%; height: 100%; background-color: #1d1f23; color: #d8dbe0">
  <style>
    .title { font-size: 22; font-weight: bold }
    .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42; cursor: pointer }
    .btn:hover { background-color: #454953 }
    .card { padding: 12; border-radius: 8; border: 1 solid #3a3d44; background-color: #24262b; box-shadow: 0 4 12 #00000060 }
  </style>
  <text class="title">Hello renderfi</text>
  <text text={msg}>Click the button.</text>
  <box class="btn" on-click="hello"><text>Say hello</text></box>
  <box class="card"><text>This page is drawn with WebGPU.</text></box>
</box>"##;

/// The app's state: how often the button was clicked.
#[derive(Default)]
pub struct Hello {
    clicks: u32,
}

impl Hello {
    /// The UI of the app.
    pub fn ui() -> Ui {
        let mut ui = Ui::new();
        let root = ui.load_markup(HELLO).expect("markup");
        ui.set_root(root).expect("root");
        ui
    }

    /// Handle the actions of an input.
    pub fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) {
        for action in actions {
            if &*action.name == "hello" {
                self.clicks += 1;
                ui.set_data("msg", format!("Hello! You clicked {} time(s).", self.clicks));
            }
        }
    }
}
