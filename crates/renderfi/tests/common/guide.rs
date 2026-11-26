//! Shared by the guide examples (`examples/guide_*.rs`) and `tests/guide.rs`.
//!
//! `base_ui` is the start of every cookbook recipe (docs/guide/cookbook.md).
//! The rest is test plumbing: it makes a frame, simulates input on the
//! `Ui` (never on the desktop), checks for warnings and writes the PNG.
#![allow(dead_code)]

use renderfi::{Action, Input, Key, Modifiers, NodeId, PointerButton, Ui};
use rf_widgets::Widgets;
use std::path::PathBuf;

// region: base
/// Colors as variables: a theme is only a set of `--names`. The widgets'
/// default look (`rf_widgets::STYLE`) reads the same names.
pub const THEME_DARK: &str = r#"
:root { --bg: #1d1f23; --panel: #26282d; --header: #2f3238; --line: #3a3d44; --fg: #d8dbe0; --muted: #9aa0aa;
        --accent: #4a8cff; --accent-fg: #ffffff; --button: #383b42; --button-hover: #454953; --field: #1b1d21;
        --danger: #e5534b; --ok: #3fb950 }
"#;

pub const THEME_LIGHT: &str = r#"
:root { --bg: #f2f3f5; --panel: #ffffff; --header: #e4e6ea; --line: #c9cdd4; --fg: #22252a; --muted: #636a75;
        --accent: #2f6fe0; --accent-fg: #ffffff; --button: #e1e4e9; --button-hover: #d3d7de; --field: #ffffff;
        --danger: #cf222e; --ok: #1a7f37 }
"#;

/// Small building blocks the recipes share: `.app`, `.card`, `.row`, `.btn`, `.field`.
pub const BASE_CSS: &str = r#"
.app { flex-direction: column; background-color: var(--bg); color: var(--fg); padding: 16; gap: 12 }
.card { flex-direction: column; background-color: var(--panel); border-radius: 8; padding: 12; gap: 8; border-width: 1; border-color: var(--line) }
.row { flex-direction: row; align-items: center; gap: 8 }
.grow { flex-grow: 1 }
.title { font-size: 16; font-weight: bold }
.muted { color: var(--muted) }
.btn { height: 26; padding: 0 12; justify-content: center; border-radius: 4; background-color: var(--button) }
.btn:hover { background-color: var(--button-hover) }
.btn.primary { background-color: var(--accent); color: var(--accent-fg) }
.btn:disabled { opacity: 0.45 }
.field { height: 24; padding: 0 8; border-radius: 4; background-color: var(--field); border-width: 1; border-color: var(--line);
         justify-content: center; cursor: text; overflow: hidden }
.field:focus { border-color: var(--accent) }
.label { width: 110; flex-shrink: 0; color: var(--muted) }
"#;

/// A `Ui` with the widget types, the default widget look, a theme and the base classes.
/// Load your markup into it, then make `Widgets::new(&mut ui)`.
pub fn base_ui() -> Ui {
    let mut ui = Ui::new();
    rf_widgets::dock::register(&mut ui).unwrap();
    rf_widgets::register(&mut ui).unwrap();
    ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
    ui.set_stylesheet("theme", THEME_DARK).unwrap();
    ui.set_stylesheet("base", BASE_CSS).unwrap();
    ui
}
// endregion

/// Size of the test window (logical pixels).
pub const W: f32 = 520.0;
pub const H: f32 = 340.0;

/// A UI with its widgets and a window size: what an app loop holds.
pub struct Harness {
    pub ui: Ui,
    pub widgets: Widgets,
    pub size: (f32, f32),
}

impl Harness {
    /// Load `markup` as the root of `ui` (made by `base_ui`, or your own) and show it at `size`.
    pub fn new(mut ui: Ui, markup: &str, size: (f32, f32)) -> Harness {
        ui.set_time(0.0);
        let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("markup: {e:#?}"));
        ui.set_root(root).unwrap();
        let widgets = Widgets::new(&mut ui).unwrap();
        let mut h = Harness { ui, widgets, size };
        h.frame();
        h
    }

    /// Like `new`, with widgets made before the markup (composite widget
    /// types are registered in `Widgets` before markup uses them).
    pub fn with_widgets(mut ui: Ui, widgets: Widgets, markup: &str, size: (f32, f32)) -> Harness {
        ui.set_time(0.0);
        let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("markup: {e:#?}"));
        ui.set_root(root).unwrap();
        let mut h = Harness { ui, widgets, size };
        h.widgets.frame(&mut h.ui); // builds the parts before the first layout
        h.frame();
        h
    }

    /// Update and let the widgets react, a few times (like the first frames of an app).
    pub fn frame(&mut self) {
        for _ in 0..3 {
            self.ui.update(self.size.0, self.size.1);
            self.widgets.frame(&mut self.ui);
        }
        self.ui.update(self.size.0, self.size.1);
    }

    /// Move the clock on (transitions, animations, tooltips) and make a frame.
    pub fn advance(&mut self, seconds: f64) {
        self.ui.set_time(self.ui.now() + seconds);
        self.frame();
    }

    pub fn input(&mut self, event: Input) -> Vec<Action> {
        let actions = self.widgets.input(&mut self.ui, event);
        self.frame();
        actions
    }

    pub fn center(&self, id: &str) -> (f32, f32) {
        let n = self.ui.find(id).unwrap_or_else(|| panic!("no node with id {id}"));
        self.center_of(n)
    }

    pub fn center_of(&self, n: NodeId) -> (f32, f32) {
        let r = self.ui.layout(n).unwrap().rect;
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    /// Click the node with this id. Returns the actions for the app.
    pub fn click(&mut self, id: &str) -> Vec<Action> {
        let at = self.center(id);
        self.click_at(at, PointerButton::Primary)
    }

    pub fn click_at(&mut self, (x, y): (f32, f32), button: PointerButton) -> Vec<Action> {
        let mods = Modifiers::default();
        self.input(Input::PointerMove { x, y });
        let mut out = self.input(Input::PointerDown { x, y, button, mods });
        out.extend(self.input(Input::PointerUp { x, y, button }));
        out
    }

    /// Type into the input with this id (its old text is replaced).
    pub fn type_into(&mut self, id: &str, text: &str) -> Vec<Action> {
        let n = self.ui.find(id).unwrap();
        self.ui.focus(Some(n));
        let out = self.input(Input::Text(text.into()));
        self.ui.stop_edit();
        out
    }

    pub fn press(&mut self, key: Key, mods: Modifiers) -> Vec<Action> {
        self.input(Input::Key { key, pressed: true, mods })
    }

    /// Focus the node with this id and press a key.
    pub fn press_on(&mut self, id: &str, key: Key) -> Vec<Action> {
        let n = self.ui.find(id).unwrap();
        self.ui.focus(Some(n));
        self.press(key, Modifiers::default())
    }

    /// Drag from `from` to `to` in a few steps. Returns all actions.
    pub fn drag(&mut self, from: (f32, f32), to: (f32, f32)) -> Vec<Action> {
        let mods = Modifiers::default();
        let mut out = self.input(Input::PointerMove { x: from.0, y: from.1 });
        out.extend(self.input(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods }));
        for i in 1..=5 {
            let t = i as f32 / 5.0;
            out.extend(self.input(Input::PointerMove { x: from.0 + (to.0 - from.0) * t, y: from.1 + (to.1 - from.1) * t }));
        }
        out.extend(self.input(Input::PointerUp { x: to.0, y: to.1, button: PointerButton::Primary }));
        out
    }

    /// Render to `out/guide/<name>.png`. Fails on any warning or queued error:
    /// a recipe that styles something wrong does not pass.
    pub fn png(&mut self, name: &str) {
        self.picture(name);
        self.no_problems(name);
    }

    /// Like `png`, without the check: for a picture taken while loads
    /// that may fail (and warn) are still running.
    pub fn picture(&mut self, name: &str) {
        self.advance(0.3); // let short transitions finish
        let dir = out_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (self.size.0 as u32, self.size.1 as u32);
        let surface = self.ui.render(w, h, 1.0);
        surface.write_png(&dir.join(format!("{name}.png"))).unwrap();
    }

    pub fn no_problems(&mut self, what: &str) {
        let warnings = self.ui.take_warnings();
        assert!(warnings.is_empty(), "{what}: warnings: {warnings:#?}");
        let errors = self.ui.take_errors();
        assert!(errors.is_empty(), "{what}: errors: {errors:#?}");
    }
}

pub fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/guide")
}
