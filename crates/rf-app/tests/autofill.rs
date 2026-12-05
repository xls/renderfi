//! Autofill by the system, from the UI to the window and back: an
//! `AppWindow` on the headless backend, which records the steps a real
//! system would get (`Window::autofill_log`) and stands in for it
//! (`Event::Autofill`). The form of the edited field reaches the window
//! after a frame, what the system puts into a field is typed into the
//! UI's field, and a sent form that goes away ends with "save".

use renderfi::{NodeId, Ui, Value};
use rf_app::AppWindow;
use rf_platform as pf;
use rf_platform::autofill::Op;
use std::time::Duration;

const FRAME: Duration = Duration::from_millis(10);

const MARKUP: &str = r#"<link rel="preset" href="html">
<div>
  <form id="login" on-submit="sign-in">
    <input id="user" autocomplete="username">
    <input id="pass" type="password" autocomplete="current-password">
    <input id="note">
    <button id="go">Sign in</button>
  </form>
</div>"#;

struct App {
    platform: pf::Platform,
    win: AppWindow,
    actions: Vec<String>,
}

impl App {
    fn open() -> App {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(MARKUP).unwrap();
        ui.set_root(root).unwrap();
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(FRAME);
        let desc = pf::WindowDesc { width: 400, height: 300, ..Default::default() };
        let win = AppWindow::open(&mut platform, &desc, ui, None).unwrap();
        let mut app = App { platform, win, actions: Vec::new() };
        app.frame();
        app
    }

    /// The display's next frame and one turn of the app's loop.
    fn frame(&mut self) {
        self.platform.advance_clock(FRAME);
        for e in self.platform.wait_events(Some(Duration::ZERO)) {
            for a in self.win.event(&e) {
                self.actions.push(format!("{} {}", a.name, a.event));
            }
        }
        self.win.draw();
    }

    fn node(&self, id: &str) -> NodeId {
        self.win.ui.find(id).unwrap()
    }

    fn focus(&mut self, id: &str) {
        let n = self.node(id);
        self.win.ui.focus(Some(n));
        self.frame();
    }

    /// The system says: field `id` has `text` now.
    fn system_text(&mut self, id: &str, text: &str, caret: Option<usize>) {
        let (window, field) = (self.win.id(), self.node(id).0);
        self.platform.inject(pf::Event::Autofill { window, field, text: text.into(), selection: caret.map(|c| (c, c)) });
        self.frame();
        // (one more: what the app shows after it goes to the window)
        self.frame();
    }

    fn text(&self, id: &str) -> String {
        self.win.ui.get(self.node(id), "text").unwrap().as_str().unwrap_or_default().to_string()
    }

    /// The steps the window asked of the system since the last call,
    /// without the moves of a box (a field grows with its text).
    fn steps(&mut self, seen: &mut usize) -> Vec<Op> {
        let log = self.win.window.autofill_log().expect("the headless backend records autofill");
        let new = log[*seen..].iter().filter(|op| !matches!(op, Op::Rect { .. })).cloned().collect();
        *seen = log.len();
        new
    }

    fn key(&mut self, key: pf::Key) {
        let window = self.win.id();
        let mods = pf::Modifiers::default();
        self.platform.inject(pf::Event::Key { window, key: key.clone(), pressed: true, repeat: false, mods });
        self.platform.inject(pf::Event::Key { window, key, pressed: false, repeat: false, mods });
        self.frame();
    }
}

#[test]
fn the_form_of_the_edited_field_goes_to_the_system() {
    let mut app = App::open();
    let mut seen = 0;
    assert_eq!(app.steps(&mut seen), [], "no field is edited: no form");
    app.focus("note");
    assert_eq!(app.steps(&mut seen), [], "a field without a field name");
    app.focus("user");
    let steps = app.steps(&mut seen);
    let (user, pass) = (app.node("user").0, app.node("pass").0);
    assert!(
        matches!(steps.as_slice(), [Op::Add { slot: 1, id: a, hints: ha, rect, .. }, Op::Add { slot: 2, id: b, hints: hb, .. }, Op::Focus { from: None, to: Some(1) }, Op::Select { slot: 1, .. }]
            if *a == user && *b == pass && ha.autofill == "username" && hb.secure && rect[2] > 0.0 && rect[3] > 0.0),
        "{steps:?}"
    );
    // nothing changes: nothing is asked
    app.frame();
    app.frame();
    assert_eq!(app.steps(&mut seen), []);
    // the focus goes to the password, then to the button: the fields stay
    app.focus("pass");
    assert!(matches!(app.steps(&mut seen).as_slice(), [Op::Focus { from: Some(1), to: Some(2) }, ..]));
    app.focus("go");
    assert_eq!(app.steps(&mut seen), [Op::Focus { from: Some(2), to: None }]);
}

