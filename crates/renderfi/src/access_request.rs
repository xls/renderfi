//! What a screen reader asks of the UI ([`AccessRequest`]), as input
//! (`Input::Access`): press, focus, a new text or value, a selection, an
//! edit, copy and paste, a scroll, a step, open and close.
//!
//! rf-access gets the requests from the system's screen reader bridge;
//! the app gives each to the UI as `Input::Access` (rf-app's
//! `AppWindow::access_actions` does it on the app's input path,
//! `WindowUi::input`). So the actions a request causes come where those of
//! a click or a key come, and `Ui::input` does the same with them
//! (bindings, components, forms).

use crate::input::{Action, Input, Key, Modifiers};
use crate::{NodeId, Ui, Value};
use std::sync::Arc;

/// The name of the action that asks the app to copy, cut or paste for a
/// screen reader ([`AccessRequest::Clipboard`]) when the UI does not serve
/// the clipboard keys itself ([`Ui::set_clipboard_keys`] off): its `event`
/// is "copy", "cut" or "paste", the text to copy is selected in the
/// field, and a paste goes in place of the selection. With the clipboard
/// keys on (the default) the UI does the copy, cut or paste itself, as
/// for the keys.
pub const CLIPBOARD: &str = "access:clipboard";

/// The `event` of the action a screen reader's new value for a slider or
/// number field makes ([`AccessRequest::SetValue`]): it goes to the node's
/// `on-key` handler (rf-widgets handles it), or else its `on-change`
/// handler, with the number in `payload`.
pub const SET_VALUE: &str = "set-value";

/// The `event` of the action a screen reader's "open" of a tree item
/// makes ([`AccessRequest::Expand`]): it goes to the item's `on-click`
/// handler (the rf-widgets tree-view handles it). Closing is [`COLLAPSE`].
pub const EXPAND: &str = "expand";
/// See [`EXPAND`].
pub const COLLAPSE: &str = "collapse";

/// Names one accessible object: a node, or a part inside a native widget
/// (`part` is the id the widget gave it; 0 for the node itself).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AccessId {
    pub node: NodeId,
    pub part: u64,
}

impl AccessId {
    /// The node itself.
    pub fn node(node: NodeId) -> AccessId {
        AccessId { node, part: 0 }
    }
}

/// What the clipboard should do for a screen reader (see [`CLIPBOARD`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardOp {
    Copy,
    Cut,
    Paste,
}

impl ClipboardOp {
    pub fn event(self) -> &'static str {
        match self {
            ClipboardOp::Copy => "copy",
            ClipboardOp::Cut => "cut",
            ClipboardOp::Paste => "paste",
        }
    }

    fn command(self) -> crate::EditCommand {
        match self {
            ClipboardOp::Copy => crate::EditCommand::Copy,
            ClipboardOp::Cut => crate::EditCommand::Cut,
            ClipboardOp::Paste => crate::EditCommand::Paste,
        }
    }
}

