//! The inspector leaves the app's input alone, as a browser's developer
//! tools do. Docked into a panel of the app or over the app: clicks,
//! drags, the wheel, keys and text go to the app as usual. Only a pick
//! (the arrow button or Ctrl+Shift+C) takes the next click in the app,
//! and one pick ends it; Escape ends it too. The layout editor (Edit) is
//! opt-in and works like a design tool: a click in the app selects an
//! element. Its button shows that it is on and always works, and Escape
//! with nothing selected ends it.
//!
//! A small app on the headless backend, with the loop of a real app: a
//! frame clock, `map_event` and `Ui::input`. The tools are add-ins.

#![cfg(feature = "tools")]

use renderfi::{NodeId, Ui};
use rf_app::rf_tool::Mode;
use rf_app::tools::with_inspector;
use rf_app::{FrameClock, Renderer};
use rf_platform as pf;
use std::time::Duration;

const W: u32 = 1000;
const H: u32 = 700;

const MARKUP: &str = r##"<box id="app" style="flex-direction: row; width: 100%; height: 100%; background-color: #203040">
  <box id="main" style="flex-grow: 1; flex-direction: column; gap: 10; padding: 10">
    <box id="go" style="width: 120; height: 40; background-color: #3366ff" on-click="app.go"><text>Go</text></box>
    <input id="name" style="width: 200; height: 30" text="" on-change="app.name"/>
    <box id="list" style="width: 200; height: 120; overflow: scroll; flex-direction: column">
      <box style="height: 60; flex-shrink: 0"><text>1</text></box>
      <box style="height: 60; flex-shrink: 0"><text>2</text></box>
      <box style="height: 60; flex-shrink: 0"><text>3</text></box>
      <box style="height: 60; flex-shrink: 0"><text>4</text></box>
      <box style="height: 60; flex-shrink: 0"><text>5</text></box>
    </box>
    <box id="list2" style="width: 200; height: 120; overflow: scroll; flex-direction: column">
      <box style="height: 100; flex-shrink: 0"><text>a</text></box>
      <box style="height: 100; flex-shrink: 0"><text>b</text></box>
      <box style="height: 100; flex-shrink: 0"><text>c</text></box>
    </box>
  </box>
  <box id="side" style="width: 380; height: 100%; flex-direction: column"/>
</box>"##;

struct App {
    platform: pf::Platform,
    renderer: Renderer,
    window: pf::Window,
    ui: Ui,
    clock: FrameClock,
    /// The actions the app's own input handling got.
    actions: Vec<String>,
    /// The texts of the app's `name` field at each change.
    names: Vec<String>,
}

impl App {
    fn new() -> App {
        let mut platform = pf::Platform::headless();
        let window = platform.create_window(&pf::WindowDesc { width: W, height: H, ..Default::default() }).unwrap();
        let renderer = Renderer::new(&window);
        let mut ui = Ui::with_threads(1);
        ui.set_mode(renderfi::Mode::Debug);
        let root = ui.load_markup(MARKUP).unwrap();
        ui.set_root(root).unwrap();
        rf_app::tools::install_with(&mut ui, rf_app::tools::Tools { profiler: false, protocol: rf_app::tools::Protocol::Off, ..Default::default() });
        let mut app = App { platform, renderer, window, ui, clock: FrameClock::unpaced(), actions: Vec::new(), names: Vec::new() };
        app.turns(2);
        app
    }

