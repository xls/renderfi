//! A port's screen tested the way the app runs it: the app's own state and
//! actions in a `WindowUi`, in an `AppWindow` on the headless platform,
//! with the app's loop, and input as platform events (`Platform::inject`).
//! A test that calls `Ui::input` or `Ui::autofill_input` and gives the
//! actions to the app itself skips the window's event path: on iOS a field
//! with autofill names is typed into by the system (`Event::Autofill`), and
//! a port shipped with a Continue button that stayed grey because its loop
//! did not take the actions of that path. These tests would have caught it.
//! docs/guide/testing.md ("Through the window's event path") quotes them.

use renderfi::{Action, Input, Ui, Value};
use rf_app::{AppOptions, AppWindow, WindowUi};
use rf_platform as pf;
use std::time::Duration;

const FRAME: Duration = Duration::from_millis(8);

const MARKUP: &str = r#"<link rel="preset" href="html">
<form class="signin-form" on-submit="signin.next">
  <input id="email" type="email" autocomplete="email" text={bind email} on-change="signin.typed">
  <button id="go" class="btn-primary" disabled={!complete}>Continue</button>
</form>"#;

// region: stage
/// The port's state and its actions: what the React component's handlers did.
#[derive(Default)]
struct SignIn {
    sent: Vec<String>,
}

impl SignIn {
    /// True: the action was the app's.
    fn action(&mut self, ui: &mut Ui, a: &Action) -> bool {
        match &*a.name {
            "signin.typed" => {
                let email = ui.data("email").and_then(Value::as_str).unwrap_or("").to_string();
                ui.set_data("complete", email.contains('@') && email.contains('.'));
            }
            "signin.next" => self.sent.push(ui.data("email").and_then(Value::as_str).unwrap_or("").to_string()),
            _ => return false,
        }
        true
    }
}

/// The UI and the app in one: the window gives every input to `input`,
/// and the app takes its actions there, whatever path the input came by
/// (a key, a tap, a paste, the system's autofill).
struct Stage {
    ui: Ui,
    app: SignIn,
}

impl WindowUi for Stage {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, input: Input) -> Vec<Action> {
        let actions = self.ui.input(input);
        actions.into_iter().filter(|a| !self.app.action(&mut self.ui, a)).collect()
    }
}
// endregion

struct Phone {
    platform: pf::Platform,
    win: AppWindow<Stage>,
}

impl Phone {
    // region: open
    /// The same window as the app opens, on the headless platform: a
    /// virtual display (a frame every 8 ms) and a phone's size and scale.
    fn open() -> Phone {
        let mut ui = Ui::with_threads(1);
        ui.set_data("email", "");
        ui.set_data("complete", false);
        let root = ui.load_markup(MARKUP).unwrap();
        ui.set_root(root).unwrap();
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(FRAME);
        let desc = pf::WindowDesc { width: 393, height: 852, ..Default::default() };
        let options = AppOptions { render_thread: false, ..AppOptions::default() };
        let win = AppWindow::open_with(&mut platform, &desc, Stage { ui, app: SignIn::default() }, None, &options).unwrap();
        platform.inject(pf::Event::Resized { window: win.id(), width: 393, height: 852, scale: 3.0 });
        let mut phone = Phone { platform, win };
        phone.turns(3);
        phone
    }

    /// Turns of the app's loop, as its `main` runs them: the events of the
    /// platform to the window, then a draw, then the next display frame.
    fn turns(&mut self, n: usize) {
        for _ in 0..n {
            for event in self.platform.wait_events(Some(Duration::ZERO)) {
                self.win.event(&event);
            }
            self.win.draw();
            self.platform.advance_clock(FRAME);
        }
    }
    // endregion

    // region: tap
    /// A finger on the middle of an element: the platform's events, not `Ui::input`.
    fn tap(&mut self, id: &str) {
        let node = self.win.ui.ui.find(id).unwrap();
        let r = self.win.ui.ui.screen_rect(node).unwrap();
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let window = self.win.id();
        let mods = pf::Modifiers::default();
        self.platform.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed: true, mods });
        self.platform.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed: false, mods });
        self.turns(2);
    }
    // endregion

    fn continue_on(&self) -> bool {
        let ui = &self.win.ui.ui;
        ui.get(ui.find("go").unwrap(), "disabled").unwrap() == Value::Bool(false)
    }
}

#[test]
fn keys_typed_in_the_window_light_continue() {
    let mut phone = Phone::open();
    assert!(!phone.continue_on());
    phone.tap("email");
    let window = phone.win.id();
    phone.platform.inject(pf::Event::Text { window, text: "ada@example.org".into() });
    phone.turns(2);
    assert!(phone.continue_on(), "Continue stays grey");
    phone.tap("go");
    assert_eq!(phone.win.ui.app.sent, ["ada@example.org"]);
}

#[test]
fn what_the_system_types_lights_continue() {
    let mut phone = Phone::open();
    phone.tap("email");
    // region: autofill
    // On iOS the system's own field takes the keys of a field with an
    // autofill name: each key comes as the field's whole text.
    let window = phone.win.id();
    let field = phone.win.ui.ui.find("email").unwrap().0;
    let address = "ada@example.org";
    for i in 1..=address.len() {
        phone.platform.inject(pf::Event::Autofill { window, field, text: address[..i].into(), selection: Some((i, i)) });
        phone.turns(1);
    }
    assert!(phone.continue_on(), "Continue stays grey");
    // endregion
}

#[test]
fn a_saved_login_lights_continue_with_no_key() {
    let mut phone = Phone::open();
    let window = phone.win.id();
    let field = phone.win.ui.ui.find("email").unwrap().0;
    phone.platform.inject(pf::Event::Autofill { window, field, text: "ada@example.org".into(), selection: None });
    phone.turns(2);
    assert!(phone.continue_on(), "Continue stays grey");
    phone.tap("go");
    assert_eq!(phone.win.ui.app.sent, ["ada@example.org"]);
}