#[test]
fn what_the_system_types_and_fills_in_reaches_the_fields() {
    let mut app = App::open();
    let mut seen = 0;
    app.focus("user");
    app.steps(&mut seen);
    // typed in the system's field, a key at a time
    app.system_text("user", "a", Some(1));
    app.system_text("user", "ad", Some(2));
    assert_eq!(app.text("user"), "ad");
    assert_eq!(app.win.ui.get(app.node("user"), "autofilled").unwrap(), Value::Bool(false));
    // the app shows what the system has: nothing is written back
    assert_eq!(app.steps(&mut seen), []);
    // a saved login: both fields at once, the password without the focus
    let (window, user, pass) = (app.win.id(), app.node("user").0, app.node("pass").0);
    app.platform.inject(pf::Event::Autofill { window, field: user, text: "ada@example.org".into(), selection: Some((15, 15)) });
    app.platform.inject(pf::Event::Autofill { window, field: pass, text: "secret".into(), selection: None });
    app.frame();
    app.frame();
    assert_eq!((app.text("user"), app.text("pass")), ("ada@example.org".to_string(), "secret".to_string()));
    for id in ["user", "pass"] {
        assert_eq!(app.win.ui.get(app.node(id), "autofilled").unwrap(), Value::Bool(true), "{id}");
    }
    assert_eq!(app.win.ui.editing(), Some(app.node("user")));
    assert_eq!(app.steps(&mut seen), []);
    // the app changes a text by code: that goes to the system
    let pass_node = app.node("pass");
    app.win.ui.set(pass_node, "text", "").unwrap();
    app.frame();
    assert_eq!(app.steps(&mut seen), [Op::Text { slot: 2, text: String::new() }]);
}

#[test]
fn a_sent_form_that_goes_away_is_offered_for_saving() {
    let mut app = App::open();
    let mut seen = 0;
    app.focus("pass");
    app.system_text("pass", "secret", Some(6));
    app.steps(&mut seen);
    app.key(pf::Key::Enter);
    assert_eq!(app.actions, ["sign-in submit"]);
    assert_eq!(app.steps(&mut seen), [], "sent, and still on the screen");
    // the sign-in went through: the app takes the form away
    let login = app.node("login");
    app.win.ui.destroy(login).unwrap();
    app.frame();
    assert_eq!(app.steps(&mut seen), [Op::End { save: true }]);
    app.frame();
    assert_eq!(app.steps(&mut seen), []);
}

#[test]
fn a_form_that_goes_away_unsent_is_not() {
    let mut app = App::open();
    let mut seen = 0;
    app.focus("user");
    app.system_text("user", "ada", Some(3));
    let login = app.node("login");
    app.win.ui.destroy(login).unwrap();
    app.frame();
    assert_eq!(app.steps(&mut seen).last(), Some(&Op::End { save: false }));
}

#[test]
fn the_app_says_that_a_sign_in_went_through() {
    let mut app = App::open();
    let mut seen = 0;
    app.focus("pass");
    app.steps(&mut seen);
    let ui = &mut app.win.ui;
    // region: finish
    // the sign-in went through, and a button of the app sent it (not a
    // submit of the form): the system may offer to save the login
    ui.finish_autofill(true);
    // endregion
    app.frame();
    assert_eq!(app.steps(&mut seen), [Op::End { save: true }]);
    // the field keeps the focus: no new form
    app.frame();
    assert_eq!(app.steps(&mut seen), []);
}

/// An app whose input goes through its own code first (`WindowUi::input`),
/// as an app that takes its actions there does: it reads the actions of
/// each input, and drops what `AppWindow::event` returns.
struct Stage {
    ui: Ui,
    seen: Vec<String>,
}