    /// One turn of the app's loop. The inspector's own actions (from its
    /// docked panel) go to it, as the app's loop passes them on.
    fn turn(&mut self) {
        for event in self.platform.wait_events(Some(Duration::ZERO)) {
            if self.clock.event(self.window.id(), &event) {
                continue;
            }
            let Some(input) = rf_app::map_event(&event) else { continue };
            for a in self.ui.input(input) {
                if with_inspector(&mut self.ui, |i, ui| i.tool.tool.handle(ui, &a)) == Some(true) {
                    continue;
                }
                if &*a.name == "app.name" {
                    self.names.push(self.ui.get(a.node, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default());
                }
                self.actions.push(a.name.to_string());
            }
        }
        if self.clock.begin(&mut self.window, &mut self.renderer, &mut self.ui) {
            let drew = self.ui.needs_render(W as f32, H as f32);
            if drew {
                self.renderer.draw(&mut self.ui, &mut self.window, W, H, 1.0).unwrap();
            }
            self.clock.end(&mut self.window, &mut self.renderer, &self.ui, drew);
        }
    }

    fn turns(&mut self, n: usize) {
        for _ in 0..n {
            self.turn();
        }
    }

    fn inject(&mut self, event: pf::Event) {
        self.platform.inject(event);
        self.turns(2);
    }

    fn move_to(&mut self, (x, y): (f32, f32)) {
        let window = self.window.id();
        self.inject(pf::Event::PointerMoved { window, x, y });
    }

    fn button(&mut self, (x, y): (f32, f32), pressed: bool) {
        let window = self.window.id();
        self.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: pf::Modifiers::default() });
    }

    fn click(&mut self, at: (f32, f32)) {
        self.move_to(at);
        self.button(at, true);
        self.button(at, false);
    }

    fn key(&mut self, key: pf::Key, mods: pf::Modifiers) {
        let window = self.window.id();
        self.inject(pf::Event::Key { window, key: key.clone(), pressed: true, repeat: false, mods });
        self.inject(pf::Event::Key { window, key, pressed: false, repeat: false, mods });
    }

    fn hotkey(&mut self, letter: char) {
        self.key(pf::Key::Char(letter.to_ascii_uppercase()), pf::Modifiers { ctrl: true, shift: true, ..Default::default() });
    }

    fn text(&mut self, text: &str) {
        let window = self.window.id();
        self.inject(pf::Event::Text { window, text: text.into() });
    }

    fn wheel(&mut self, dy: f32) {
        let window = self.window.id();
        self.inject(pf::Event::Wheel { window, dx: 0.0, dy, mods: pf::Modifiers::default(), source: pf::WheelSource::Touchpad });
    }

    /// The middle of the app's node `id`.
    fn at(&self, id: &str) -> (f32, f32) {
        let r = self.ui.screen_rect(self.ui.find(id).unwrap()).unwrap();
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    fn click_part(&mut self, class: &str) {
        let at = self.part(class);
        self.click(at);
    }

    /// The middle of a part of the inspector's panel, wherever it is.
    fn part(&mut self, class: &str) -> (f32, f32) {
        with_inspector(&mut self.ui, |i, app| {
            let ui = i.tool.tool.ui().unwrap_or(app);
            let n = ui.find_by_class(class)[0];
            let r = ui.screen_rect(n).expect("the part is laid out");
            (r.x + r.width / 2.0, r.y + r.height / 2.0)
        })
        .unwrap()
    }

    /// Is the part (inspector's panel) inside the window and inside its panel?
    fn shows(&mut self, class: &str) -> bool {
        with_inspector(&mut self.ui, |i, app| {
            let ui = i.tool.tool.ui().unwrap_or(app);
            let outer = i.tool.tool.node("window").unwrap();
            let (Some(n), Some(o)) = (ui.find_by_class(class).first().and_then(|&n| ui.screen_rect(n)), ui.screen_rect(outer)) else { return false };
            n.width > 0.0 && n.x >= o.x - 0.5 && n.x + n.width <= o.x + o.width + 0.5 && n.y >= o.y - 0.5 && n.y + n.height <= o.y + o.height + 0.5
        })
        .unwrap()
    }

    /// Is the panel's button with this class shown as on?
    fn button_on(&mut self, class: &str) -> bool {
        with_inspector(&mut self.ui, |i, app| {
            let ui = i.tool.tool.ui().unwrap_or(app);
            ui.has_class(ui.find_by_class(class)[0], "on")
        })
        .unwrap()
    }

    /// The layout editor's selection.
    fn edit_selection(&mut self) -> Vec<u64> {
        with_inspector(&mut self.ui, |i, ui| {
            let state = i.tool.tool.agent.call(ui, "Editor.getState", &rf_app::rf_inspect::Json::Null).unwrap();
            state.get("selection").items().iter().filter_map(|j| j.as_u64()).collect()
        })
        .unwrap()
    }

    fn picking(&mut self) -> bool {
        with_inspector(&mut self.ui, |i, _| i.tool.tool.is_picking()).unwrap()
    }

    fn editing(&mut self) -> bool {
        with_inspector(&mut self.ui, |i, _| i.tool.tool.is_editing()).unwrap()
    }

    fn selected(&mut self) -> Option<NodeId> {
        with_inspector(&mut self.ui, |i, _| i.tool.tool.selected()).unwrap()
    }

    fn open_over(&mut self) {
        self.hotkey('i');
        assert!(with_inspector(&mut self.ui, |i, _| i.tool.tool.is_open() && i.tool.tool.mode() == Mode::Overlay).unwrap());
    }

    fn dock(&mut self) {
        let side = self.ui.find("side").unwrap();
        with_inspector(&mut self.ui, |i, ui| i.tool.tool.mount(ui, side)).unwrap().unwrap();
        self.turns(3);
        assert!(with_inspector(&mut self.ui, |i, _| i.tool.tool.is_docked() && i.tool.tool.is_open()).unwrap());
    }

    fn scroll(&self) -> f32 {
        self.ui.scroll_offset(self.ui.find("list").unwrap()).1
    }

    /// What the app does with its input: a click, a key into its field,
    /// the wheel over its list. All of it arrives.
    #[track_caller]
    fn app_works(&mut self, typed: &str) {
        self.actions.clear();
        self.click(self.at("go"));
        assert_eq!(self.actions, ["app.go"], "the app's click");
        self.click(self.at("name"));
        assert!(self.ui.editing().is_some(), "the app's field takes the keys");
        let before = self.names.len();
        self.text(typed);
        assert!(self.names[before..].iter().any(|t| t.ends_with(typed)), "the app's field got the text: {:?}", self.names);
        self.key(pf::Key::Backspace, pf::Modifiers::default());
        assert!(self.ui.editing().is_some(), "the field still edits after Backspace");
        self.key(pf::Key::Escape, pf::Modifiers::default());
        let scroll = self.scroll();
        self.move_to(self.at("list"));
        self.wheel(40.0);
        self.turns(30);
        assert!(self.scroll() != scroll, "the wheel scrolls the app's list");
        self.wheel(-40.0);
        self.turns(30);
    }
}

