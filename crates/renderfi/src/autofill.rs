//! Autofill by the system (iOS, Android, the web): the form around the focused
//! field, for the platform layer.
//!
//! The system fills in a login only when it sees the user name field and
//! the password field together, and it offers to save a new login only
//! when it sees the form go away after it was sent. So the UI tells the
//! platform more than the focused field's hints
//! ([`Ui::text_input_hints`]):
//!
//! - [`Ui::autofill_form`]: the fields of the form around the edited
//!   field that have an `autocomplete` field name (and its password
//!   fields), with their boxes and texts. Read-only fields and fields
//!   that are not shown (`display: none`, moved off the screen) are in it
//!   too, as in a browser: the system reads the user name from one on the
//!   password page of a sign-in in two steps. Disabled fields are not.
//!   The form is the nearest `form`
//!   above the field, else the nearest node with the attribute
//!   `autofill-group`, else the field alone. It stays the form while it is
//!   in the tree, also when the focus moves to a button.
//! - When the form goes away (removed, or `display: none`), the next
//!   [`Ui::autofill_form`] says that it is over, and whether it was sent:
//!   a `submit` action came from it (Enter in a field with `on-submit`, a
//!   submit button, [`crate::FORM_SUBMIT`]). An app that sends the values
//!   another way says so itself: [`Ui::finish_autofill`].
//! - [`Ui::autofill_input`]: the text the system put into a field, as if
//!   the user had typed it.
//!
//! An app loop passes these on (`Window::set_autofill` and
//! `Event::Autofill` of rf-platform; rf-app does it). On the desktop
//! nothing calls them, and they cost nothing.

use crate::edit::{EditState, Kind, snap};
use crate::input::Action;
use crate::{NodeId, Ui, atoms};
use rf_core::Value;
use rf_text::grapheme;
use rf_util::autofill::{Form, FormField, FormState};

/// The attribute that makes a node a group of fields for autofill, as a
/// `form` is one: `<box autofill-group="true">`.
pub(crate) const GROUP_ATTRIBUTE: &str = "autofill-group";

/// The form the system may fill in now.
#[derive(Default)]
pub(crate) struct Session {
    /// The form, the group, or the field alone.
    scope: Option<NodeId>,
    /// The scope had a box at an earlier look: without one it is gone now.
    shown: bool,
    /// A submit came from the form.
    sent: bool,
    /// The end of a form, to tell at the next look.
    finish: Option<bool>,
    /// The app ended the form while this field was edited (None inside:
    /// no field was): no new form until another field is.
    held: Option<Option<NodeId>>,
}

impl Ui {
    /// The form the system may fill in now, and the end of the one before
    /// (see the module docs of `autofill`). Call it after a frame and give
    /// the answer to the platform (`Window::set_autofill`; rf-app does it
    /// on the systems that fill forms in: iOS, Android and the web).
    ///
    /// While no field with a field name was edited, this is one test.
    /// Else it walks the nodes of the form.
    pub fn autofill_form(&mut self) -> FormState {
        let edit = self.editing();
        if self.input.autofill.held.is_some_and(|h| h != edit) {
            self.input.autofill.held = None;
        }
        // the form went away, or has no field left
        let mut fields = Vec::new();
        if let Some(scope) = self.input.autofill.scope {
            fields = self.autofill_fields(scope);
            let s = &mut self.input.autofill;
            if fields.is_empty() {
                s.finish = Some(s.sent);
                s.scope = None;
            }
        }
        // the edited field starts a form, or changes it
        if self.input.autofill.held.is_none()
            && let Some(e) = edit
            && self.autofill_field(e).is_some()
        {
            let scope = self.autofill_scope(e);
            if self.input.autofill.scope != Some(scope) {
                self.input.autofill.scope = Some(scope);
                self.input.autofill.sent = false;
                self.input.autofill.shown = false;
                fields = self.autofill_fields(scope);
            }
        }
        let finished = self.input.autofill.finish.take();
        let form = self.input.autofill.scope.filter(|_| !fields.is_empty()).map(|scope| {
            let focused = edit.and_then(|e| fields.iter().position(|f| f.id == e.0));
            let selection = match (focused, self.selection()) {
                (Some(_), Some((_, a, b))) => (a, b),
                _ => (0, 0),
            };
            Form { id: scope.0, fields, focused, selection }
        });
        FormState { finished, form }
    }

