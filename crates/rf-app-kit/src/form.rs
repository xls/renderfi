//! Form validation: rules in the markup, state for CSS, error messages
//! from the language table, and a submit action only when all is right.
//!
//! ```text
//! <form id="signup" on-submit="signup">
//!   <input id="email" required pattern="[^@ ]+@[^@ ]+\.[a-z]+"/>
//!   <field-error for="email"/>
//!   <input id="age" min="18" max="130"/>
//!   <field-error for="age"/>
//!   <select id="plan" required>...</select>
//!   <checkbox id="terms" required>I agree</checkbox>
//!   <button on-click="form:submit">Sign up</button>
//! </form>
//! ```
//!
//! **Rules.** `input` (and `textarea`): `required`, `min-length`,
//! `max-length`, `pattern` (see [`crate::pattern`]), `min`, `max` and `step` (the
//! text must be a number), `validate` (names of validators the app
//! registered with [`Forms::add_validator`], separated by spaces).
//! `select`, `combo-box`, `radio-group`, `time-picker` and
//! `checkbox`/`toggle`: `required` (a value is chosen, the box is checked)
//! and `validate`. `date-picker`: `required`, `validate`, and its `min`
//! and `max` (dates: the picker keeps typed and chosen dates inside them,
//! but code can set any value). `min`/`max` that are dates work on an
//! `input` too. `number-field`: `validate` (its `min` and `max` already
//! hold, it clamps). An empty, optional field skips the other rules.
//!
//! **State.** Every field in a form gets the `validity` property:
//! `valid`, `invalid`, or `user-invalid` once the user changed it (or
//! tried to submit). CSS: `input:invalid`, `input:user-invalid`,
//! `input:valid`. Style `:user-invalid`, so an untouched form shows no red.
//!
//! **Messages.** A `field-error` with `for="<field id>"` shows the first
//! broken rule's message while the field is `user-invalid` (it is hidden
//! otherwise). The text comes from the language table: `validation.required`,
//! `validation.min-length` (`{min}`), `validation.max-length` (`{max}`),
//! `validation.pattern`, `validation.number`, `validation.min` (`{min}`),
//! `validation.max` (`{max}`), `validation.step` (`{step}`), `validation.date`, `validation.date-min`
//! (`{min:date}`), `validation.date-max` (`{max:date}`), with English
//! texts when the key is missing.
//! `message-key` on the `field-error` replaces the key for every rule.
//! The field's `described-by` names the error, so screen readers read it.
//!
//! **Submit.** An action named [`SUBMIT`] (`form:submit`) from a node in a
//! form, such as `<button on-click="form:submit">`, and Enter in its
//! inputs, validates every field. If one is wrong, all fields show their
//! state and the first wrong one gets the focus; otherwise the form's
//! `on-submit` action goes to the app (event "submit", node: the form,
//! payload: the form's data URL-encoded, see `Ui::form_data`). An HTML page
//! (the HTML preset of renderfi) sends these from its submit buttons, and
//! `form:reset` from its reset buttons: the fields get their first values
//! back, and the form's `on-reset` action goes to the app. The messages are
//! readable with [`Forms::error`].
//!
//! **Use.** [`register`] the types, then pass the actions through
//! [`Forms::filter`] and call [`Forms::frame`] after each update.
//!
//! **Cost.** Forms and fields are found again only when the tree's
//! structure changed (`Context::structure_version`: nodes added, removed
//! or moved); a changed value only checks that field. So an `id` or a
//! `for` changed by code (not by new markup) is seen at the next
//! structure change or [`Forms::validate`].

use crate::pattern::Pattern;
use renderfi::locale::{Date, fill};
use renderfi::{Action, Atom, Error, Kind, NodeId, PropDesc, TypeId, Ui, Value, atoms};
use std::collections::HashMap;

/// The action that submits the form a node is in.
pub const SUBMIT: &str = renderfi::FORM_SUBMIT;