fn passive(docked: bool) {
    let mut app = App::new();
    app.open_over();
    if docked {
        app.dock();
    }
    // open, but nothing on: the app has all its input
    assert!(!app.picking() && !app.editing());
    app.app_works("a");

    // Pick (the arrow): the next click in the app is the inspector's, and it ends the pick
    app.click_part("ins-pick");
    assert!(app.picking(), "the arrow starts a pick");
    app.actions.clear();
    app.click(app.at("go"));
    assert!(app.actions.is_empty(), "the pick's click reached the app: {:?}", app.actions);
    assert!(!app.picking(), "one pick ends it");
    let go = app.ui.find("go").unwrap();
    assert!(app.selected().is_some_and(|n| app.ui.context().tree().is_ancestor(go, n)), "the pick selected Go");
    app.app_works("b");

    // the wheel still scrolls the app while a pick waits; Escape ends the pick
    app.hotkey('c');
    assert!(app.picking());
    let scroll = app.scroll();
    app.move_to(app.at("list"));
    app.wheel(40.0);
    app.turns(30);
    assert!(app.scroll() != scroll, "the wheel is the app's while a pick waits");
    assert!(app.picking(), "the wheel does not end the pick");
    app.key(pf::Key::Escape, pf::Modifiers::default());
    assert!(!app.picking(), "Escape ends the pick");
    app.app_works("c");

    // Edit (opt-in, a design tool): its button shows that it is on, and
    // a click in the app selects the element instead of pressing it
    assert!(app.shows("ins-edit") && app.shows("ins-pick"), "the Edit and the Pick buttons show");
    app.click_part("ins-edit");
    assert!(app.editing() && app.button_on("ins-edit"), "Edit starts the layout editor, and its button is on");
    let go = app.ui.find("go").unwrap();
    app.actions.clear();
    app.click(app.at("go"));
    assert!(app.actions.is_empty(), "the click selected, it did not press: {:?}", app.actions);
    assert_eq!(app.edit_selection(), [go.0]);
    // a pick in the editor selects the element there too, and ends
    app.click_part("ins-pick");
    assert!(app.picking() && app.editing());
    app.click(app.at("name"));
    assert!(!app.picking());
    assert_eq!(app.edit_selection(), [app.ui.find("name").unwrap().0]);
    // Escape selects nothing, then a second Escape ends the editor
    app.key(pf::Key::Escape, pf::Modifiers::default());
    assert!(app.editing() && app.edit_selection().is_empty());
    app.key(pf::Key::Escape, pf::Modifiers::default());
    assert!(!app.editing() && !app.button_on("ins-edit"), "Escape with nothing selected ends the editor");
    app.app_works("d");
    // the Edit button works both ways
    app.click_part("ins-edit");
    assert!(app.editing());
    app.click_part("ins-edit");
    assert!(!app.editing(), "Edit ends the layout editor");
    app.app_works("e");
}

