//! The modeler with the inspector as an app's loop runs them, for the
//! tests of the inspector and of the layout editor.

#![allow(dead_code)]

#[path = "../../src/modeler.rs"]
pub mod modeler;
#[path = "../../src/tool_panel.rs"]
pub mod tool_panel;

use renderfi::{Action, Input, Key, Mode, Modifiers, NodeId, PointerButton, Surface, Ui};
use rf_app::rf_inspector::Inspector;
use rf_testkit::Golden;
use rf_widgets::dock::Dock;

pub const W: f32 = 1400.0;
pub const H: f32 = 900.0;

pub struct App {
    pub ui: Ui,
    pub m: modeler::Modeler,
    pub dock: Dock,
    pub inspector: Inspector,
    /// The actions the modeler itself got.
    pub actions: Vec<Action>,
}

pub fn key(c: char) -> Input {
    Input::Key { key: Key::Char(c), pressed: true, mods: Modifiers { ctrl: true, shift: true, ..Modifiers::default() } }
}

impl App {
    pub fn new() -> App {
        App::with_ui(Ui::with_threads(1))
    }

    /// The modeler in `ui` (which may have its assets set already).
    pub fn with_ui(mut ui: Ui) -> App {
        ui.set_mode(Mode::Debug);
        ui.set_time(0.0);
        let mut m = modeler::open(&mut ui, "dark", "en");
        let node = modeler::dock_node(&ui);
        let dock = Dock::attach(&mut ui, node).unwrap();
        m.frame(&mut ui, W, H);
        let inspector = Inspector::new(&ui);
        assert!(inspector.is_enabled() && !inspector.is_open() && inspector.ui().is_none());
        App { ui, m, dock, inspector, actions: Vec::new() }
    }

    /// The modeler with the timeline crate's demo in its timeline, with
    /// every column (blend modes, mattes, parents): for tests of the
    /// inspector's timeline parts. The app itself shows the scene's
    /// animations (apps/modeler/src/anim.rs).
    pub fn with_demo_timeline() -> App {
        let mut app = App::new();
        app.m.scene = timeline::demo::timeline();
        let node = app.m.timeline.node();
        app.ui.set_class(node, "tl-plain", false).unwrap();
        app.m.timeline.sync(&mut app.ui, &app.m.widgets, &app.m.scene).unwrap();
        app.turn();
        app
    }

    /// One turn of the app's loop.
    pub fn turn(&mut self) {
        for _ in 0..3 {
            self.inspector.frame(&mut self.ui);
            tool_panel::INSPECTOR.frame(&mut self.ui, &mut self.dock, &mut self.inspector);
            self.dock.frame(&mut self.ui);
            self.m.frame(&mut self.ui, W, H);
        }
        // (the clock moves on: the inspector follows the app ten times a second)
        self.ui.set_time(self.ui.now() + 0.2);
        self.inspector.frame(&mut self.ui);
        self.m.frame(&mut self.ui, W, H);
    }

    /// An input event as the app's loop gives it: the inspector first.
    pub fn send(&mut self, input: Input) {
        if !self.inspector.event(&mut self.ui, &input) {
            let actions = self.m.widgets.input(&mut self.ui, input);
            for a in actions {
                if !tool_panel::INSPECTOR.action(&mut self.ui, &mut self.dock, &mut self.inspector, &a) && !self.dock.handle(&mut self.ui, &a) {
                    self.actions.push(a);
                }
            }
        }
        self.turn();
    }