/// Register `form` and `field-error`. Call it once, before loading markup
/// that uses them (after `Widgets::install` if you use widgets).
pub fn register(ui: &mut Ui) -> Result<(), Error> {
    let s = |name: &str, doc: &str| PropDesc::new(name, Kind::String, "").with_doc(doc);
    let ctx = ui.context_mut();
    ctx.add_type(
        "form",
        "box",
        "A group of fields that is validated together. form:submit actions inside it send its on-submit action when every field is right.",
        &[("flex-direction", Value::from("column"))],
        vec![
            s("on-submit", "Action name sent (event 'submit', payload: the form's data URL-encoded) when the form is submitted and every field is right."),
            s("on-reset", "Action name sent (event 'reset') after a form:reset action gave the fields their first values back."),
        ],
    )?;
    ctx.add_type(
        "field-error",
        "text",
        "The error message of a field in a form. Shown while the field is user-invalid; hidden otherwise.",
        &[],
        vec![s("for", "id of the field it belongs to."), s("message-key", "Language key used for every rule instead of validation.<rule>.")],
    )?;
    Ok(())
}

/// Why a field is wrong: a language key, its placeholder values, and the
/// English text for languages without the key.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    /// "validation.required", ...
    pub key: String,
    /// `text-args` for the key: "min=3".
    pub args: String,
    /// The English text; placeholders are filled like a translation's
    /// (`Use at least {min} characters.`).
    pub text: String,
}

impl Message {
    pub fn new(key: impl Into<String>, args: impl Into<String>, text: impl Into<String>) -> Message {
        Message { key: key.into(), args: args.into(), text: text.into() }
    }

    /// The text in the UI's language (its translation of `key`, else `text`),
    /// placeholders filled.
    pub fn shown(&self, ui: &Ui) -> String {
        let template = ui.translate(&self.key).unwrap_or(&self.text);
        fill(template, &self.args, &ui.locale()).into_owned()
    }
}

/// A validator the app registers by name: the field's value (an input's
/// text as a string, a number-field's number, a checkbox's bool) in, a
/// message out when it is wrong.
pub type Validator = Box<dyn Fn(&Value) -> Option<Message>>;

/// One field of a form.
struct Field {
    node: NodeId,
    /// The value property and its last value.
    prop: Atom,
    last: Value,
    first: Value,
    /// The user changed it, or a submit was tried.
    touched: bool,
    error: Option<Message>,
    /// Its `field-error`, if any.
    message: Option<NodeId>,
    /// What was last written to the node (validity, message), to skip
    /// writing the same again.
    shown: Option<(Atom, Option<Message>)>,
}

struct FormState {
    node: NodeId,
    fields: Vec<Field>,
}

/// Type ids and property names, looked up once.
struct Names {
    form: TypeId,
    field_error: TypeId,
    input: TypeId,
    value: Atom,
    required: Atom,
    validate: Atom,
    for_: Atom,
    message_key: Atom,
}

/// The forms of a UI and their fields' state. See the [module docs](self).
pub struct Forms {
    n: Option<Names>,
    validators: HashMap<String, Validator>,
    patterns: HashMap<String, Result<Pattern, String>>,
    forms: Vec<FormState>,
    /// `structure_version` and `paint_version` at the last scan and check.
    scanned: u64,
    checked: u64,
    lang: Option<String>,
    warnings: Vec<String>,
}

impl Default for Forms {
    fn default() -> Self {
        Forms::new()
    }
}

impl Forms {
    pub fn new() -> Forms {
        Forms { n: None, validators: HashMap::new(), patterns: HashMap::new(), forms: Vec::new(), scanned: u64::MAX, checked: u64::MAX, lang: None, warnings: Vec::new() }
    }

    /// Register a validator for `validate="name"`.
    pub fn add_validator(&mut self, name: &str, f: impl Fn(&Value) -> Option<Message> + 'static) {
        self.validators.insert(name.to_string(), Box::new(f));
        self.checked = u64::MAX; // check again with it
    }

    /// Problems found in the markup (a bad pattern, an unknown validator).
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    // ---- the app loop ---------------------------------------------------------

    /// Handle the [`SUBMIT`] actions and pass the others on. A submit of a
    /// valid form becomes the form's `on-submit` action.
    pub fn filter(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        let mut out = Vec::with_capacity(actions.len());
        for a in actions {
            if &*a.name == renderfi::FORM_RESET {
                // a reset button of an HTML page: the fields get their first values back
                let Some(form) = self.form_of(ui, a.node) else { continue };
                self.put_back(ui, form);
                if let Some(Value::String(name)) = ui.context().get_set(form, ui.context().intern("on-reset")).cloned().filter(|v| v.as_str().is_some_and(|s| !s.is_empty())) {
                    out.push(Action { name, event: "reset", node: form, target: a.node, ..Default::default() });
                }
                continue;
            }
            if &*a.name != SUBMIT {
                out.push(a);
                continue;
            }
            let Some(form) = self.form_of(ui, a.node) else { continue };
            if let Some(mut submit) = self.submit(ui, form) {
                submit.target = a.node;
                out.push(submit);
            }
        }
        out
    }

