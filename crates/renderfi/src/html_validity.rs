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
//!   first wrong field gets the focus (unless the form has `novalidate`),
//!   and a bubble under it (a `validation-bubble` node at the end of the
//!   root, in the top layer) says what is wrong, in the words of
//!   Chromium's messages ("Please fill out this field."). The bubble goes
//!   when the field changes, loses the focus, or after 5 seconds. The
//!   skin's popup colors style it (`--rf-popup`, `--rf-line`, `--rf-fg`);
//!   a page styles it with `validation-bubble { ... }`. A language table
//!   may give the messages (`rf.validity.required` ..., see `html_message`).
//! - The app may set a message of its own on a field
//!   ([`Ui::set_custom_validity`], the web's `setCustomValidity`): the
//!   field is wrong until the app sets an empty message, whatever its
//!   value, and the bubble shows that message. A reset of the form keeps
//!   it, as in a browser.
//! - Disabled and read-only fields are not checked (no state).
//! - With rf-app-kit's forms, `form` is theirs and they do all this.
//!
//! Cost: the nodes that changed (`Tree::changed`, new nodes among them),
//! before they are styled. After a change of the tree's structure also
//! the fields below a node that moved (its form may be another one) and
//! the radios (a group may be another one). Never all nodes of the page.

use crate::validity::{CustomValidity, FieldRule, Patterns, RuleInfo};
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
    /// The app's messages (`Ui::set_custom_validity`).
    custom: FastMap<NodeId, String>,
    patterns: Patterns,
    /// `Context::structure_version` at the last check of all fields.
    scanned: u64,
    /// By type id: a node of the type may be a field (an input, or a
    /// widget with a value). Index 0 is no type; made again for new types.
    field_types: Vec<bool>,
    /// The bubble with the message of the field that stopped a submit.
    bubble: Option<Bubble>,
}

/// The validation bubble that is shown (see the module docs).
struct Bubble {
    node: NodeId,
    field: NodeId,
    /// The field's value when the bubble came: a change hides it.
    value: Option<Value>,
    /// When it goes by itself (`Ui::now`).
    until: f64,
    /// Where it was put last (left, top), in window pixels.
    at: Option<(f32, f32)>,
}