    pub fn click(&mut self, x: f32, y: f32) {
        self.send(Input::PointerMove { x, y });
        self.send(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        self.send(Input::PointerUp { x, y, button: PointerButton::Primary });
    }

    /// The middle of a node of the UI the inspector's panel is in.
    pub fn panel_point(&self, node: NodeId) -> (f32, f32) {
        let ui = self.inspector.ui().unwrap_or(&self.ui);
        let r = ui.box_model(node).expect("laid out").border;
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    /// The first node of the panel with this class (and text, if given).
    pub fn part(&self, class: &str, text: Option<&str>) -> NodeId {
        let ui = self.inspector.ui().unwrap_or(&self.ui);
        let fits = |n: &NodeId| text.is_none_or(|t| ui.text_content(*n).contains(t));
        ui.find_by_class(class).into_iter().find(fits).unwrap_or_else(|| panic!("no .{class} {text:?} in the panel"))
    }

    pub fn click_part(&mut self, class: &str, text: Option<&str>) {
        self.show(|app| app.part(class, text));
        let (x, y) = self.panel_point(self.part(class, text));
        self.click(x, y);
    }

    /// The app's picture with the inspector on top, as the window shows it.
    pub fn picture(&mut self) -> Surface {
        let mut s = Surface::new(W as u32, H as u32);
        self.ui.render_into(&mut s, 1.0);
        if let Some(over) = self.inspector.overlay() {
            over.ui.render_over(&mut s, 1.0);
        }
        s
    }

    /// The value field of a row of the Props tab (or of the Styles tab,
    /// where the name ends with a colon).
    pub fn value_field(&self, name: &str) -> NodeId {
        let ui = self.inspector.ui().unwrap_or(&self.ui);
        let rows = ui.find_by_class("ins-kv").into_iter().chain(ui.find_by_class("ins-decl"));
        for row in rows {
            let children = ui.context().node(row).map(|n| n.children.clone()).unwrap_or_default();
            let named = children.iter().any(|c| ui.text_content(*c).trim_end_matches(':') == name);
            if let Some(field) = children.iter().copied().find(|c| named && ui.has_class(*c, "ins-value")) {
                return field;
            }
        }
        panic!("no field for {name} in the panel");
    }

    /// Type `value` into the field of `name` and press Enter, as a user does.
    /// Turn the wheel over the panel's content until `node` shows (the
    /// panel keeps its scroll place from one tab to the next).
    pub fn show(&mut self, node: impl Fn(&Self) -> NodeId) {
        let content = self.inspector.node("content").expect("the panel is open");
        for _ in 0..80 {
            let ui = self.inspector.ui().unwrap_or(&self.ui);
            // (only what is inside the content scrolls)
            if !ui.context().tree().is_ancestor(content, node(self)) {
                break;
            }
            let (area, field) = (ui.box_model(content).unwrap().border, ui.box_model(node(self)).unwrap().border);
            if field.y + field.height <= area.y + area.height && field.y >= area.y {
                break;
            }
            self.send(Input::PointerMove { x: area.x + 20.0, y: area.y + 20.0 });
            self.send(Input::Wheel { dx: 0.0, dy: if field.y < area.y { -60.0 } else { 60.0 } });
        }
    }

    pub fn edit_value(&mut self, name: &str, value: &str) {
        self.show(|app| app.value_field(name));
        let (x, y) = self.panel_point(self.value_field(name));
        self.click(x, y);
        self.send(Input::Key { key: Key::Char('a'), pressed: true, mods: Modifiers { ctrl: true, ..Modifiers::default() } });
        self.send(Input::Text(value.into()));
        self.send(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
    }

    /// Turn the wheel over the panel's content until its top shows.
    pub fn scroll_to_top(&mut self) {
        let content = self.inspector.node("content").expect("the panel is open");
        let ui = self.inspector.ui().unwrap_or(&self.ui);
        let area = ui.box_model(content).unwrap().border;
        self.send(Input::PointerMove { x: area.x + 20.0, y: area.y + 20.0 });
        for _ in 0..10 {
            self.send(Input::Wheel { dx: 0.0, dy: -400.0 });
        }
    }

    /// The app's own picture (without the inspector over it) as a number
    /// that changes when a pixel changes.
    pub fn app_pixels(&mut self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut s = Surface::new(W as u32, H as u32);
        self.ui.render_into(&mut s, 1.0);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        s.pixels().hash(&mut h);
        h.finish()
    }

    /// The texts of the panel's rows of one class.
    pub fn texts(&self, class: &str) -> Vec<String> {
        let ui = self.inspector.ui().unwrap_or(&self.ui);
        ui.find_by_class(class).into_iter().map(|n| ui.text_content(n)).collect()
    }
}

/// Compare the picture (the app with the inspector over it) and the
/// panel's laid-out tree with the stored golden `name`. The picture is
/// also written to `out/golden/<name>.png`: look at it before blessing
/// (`RF_BLESS=1`).
pub fn check(app: &mut App, name: &str) {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = here.join("../../out/golden");
    let picture = app.picture();
    let _ = std::fs::create_dir_all(&out);
    picture.save(&out.join(format!("{name}.png"))).expect("the picture is written");
    let panel = app.inspector.ui().map(Ui::dump_tree).unwrap_or_default();
    Golden::new(here.join("tests/golden"), out).check(name).text("txt", &panel).hash(&picture).finish();
}

