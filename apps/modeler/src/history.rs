//! Undo in the modeler: one stack (rf-app-kit) for
//!
//! - property edits: the Properties panel (a property grid; each commit,
//!   one per drag or typed value, is one step) and the toolbar's widgets
//!   (the shading select, the snap toggle), recorded by a `ValueTracker`
//!   with no code per widget;
//! - every edit in the timeline (keys, handles, interpolation, values,
//!   clips, the work area, markers, switches, parents): rf-timeline sends
//!   each as an `Event::Edit` that can revert and apply itself, one per
//!   drag;
//! - outliner moves (rows dragged in the tree-view).
//!
//! Edit > Undo and Redo show the step ("Undo Location") and work with
//! Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y (their menu-item shortcuts). Labels are
//! language keys (`undo.move-item = Move {name}`), so the menu follows a
//! language switch.

use renderfi::{Action, NodeId, Ui};
use rf_app_kit::history::{self, HasUi, UndoMenu, ValueTracker};
use rf_app_kit::{Command, Context, UndoStack};
use rf_timeline::{Edit, Part, Timeline, TimelineView};
use rf_widgets::Widgets;
use rf_widgets::property_grid::{PropValue, PropertyChange, PropertyGrid};
use rf_widgets::tree_view::{ItemId, TreeMove};
use std::any::Any;

/// The parts of the modeler that commands change, borrowed for one call.
pub struct Parts<'a> {
    pub ui: &'a mut Ui,
    pub widgets: &'a mut Widgets,
    pub timeline: &'a mut TimelineView,
    pub scene: &'a mut Timeline,
}

impl HasUi for Parts<'_> {
    fn ui(&mut self) -> &mut Ui {
        self.ui
    }
}

/// The undo context of the modeler: its commands get [`Parts`].
pub struct Modeler;

impl Context for Modeler {
    type Of<'a> = Parts<'a>;
}

/// An edit made in the timeline, as rf-timeline sent it. Its label is a
/// language key (`timeline.undo.move-keyframes`). A value field that is
/// dragged sends many edits of one kind: they merge into one step.
pub struct TimelineEdit(Edit);

impl TimelineEdit {
    fn show(p: &mut Parts) {
        let r = p.timeline.sync(p.ui, p.widgets, p.scene);
        debug_assert!(r.is_ok(), "timeline sync: {r:?}");
    }
}

impl Command<Modeler> for TimelineEdit {
    fn apply(&mut self, p: &mut Parts) {
        self.0.apply(p.scene);
        Self::show(p);
    }
    fn revert(&mut self, p: &mut Parts) {
        self.0.revert(p.scene);
        Self::show(p);
    }
    fn label(&self) -> &str {
        self.0.key
    }
    fn merge_key(&self) -> Option<u64> {
        Some(self.0.merge_key())
    }
    fn merge(&mut self, next: &dyn Any) -> bool {
        next.downcast_ref::<TimelineEdit>().is_some_and(|n| self.0.merge(&n.0))
    }
    fn is_noop(&self) -> bool {
        self.0.is_noop()
    }
    fn size(&self) -> usize {
        let keys = |s: &rf_timeline::edit::PropertyState| s.keys.len() * std::mem::size_of::<rf_timeline::Keyframe>();
        let part = |p: &Part| match p {
            Part::Property { before, after, .. } => keys(before) + keys(after),
            _ => 256,
        };
        std::mem::size_of::<Self>() + self.0.parts.iter().map(part).sum::<usize>()
    }
}

/// Items moved in the outliner. Undo puts them back where they were.
pub struct MoveItems {
    tree: NodeId,
    mv: TreeMove,
    before: Vec<(ItemId, Option<ItemId>, usize)>,
    label: &'static str,
    args: String,
}

impl Command<Modeler> for MoveItems {
    fn apply(&mut self, p: &mut Parts) {
        if let Some(m) = p.widgets.tree_model_mut(self.tree) {
            m.apply_move(&self.mv);
        }
    }
    fn revert(&mut self, p: &mut Parts) {
        if let Some(m) = p.widgets.tree_model_mut(self.tree) {
            m.restore_positions(&self.before);
        }
    }
    fn label(&self) -> &str {
        self.label
    }
    fn label_args(&self) -> &str {
        &self.args
    }
}

/// A value set in the Properties panel (a property grid).
pub struct GridValue {
    grid: NodeId,
    field: String,
    before: PropValue,
    after: PropValue,
    /// The field's language key, or its label.
    label: String,
}

