//! Every action that `AppWindow::event` makes comes from the app's own
//! input code (`WindowUi::input`), as a typed key's does. An app that
//! takes its actions there, and drops what `event` returns, misses none:
//! a paste answered by the clipboard, a drag that leaves the window, a
//! key typed in iOS's hidden field (tests/autofill.rs). A screen reader's
//! request (`AppWindow::access_actions`) goes the same way.

use renderfi::{Action, Input, Ui};
use rf_app::{AppWindow, WindowUi};
use rf_platform as pf;
use std::time::Duration;

const NONE: pf::Modifiers = pf::Modifiers { shift: false, ctrl: false, alt: false, logo: false };

/// An app that takes its actions in `input` and gives none back.
struct Stage {
    ui: Ui,
    seen: Vec<String>,
}

impl WindowUi for Stage {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, input: Input) -> Vec<Action> {
        for a in self.ui.input(input) {
            self.seen.push(format!("{} {}", a.name, a.event));
        }
        Vec::new()
    }
}

fn open(platform: &mut pf::Platform, markup: &str) -> AppWindow<Stage> {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let desc = pf::WindowDesc { width: 300, height: 200, ..Default::default() };
    AppWindow::open(platform, &desc, Stage { ui, seen: Vec::new() }, None).unwrap()
}

/// Gives the injected events to the window. `event` returns nothing: the
/// app took every action in `Stage::input`.
fn turn(platform: &mut pf::Platform, win: &mut AppWindow<Stage>) {
    for e in platform.wait_events(Some(Duration::from_millis(1))) {
        let left = win.event(&e);
        assert!(left.is_empty(), "an action only in what event returns: {left:?} (for {e:?})");
    }
    win.ui.ui.update(300.0, 200.0);
}

#[test]
fn a_paste_answered_by_the_clipboard_reaches_the_apps_input() {
    let mut platform = pf::Platform::headless();
    let mut win = open(&mut platform, r#"<box><input id="f" on-change="typed" style="width: 200"/></box>"#);
    let f = win.ui.ui.find("f").unwrap();
    win.ui.ui.focus(Some(f));
    // the clipboard's answer to Ctrl+V
    platform.inject(pf::Event::Clipboard { window: win.id(), text: Some("hello".into()) });
    turn(&mut platform, &mut win);
    assert_eq!(win.ui.seen, ["typed change"]);
    assert_eq!(win.ui.ui.get(f, "text").unwrap().as_str(), Some("hello"));
    // an empty answer pastes nothing
    platform.inject(pf::Event::Clipboard { window: win.id(), text: None });
    turn(&mut platform, &mut win);
    assert_eq!(win.ui.seen.len(), 1);
}

#[test]
fn a_drag_that_leaves_the_window_reaches_the_apps_input() {
    let mut platform = pf::Platform::headless();
    let mut win = open(&mut platform, r#"<box><box id="card" draggable="true" drag-data="application/x-card 42" on-drag="card" style="width: 100; height: 60"/></box>"#);
    let w = win.id();
    for e in [
        pf::Event::PointerMoved { window: w, x: 20.0, y: 20.0 },
        pf::Event::PointerButton { window: w, x: 20.0, y: 20.0, button: pf::MouseButton::Left, pressed: true, mods: NONE },
        pf::Event::PointerMoved { window: w, x: 60.0, y: 30.0 },
    ] {
        platform.inject(e);
    }
    turn(&mut platform, &mut win);
    assert!(win.ui.seen.iter().any(|a| a == "card drag-start"), "{:?}", win.ui.seen);
    // the pointer leaves the window: the system takes the drag, and the
    // UI's own drag ends
    platform.inject(pf::Event::PointerMoved { window: w, x: 320.0, y: 30.0 });
    turn(&mut platform, &mut win);
    assert_eq!(win.ui.seen.last().map(String::as_str), Some("card drag-cancel"), "{:?}", win.ui.seen);
    assert!(win.window.drag_state().unwrap().started.is_some(), "a drag of the system started");
}

/// A screen reader's requests (`AppWindow::access_actions`) go to the
/// app's input code as `Input::Access`: a press of a button, a new text
/// for a field.
#[test]
fn a_screen_readers_press_reaches_the_apps_input() {
    let mut platform = pf::Platform::headless();
    let mut win = open(&mut platform, r#"<box><box id="save" role="button" on-click="save" style="width: 60; height: 20"/><input id="name" on-change="named" style="width: 200"/></box>"#);
    let mut access = rf_access::Bridge::off();
    let (save, name) = (win.ui.ui.find("save").unwrap(), win.ui.ui.find("name").unwrap());
    access.ask(win.access_key(), rf_access::Request::Click(rf_access::AccessId::node(save)));
    access.ask(win.access_key(), rf_access::Request::SetText(rf_access::AccessId::node(name), "Ada".into()));
    let left = win.access_actions(&mut access);
    assert!(left.is_empty(), "an action only in what access_actions returns: {left:?}");
    assert_eq!(win.ui.seen, ["save click", "named change"]);
    assert_eq!(win.ui.ui.get(name, "text").unwrap().as_str(), Some("Ada"));
}
