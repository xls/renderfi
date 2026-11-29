//! Undo for a renderfi UI: property and data changes as commands, the
//! user's widget changes recorded for free, and an Edit menu that follows
//! the stack.
//!
//! - [`SetValue`]: a command that sets a property (`Ui::set`) or a data
//!   path (`Ui::set_data`). Changes of the same target merge (a drag).
//! - [`ValueTracker`]: turns a widget's "change" action into a
//!   `SetValue`. The widget changed its value already; the tracker knows
//!   the value before. A widget bound to data (`value={obj.x}`) records the
//!   data path, so every other place bound to it follows on undo.
//! - [`UndoMenu`]: keeps the Edit menu's Undo and Redo items in step:
//!   disabled when there is nothing to do, and "Undo Move Cube".
//! - [`handle_action`]: the `edit.undo` and `edit.redo` actions (menu
//!   items, and their shortcuts Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y).

use crate::undo::{Command, Context, UndoStack};
use renderfi::locale::fill;
use renderfi::{Action, Atom, NodeId, Ui, Value, atoms};
use std::any::Any;
use std::hash::{Hash, Hasher};

/// The action name of Undo: `<menu-item on-click="edit.undo" shortcut="Ctrl+Z">`.
pub const UNDO: &str = "edit.undo";
/// The action name of Redo: `<menu-item on-click="edit.redo" shortcut="Ctrl+Shift+Z, Ctrl+Y">`.
pub const REDO: &str = "edit.redo";

/// A context that holds a `Ui`, so the commands here work with any
/// context: a `Ui` itself, or your document struct that owns one.
pub trait HasUi {
    fn ui(&mut self) -> &mut Ui;
}

impl HasUi for Ui {
    fn ui(&mut self) -> &mut Ui {
        self
    }
}

/// Undo or redo for an `edit.undo` or `edit.redo` action. Returns true if
/// the action was one of them (whether or not there was something to do).
pub fn handle_action<C: Context>(stack: &mut UndoStack<C>, cx: &mut C::Of<'_>, a: &Action) -> bool {
    match &*a.name {
        UNDO => {
            stack.undo(cx);
            true
        }
        REDO => {
            stack.redo(cx);
            true
        }
        _ => false,
    }
}

/// What a [`SetValue`] changes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// A property of a node.
    Property(NodeId, Atom),
    /// A data path (every property bound to it follows).
    Data(String),
}

/// Set a property or a data path; undo sets the value before back.
#[derive(Clone, Debug)]
pub struct SetValue {
    pub target: Target,
    pub before: Value,
    pub after: Value,
    /// A text, or a language key (see `Command::label`).
    pub label: String,
}

impl SetValue {
    /// Set `prop` of `node` to `after`; the value before is read now.
    pub fn property(ui: &Ui, node: NodeId, prop: Atom, after: impl Into<Value>, label: impl Into<String>) -> SetValue {
        let before = ui.get(node, prop).unwrap_or(Value::Null);
        SetValue { target: Target::Property(node, prop), before, after: after.into(), label: label.into() }
    }

    /// Set the data at `path` to `after`; the value before is read now.
    pub fn data(ui: &Ui, path: &str, after: impl Into<Value>, label: impl Into<String>) -> SetValue {
        let before = ui.data(path).cloned().unwrap_or(Value::Null);
        SetValue { target: Target::Data(path.to_string()), before, after: after.into(), label: label.into() }
    }

    fn write(&self, ui: &mut Ui, v: &Value) {
        match &self.target {
            // the node may be gone: then there is nothing to change
            Target::Property(node, prop) => {
                let _ = ui.set(*node, *prop, v.clone());
            }
            // (at once: an undo step shows before the next frame, and
            // the code that made it may read the property back)
            Target::Data(path) => {
                ui.set_data_now(path, v.clone());
            }
        }
    }
}

impl<C: Context> Command<C> for SetValue
where
    for<'a> C::Of<'a>: HasUi,
{
    fn apply(&mut self, cx: &mut C::Of<'_>) {
        self.write(cx.ui(), &self.after);
    }
    fn revert(&mut self, cx: &mut C::Of<'_>) {
        self.write(cx.ui(), &self.before);
    }
    fn label(&self) -> &str {
        &self.label
    }
    fn merge_key(&self) -> Option<u64> {
        let mut h = std::hash::DefaultHasher::new();
        self.target.hash(&mut h);
        Some(h.finish())
    }
    fn merge(&mut self, next: &dyn Any) -> bool {
        match next.downcast_ref::<SetValue>() {
            Some(n) if n.target == self.target => {
                self.after = n.after.clone();
                true
            }
            _ => false,
        }
    }
    fn is_noop(&self) -> bool {
        self.before == self.after
    }
    fn size(&self) -> usize {
        let text = |v: &Value| v.as_str().map_or(0, str::len);
        std::mem::size_of::<Self>() + self.label.len() + text(&self.before) + text(&self.after)
    }
}