    /// The form the system fills in is over now (see
    /// [`Ui::autofill_form`]). `save`: its values were sent and taken (a
    /// sign-in went through), so the system may offer to save them: iOS
    /// asks "Save password?", Android's autofill service asks the same.
    /// False: forget them (the user gave up). Call it when the app sends
    /// the values without a `submit` action of the form, or keeps the form
    /// on the screen after it was sent. No new form starts until another
    /// field is edited. Without a form this does nothing.
    pub fn finish_autofill(&mut self, save: bool) {
        let edit = self.editing();
        let s = &mut self.input.autofill;
        if s.scope.take().is_some() {
            s.finish = Some(save);
            s.held = Some(edit);
            // (the platform hears it after the next frame)
            self.frame.repaint();
        }
    }

    /// The system put `text` into field `node`: all of the field's text
    /// now. `selection`: the caret or selection the system has in it (byte
    /// offsets: start, end). The field changes as if the user had typed
    /// the part that is new: `on-change` is sent, the edit can be undone,
    /// `max-length` holds. The field is `autofilled` (CSS `:autofill`)
    /// when it is not the edited one, or when more than one character came
    /// at once (a saved login, a code from a message; the system does not
    /// say who put the text there, so a paste counts too).
    ///
    /// It is the same as `ui.input(Input::Autofill { .. })`. An app loop
    /// whose input goes through its own code first (rf-app's
    /// `WindowUi::input`) gives it as that [`Input`](crate::Input), so the
    /// actions reach that code as a typed key's do.
    pub fn autofill_input(&mut self, node: NodeId, text: &str, selection: Option<(usize, usize)>) -> Vec<Action> {
        self.input(crate::Input::Autofill { node, text: text.to_string(), selection })
    }

    /// `Input::Autofill` (see [`Ui::autofill_input`]): the change of the
    /// field. `Ui::input` then does the rest, as for any event.
    pub(crate) fn autofill_edit(&mut self, node: NodeId, text: &str, selection: Option<(usize, usize)>) -> Vec<Action> {
        // (a read-only field is the system's to read, not to fill in)
        if !matches!(self.autofill_field(node), Some((_, false))) {
            return Vec::new();
        }
        self.input.serial += 1;
        let old = self.doc_view(node).text();
        let mut out = Vec::new();
        if old != text {
            let filled = match self.input.edit.filter(|e| e.node == node) {
                Some(e) => {
                    let (from, to, insert) = changed_part(&old, text);
                    let clean: String = if self.is_textarea(node) { insert.replace("\r\n", "\n").replace('\r', "\n") } else { insert.chars().filter(|c| !c.is_control()).collect() };
                    let clean = self.fit_max_length(node, (from, to), &clean);
                    let count = grapheme::graphemes(clean).count();
                    let kind = match (from == to, count) {
                        (true, 1) => Kind::Typing,
                        (false, 0) => Kind::Delete,
                        _ => Kind::Other,
                    };
                    let t = self.styled(&e, from, clean);
                    out = self.replace(EditState { anchor: from, caret: to, ..e }, (from, to), &t, kind);
                    count > 1
                }
                None => {
                    if self.set(node, atoms::TEXT, text).is_ok() {
                        out.extend(self.handler(node, atoms::ON_CHANGE, "change"));
                    }
                    true
                }
            };
            if filled {
                let _ = self.ctx.set(node, atoms::AUTOFILLED, true);
            }
        }
        if let Some((a, b)) = selection
            && let Some(e) = self.input.edit.filter(|e| e.node == node)
        {
            let now = self.doc_view(node).text();
            let (a, b) = (snap(&now, a.min(now.len())), snap(&now, b.min(now.len())));
            if e.selection() != (a.min(b), a.max(b)) {
                self.seal_history(node);
                self.input.edit = Some(EditState { anchor: a, caret: b, goal_x: None, reveal: true, ..e });
                self.frame.repaint();
            }
        }
        out
    }

