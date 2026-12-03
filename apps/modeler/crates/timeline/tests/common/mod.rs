//! A timeline in a headless UI, for the tests and the example: load,
//! feed input events, run frames, look at the result. Nothing here needs
//! a window.
#![allow(dead_code)]

use renderfi::{Action, FrameStats, Input, Key, Modifiers, NodeId, PointerButton, Rect, Ui};
use timeline::{Event, Timeline, TimelineView};
use rf_widgets::Widgets;
use rf_widgets::tree::{find_class, screen_rect};

/// The modeler's themes: the timeline uses the same variables.
pub const DARK: &str = include_str!("../../../../../../examples/modeler/themes/dark.css");
pub const LIGHT: &str = include_str!("../../../../../../examples/modeler/themes/light.css");

const PAGE: &str = r#"<box id="root"><timeline id="timeline"/></box>"#;
const PAGE_STYLE: &str = "#root { flex-direction: column; background-color: var(--rf-bg); color: var(--rf-fg); font-size: 12 } #timeline { flex-grow: 1 }";

pub struct Harness {
    pub ui: Ui,
    pub widgets: Widgets,
    pub view: TimelineView,
    pub model: Timeline,
    pub size: (f32, f32),
    /// Every event the view sent.
    pub events: Vec<Event>,
}

impl Harness {
    pub fn new(model: Timeline, theme: &str, width: f32, height: f32) -> Harness {
        let mut ui = Ui::with_threads(0);
        ui.set_time(0.0);
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
        timeline::register(&mut ui).unwrap();
        ui.set_stylesheet("theme", theme).unwrap();
        ui.set_stylesheet("timeline", timeline::STYLE).unwrap_or_else(|e| panic!("timeline.css: {e:#?}"));
        ui.set_stylesheet("page", PAGE_STYLE).unwrap();
        let root = ui.load_markup(PAGE).unwrap();
        ui.set_root(root).unwrap();
        ui.update(width, height);
        let widgets = Widgets::new(&mut ui).unwrap();
        let node = ui.find("timeline").unwrap();
        let view = TimelineView::new(&mut ui, &widgets, node, &model).unwrap();
        let mut h = Harness { ui, widgets, view, model, size: (width, height), events: Vec::new() };
        h.settle();
        h
    }

    /// One frame as an app runs it: update, then the widgets and the
    /// timeline react. Returns the stats of the update and whether
    /// something changed after it.
    pub fn frame(&mut self) -> (FrameStats, bool) {
        let stats = self.ui.update(self.size.0, self.size.1);
        let changed = self.widgets.frame(&mut self.ui) | self.view.frame(&mut self.ui, &self.widgets, &mut self.model);
        self.events.extend(self.view.take_events());
        (stats, changed)
    }

    /// Run frames until nothing changes any more.
    pub fn settle(&mut self) {
        for _ in 0..6 {
            if !self.frame().1 {
                break;
            }
        }
        self.ui.update(self.size.0, self.size.1);
    }

    pub fn input(&mut self, event: Input) -> Vec<Action> {
        let rest = self.view.input(&mut self.ui, &mut self.widgets, &mut self.model, event);
        self.events.extend(self.view.take_events());
        rest
    }

    pub fn move_to(&mut self, (x, y): (f32, f32)) {
        self.input(Input::PointerMove { x, y });
    }

    pub fn press(&mut self, (x, y): (f32, f32), button: PointerButton, mods: Modifiers) {
        self.input(Input::PointerMove { x, y });
        self.input(Input::PointerDown { x, y, button, mods });
    }

    pub fn release(&mut self, (x, y): (f32, f32)) {
        self.input(Input::PointerUp { x, y, button: PointerButton::Primary });
    }

    pub fn click_with(&mut self, at: (f32, f32), mods: Modifiers) {
        self.press(at, PointerButton::Primary, mods);
        self.release(at);
        self.settle();
    }

    pub fn click(&mut self, at: (f32, f32)) {
        self.click_with(at, Modifiers::default());
    }

