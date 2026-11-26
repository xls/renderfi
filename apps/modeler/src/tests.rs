//! The modeler's undo, headless: the app's own action handling with real
//! input (no window, no desktop events). Property edits, a keyframe drag
//! in the timeline and an outliner move undo and redo with Ctrl+Z,
//! Ctrl+Shift+Z and Ctrl+Y, and Edit > Undo shows the step.

use crate::{App, modeler};
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, Ui, Value, atoms};
use rf_timeline::{Keyframe, Timeline, TimelineView};
use rf_widgets::{Widgets, number};

/// The keys of every property, to compare (which keys are selected does
/// not count: undo puts back the selection the edit began with).
#[derive(Debug, PartialEq)]
struct Keys(Vec<Vec<Keyframe>>);

impl Keys {
    fn of(scene: &Timeline) -> Keys {
        let unselected = |k: &Keyframe| {
            let mut k = k.clone();
            k.selected = false;
            k
        };
        Keys(scene.tracks.iter().flat_map(|t| t.properties.iter().map(|p| p.keys().iter().map(unselected).collect())).collect())
    }
}

const W: f32 = 1600.0;
const H: f32 = 1000.0;

struct T {
    ui: Ui,
    widgets: Widgets,
    timeline: TimelineView,
    scene: Timeline,
    app: App,
}

impl T {
    fn new() -> T {
        let mut ui = Ui::with_threads(1);
        ui.set_time(0.0);
        let modeler::Modeler { widgets, timeline, scene, .. } = modeler::open(&mut ui, "dark", "en");
        let app = App::new(&ui, &scene);
        let mut t = T { ui, widgets, timeline, scene, app };
        t.frame();
        t
    }

    /// A frame as main() runs it.
    fn frame(&mut self) {
        for _ in 0..3 {
            self.ui.update(W, H);
            self.widgets.frame(&mut self.ui);
            self.app.history.frame(&mut self.ui);
            self.timeline.frame(&mut self.ui, &self.widgets, &mut self.scene);
            for e in self.timeline.take_events() {
                self.app.timeline_event(&mut self.ui, &self.scene, e);
            }
        }
        self.ui.update(W, H);
    }

    /// One event as main() handles it.
    fn input(&mut self, e: Input) {
        if matches!(e, Input::PointerDown { .. }) {
            self.app.history.seal();
        }
        let actions = self.timeline.input(&mut self.ui, &mut self.widgets, &mut self.scene, e);
        for a in actions {
            self.app.handle(&mut self.ui, &mut self.widgets, &mut self.timeline, &mut self.scene, &a);
        }
        for e in self.timeline.take_events() {
            self.app.timeline_event(&mut self.ui, &self.scene, e);
        }
        self.frame();
    }

    fn key(&mut self, key: Key, mods: Modifiers) {
        self.input(Input::Key { key: key.clone(), pressed: true, mods });
        self.input(Input::Key { key, pressed: false, mods });
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        let mods = Modifiers::default();
        self.input(Input::PointerMove { x: from.0, y: from.1 });
        self.input(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods });
        for i in 1..=6 {
            let f = i as f32 / 6.0;
            self.input(Input::PointerMove { x: from.0 + (to.0 - from.0) * f, y: from.1 + (to.1 - from.1) * f });
        }
        self.input(Input::PointerUp { x: to.0, y: to.1, button: PointerButton::Primary });
    }

    fn center(&self, n: NodeId) -> (f32, f32) {
        let r = self.ui.layout(n).unwrap().rect;
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    /// The text of Edit > Undo, or None while it is disabled.
    fn undo_item(&self) -> Option<String> {
        let item = self.menu_item("edit.undo");
        (self.ui.get(item, atoms::DISABLED) == Ok(Value::Bool(false))).then(|| self.ui.shown_text(item))
    }

    fn menu_item(&self, action: &str) -> NodeId {
        let ctx = self.ui.context();
        ctx.tree().iter().find(|n| n.get_set(atoms::ON_CLICK).and_then(Value::as_str) == Some(action)).unwrap().id
    }

    fn outliner_labels(&self) -> Vec<String> {
        let tree = modeler::outliner_node(&self.ui);
        let m = self.widgets.tree_model(tree).unwrap();
        m.children_of(m.roots().first().copied()).iter().map(|&i| m.item(i).label.clone()).collect()
    }
}

const CTRL: Modifiers = Modifiers { ctrl: true, shift: false, alt: false, logo: false };
const CTRL_SHIFT: Modifiers = Modifiers { ctrl: true, shift: true, alt: false, logo: false };

