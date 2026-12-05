//! The HTML preset's validity of form fields, as a browser keeps it: every
//! field of a page gets the `validity` property, so `:valid`, `:invalid`,
//! `:user-valid` and `:user-invalid` match as on the web.
//!
//! - The rules are HTML's ([`Ui::field_rule`]): `required`, `pattern` (the
//!   page's, and the one of `type="email"` and `type="url"`), `min`, `max`
//!   and `step`, `minlength` and `maxlength` (these two only once the user
//!   changed the text, as in a browser).
//! - `:invalid` and `:valid` follow the value at once, also while the user
//!   types. `:user-invalid` and `:user-valid` match once the user changed
//!   the field and left it (a text field), or changed it (a checkbox, a
//!   select, a number), or tried to submit its form; from then on they
//!   follow the value too.
//! - A submit of a form with a wrong field sends no submit action: the
//!   first wrong field gets the focus (unless the form has `novalidate`).
//! - Disabled and read-only fields are not checked (no state).
//! - With rf-app-kit's forms, `form` is theirs and they do all this.
//!
//! Cost: all fields are checked when the tree's structure changed; else
//! only the nodes that changed (`Tree::changed`), before they are styled.

use crate::validity::{Patterns, RuleInfo};
use crate::{NodeId, Ui, Value, atoms};
use rf_util::{FastMap, FastSet};

/// What the preset keeps of the validity of a page's fields.
#[derive(Default)]
pub(crate) struct Validity {
    /// The last value of each field: a change while it has the focus is
    /// the user's.
    values: FastMap<NodeId, Value>,
    /// Fields the user changed: `minlength` and `maxlength` count.
    edited: FastSet<NodeId>,
    /// Text fields the user changed that still have the focus: their
    /// state shows when the focus leaves (a browser's change event).
    pending: Vec<NodeId>,
    /// Fields whose state the user sees (`user-valid`, `user-invalid`).
    user: FastSet<NodeId>,
    patterns: Patterns,
    /// `Context::structure_version` at the last check of all fields.
    scanned: u64,
}

impl Ui {
    /// Before the style pass: the `validity` of the fields that changed
    /// (all of them after a change of the tree's structure), and of the
    /// text fields the user left.
    pub(crate) fn html_validity(&mut self) {
        let Some(h) = self.html.as_mut() else { return };
        if h.own_form.is_none() {
            return;
        }
        let mut v = std::mem::take(&mut h.validity);
        let version = self.ctx.structure_version();
        let mut nodes: Vec<NodeId> = if version != v.scanned {
            v.scanned = version;
            v.values.retain(|n, _| self.ctx.node(*n).is_some());
            v.edited.retain(|n| self.ctx.node(*n).is_some());
            v.user.retain(|n| self.ctx.node(*n).is_some());
            self.ctx.tree().iter().map(|n| n.id).filter(|&n| self.html_validated(n)).collect()
        } else {
            self.ctx.tree().changed().iter().copied().filter(|&n| self.html_validated(n)).collect()
        };
        // a text field the user changed and left: its state shows
        let mut k = 0;
        while k < v.pending.len() {
            let n = v.pending[k];
            if self.ctx.node(n).is_some() && self.focus_within(n) {
                k += 1;
                continue;
            }
            v.pending.swap_remove(k);
            if self.ctx.node(n).is_some() {
                v.user.insert(n);
                nodes.push(n);
            }
        }
        for n in nodes {
            self.html_check_field(&mut v, n);
        }
        if let Some(h) = self.html.as_mut() {
            h.validity = v;
        }
    }

    /// Is `n` a field of the page whose validity the preset keeps? (Not a
    /// part of a widget: a number-field's editor is not a field.)
    fn html_validated(&self, n: NodeId) -> bool {
        self.ctx.node(n).is_some_and(|x| x.host.is_null()) && self.html_field_value(n).is_some() && !self.is_type(n, self.ctx.intern("hidden-input"))
    }

    /// Is the focus at `n` or inside it?
    fn focus_within(&self, n: NodeId) -> bool {
        self.focused().is_some_and(|f| f == n || self.ctx.tree().is_ancestor(n, f))
    }

    /// The value of field `n` for its rules: a radio counts as checked
    /// when a radio of its group (the same `name` in the same form) is.
    fn html_rule_value(&self, n: NodeId) -> Option<Value> {
        let (_, value) = self.html_field_value(n)?;
        let radio = self.ctx.registry().find(atoms::RADIO).is_some_and(|r| self.ctx.node(n).is_some_and(|x| self.ctx.registry().is_a(x.ty, r)));
        if !radio || value == Value::Bool(true) {
            return Some(value);
        }
        let name = self.ctx.intern("name");
        let group = self.ctx.get_set(n, name).and_then(Value::as_str).filter(|s| !s.is_empty())?.to_string();
        let form = self.html_form_of(n);
        let checked = self.ctx.tree().iter().any(|x| {
            x.ty == self.ctx.node(n).map_or(x.ty, |m| m.ty) && x.get_set(name).and_then(Value::as_str) == Some(group.as_str()) && x.get_set(atoms::CHECKED) == Some(&Value::Bool(true)) && self.html_form_of(x.id) == form
        });
        Some(Value::Bool(checked))
    }

