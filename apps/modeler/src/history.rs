//! Undo in the modeler: one stack (rf-app-kit) for
//!
//! - every edit of the document (doc.rs): moves, turns and scales in the
//!   3D views, the edit mode tools, new and deleted objects, parenting and
//!   names in the outliner, values of the Properties panel. Each is a
//!   `DocStep` that holds the document's state before and after;
//! - every edit in the timeline (keys, handles, interpolation, values,
//!   clips, the work area, markers, switches, parents): the timeline sends
//!   each as an `Event::Edit` that can revert and apply itself, one per
//!   drag.
//!
//! Edit > Undo and Redo show the step ("Undo Location") and work with
//! Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y (their menu-item shortcuts). Labels are
//! language keys (`undo.move-item = Move {name}`), so the menu follows a
//! language switch.

use crate::doc::{Shared, Step};
use renderfi::{Action, Ui};
use rf_app_kit::history::{self, HasUi, UndoMenu, ValueTracker};
use rf_app_kit::{Command, Context, UndoStack};
use timeline::{Edit, Part, Timeline, TimelineView};
use rf_widgets::Widgets;
use std::any::Any;

/// The parts of the modeler that commands change, borrowed for one call.
pub struct Parts<'a> {
    pub ui: &'a mut Ui,
    pub widgets: &'a mut Widgets,
    pub timeline: &'a mut TimelineView,
    pub scene: &'a mut Timeline,
    pub doc: &'a Shared,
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

/// An edit made in the timeline, as the timeline sent it. Its label is a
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
        let keys = |s: &timeline::edit::PropertyState| s.keys.len() * std::mem::size_of::<timeline::Keyframe>();
        let part = |p: &Part| match p {
            Part::Property { before, after, .. } => keys(before) + keys(after),
            _ => 256,
        };
        std::mem::size_of::<Self>() + self.0.parts.iter().map(part).sum::<usize>()
    }
}

// region: doc-step
/// An edit of the document (doc.rs): the state before and after it.
/// Undo and redo show one of the two. The states share their meshes, so
/// a step costs only what the edit changed.
pub struct DocStep(pub Step);

impl Command<Modeler> for DocStep {
    fn apply(&mut self, p: &mut Parts) {
        p.doc.lock().unwrap_or_else(|e| e.into_inner()).restore(&self.0.after);
    }
    fn revert(&mut self, p: &mut Parts) {
        p.doc.lock().unwrap_or_else(|e| e.into_inner()).restore(&self.0.before);
    }
    fn label(&self) -> &str {
        self.0.label
    }
    fn size(&self) -> usize {
        // the meshes the edit made new: the ones the two states do not share
        let (before, after) = (&self.0.before.scene, &self.0.after.scene);
        let mesh_bytes = |m: &mesh::PolyMesh| m.vertex_count() * 12 + m.corner_count() * 12;
        let changed = after.iter().filter_map(|(id, o)| {
            let m = o.mesh.as_ref()?;
            let same = before.get(id).and_then(|b| b.mesh.as_ref()).is_some_and(|b| std::sync::Arc::ptr_eq(b, m));
            (!same).then(|| mesh_bytes(m))
        });
        std::mem::size_of::<Self>() + (before.len() + after.len()) * 256 + changed.sum::<usize>()
    }
}
// endregion

/// The modeler's undo history and its Edit menu.
pub struct History {
    pub stack: UndoStack<Modeler>,
    tracker: ValueTracker,
    menu: UndoMenu,
}

impl History {
    /// Watch the panels' widgets. Not undoable: the frame rate fields (the document step is the undo), the Frame field (the
    /// playhead) and the outliner's search box.
    pub fn new(ui: &Ui) -> History {
        let mut tracker = ValueTracker::new();
        if let Some(root) = ui.context().root() {
            tracker.watch(ui, root);
        }
        let settings = ["frame", "anim-fps", "anim-fps-value", "prop-material", "mode", "pivot", "orientation", "snap-to", "snap", "nav"].into_iter().filter_map(|id| ui.find(id));
        for n in settings.chain(["search", "view-shading", "toolbar", "tool-column"].into_iter().flat_map(|c| ui.find_by_class(c))) {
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

    // region: take-doc-steps
    /// Take the document's finished edits: each becomes one step.
    pub fn take_doc_steps(&mut self, doc: &Shared) {
        let steps = std::mem::take(&mut doc.lock().unwrap_or_else(|e| e.into_inner()).outbox);
        for step in steps {
            self.stack.seal();
            self.stack.record(DocStep(step));
            self.stack.seal();
        }
    }
    // endregion

    /// The timeline changed the scene itself and sent the change for undo.
    pub fn timeline_event(&mut self, e: &timeline::Event) {
        if let timeline::Event::Edit(edit) = e {
            self.stack.record(TimelineEdit(edit.clone()));
        }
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
fn field_label(_action: &str) -> Option<&'static str> {
    None
}