    /// Give every field of `form` the value it had when it was found (or
    /// at the last [`Forms::reset`]), and count them as untouched.
    pub fn put_back(&mut self, ui: &mut Ui, form: NodeId) {
        if let Some(f) = self.forms.iter().position(|s| s.node == form) {
            for x in &self.forms[f].fields {
                let _ = ui.set(x.node, x.prop, x.first.clone());
            }
            self.reset(ui, form);
        }
    }

    /// Call once per frame after `Ui::update`: finds forms and fields, checks
    /// changed fields, and shows their state. Returns true if it changed
    /// the UI (draw another frame).
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        if self.n.is_none() {
            self.n = names(ui);
        }
        if self.n.is_none() {
            return false;
        }
        let before = ui.context().paint_version();
        // nodes added, removed or moved: find the forms and fields again.
        // A changed value is not a new structure; the check below sees it.
        if ui.context().structure_version() != self.scanned {
            self.scan(ui);
        }
        if ui.language() != self.lang.as_deref() {
            // messages are written again: numbers in them change (0.5, 0,5)
            self.lang = ui.language().map(str::to_string);
            for x in self.forms.iter_mut().flat_map(|s| &mut s.fields) {
                x.shown = None;
            }
            self.checked = u64::MAX;
        }
        if before != self.checked {
            for f in 0..self.forms.len() {
                for i in 0..self.forms[f].fields.len() {
                    self.check(ui, f, i, false);
                }
            }
        }
        self.checked = ui.context().paint_version();
        self.checked != before
    }

    /// Check every field of `form` now and show all their states (as a
    /// submit does). True if all are right.
    pub fn validate(&mut self, ui: &mut Ui, form: NodeId) -> bool {
        if self.n.is_none() {
            self.n = names(ui);
        }
        self.scan(ui);
        let Some(f) = self.forms.iter().position(|s| s.node == form) else { return true };
        for i in 0..self.forms[f].fields.len() {
            self.forms[f].fields[i].touched = true;
            self.check(ui, f, i, true);
        }
        self.checked = ui.context().paint_version();
        self.forms[f].fields.iter().all(|x| x.error.is_none())
    }

    /// Submit `form`: validate it; when it is right, the form's `on-submit`
    /// action; otherwise the focus goes to the first wrong field and None.
    pub fn submit(&mut self, ui: &mut Ui, form: NodeId) -> Option<Action> {
        if !self.validate(ui, form) {
            let first = self.forms.iter().find(|s| s.node == form).and_then(|s| s.fields.iter().find(|x| x.error.is_some())).map(|x| x.node);
            // a widget made of parts (a date-picker) gives the focus to its first part
            let target = first.map(|f| if ui.can_focus(f) { f } else { ui.focus_order(Some(f)).first().copied().unwrap_or(f) });
            ui.focus(target);
            return None;
        }
        let name = match ui.context().get_set(form, ui.context().intern("on-submit")) {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            _ => return None,
        };
        // the payload: the form's data, URL-encoded (`Ui::form_data` has the pairs)
        let payload = Value::from(renderfi::encode_form_data(&ui.form_data(form)));
        Some(Action { name, event: "submit", node: form, target: form, payload, ..Default::default() })
    }

    /// The message of a field that is wrong (checked at the last frame).
    pub fn error(&self, field: NodeId) -> Option<&Message> {
        self.field(field).and_then(|x| x.error.as_ref())
    }

    /// True if every field of the form was right at the last check.
    pub fn is_valid(&self, form: NodeId) -> bool {
        self.forms.iter().find(|s| s.node == form).is_none_or(|s| s.fields.iter().all(|x| x.error.is_none()))
    }

    /// Forget what the user did: fields count as untouched again (after a
    /// successful submit that clears the form, for example).
    pub fn reset(&mut self, ui: &mut Ui, form: NodeId) {
        if let Some(f) = self.forms.iter().position(|s| s.node == form) {
            for i in 0..self.forms[f].fields.len() {
                let x = &mut self.forms[f].fields[i];
                x.touched = false;
                x.first = ui.get(x.node, x.prop).unwrap_or(Value::Null);
                self.check(ui, f, i, true);
            }
        }
    }

    // ---- inside -----------------------------------------------------------------

    fn field(&self, node: NodeId) -> Option<&Field> {
        self.forms.iter().flat_map(|s| &s.fields).find(|x| x.node == node)
    }

    fn form_of(&self, ui: &Ui, node: NodeId) -> Option<NodeId> {
        let n = self.n.as_ref()?;
        let ctx = ui.context();
        std::iter::successors(Some(node), |&x| ctx.node(x)?.parent).find(|&x| ctx.node(x).is_some_and(|k| k.ty == n.form))
    }

    /// Find the forms, their fields and their error elements. Fields keep
    /// their state.
    fn scan(&mut self, ui: &mut Ui) {
        let Some(n) = &self.n else { return };
        let ctx = ui.context();
        let reg = ctx.registry();
        let form_nodes: Vec<NodeId> = ctx.tree().iter().filter(|x| x.ty == n.form).map(|x| x.id).collect();
        let mut old: HashMap<NodeId, Field> = self.forms.drain(..).flat_map(|s| s.fields).map(|x| (x.node, x)).collect();
        let mut submit_on_enter = Vec::new();
        let mut lost = Vec::new();
        for form in form_nodes {
            let mut fields = Vec::new();
            let mut errors: Vec<(String, NodeId)> = Vec::new();
            let mut stack = vec![form];
            while let Some(id) = stack.pop() {
                let Some(node) = ctx.node(id) else { continue };
                let info = ctx.type_info(id);
                let is_field = id != form && info.is_some_and(|t| t.property(n.required).is_some() || t.property(n.validate).is_some());
                if node.ty == n.field_error {
                    if let Some(Value::String(f)) = ctx.get_set(id, n.for_) {
                        errors.push((f.to_string(), id));
                    }
                } else if is_field {
                    let is_input = reg.is_a(node.ty, n.input);
                    let prop = if is_input {
                        atoms::TEXT
                    } else if info.is_some_and(|t| t.property(n.value).is_some()) {
                        n.value
                    } else {
                        atoms::CHECKED
                    };
                    let field = old.remove(&id).unwrap_or_else(|| {
                        let v = ui.get(id, prop).unwrap_or(Value::Null);
                        Field { node: id, prop, last: v.clone(), first: v, touched: false, error: None, message: None, shown: None }
                    });
                    if is_input && ctx.get_set(id, atoms::ON_SUBMIT).is_none() {
                        submit_on_enter.push(id);
                    }
                    fields.push(field);
                    continue; // a field's parts are not fields
                }
                stack.extend(node.children.iter().rev().copied());
            }
            for x in &mut fields {
                let id = ctx.get_set(x.node, atoms::ID).and_then(Value::as_str).unwrap_or("");
                x.message = errors.iter().find(|e| !id.is_empty() && e.0 == id).map(|e| e.1);
            }
            for (name, e) in errors {
                if !fields.iter().any(|x| x.message == Some(e)) {
                    lost.push((name, e));
                }
            }
            self.forms.push(FormState { node: form, fields });
        }
        // Enter in an input of a form submits it
        for id in submit_on_enter {
            let _ = ui.set(id, atoms::ON_SUBMIT, SUBMIT);
        }
        // an error element without its field says nothing
        for (name, e) in lost {
            let _ = ui.set(e, atoms::DISPLAY, "none");
            let w = format!("<field-error for=\"{name}\">: no field with that id in its form");
            if !self.warnings.contains(&w) {
                self.warnings.push(w);
            }
        }
        self.scanned = ui.context().structure_version();
    }

    /// Check field `i` of form `f` if its value changed (or `force`), and show its state.
    fn check(&mut self, ui: &mut Ui, f: usize, i: usize, force: bool) {
        let (node, prop) = {
            let x = &self.forms[f].fields[i];
            (x.node, x.prop)
        };
        let Ok(now) = ui.get(node, prop) else { return };
        let x = &mut self.forms[f].fields[i];
        let changed = now != x.last;
        if changed {
            x.last = now.clone();
            if now != x.first {
                x.touched = true;
            }
        }
        if changed || force || x.shown.is_none() {
            let error = self.rules(ui, node, &now);
            self.forms[f].fields[i].error = error;
        }
        self.show(ui, f, i);
    }

    /// The first broken rule of a field with this value.
    fn rules(&mut self, ui: &Ui, node: NodeId, value: &Value) -> Option<Message> {
        let ctx = ui.context();
        let get = |name: &str| ctx.get_set(node, ctx.intern(name)).cloned();
        let empty = match value {
            Value::String(s) => s.is_empty(),
            Value::Bool(b) => !b,
            Value::Null => true,
            _ => false,
        };
        if empty {
            let required = matches!(get("required"), Some(Value::Bool(true)));
            return required.then(|| Message::new("validation.required", "", "Fill in this field."));
        }
        if let Value::String(text) = value {
            let len = text.chars().count();
            let int = |name| match get(name) {
                Some(Value::Int(n)) if n > 0 => Some(n as usize),
                _ => None,
            };
            if let Some(min) = int("min-length").filter(|&m| len < m) {
                return Some(Message::new("validation.min-length", format!("min={min}"), "Use at least {min} characters."));
            }
            if let Some(max) = int("max-length").filter(|&m| len > m) {
                return Some(Message::new("validation.max-length", format!("max={max}"), "Use at most {max} characters."));
            }
            if let Some(Value::String(p)) = get("pattern").filter(|p| p.as_str().is_some_and(|s| !s.is_empty())) {
                let compiled = self.patterns.entry(p.to_string()).or_insert_with(|| Pattern::new(&p).map_err(|e| e.to_string()));
                match compiled {
                    Ok(pat) if !pat.matches(text) => return Some(Message::new("validation.pattern", "", "Use the format asked for.")),
                    Ok(_) => {}
                    Err(e) => {
                        let w = format!("{}: {e}", describe(ui, node));
                        if !self.warnings.contains(&w) {
                            self.warnings.push(w);
                        }
                    }
                }
            }
        }
        // min and max as dates (date-picker, or an input for dates)
        if let Some(m) = date_range(value, get("min"), get("max")) {
            return m;
        }
        // min and max: numbers given as text (input) or numbers (number-field)
        let bound = |name| match get(name) {
            Some(Value::String(s)) if !s.trim().is_empty() => s.trim().parse::<f64>().ok(),
            Some(Value::Float(v)) => Some(v),
            Some(Value::Int(v)) => Some(v as f64),
            _ => None,
        };
        let (min, max) = (bound("min"), bound("max"));
        // (`step` of a text field: "any" or empty is no step)
        let step = match get("step") {
            Some(Value::String(s)) => s.trim().parse::<f64>().ok().filter(|&s| s > 0.0),
            _ => None,
        };
        if min.is_some() || max.is_some() || step.is_some() {
            let number = match value {
                Value::String(s) => ui.locale().parse_number(s).or_else(|| s.trim().parse::<f64>().ok()),
                Value::Float(v) => Some(*v),
                Value::Int(v) => Some(*v as f64),
                _ => None,
            };
            let Some(number) = number else { return Some(Message::new("validation.number", "", "Enter a number.")) };
            if let Some(min) = min.filter(|&m| number < m) {
                return Some(Message::new("validation.min", format!("min={min}"), "Enter {min:number} or more."));
            }
            if let Some(max) = max.filter(|&m| number > m) {
                return Some(Message::new("validation.max", format!("max={max}"), "Enter {max:number} or less."));
            }
            // a whole number of steps from min (or 0)
            if let Some(step) = step {
                let k = (number - min.unwrap_or(0.0)) / step;
                if (k - k.round()).abs() > 1e-9 * k.abs().max(1.0) {
                    return Some(Message::new("validation.step", format!("step={step}"), "Enter a value in steps of {step:number}."));
                }
            }
        }
        if let Some(Value::String(names)) = get("validate") {
            for name in names.split_whitespace() {
                match self.validators.get(name) {
                    Some(v) => {
                        if let Some(m) = v(value) {
                            return Some(m);
                        }
                    }
                    None => {
                        let w = format!("{}: no validator named '{name}' (Forms::add_validator)", describe(ui, node));
                        if !self.warnings.contains(&w) {
                            self.warnings.push(w);
                        }
                    }
                }
            }
        }
        None
    }

    /// Write a field's state to the UI: `validity`, its error element, `described-by`.
    fn show(&mut self, ui: &mut Ui, f: usize, i: usize) {
        let Some(n) = &self.n else { return };
        let x = &self.forms[f].fields[i];
        let validity = match (&x.error, x.touched) {
            (None, false) => atoms::VALID,
            (None, true) => atoms::USER_VALID,
            (Some(_), false) => atoms::INVALID,
            (Some(_), true) => atoms::USER_INVALID,
        };
        // the message shows only while the user can see it is wrong
        let shown_error = if validity == atoms::USER_INVALID { x.error.clone() } else { None };
        let state = (validity, shown_error);
        if x.shown.as_ref() == Some(&state) {
            return;
        }
        let (node, message) = (x.node, x.message);
        let _ = ui.set(node, atoms::VALIDITY, Value::Atom(validity));
        if let Some(m) = message {
            match &state.1 {
                Some(err) => {
                    let key = match ui.context().get_set(m, n.message_key) {
                        Some(Value::String(k)) if !k.is_empty() => k.to_string(),
                        _ => err.key.clone(),
                    };
                    // the plain text is the English one with its placeholders filled
                    let _ = ui.set(m, atoms::TEXT, fill(&err.text, &err.args, &ui.locale()).into_owned());
                    let _ = ui.set(m, atoms::TEXT_KEY, key);
                    let _ = ui.set(m, atoms::TEXT_ARGS, err.args.as_str());
                    let _ = ui.set(m, atoms::DISPLAY, Value::Null); // the type's or the stylesheet's display
                    let _ = ui.set(m, atoms::ROLE, "none"); // read as the field's description, not twice
                }
                None => {
                    let _ = ui.set(m, atoms::DISPLAY, "none");
                }
            }
            // the field is described by its message; it needs an id
            let id = match ui.context().get_set(m, atoms::ID) {
                Some(Value::String(s)) if !s.is_empty() => s.to_string(),
                _ => {
                    let id = format!("rf-error-{:x}", m.0);
                    let _ = ui.set(m, atoms::ID, id.as_str());
                    id
                }
            };
            if ui.context().get_set(node, atoms::DESCRIBED_BY).and_then(Value::as_str) != Some(id.as_str()) {
                let _ = ui.set(node, atoms::DESCRIBED_BY, id);
            }
        }
        self.forms[f].fields[i].shown = Some(state);
    }
}