#[test]
fn property_keyframe_and_outliner_edits_undo() {
    let mut t = T::new();
    assert_eq!(t.undo_item(), None, "nothing to undo yet");

    // 1. a property in the Properties panel: Location X goes up two steps
    // (one undo step)
    let grid = modeler::properties_node(&t.ui);
    let loc_x = t.widgets.property_grid(grid).unwrap().editors("location")[0];
    t.ui.focus(Some(loc_x));
    t.key(Key::Up, Modifiers::default());
    t.key(Key::Up, Modifiers::default());
    assert!((number::value(&t.ui, loc_x) - 0.2).abs() < 1e-9);
    assert_eq!(t.undo_item().as_deref(), Some("Undo Location"));
    t.ui.focus(None);

    // 2. a keyframe dragged in the timeline: the drag is one step
    let keys_before = Keys::of(&t.scene);
    let ctx = t.ui.context();
    let key_type = ctx.registry().find(ctx.intern("tl-key")).unwrap();
    let key = ctx.tree().iter().find(|n| n.ty == key_type && t.ui.layout(n.id).is_some_and(|l| l.rect.width > 0.0)).expect("a keyframe on screen").id;
    let from = t.center(key);
    t.drag(from, (from.0 + 40.0, from.1));
    let keys_moved = Keys::of(&t.scene);
    assert_ne!(keys_moved, keys_before, "the drag moved a key");
    assert_eq!(t.undo_item().as_deref(), Some("Undo Move Keyframes"));

    // 3. an outliner row dragged below Suzanne
    let tree = modeler::outliner_node(&t.ui);
    let m = t.widgets.tree_model(tree).unwrap();
    let find = |label: &str| m.preorder().into_iter().find(|&i| m.item(i).label == label).unwrap();
    let (camera, suzanne) = (find("Camera"), find("Suzanne"));
    let row = |t: &T, item| {
        let r = t.ui.layout(t.widgets.tree_row(tree, item).unwrap()).unwrap().rect;
        (r.x + 120.0, r.y - t.ui.scroll_offset(tree).1 + r.height * 0.9)
    };
    let (a, b) = (row(&t, camera), row(&t, suzanne));
    let first = t.outliner_labels();
    t.drag((a.0, a.1 - 6.0), b);
    let moved = t.outliner_labels();
    assert_ne!(moved, first, "the drag moved Camera");
    assert_eq!(moved.iter().position(|l| l == "Camera"), moved.iter().position(|l| l == "Suzanne").map(|i| i + 1));
    assert_eq!(t.undo_item().as_deref(), Some("Undo Move Camera"));

    // in German
    t.app.switch_language(&mut t.ui);
    t.frame();
    assert_eq!(t.undo_item().as_deref(), Some("Rückgängig: Camera verschieben"));

    // Ctrl+Z three times: everything is back, newest first
    t.key(Key::Char('z'), CTRL);
    assert_eq!(t.outliner_labels(), first);
    t.key(Key::Char('z'), CTRL);
    assert_eq!(Keys::of(&t.scene), keys_before);
    t.key(Key::Char('z'), CTRL);
    assert_eq!(number::value(&t.ui, loc_x), 0.0);
    assert_eq!(t.undo_item(), None);
    let redo = t.menu_item("edit.redo");
    assert_eq!(t.ui.shown_text(redo), "Wiederholen: Position");

    // Ctrl+Y and Ctrl+Shift+Z redo
    t.key(Key::Char('y'), CTRL);
    assert!((number::value(&t.ui, loc_x) - 0.2).abs() < 1e-9);
    t.key(Key::Char('z'), CTRL_SHIFT);
    assert_eq!(Keys::of(&t.scene), keys_moved);
    t.key(Key::Char('y'), CTRL);
    assert_eq!(t.outliner_labels(), moved);
    assert!(!t.app.history.stack.can_redo());
    assert!(t.app.history.stack.is_dirty(), "unsaved changes");
    assert!(t.ui.take_warnings().is_empty());
}

#[test]
fn timeline_switches_and_the_work_area_undo() {
    let mut t = T::new();
    // the eye of the second layer: one step
    let eye = t.ui.find_by_class("tl-visible")[1];
    let at = t.center(eye);
    t.drag(at, at);
    assert!(!t.scene.tracks[1].visible);
    assert_eq!(t.undo_item().as_deref(), Some("Undo Video Switch"));
    // the end of the work area: one step for the whole drag
    let handle = t.ui.find_by_class("tl-work-handle")[1];
    let from = t.center(handle);
    t.drag(from, (from.0 - 60.0, from.1));
    let moved = t.scene.work_area;
    assert!(moved.1 < 200.0, "{moved:?}");
    assert_eq!(t.undo_item().as_deref(), Some("Undo Change Work Area"));
    t.app.switch_language(&mut t.ui);
    t.frame();
    assert_eq!(t.undo_item().as_deref(), Some("Rückgängig: Arbeitsbereich ändern"));
    t.key(Key::Char('z'), CTRL);
    assert_eq!(t.scene.work_area, (0.0, 200.0));
    t.key(Key::Char('z'), CTRL);
    assert!(t.scene.tracks[1].visible);
    // the timeline shows it again
    assert_eq!(t.ui.get(t.ui.find_by_class("tl-visible")[1], "checked"), Ok(Value::Bool(true)));
    t.key(Key::Char('y'), CTRL);
    t.key(Key::Char('y'), CTRL);
    assert_eq!(t.scene.work_area, moved);
}

#[test]
fn the_frame_field_is_not_undone() {
    let mut t = T::new();
    let frame = t.ui.find("frame").unwrap();
    t.ui.focus(Some(frame));
    t.key(Key::Up, Modifiers::default());
    t.ui.focus(None);
    assert_eq!(t.undo_item(), None, "moving the playhead is not an edit");
}