/// How long the bubble stays, in seconds.
const BUBBLE_TIME: f64 = 5.0;
/// The gap between the field and the bubble below it.
const BUBBLE_GAP: f32 = 4.0;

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
        // (the types that may be fields: a node of another type is passed
        // over at once; the list follows new types)
        let registry = self.ctx.registry();
        if v.field_types.len() != registry.len() + 1 {
            const FIELDS: &[&str] = &["checkbox", "toggle", "radio", "select", "slider", "number-field", "date-picker", "time-picker", "color-picker", "combo-box", "hidden-input", "file-input"];
            let input = registry.find(atoms::INPUT);
            let fields: Vec<rf_core::TypeId> = FIELDS.iter().filter_map(|f| self.ctx.lookup_atom(f).and_then(|a| registry.find(a))).collect();
            v.field_types = std::iter::once(false).chain(registry.ids().map(|t| fields.contains(&t) || input.is_some_and(|i| registry.is_a(t, i)))).collect();
        }
        let maybe = |v: &Validity, n: NodeId| self.ctx.node(n).is_some_and(|x| v.field_types.get(x.ty.0 as usize).copied().unwrap_or(true));
        let mut nodes: Vec<NodeId> = self.ctx.tree().changed().iter().copied().filter(|&n| maybe(&v, n) && self.html_validated(n)).collect();
        if version != v.scanned {
            // a change of the structure: what came is in `changed`; what
            // moved (with all below it) may be in another form now, and
            // a radio's group may have changed. Not the whole page: a
            // feed that gets new rows costs its rows.
            v.scanned = version;
            v.values.retain(|n, _| self.ctx.node(*n).is_some());
            v.edited.retain(|n| self.ctx.node(*n).is_some());
            v.user.retain(|n| self.ctx.node(*n).is_some());
            v.custom.retain(|n, _| self.ctx.node(*n).is_some());
            let tree = self.ctx.tree();
            let mut stack: Vec<NodeId> = tree.detached().iter().copied().filter(|&n| tree.get(n).is_some_and(|x| x.parent.is_some())).collect();
            while let Some(n) = stack.pop() {
                if let Some(x) = tree.get(n) {
                    stack.extend(x.children.iter().copied());
                    if maybe(&v, n) && self.html_validated(n) {
                        nodes.push(n);
                    }
                }
            }
            nodes.extend(v.values.keys().copied().filter(|&n| self.is_type(n, atoms::RADIO)));
            rf_util::sort::sort(&mut nodes);
            nodes.dedup();
        }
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
            let broken = self.html_broken(v, n, &value);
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

    /// The first rule of field `n` that `value` breaks (a pattern that does
    /// not compile: a warning).
    fn html_broken(&mut self, v: &mut Validity, n: NodeId, value: &Value) -> Option<FieldRule> {
        // (the app's message comes first, as the web's customError)
        if let Some(m) = v.custom.get(&n) {
            return Some(FieldRule::Custom(m.clone()));
        }
        let mut warnings = Vec::new();
        // (min, max and step are of numbers and dates: a text field of
        // another type has none, a widget has its own)
        let typed = self.ctx.get_set(n, self.ctx.intern("type")).and_then(Value::as_str).map(str::to_ascii_lowercase);
        let ranges = !self.is_input(n) || typed.is_some_and(|t| matches!(t.as_str(), "number" | "range" | "date" | "time" | "month" | "week" | "datetime-local"));
        let broken = self.field_rule(n, value, RuleInfo { lengths: v.edited.contains(&n), ranges }, &mut v.patterns, &mut warnings);
        for w in warnings {
            self.frame.warn(format!("pattern of a field: {w}"));
        }
        broken
    }

    /// Set or clear the app's own validity message on field `node`, as
    /// the web's `setCustomValidity` (see the module docs): a message
    /// that is not empty makes the field wrong (`:invalid`, and
    /// `:user-invalid` once the user changed it or tried to submit), stops
    /// a submit of its form at it, and is the text of its bubble. An
    /// empty message clears it. A field of the HTML preset only (an
    /// `input`, `textarea`, `select` or a widget made of one, in a page
    /// with the preset): false for any other node.
    pub fn set_custom_validity(&mut self, node: NodeId, info: &CustomValidity) -> bool {
        if !self.html_preset() || self.html.as_ref().and_then(|h| h.own_form).is_none() || !self.html_validated(node) {
            return false;
        }
        let Some(h) = self.html.as_mut() else { return false };
        let mut v = std::mem::take(&mut h.validity);
        if info.message.is_empty() {
            v.custom.remove(&node);
        } else {
            v.custom.insert(node, info.message.to_string());
        }
        self.html_check_field(&mut v, node);
        if let Some(h) = self.html.as_mut() {
            h.validity = v;
        }
        true
    }

    /// The app's validity message on field `node` (see
    /// [`Ui::set_custom_validity`]); empty when it has none.
    pub fn custom_validity(&self, node: NodeId) -> &str {
        self.html.as_ref().and_then(|h| h.validity.custom.get(&node)).map_or("", String::as_str)
    }

    /// A submit of `form`: every field shows its state. The first wrong
    /// field, if any (and the form has no `novalidate`): it gets the focus
    /// and a bubble with its message, and the submit does not happen.
    pub(crate) fn html_validate_form(&mut self, form: NodeId) -> Option<NodeId> {
        let h = self.html.as_mut()?;
        h.own_form?;
        let mut v = std::mem::take(&mut h.validity);
        let fields: Vec<NodeId> = self.ctx.tree().iter().map(|n| n.id).filter(|&n| n != form && self.ctx.tree().is_ancestor(form, n) && self.html_validated(n)).collect();
        for &f in &fields {
            v.user.insert(f);
            v.pending.retain(|&p| p != f);
            self.html_check_field(&mut v, f);
        }
        let novalidate = self.ctx.get_set(form, self.ctx.intern("novalidate")).is_some();
        let bad = fields.into_iter().find(|&f| matches!(self.ctx.get_set(f, atoms::VALIDITY), Some(Value::Atom(a)) if *a == atoms::USER_INVALID)).filter(|_| !novalidate);
        if let Some(bad) = bad {
            // a widget made of parts (a date-picker) gives the focus to its first part
            let target = if self.can_focus(bad) { bad } else { self.focus_order(Some(bad)).first().copied().unwrap_or(bad) };
            self.focus(Some(target));
            let value = self.html_rule_value(bad).unwrap_or(Value::Null);
            if let Some(rule) = self.html_broken(&mut v, bad, &value) {
                let text = self.html_message(bad, &rule, &value);
                self.html_show_bubble(&mut v, bad, text);
            }
        }
        if let Some(h) = self.html.as_mut() {
            h.validity = v;
        }
        bad
    }

    /// The message of `rule` for field `n` with `value`, as Chromium words
    /// it. A language table may give it: the key is `rf.validity.` and the
    /// rule's name; `{min}`, `{max}`, `{length}`, `{value}`, `{symbol}`,
    /// `{low}` and `{high}` in its text are put in.
    fn html_message(&self, n: NodeId, rule: &FieldRule, value: &Value) -> String {
        if let FieldRule::Custom(m) = rule {
            return m.clone();
        }
        let text = value.as_str().unwrap_or("").trim().to_string();
        let len = text.chars().count().to_string();
        let is = |t: &str| self.is_type(n, self.ctx.intern(t));
        let num = |name: &str| self.ctx.get_set(n, self.ctx.intern(name)).and_then(|v| match v {
            Value::String(s) => s.trim().parse::<f64>().ok(),
            Value::Float(f) => Some(*f),
            Value::Int(i) => Some(*i as f64),
            _ => None,
        });
        let mut args: Vec<(&str, String)> = Vec::new();
        let (key, english) = match rule {
            FieldRule::Required if is("checkbox") || is("toggle") => ("required-check", "Please check this box if you want to proceed."),
            FieldRule::Required if is("radio") => ("required-radio", "Please select one of these options."),
            FieldRule::Required if is("select") => ("required-select", "Please select an item in the list."),
            FieldRule::Required if is("file-input") => ("required-file", "Please select a file."),
            FieldRule::Required => ("required", "Please fill out this field."),
            FieldRule::Email => {
                use crate::validity::EmailProblem as P;
                args.push(("value", text.clone()));
                let domain = text.split_once('@').map_or("", |d| d.1).to_string();
                match crate::validity::email_problem(&text) {
                    Some(P::NoAt) => ("email-at", "Please include an '@' in the email address. '{value}' is missing an '@'."),
                    Some(P::NoLocal) => ("email-before", "Please enter a part followed by '@'. '{value}' is incomplete."),
                    Some(P::NoDomain) => ("email-after", "Please enter a part following '@'. '{value}' is incomplete."),
                    Some(P::LocalSymbol(c)) => {
                        args.push(("symbol", c.to_string()));
                        ("email-symbol-before", "A part followed by '@' should not contain the symbol '{symbol}'.")
                    }
                    Some(P::DomainSymbol(c)) => {
                        args.push(("symbol", c.to_string()));
                        ("email-symbol-after", "A part following '@' should not contain the symbol '{symbol}'.")
                    }
                    Some(P::Wrong('.')) => {
                        args = vec![("value", domain)];
                        ("email-dot", "'.' is used at a wrong position in '{value}'.")
                    }
                    _ => ("email", "Please enter an email address."),
                }
            }
            FieldRule::Url => ("url", "Please enter a URL."),
            FieldRule::Pattern => ("pattern", "Please match the requested format."),
            FieldRule::MinLength(min) => {
                args.extend([("min", min.to_string()), ("length", len)]);
                ("min-length", "Please lengthen this text to {min} characters or more (you are currently using {length} characters).")
            }
            FieldRule::MaxLength(max) => {
                args.extend([("max", max.to_string()), ("length", len)]);
                ("max-length", "Please shorten this text to {max} characters or less (you are currently using {length} characters).")
            }
            FieldRule::Number => ("number", "Please enter a number."),
            FieldRule::Min(min) => {
                args.push(("min", min.to_string()));
                ("min", "Value must be greater than or equal to {min}.")
            }
            FieldRule::Max(max) => {
                args.push(("max", max.to_string()));
                ("max", "Value must be less than or equal to {max}.")
            }
            FieldRule::Step(step) => {
                // the valid values on both sides of the value
                let base = num("min").unwrap_or(0.0);
                let x = self.locale().parse_number(&text).or_else(|| text.parse::<f64>().ok()).unwrap_or(base);
                let low = base + ((x - base) / step).floor() * step;
                let high = low + step;
                args.extend([("low", low.to_string()), ("high", high.to_string())]);
                if num("max").is_some_and(|m| high > m) {
                    ("step-one", "Please enter a valid value. The nearest valid value is {low}.")
                } else {
                    ("step", "Please enter a valid value. The two nearest valid values are {low} and {high}.")
                }
            }
            FieldRule::Date => ("date", "Please enter a valid value."),
            FieldRule::DateMin(min) => {
                args.push(("min", min.to_string()));
                ("date-min", "Value must be {min} or later.")
            }
            FieldRule::DateMax(max) => {
                args.push(("max", max.to_string()));
                ("date-max", "Value must be {max} or earlier.")
            }
            FieldRule::Custom(_) => return String::new(),
        };
        let mut out = self.translate(&format!("rf.validity.{key}")).unwrap_or(english).to_string();
        for (name, value) in args {
            out = out.replace(&format!("{{{name}}}"), &value);
        }
        // (a pattern's field may say what it wants in its title: the
        // bubble shows it on a line of its own, as a browser does)
        if *rule == FieldRule::Pattern
            && let Some(title) = self.ctx.get_set(n, self.ctx.intern("title")).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty())
        {
            out.push('\n');
            out.push_str(title);
        }
        out
    }

    /// Show the bubble with `text` under `field` (the one shown before goes).
    fn html_show_bubble(&mut self, v: &mut Validity, field: NodeId, text: String) {
        self.html_hide_bubble(v);
        let Some(root) = self.ctx.root() else { return };
        let Ok(node) = self.ctx.create("validation-bubble") else { return };
        let _ = self.ctx.set(node, atoms::TEXT, text);
        if self.ctx.append_child(root, node).is_err() {
            let _ = self.ctx.destroy(node);
            return;
        }
        let value = self.html_rule_value(field);
        v.bubble = Some(Bubble { node, field, value, until: self.now() + BUBBLE_TIME, at: None });
    }

    fn html_hide_bubble(&mut self, v: &mut Validity) {
        if let Some(b) = v.bubble.take()
            && self.ctx.node(b.node).is_some()
        {
            let _ = self.ctx.destroy(b.node);
        }
    }

    /// After an update: the bubble goes when its field changed, lost the
    /// focus or is gone, or its time is over; else it follows the field.
    /// True when something changed.
    pub(crate) fn html_bubble_sync(&mut self) -> bool {
        let Some(h) = self.html.as_mut() else { return false };
        if h.validity.bubble.is_none() {
            return false;
        }
        let mut v = std::mem::take(&mut h.validity);
        let changed = self.html_bubble_follow(&mut v);
        if let Some(h) = self.html.as_mut() {
            h.validity = v;
        }
        changed
    }

    fn html_bubble_follow(&mut self, v: &mut Validity) -> bool {
        let Some(b) = v.bubble.as_ref() else { return false };
        let (node, field) = (b.node, b.field);
        let gone = self.ctx.node(node).is_none() || self.ctx.node(field).is_none();
        if gone || !self.focus_within(field) || self.html_rule_value(field) != b.value || self.now() >= b.until {
            self.html_hide_bubble(v);
            return true;
        }
        // under the field, inside the window (above the field when there
        // is no room below)
        let (Some(f), Some(l)) = (self.screen_rect(field), self.layout(node)) else { return false };
        let (w, h) = (l.rect.width, l.rect.height);
        let (vw, vh) = self.viewport();
        let x = f.x.min(vw - w).max(0.0);
        let below = f.y + f.height + BUBBLE_GAP;
        let y = if below + h > vh && f.y - BUBBLE_GAP - h >= 0.0 { f.y - BUBBLE_GAP - h } else { below };
        let at = Some((x.round(), y.round()));
        if v.bubble.as_ref().is_some_and(|b| b.at == at) {
            return false;
        }
        let _ = self.set_declaration(node, "left", &format!("{}px", x.round()));
        let _ = self.set_declaration(node, "top", &format!("{}px", y.round()));
        if let Some(b) = v.bubble.as_mut() {
            b.at = at;
        }
        true
    }

    /// Seconds until the bubble goes by itself (for the app's next frame).
    pub(crate) fn html_wait(&self) -> Option<f64> {
        let b = self.html.as_ref()?.validity.bubble.as_ref()?;
        Some((b.until - self.now()).max(0.0))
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