#[test]
fn a_docked_inspector_leaves_the_apps_input_alone() {
    passive(true);
}

#[test]
fn an_inspector_over_the_app_leaves_the_apps_input_alone() {
    passive(false);
}

/// A text field of the panel has the keys only while it is edited: a
/// click in the app gives them back, and the app's keys work again.
#[test]
fn the_panels_text_field_lets_the_keys_go_when_the_app_is_clicked() {
    for docked in [true, false] {
        let mut app = App::new();
        app.open_over();
        if docked {
            app.dock();
        }
        // a text field of the panel (the Console's filter)
        let console = with_inspector(&mut app.ui, |i, ui| {
            let ui = i.tool.tool.ui().unwrap_or(ui);
            ui.find_by_class("ins-tab").into_iter().find(|&n| ui.text_content(n).trim() == "Console").map(|n| {
                let r = ui.screen_rect(n).unwrap();
                (r.x + r.width / 2.0, r.y + r.height / 2.0)
            })
        })
        .unwrap()
        .expect("the Console tab");
        app.click(console);
        let field = app.part("ins-field");
        app.click(field);
        app.text("zz");
        assert!(app.names.is_empty(), "the panel's text went to the app");
        // a click in the app: the keys are the app's again
        app.app_works("g");
        assert!(!with_inspector(&mut app.ui, |i, _| rf_app::rf_tool::Tool::takes_keys(&i.tool.tool)).unwrap(), "docked {docked}");
    }
}

/// Docking, moving out and back keep the pick and the editor as they are.
#[test]
fn docking_keeps_the_pick_and_the_editor() {
    let mut app = App::new();
    app.open_over();
    app.hotkey('e');
    app.hotkey('c');
    assert!(app.editing() && app.picking());
    app.dock();
    assert!(app.editing() && app.picking(), "docked");
    // out of the panel, over the app again (what the app's View menu does)
    with_inspector(&mut app.ui, |i, ui| i.tool.tool.set_mode(ui, Mode::Overlay)).unwrap().unwrap();
    app.turns(3);
    assert!(with_inspector(&mut app.ui, |i, _| i.tool.tool.is_open() && !i.tool.tool.is_docked()).unwrap());
    assert!(app.editing() && app.picking(), "over the app again");
    app.key(pf::Key::Escape, pf::Modifiers::default());
    assert!(!app.picking() && app.editing());
    // docked again: still the same
    app.dock();
    assert!(app.editing() && !app.picking() && app.button_on("ins-edit"));
    // Escape with nothing selected ends the editor: the app has its input again
    app.key(pf::Key::Escape, pf::Modifiers::default());
    assert!(!app.editing());
    app.app_works("h");
}

/// While the layout editor (or a pick) takes the pointer's moves, the
/// wheel still scrolls what is under the pointer now, not what was under
/// it when the editor started.
#[test]
fn the_wheel_scrolls_what_is_under_the_pointer_while_editing() {
    for docked in [true, false] {
        let mut app = App::new();
        app.open_over();
        if docked {
            app.dock();
        }
        let scroll_of = |app: &App, id: &str| app.ui.scroll_offset(app.ui.find(id).unwrap()).1;
        app.move_to(app.at("list"));
        app.hotkey('e');
        assert!(app.editing());
        // over the other list, then the wheel: that one scrolls
        app.move_to(app.at("list2"));
        let (one, two) = (scroll_of(&app, "list"), scroll_of(&app, "list2"));
        app.wheel(40.0);
        app.turns(30);
        assert_eq!(scroll_of(&app, "list"), one, "docked {docked}: the list the pointer left did not scroll");
        assert!(scroll_of(&app, "list2") != two, "docked {docked}: the list under the pointer scrolls");
        // the same while a pick waits
        app.hotkey('c');
        assert!(app.picking());
        app.move_to(app.at("list"));
        let (one, two) = (scroll_of(&app, "list"), scroll_of(&app, "list2"));
        app.wheel(40.0);
        app.turns(30);
        assert!(scroll_of(&app, "list") != one && scroll_of(&app, "list2") == two, "docked {docked}: a pick waits");
    }
}