impl GridValue {
    fn set(&self, p: &mut Parts, v: &PropValue) {
        if let Some(g) = p.widgets.property_grid_mut(self.grid) {
            g.set_value(&self.field, v.clone());
        }
    }
}

impl Command<Modeler> for GridValue {
    fn apply(&mut self, p: &mut Parts) {
        self.set(p, &self.after);
    }
    fn revert(&mut self, p: &mut Parts) {
        self.set(p, &self.before);
    }
    fn label(&self) -> &str {
        &self.label
    }
    // steps of one field in a row (arrow keys) merge, like other values
    fn merge_key(&self) -> Option<u64> {
        let mut h = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&(self.grid, &self.field), &mut h);
        Some(std::hash::Hasher::finish(&h))
    }
    fn merge(&mut self, next: &dyn Any) -> bool {
        match next.downcast_ref::<GridValue>() {
            Some(n) if (n.grid, &n.field) == (self.grid, &self.field) => {
                self.after = n.after.clone();
                true
            }
            _ => false,
        }
    }
    fn is_noop(&self) -> bool {
        self.before == self.after
    }
}

/// The modeler's undo history and its Edit menu.
pub struct History {
    pub stack: UndoStack<Modeler>,
    tracker: ValueTracker,
    menu: UndoMenu,
}

impl History {
    /// Watch the panels' widgets. Not undoable: the Frame field (the
    /// playhead) and the outliner's search box.
    pub fn new(ui: &Ui) -> History {
        let mut tracker = ValueTracker::new();
        if let Some(root) = ui.context().root() {
            tracker.watch(ui, root);
        }
        for n in ui.find("frame").into_iter().chain(ui.find_by_class("search")) {
            tracker.unwatch(ui, n);
        }
        History { stack: UndoStack::new(), tracker, menu: UndoMenu::new(ui) }
    }

    /// An action of the app. Undo and redo are done here (true: taken);
    /// a widget's change is recorded and still goes to the app (false).
    pub fn action(&mut self, p: &mut Parts, a: &Action) -> bool {
        if history::handle_action(&mut self.stack, p, a) {
            return true;
        }
        if a.event == "change"
            && let Some(cmd) = self.tracker.change(p.ui, a, field_label(&a.name))
        {
            self.stack.record(cmd);
        }
        false
    }

    /// A property grid's change. Only commits count: a drag sends previews
    /// while it runs and one commit at its end, which is one step.
    pub fn grid_change(&mut self, grid: NodeId, g: &PropertyGrid, c: &PropertyChange) {
        // the value before is None when several objects had different values
        let (true, Some(before), Some(after)) = (c.commit, c.old.clone(), g.value(&c.field).cloned()) else { return };
        let label = g.field(&c.field).map(|f| if f.label_key.is_empty() { f.label.clone() } else { f.label_key.clone() }).unwrap_or_else(|| c.field.clone());
        self.stack.record(GridValue { grid, field: c.field.clone(), before, after, label });
    }

    /// The timeline changed the scene itself and sent the change for undo.
    pub fn timeline_event(&mut self, e: &rf_timeline::Event) {
        if let rf_timeline::Event::Edit(edit) = e {
            self.stack.record(TimelineEdit(edit.clone()));
        }
    }

    /// Move outliner items (the tree-view asked for it) as an undoable step.
    pub fn move_items(&mut self, p: &mut Parts, tree: NodeId, mv: TreeMove) {
        let Some(m) = p.widgets.tree_model(tree) else { return };
        if !m.can_move(&mv) {
            return;
        }
        let before = mv.items.iter().map(|&i| (i, m.position(i).0, m.position(i).1)).collect();
        let (label, args) = match mv.items.as_slice() {
            [one] => ("undo.move-item", format!("name={}", m.item(*one).label.replace([';', '='], " "))),
            many => ("undo.move-items", format!("n={}", many.len())),
        };
        self.stack.seal();
        self.stack.push(p, MoveItems { tree, mv, before, label, args });
        self.stack.seal();
    }

    /// A new press: the next change is a new step (a drag ended).
    pub fn seal(&mut self) {
        self.stack.seal();
    }

    /// Once per frame, after the update: values the app set from code are
    /// read again, and the Edit menu shows the stack.
    pub fn frame(&mut self, ui: &mut Ui) {
        self.tracker.frame(ui);
        self.menu.update(ui, &self.stack);
    }
}

/// The label of a toolbar widget's step: a language key. None: the
/// widget's own accessible name.
fn field_label(action: &str) -> Option<&'static str> {
    match action {
        "shading" => Some("tip.shading"),
        _ => None,
    }
}