/// Records the user's widget changes as [`SetValue`] commands.
///
/// Watch the part of the UI whose widgets should be undoable, then give
/// it every "change" action:
///
/// ```text
/// let mut tracker = ValueTracker::new();
/// tracker.watch(&ui, root);                 // widgets with an on-change inside
/// // for each action:
/// if let Some(cmd) = tracker.change(&mut ui, &action, None) {
///     stack.record(cmd);                     // the widget changed it already
/// }
/// // once per frame, after the update:
/// tracker.frame(&ui);
/// ```
///
/// Which value: an input's `text`, else the `value` property (sliders,
/// number fields, selects, color pickers), else `checked` (checkboxes,
/// toggles). When that property is bound to data, the data path is
/// recorded.
#[derive(Default)]
pub struct ValueTracker {
    /// (node, property, its value as last seen)
    watched: Vec<(NodeId, Atom, Value)>,
    /// `paint_version` when the values were last read.
    seen: u64,
}

impl ValueTracker {
    pub fn new() -> ValueTracker {
        ValueTracker::default()
    }

    /// Watch every node with an `on-change` action at or inside `root`,
    /// and remember their values now. Call it again for widgets added later.
    pub fn watch(&mut self, ui: &Ui, root: NodeId) {
        let ctx = ui.context();
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            let Some(node) = ctx.node(n) else { continue };
            if matches!(ctx.get_set(n, atoms::ON_CHANGE), Some(Value::String(s)) if !s.is_empty())
                && !self.watched.iter().any(|w| w.0 == n)
            {
                let prop = value_property(ui, n);
                self.watched.push((n, prop, ui.get(n, prop).unwrap_or(Value::Null)));
            }
            stack.extend(node.children.iter().rev().copied());
        }
        self.seen = ctx.paint_version();
    }

    /// Stop watching a node (and nodes that are gone).
    pub fn unwatch(&mut self, ui: &Ui, node: NodeId) {
        self.watched.retain(|w| w.0 != node && ui.context().node(w.0).is_some());
    }

    /// Read the watched values again when something changed (the app set
    /// a value from code), so the next change knows its value before.
    /// Call it once per frame; it costs nothing when nothing changed.
    pub fn frame(&mut self, ui: &Ui) {
        let v = ui.context().paint_version();
        if v == self.seen {
            return;
        }
        self.seen = v;
        let ctx = ui.context();
        self.watched.retain(|w| ctx.node(w.0).is_some());
        for (node, prop, value) in &mut self.watched {
            if let Ok(now) = ui.get(*node, *prop)
                && now != *value
            {
                *value = now;
            }
        }
    }

    /// The command for a widget's "change" action, or None (not a change,
    /// not watched, or the value is the same). The change already happened:
    /// give the command to `UndoStack::record`. `label` names the step;
    /// None uses the widget's accessible name (else its tooltip, its `id`
    /// or its action name).
    ///
    /// A widget bound to data gets its data path set now, so the store and
    /// every other bound property follow; undo sets the data back.
    pub fn change(&mut self, ui: &mut Ui, a: &Action, label: Option<&str>) -> Option<SetValue> {
        if a.event != "change" {
            return None;
        }
        let i = self.watched.iter().position(|w| w.0 == a.node)?;
        let (node, prop, ref before) = self.watched[i];
        let after = ui.get(node, prop).ok()?;
        if after == *before {
            return None;
        }
        let label = label.map_or_else(|| default_label(ui, node), str::to_string);
        let cmd = match ui.binding_of(node, prop).map(str::to_string) {
            Some(path) => {
                // the store still has the value before: it is the truth
                let cmd = SetValue { target: Target::Data(path.clone()), before: ui.data(&path).cloned().unwrap_or_else(|| before.clone()), after: after.clone(), label };
                ui.set_data(&path, after.clone());
                cmd
            }
            None => SetValue { target: Target::Property(node, prop), before: before.clone(), after: after.clone(), label },
        };
        self.watched[i].2 = after;
        Some(cmd)
    }
}