    /// The form `n` is in (any `form` type), if any.
    pub(crate) fn html_form_of(&self, n: NodeId) -> Option<NodeId> {
        let form = self.html.as_ref()?.form?;
        std::iter::successors(Some(n), |&a| self.ctx.node(a).and_then(|x| x.parent)).find(|&a| self.ctx.node(a).map(|x| x.ty) == Some(form))
    }

    /// Check field `n` and set its `validity`.
    fn html_check_field(&mut self, v: &mut Validity, n: NodeId) {
        let Some(value) = self.html_rule_value(n) else { return };
        let before = v.values.insert(n, value.clone());
        if before.is_some_and(|b| b != value) && self.focus_within(n) {
            // the user changed it: a text field shows its state when the
            // user leaves it, any other field at once
            v.edited.insert(n);
            if self.is_input(n) {
                if !v.pending.contains(&n) {
                    v.pending.push(n);
                }
            } else {
                v.user.insert(n);
            }
        }
        let on = |p| self.ctx.get_set(n, p) == Some(&Value::Bool(true));
        let barred = on(atoms::DISABLED) || (on(atoms::READONLY) && self.is_input(n));
        let state = if barred {
            Value::from("none")
        } else {
            let mut warnings = Vec::new();
            // (min, max and step are of numbers and dates: a text field of
            // another type has none, a widget has its own)
            let typed = self.ctx.get_set(n, self.ctx.intern("type")).and_then(Value::as_str).map(str::to_ascii_lowercase);
            let ranges = !self.is_input(n) || typed.is_some_and(|t| matches!(t.as_str(), "number" | "range" | "date" | "time" | "month" | "week" | "datetime-local"));
            let broken = self.field_rule(n, &value, RuleInfo { lengths: v.edited.contains(&n), ranges }, &mut v.patterns, &mut warnings);
            for w in warnings {
                self.frame.warn(format!("pattern of a field: {w}"));
            }
            Value::Atom(match (broken.is_some(), v.user.contains(&n)) {
                (false, false) => atoms::VALID,
                (false, true) => atoms::USER_VALID,
                (true, false) => atoms::INVALID,
                (true, true) => atoms::USER_INVALID,
            })
        };
        let now = self.ctx.get_set(n, atoms::VALIDITY).cloned();
        let same = match (&now, &state) {
            (Some(a), b) => a == b || (a.as_str() == Some("none") && b.as_str() == Some("none")),
            (None, b) => b.as_str() == Some("none"),
        };
        if !same {
            let _ = self.ctx.set(n, atoms::VALIDITY, state);
        }
    }

    /// A submit of `form`: every field shows its state. The first wrong
    /// field, if any (and the form has no `novalidate`): it gets the focus
    /// and the submit does not happen.
    pub(crate) fn html_validate_form(&mut self, form: NodeId) -> Option<NodeId> {
        let Some(h) = self.html.as_mut() else { return None };
        if h.own_form.is_none() {
            return None;
        }
        let mut v = std::mem::take(&mut h.validity);
        let fields: Vec<NodeId> = self.ctx.tree().iter().map(|n| n.id).filter(|&n| n != form && self.ctx.tree().is_ancestor(form, n) && self.html_validated(n)).collect();
        for &f in &fields {
            v.user.insert(f);
            v.pending.retain(|&p| p != f);
            self.html_check_field(&mut v, f);
        }
        if let Some(h) = self.html.as_mut() {
            h.validity = v;
        }
        if self.ctx.get_set(form, self.ctx.intern("novalidate")).is_some() {
            return None;
        }
        let bad = fields.into_iter().find(|&f| matches!(self.ctx.get_set(f, atoms::VALIDITY), Some(Value::Atom(a)) if *a == atoms::USER_INVALID))?;
        // a widget made of parts (a date-picker) gives the focus to its first part
        let target = if self.can_focus(bad) { bad } else { self.focus_order(Some(bad)).first().copied().unwrap_or(bad) };
        self.focus(Some(target));
        Some(bad)
    }

    /// A reset of `form`: its fields are untouched again.
    pub(crate) fn html_reset_validity(&mut self, form: NodeId) {
        let Some(h) = self.html.as_mut() else { return };
        let mut v = std::mem::take(&mut h.validity);
        let fields: Vec<NodeId> = self.ctx.tree().iter().map(|n| n.id).filter(|&n| self.ctx.tree().is_ancestor(form, n) && self.html_validated(n)).collect();
        for &f in &fields {
            v.user.remove(&f);
            v.edited.remove(&f);
            v.values.remove(&f);
            v.pending.retain(|&p| p != f);
            self.html_check_field(&mut v, f);
        }
        if let Some(h) = self.html.as_mut() {
            h.validity = v;
        }
    }
}