/// The `min` and `max` rules when they are dates (`YYYY-MM-DD`): None when
/// neither is a date, Some(None) when the value is a date between them,
/// Some(message) when it is not. ISO dates compare like their text, but
/// they are read, so "2026-02-30" is no date.
fn date_range(value: &Value, min: Option<Value>, max: Option<Value>) -> Option<Option<Message>> {
    let date = |v: &Option<Value>| v.as_ref().and_then(Value::as_str).and_then(Date::parse);
    let (min, max) = (date(&min), date(&max));
    if min.is_none() && max.is_none() {
        return None;
    }
    let Some(d) = value.as_str().and_then(Date::parse) else { return Some(Some(Message::new("validation.date", "", "Enter a date."))) };
    if let Some(min) = min.filter(|&m| d < m) {
        return Some(Some(Message::new("validation.date-min", format!("min={min}"), "Choose {min:date} or later.")));
    }
    if let Some(max) = max.filter(|&m| d > m) {
        return Some(Some(Message::new("validation.date-max", format!("max={max}"), "Choose {max:date} or earlier.")));
    }
    Some(None)
}

/// The node for warnings: `<input id="email">` or the type name.
fn describe(ui: &Ui, node: NodeId) -> String {
    let ctx = ui.context();
    let ty = ctx.type_info(node).and_then(|t| ctx.atom_name(t.name)).map(|s| s.to_string()).unwrap_or_default();
    match ctx.get_set(node, atoms::ID) {
        Some(Value::String(id)) => format!("<{ty} id=\"{id}\">"),
        _ => format!("<{ty}>"),
    }
}

fn names(ui: &Ui) -> Option<Names> {
    let ctx = ui.context();
    let reg = ctx.registry();
    let ty = |s: &str| reg.find(ctx.intern(s));
    Some(Names {
        form: ty("form")?,
        field_error: ty("field-error")?,
        input: ty("input")?,
        value: ctx.intern("value"),
        required: atoms::REQUIRED,
        validate: atoms::VALIDATE,
        for_: ctx.intern("for"),
        message_key: ctx.intern("message-key"),
    })
}