/// The property that holds a widget's value.
fn value_property(ui: &Ui, node: NodeId) -> Atom {
    let ctx = ui.context();
    let reg = ctx.registry();
    let is_input = match (ctx.node(node), reg.find(atoms::INPUT)) {
        (Some(n), Some(input)) => reg.is_a(n.ty, input),
        _ => false,
    };
    if is_input {
        return atoms::TEXT;
    }
    let value = ctx.intern("value");
    if ctx.type_info(node).is_some_and(|t| t.property(value).is_some()) { value } else { atoms::CHECKED }
}

/// A name for the step: the accessible name, else the tooltip, the id or the action.
fn default_label(ui: &Ui, node: NodeId) -> String {
    let name = ui.accessible_name(node);
    if !name.is_empty() {
        return name;
    }
    let ctx = ui.context();
    let tooltip = ctx.intern("tooltip");
    [tooltip, atoms::ID, atoms::ON_CHANGE]
        .into_iter()
        .find_map(|p| match ctx.get_set(node, p) {
            Some(Value::String(s)) if !s.is_empty() => Some(s.to_string()),
            _ => None,
        })
        .unwrap_or_default()
}

/// A step's label in the active language: the translation of its label
/// (when the label is a language key) with its placeholders filled, else
/// the label as it is.
pub fn shown_label<C: Context>(ui: &Ui, cmd: &dyn Command<C>) -> String {
    let label = cmd.label();
    fill(ui.translate(label).unwrap_or(label), cmd.label_args(), &ui.locale()).into_owned()
}

/// Keeps the Undo and Redo menu items in step with an [`UndoStack`].
///
/// It finds the `menu-item`s (or any nodes) whose `on-click` is
/// [`UNDO`] and [`REDO`]. Each is disabled when there is nothing to undo
/// or redo (then it also ignores its shortcut); otherwise it reads
/// "Undo Move Cube": the item's language key with `.named` added
/// (`edit.undo.named = Rückgängig: {action}`), else its own text and the
/// label. The label is shown in the active language (see
/// [`shown_label`]), also after the language changes.
pub struct UndoMenu {
    items: [Option<Item>; 2],
    /// The stack's version and the language at the last update.
    seen: Option<(u64, Option<String>)>,
}

/// A menu item and its own text.
struct Item {
    node: NodeId,
    text: String,
    key: String,
}

impl UndoMenu {
    /// Find the items in the UI.
    pub fn new(ui: &Ui) -> UndoMenu {
        let find = |name: &str| {
            let ctx = ui.context();
            let node = ctx.tree().iter().find(|n| matches!(n.get_set(atoms::ON_CLICK), Some(Value::String(s)) if &**s == name))?.id;
            let text = |p| ctx.get_set(node, p).and_then(Value::as_str).unwrap_or("").to_string();
            Some(Item { node, text: text(atoms::TEXT), key: text(atoms::TEXT_KEY) })
        };
        UndoMenu { items: [find(UNDO), find(REDO)], seen: None }
    }

    /// The Undo and Redo items it found.
    pub fn items(&self) -> (Option<NodeId>, Option<NodeId>) {
        (self.items[0].as_ref().map(|i| i.node), self.items[1].as_ref().map(|i| i.node))
    }

    /// Show the stack's state. Cheap when neither the stack nor the
    /// language changed.
    pub fn update<C: Context>(&mut self, ui: &mut Ui, stack: &UndoStack<C>) {
        let now = (stack.version(), ui.language().map(str::to_string));
        if self.seen.as_ref() == Some(&now) {
            return;
        }
        self.seen = Some(now);
        for (item, cmd) in self.items.iter().zip([stack.undo_command(), stack.redo_command()]) {
            let Some(item) = item else { continue };
            let n = item.node;
            let _ = ui.set(n, atoms::DISABLED, cmd.is_none());
            match cmd {
                Some(cmd) => {
                    let action = shown_label(ui, cmd);
                    let named = if item.key.is_empty() { None } else { ui.translate(&format!("{}.named", item.key)) };
                    let text = match named {
                        Some(t) => t.replace("{action}", &action),
                        None => format!("{} {action}", ui.translate(&item.key).unwrap_or(&item.text)),
                    };
                    // the whole text is made here; the item's own key would replace it
                    let _ = ui.set(n, atoms::TEXT_KEY, Value::Null);
                    let _ = ui.set(n, atoms::TEXT, text);
                }
                None => {
                    let _ = ui.set(n, atoms::TEXT, item.text.as_str());
                    let _ = ui.set(n, atoms::TEXT_KEY, item.key.as_str());
                }
            }
        }
    }
}