impl rf_app::WindowUi for Stage {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, input: renderfi::Input) -> Vec<renderfi::Action> {
        for a in self.ui.input(input) {
            // the app's answer to a change: Continue lights up with an address
            if &*a.name == "signin.typed" {
                let email = self.ui.data("signin.email").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                self.ui.set_data("signin.complete", email.contains('@'));
            }
            self.seen.push(format!("{} {}", a.name, a.event));
        }
        Vec::new()
    }
}

/// The email step of a sign-in in two steps, as a port has it: a bound
/// e-mail field with on-change, an unseen password field for a saved
/// login, and a submit button that waits for an address.
const SIGN_IN: &str = r#"<link rel="preset" href="html">
<div>
  <form on-submit="signin.email">
    <input id="email" type="email" inputmode="email" autocomplete="username" spellcheck="false" text={bind signin.email} on-change="signin.typed">
    <input id="pw" style="position: absolute; opacity: 0; width: 1px; height: 1px" type="password" autocomplete="current-password" tabindex="-1" text={bind signin.filledPw}>
    <button id="go" type="submit" disabled={!signin.complete}>Continue</button>
  </form>
</div>"#;

fn stage_frame(platform: &mut pf::Platform, win: &mut AppWindow<Stage>) {
    platform.advance_clock(FRAME);
    for e in platform.wait_events(Some(Duration::ZERO)) {
        // (the app takes its actions in `Stage::input`)
        win.event(&e);
    }
    win.draw();
}

/// On iOS each key goes into the system's hidden text field and comes to
/// the app as `Event::Autofill`. Its on-change must reach the app's own
/// input code, as a typed key's does. (It went past it: an app that takes
/// its actions there never heard of the address, and its Continue stayed
/// grey.)
#[test]
fn keys_typed_in_the_system_field_reach_the_apps_input() {
    let mut ui = Ui::with_threads(1);
    ui.set_data("signin.email", "");
    ui.set_data("signin.filledPw", "");
    ui.set_data("signin.complete", false);
    let root = ui.load_markup(SIGN_IN).unwrap();
    ui.set_root(root).unwrap();
    let mut platform = pf::Platform::headless();
    platform.set_virtual_clock(FRAME);
    let desc = pf::WindowDesc { width: 400, height: 300, ..Default::default() };
    let mut win = AppWindow::open(&mut platform, &desc, Stage { ui, seen: Vec::new() }, None).unwrap();
    stage_frame(&mut platform, &mut win);
    let email = win.ui.ui.find("email").unwrap();
    win.ui.ui.focus(Some(email));
    stage_frame(&mut platform, &mut win);
    let address = "ada@example.org";
    for i in 1..=address.len() {
        let typed = &address[..i];
        platform.inject(pf::Event::Autofill { window: win.id(), field: email.0, text: typed.into(), selection: Some((i, i)) });
        stage_frame(&mut platform, &mut win);
        assert_eq!(win.ui.ui.data("signin.email").and_then(Value::as_str), Some(typed), "the bound signal after {typed:?}");
        assert_eq!(win.ui.seen.len(), i, "an on-change for each key: {:?}", win.ui.seen);
    }
    assert!(win.ui.seen.iter().all(|a| a == "signin.typed change"), "{:?}", win.ui.seen);
    let go = win.ui.ui.find("go").unwrap();
    assert_eq!(win.ui.ui.get(go, "disabled").unwrap(), Value::Bool(false), "Continue is lit");
    // a saved login fills both fields at once
    let pw = win.ui.ui.find("pw").unwrap();
    platform.inject(pf::Event::Autofill { window: win.id(), field: email.0, text: "bo@example.org".into(), selection: Some((14, 14)) });
    platform.inject(pf::Event::Autofill { window: win.id(), field: pw.0, text: "secret".into(), selection: None });
    stage_frame(&mut platform, &mut win);
    assert_eq!(win.ui.ui.data("signin.email").and_then(Value::as_str), Some("bo@example.org"));
    assert_eq!(win.ui.ui.data("signin.filledPw").and_then(Value::as_str), Some("secret"));
    assert_eq!(win.ui.seen.len(), address.len() + 1, "the fill's on-change too: {:?}", win.ui.seen);
}
