//! The test harness shared by the widget tests: a headless UI with the
//! widgets, and helpers that feed input events.
#![allow(dead_code)]

use renderfi::{Action, Input, Key, Modifiers, NodeId, PointerButton, Rect, Ui};
use rf_widgets::Widgets;

pub const W: f32 = 800.0;
pub const H: f32 = 600.0;

pub struct Test {
    pub ui: Ui,
    pub w: Widgets,
}

impl Test {
    pub fn new(markup: &str) -> Test {
        let mut ui = Ui::with_threads(1);
        rf_widgets::register(&mut ui).unwrap();
        ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
        let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        ui.set_time(0.0);
        ui.update(W, H);
        let w = Widgets::new(&mut ui).unwrap();
        let mut t = Test { ui, w };
        t.update();
        let warnings = t.ui.take_warnings();
        assert!(warnings.is_empty(), "{warnings:#?}");
        t
    }

    /// Update and let the widgets react, a few rounds (popups are placed
    /// after their first layout, editors focused after theirs).
    pub fn update(&mut self) {
        for _ in 0..3 {
            self.ui.update(W, H);
            self.w.frame(&mut self.ui);
        }
        self.ui.update(W, H);
    }

    pub fn input(&mut self, event: Input) -> Vec<Action> {
        let out = self.w.input(&mut self.ui, event);
        self.update();
        out
    }

    pub fn names(actions: &[Action]) -> Vec<String> {
        actions.iter().map(|a| format!("{}/{}", a.name, a.event)).collect()
    }

    pub fn press_with(&mut self, (x, y): (f32, f32), button: PointerButton, mods: Modifiers) -> Vec<Action> {
        let mut a = self.input(Input::PointerMove { x, y });
        a.extend(self.input(Input::PointerDown { x, y, button, mods }));
        a
    }

    pub fn press(&mut self, at: (f32, f32)) -> Vec<Action> {
        self.press_with(at, PointerButton::Primary, Modifiers::default())
    }

    pub fn release(&mut self, (x, y): (f32, f32)) -> Vec<Action> {
        self.input(Input::PointerUp { x, y, button: PointerButton::Primary })
    }

    pub fn click(&mut self, at: (f32, f32)) -> Vec<Action> {
        let mut a = self.press(at);
        a.extend(self.release(at));
        a
    }

    pub fn key(&mut self, key: Key) -> Vec<Action> {
        self.key_with(key, Modifiers::default())
    }

    pub fn key_with(&mut self, key: Key, mods: Modifiers) -> Vec<Action> {
        let mut a = self.input(Input::Key { key: key.clone(), pressed: true, mods });
        a.extend(self.input(Input::Key { key, pressed: false, mods }));
        a
    }

    /// Press at `from`, move to `to` in steps, release.
    pub fn drag(&mut self, from: (f32, f32), to: (f32, f32), mods: Modifiers) -> Vec<Action> {
        let mut a = self.press_with(from, PointerButton::Primary, mods);
        for i in 1..=4 {
            let f = i as f32 / 4.0;
            a.extend(self.input(Input::PointerMove { x: from.0 + (to.0 - from.0) * f, y: from.1 + (to.1 - from.1) * f }));
        }
        a.extend(self.release(to));
        a
    }

    pub fn node(&self, id: &str) -> NodeId {
        self.ui.find(id).unwrap_or_else(|| panic!("no node #{id}"))
    }

    pub fn rect(&self, node: NodeId) -> Rect {
        self.ui.layout(node).expect("laid out").rect
    }

    pub fn center(&self, node: NodeId) -> (f32, f32) {
        let r = self.rect(node);
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    pub fn at(&self, id: &str) -> (f32, f32) {
        self.center(self.node(id))
    }

    pub fn popup(&self) -> Option<NodeId> {
        self.w.popup_node()
    }

    /// The rows of the open popup list.
    pub fn rows(&self) -> Vec<NodeId> {
        let p = self.popup().expect("a popup is open");
        let row = self.ui.context().registry().find(self.ui.context().intern("popup-item")).unwrap();
        self.ui.context().node(p).unwrap().children.iter().copied().filter(|&c| self.ui.context().node(c).unwrap().ty == row).collect()
    }

    /// The text of a popup row.
    pub fn row_text(&self, row: NodeId) -> String {
        let kids = &self.ui.context().node(row).unwrap().children;
        kids.iter().find_map(|&k| self.ui.get(k, "text").ok().and_then(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty())).unwrap_or_default()
    }

    pub fn row_texts(&self) -> Vec<String> {
        self.rows().into_iter().map(|r| self.row_text(r)).collect()
    }

    pub fn outside(&self) -> (f32, f32) {
        (700.0, 500.0)
    }
}