    /// Press at `from`, move to `to` in a few steps, release.
    pub fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.drag_to(from, to);
        self.release(to);
        self.settle();
    }

    /// Like `drag`, but the button stays down.
    pub fn drag_to(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.drag_to_with(from, to, Modifiers::default());
    }

    /// `drag` with modifier keys held (Alt breaks a tangent).
    pub fn drag_with(&mut self, from: (f32, f32), to: (f32, f32), mods: Modifiers) {
        self.drag_to_with(from, to, mods);
        self.release(to);
        self.ui.set_modifiers(Modifiers::default());
        self.settle();
    }

    /// `drag_to` with modifier keys held.
    pub fn drag_to_with(&mut self, from: (f32, f32), to: (f32, f32), mods: Modifiers) {
        self.ui.set_modifiers(mods);
        self.press(from, PointerButton::Primary, mods);
        for i in 1..=4 {
            let t = i as f32 / 4.0;
            self.move_to((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t));
            self.settle();
        }
    }

    /// Let time pass while nothing else happens: `frames` frames of `step` seconds.
    pub fn wait(&mut self, frames: usize, step: f64) {
        for _ in 0..frames {
            let now = self.ui.now();
            self.ui.set_time(now + step);
            self.frame();
        }
    }

    /// The edits for undo the view sent since the events were last cleared.
    pub fn edits(&self) -> Vec<timeline::Edit> {
        self.events.iter().filter_map(|e| if let Event::Edit(e) = e { Some(e.clone()) } else { None }).collect()
    }

    /// Undo an edit, as an app does: revert the model and show it again.
    pub fn undo(&mut self, edit: &timeline::Edit) {
        edit.revert(&mut self.model);
        self.view.sync(&mut self.ui, &self.widgets, &self.model).unwrap();
        self.settle();
    }

    /// Redo an edit.
    pub fn redo(&mut self, edit: &timeline::Edit) {
        edit.apply(&mut self.model);
        self.view.sync(&mut self.ui, &self.widgets, &self.model).unwrap();
        self.settle();
    }

    pub fn key(&mut self, key: Key, mods: Modifiers) {
        self.input(Input::Key { key, pressed: true, mods });
        self.settle();
    }

    pub fn wheel(&mut self, at: (f32, f32), dy: f32, mods: Modifiers) {
        self.move_to(at);
        self.ui.set_modifiers(mods);
        self.input(Input::Wheel { dx: 0.0, dy });
        self.ui.set_modifiers(Modifiers::default());
        self.settle();
    }

    /// The first node with this class.
    pub fn node(&self, class: &str) -> NodeId {
        find_class(&self.ui, self.view.node(), class).unwrap_or_else(|| panic!("no node with class {class}"))
    }

    /// Every node of a type, in tree order.
    pub fn nodes_of_type(&self, ty: &str) -> Vec<NodeId> {
        let ctx = self.ui.context();
        let ty = ctx.registry().find(ctx.intern(ty)).unwrap();
        let mut out = Vec::new();
        let mut stack = vec![self.view.node()];
        while let Some(n) = stack.pop() {
            let node = ctx.node(n).unwrap();
            if node.ty == ty {
                out.push(n);
            }
            stack.extend(node.children.iter().rev());
        }
        out
    }

    /// The centers of the keys the graph editor draws, curve by curve,
    /// each curve's keys in time order. Read from the parts the timeline
    /// gives tools (the keys are drawn, not nodes).
    pub fn graph_keys(&mut self) -> Vec<(f32, f32)> {
        let root = self.view.node();
        let _ = self.ui.regions(root);
        self.frame();
        let parts = self.ui.cached_regions(root).expect("the timeline gave its parts");
        let mut keys = Vec::new();
        renderfi::Region::walk(&parts, "", &mut |path, p| {
            if p.kind == "key" && path.starts_with("graph") {
                keys.push((p.rect.x + p.rect.width / 2.0, p.rect.y + p.rect.height / 2.0));
            }
        });
        keys
    }

    /// Where a node is on screen.
    pub fn rect(&self, node: NodeId) -> Rect {
        screen_rect(&self.ui, node).unwrap()
    }

    pub fn center(&self, node: NodeId) -> (f32, f32) {
        let r = self.rect(node);
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    /// The window x of a frame in the lanes.
    pub fn x_of(&self, frame: f64) -> f32 {
        let view = self.rect(self.node("tl-view"));
        let (start, end) = self.view.view_range();
        view.x + ((frame - start) / (end - start)) as f32 * view.width
    }

    pub fn png(&mut self, path: &str) {
        self.settle();
        self.ui.render_to_image(path, &renderfi::ImageOptions::new(self.size.0 as u32, self.size.1 as u32)).unwrap();
        for w in self.ui.take_warnings() {
            eprintln!("{path}: {w}");
        }
        println!("{path}");
    }
}