    /// A `submit` from the form that is filled in: it was sent.
    pub(crate) fn autofill_note(&mut self, actions: &[Action]) {
        let Some(scope) = self.input.autofill.scope else { return };
        if self.input.autofill.sent {
            return;
        }
        let tree = self.ctx.tree();
        self.input.autofill.sent = actions.iter().any(|a| (a.event == "submit" || &*a.name == crate::FORM_SUBMIT) && (tree.is_ancestor(scope, a.node) || tree.is_ancestor(a.node, scope)));
    }

    /// The hints of `node` when it is a field of the system's form: a
    /// text field with a field name or a password, not disabled. The
    /// second value: it is read-only (the system reads it, as a browser's
    /// autofill does, and does not fill it in).
    fn autofill_field(&self, node: NodeId) -> Option<(rf_util::TextInputHints, bool)> {
        if !self.is_input(node) {
            return None;
        }
        let on = |a| self.ctx.get_set(node, a) == Some(&Value::Bool(true));
        if on(atoms::DISABLED) {
            return None;
        }
        let hints = self.field_hints(node);
        (!hints.autofill.is_empty() || hints.secure).then(|| (hints, on(atoms::READONLY)))
    }

    /// The node whose fields are filled in with `field`: the nearest form
    /// or `autofill-group` above it, else the field.
    fn autofill_scope(&self, field: NodeId) -> NodeId {
        let form = self.ctx.lookup_atom("form");
        let group = self.ctx.lookup_atom(GROUP_ATTRIBUTE);
        let mut at = self.ctx.node(field).and_then(|n| n.parent);
        while let Some(n) = at {
            let is_group = group.and_then(|g| self.ctx.get_set(n, g)).is_some_and(|v| !matches!(v, Value::Bool(false)) && v.as_str() != Some("false"));
            if is_group || form.is_some_and(|f| self.is_type(n, f)) {
                return n;
            }
            at = self.ctx.node(n).and_then(|x| x.parent);
        }
        field
    }

    /// The fields of `scope` the system may fill in, in the order of the
    /// document. Empty: the scope is gone (removed from the tree, or it
    /// had a box and has none now), or it has no such field.
    fn autofill_fields(&mut self, scope: NodeId) -> Vec<FormField> {
        let attached = self.ctx.node(scope).is_some() && self.ctx.root().is_none_or(|r| self.ctx.tree().is_ancestor(r, scope));
        let has_box = self.is_displayed(scope);
        if !attached || (self.input.autofill.shown && !has_box) {
            return Vec::new();
        }
        self.input.autofill.shown |= has_box;
        let mut out = Vec::new();
        let mut stack = vec![scope];
        while let Some(n) = stack.pop() {
            let Some(node) = self.ctx.node(n) else { continue };
            stack.extend(node.children.iter().rev().copied());
            if let Some((hints, readonly)) = self.autofill_field(n) {
                let rect = self.screen_rect(n).filter(|_| self.is_displayed(n)).map_or([0.0; 4], |r| [r.x, r.y, r.width, r.height]);
                out.push(FormField { id: n.0, rect, text: self.doc_view(n).text(), hints, readonly });
            }
        }
        out
    }
}

/// What changed from `old` to `new`: the bytes `from..to` of `old` are
/// now the text given third.
fn changed_part<'a>(old: &str, new: &'a str) -> (usize, usize, &'a str) {
    let mut from = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(from) {
        from -= 1;
    }
    let most = old.len().min(new.len()) - from;
    let mut same = old.bytes().rev().zip(new.bytes().rev()).take(most).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(old.len() - same) {
        same -= 1;
    }
    (from, old.len() - same, &new[from..new.len() - same])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changed_part_is_the_middle() {
        assert_eq!(changed_part("abc", "abXc"), (2, 2, "X"));
        assert_eq!(changed_part("abc", "ac"), (1, 2, ""));
        assert_eq!(changed_part("", "secret"), (0, 0, "secret"));
        assert_eq!(changed_part("old", "new!"), (0, 3, "new!"));
        assert_eq!(changed_part("aa", "aaa"), (2, 2, "a"));
        // whole characters: `é` and `è` share their first byte
        assert_eq!(changed_part("a\u{e9}", "a\u{e8}"), (1, 3, "\u{e8}"));
        assert_eq!(changed_part("\u{e9}b", "\u{e8}b"), (0, 2, "\u{e8}"));
    }
}