/// What a screen reader asked the app to do. Text offsets are characters.
#[derive(Clone, Debug, PartialEq)]
pub enum AccessRequest {
    /// Press or toggle: a click without the pointer.
    Click(AccessId),
    /// Move the keyboard focus there (a field starts editing).
    Focus(AccessId),
    /// Replace the text of a field.
    SetText(AccessId, String),
    /// An action of a part inside a native widget, by the widget's own
    /// name ("select", "increment"...).
    Part(AccessId, &'static str),
    /// A new value for a slider or number field (see [`SET_VALUE`]).
    SetValue(AccessId, f64),
    /// Select characters `start..end` of a field; equal: move the caret.
    Select(AccessId, usize, usize),
    /// Replace characters `start..end` of a field's text: an insert when
    /// they are equal, a delete when the text is empty.
    Edit(AccessId, usize, usize, String),
    /// Copy or cut characters `start..end`, or paste at `start` (see
    /// [`CLIPBOARD`]).
    Clipboard(AccessId, ClipboardOp, usize, usize),
    /// Scroll every container around the node so that it shows.
    ScrollIntoView(AccessId),
    /// One step up (true) or down (false) of a slider or spin button, as
    /// the arrow keys do. (A scroll bar takes a new value instead.)
    Step(AccessId, bool),
    /// Open (true) or close (false) a tree item, a combo box, an
    /// accordion section.
    Expand(AccessId, bool),
}

impl Ui {
    /// `Input::Access`: carries out a screen reader's request as the user
    /// would by hand. Returns the actions it caused (a click's `on-click`,
    /// a field's `on-change`, a [`CLIPBOARD`] or [`SET_VALUE`] action).
    pub(crate) fn access_request(&mut self, request: AccessRequest) -> Vec<Action> {
        match request {
            // a native widget's part acts through the widget, which may make actions
            AccessRequest::Part(id, action) => self.access_part(id, action),
            AccessRequest::Click(id) => self.activate(id.node),
            AccessRequest::Focus(id) => {
                self.focus(Some(id.node));
                Vec::new()
            }
            // As a paste over the whole text: the field's `on-change` action
            // comes as for typing (renderfi sends it for each change of the
            // text; there is no separate commit event), max-length and
            // readonly hold, and undo takes it back in one step. A browser's
            // autofill does the same (an input event, then change). The same
            // text again changes nothing and makes no action.
            AccessRequest::SetText(id, text) => {
                let n = id.node;
                self.focus(Some(n));
                if self.editing() != Some(n) {
                    return Vec::new();
                }
                let old = match self.get(n, "text") {
                    Ok(Value::String(s)) => s.to_string(),
                    _ => String::new(),
                };
                if old == text {
                    return Vec::new();
                }
                // (not a select-all key: those differ between systems)
                self.select_text(n, 0, old.len());
                self.insert_text(&text)
            }
            // a scroll bar (or a native widget's part with a number) takes the value itself
            AccessRequest::SetValue(id, v) if id.part != 0 => {
                if self.access_set_value(id.node, id.part, v) {
                    self.take_actions()
                } else {
                    Vec::new()
                }
            }
            AccessRequest::SetValue(id, v) => {
                let handler = |p: &str| self.get(id.node, p).ok().and_then(|v| v.as_str().filter(|s| !s.is_empty()).map(Arc::<str>::from));
                match handler("on-key").or_else(|| handler("on-change")) {
                    Some(name) => vec![access_action(name, SET_VALUE, id.node, Value::Float(v))],
                    None => Vec::new(),
                }
            }
            AccessRequest::Select(id, a, b) => {
                self.select_chars(id.node, a, b);
                Vec::new()
            }
            AccessRequest::Edit(id, a, b, text) => {
                if !self.select_chars(id.node, a, b) {
                    return Vec::new();
                }
                self.insert_text(&text)
            }
            // a password does not leave its field, as in browsers
            AccessRequest::Clipboard(id, ClipboardOp::Copy | ClipboardOp::Cut, ..) if self.is_password(id.node) => Vec::new(),
            AccessRequest::Clipboard(id, op, a, b) => {
                let b = if op == ClipboardOp::Paste { a } else { b };
                if !self.select_chars(id.node, a, b) {
                    return Vec::new();
                }
                // as the keys: the UI serves the clipboard, or the app does
                if self.clipboard_keys() {
                    self.edit_command(op.command())
                } else {
                    vec![access_action(Arc::from(CLIPBOARD), op.event(), id.node, Value::Null)]
                }
            }
            AccessRequest::ScrollIntoView(id) => {
                self.scroll_into_view(id.node, crate::ScrollIntoView::default());
                Vec::new()
            }
            // a native widget's part steps itself
            AccessRequest::Step(id, up) if id.part != 0 => self.access_part(id, if up { "increment" } else { "decrement" }),
            // as the arrow keys do: the node takes the focus and the key
            AccessRequest::Step(id, up) => {
                self.focus_for_keys(id.node);
                self.access_press(if up { Key::Up } else { Key::Down })
            }
            AccessRequest::Expand(id, open) if id.part != 0 => self.access_part(id, if open { "expand" } else { "collapse" }),
            AccessRequest::Expand(id, open) => {
                let word = |p: &str| match self.get(id.node, p) {
                    Ok(Value::Atom(a)) => self.context().atom_name(a).map(|n| n.to_string()),
                    Ok(Value::String(s)) => Some(s.to_string()),
                    Ok(Value::Bool(b)) => Some(b.to_string()),
                    _ => None,
                };
                if word("expanded").as_deref() == Some(if open { "true" } else { "false" }) {
                    return Vec::new();
                }
                // a tree item: an `expand` or `collapse` action for its
                // `on-click` handler (the rf-widgets tree-view takes it); other
                // nodes (a combo box, an accordion header) open with a click
                let handler = self.get(id.node, "on-click").ok().and_then(|v| v.as_str().filter(|s| !s.is_empty()).map(Arc::<str>::from));
                match handler {
                    Some(name) if word("role").as_deref() == Some("treeitem") => vec![access_action(name, if open { EXPAND } else { COLLAPSE }, id.node, Value::Null)],
                    _ => self.activate(id.node),
                }
            }
        }
    }

    /// An action of a native widget's part (`Ui::access_action`).
    fn access_part(&mut self, id: AccessId, name: &str) -> Vec<Action> {
        if self.access_action(id.node, id.part, name) { self.take_actions() } else { Vec::new() }
    }

    /// Gives `node` the keyboard focus for a key a request sends: the node
    /// itself when it can take it, else the nearest one above that can.
    fn focus_for_keys(&mut self, node: NodeId) {
        if self.focused() == Some(node) || self.editing() == Some(node) {
            return;
        }
        self.focus(Some(node));
        if self.focused() != Some(node) && self.editing() != Some(node) {
            // (activate gives the focus to the nearest node that takes it)
            let _ = self.activate(node);
        }
    }

    /// A key press and release to the focused node, as input (the hooks
    /// see them: an rf-widgets slider steps).
    fn access_press(&mut self, key: Key) -> Vec<Action> {
        let mods = Modifiers::default();
        let mut out = self.input(Input::Key { key: key.clone(), pressed: true, mods });
        out.extend(self.input(Input::Key { key, pressed: false, mods }));
        out
    }

    /// Selects characters `a..b` of a field (it gets the focus). False when
    /// the node is not a field that can be edited.
    fn select_chars(&mut self, node: NodeId, a: usize, b: usize) -> bool {
        let text = match self.get(node, "text") {
            Ok(Value::String(s)) => s,
            _ => return false,
        };
        let byte = |c: usize| text.char_indices().nth(c).map_or(text.len(), |(i, _)| i);
        self.select_text(node, byte(a), byte(b));
        self.editing() == Some(node)
    }
}

/// An action made for a screen reader's request.
fn access_action(name: Arc<str>, event: &'static str, node: NodeId, payload: Value) -> Action {
    Action { name, event, node, target: node, payload, ..Default::default() }
}
