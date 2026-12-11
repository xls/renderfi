//! The HTML preset's behavior: labels, forms, details, dialogs and links.
//!
//! - `<label for="id">` names the control with that id; a `label` without
//!   `for` names the first control inside it; a `legend` names its
//!   fieldset. A click on a label (not on the control) focuses a text
//!   field, or clicks any other control (a checkbox toggles). Screen
//!   readers hear the label's text as the control's name.
//! - Forms: Enter in a text field and a click on a submit button (a
//!   `button` in a form is one unless `type="button"`) send
//!   [`SUBMIT`]; a reset button sends [`RESET`]. In a form of the preset
//!   these become the form's own actions: `on-submit` (default `submit`,
//!   event "submit", payload: the form's data, see [`Ui::form_data`]) and
//!   `on-reset` (default `reset`, after the fields got their first values
//!   back). Enter in a field does nothing when the form's default button
//!   (its first submit button) is disabled, or when the form has no
//!   submit button and more than one field that blocks implicit
//!   submission (text, number and date inputs), as HTML's implicit
//!   submission says. A form with a wrong field is not submitted: its first wrong
//!   field gets the focus (html_validity.rs; not with `novalidate`). With
//!   rf-app-kit's forms, `form` is theirs: they validate and submit it.
//! - `details`: a click on its `summary` toggles `open` and sends the
//!   details' `on-toggle` (default `toggle`, event "toggle", payload: open).
//! - The preset's `dialog`: Escape closes a modal one and sends its
//!   `on-close` (default `close`, event "close"). A press outside does
//!   not, as with a browser's showModal(); `closedby="any"` closes it on
//!   a press outside too, `closedby="none"` on neither.
//! - A link's action has its `href` as the payload.

use crate::{Action, Atom, NodeId, TypeId, Ui, Value, atoms};

/// The action that submits the form a node is in (the same name as
/// rf-app-kit's).
pub const SUBMIT: &str = "form:submit";
/// The action that puts the fields of the form a node is in back.
pub const RESET: &str = "form:reset";
/// The action of a `summary` (turned into the details' toggle).
pub(crate) const SUMMARY: &str = "html:summary";
/// The action of `<input type="file">`: the app opens a file dialog.
pub(crate) const FILE: &str = "html:file";
/// The `on-dismiss` of the preset's dialog.
pub(crate) const DIALOG_CLOSE: &str = "html:dialog-close";

impl Ui {
    /// Every label of the tree with the control it names, and every
    /// legend with its fieldset (see the module docs). Called by
    /// `html_sync` when the tree's structure changed.
    pub(crate) fn html_labels(&self, label: Option<TypeId>) -> Vec<(NodeId, NodeId)> {
        let Some(label) = label else { return Vec::new() };
        let ty = |name: &str| self.ctx.registry().find(self.ctx.intern(name));
        let (legend, fieldset) = (ty("legend"), ty("fieldset"));
        let mut out = Vec::new();
        for n in self.ctx.tree().iter() {
            if n.ty == label {
                out.extend(self.html_control_of(n.id).map(|c| (n.id, c)));
            } else if legend == Some(n.ty)
                && let Some(p) = n.parent.filter(|&p| self.ctx.node(p).map(|x| x.ty) == fieldset)
            {
                out.push((n.id, p));
            }
        }
        out
    }

    /// The control label `l` names: its `for`, else the first control inside it.
    fn html_control_of(&self, l: NodeId) -> Option<NodeId> {
        match self.ctx.get_set(l, self.ctx.intern("for")).and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Some(id) => self.ctx.find_by_id(id),
            None => {
                let mut stack: Vec<NodeId> = self.ctx.node(l)?.children.iter().rev().copied().collect();
                while let Some(n) = stack.pop() {
                    if self.is_control(n) {
                        return Some(n);
                    }
                    stack.extend(self.ctx.node(n).map_or(&[][..], |x| &x.children).iter().rev());
                }
                None
            }
        }
    }

    /// A form control: a text field, or a node that takes the focus or a click.
    fn is_control(&self, n: NodeId) -> bool {
        self.is_input(n) || self.can_focus(n)
    }

    /// Is the ARIA attribute `name` (`aria-hidden`, `aria-disabled`) "true"
    /// on `node`?
    pub(crate) fn html_aria(&self, node: NodeId, name: &str) -> bool {
        self.ctx.lookup_atom(name).and_then(|a| self.ctx.get_set(node, a)).and_then(Value::as_str) == Some("true")
    }

    /// A key that clicks the focused node, as in a browser: Enter on a
    /// node with its own `on-click` (a button, a link, a summary), Space on
    /// one with the role `button`. Not when a key handler at or above it
    /// takes keys (a widget does it itself).
    pub(crate) fn html_activates(&self, key: &crate::Key, mods: crate::Modifiers) -> Option<NodeId> {
        let f = self.focused()?;
        let space = *key == crate::Key::Char(' ');
        if !(*key == crate::Key::Enter || space) || mods.ctrl || mods.alt || mods.logo || self.is_input(f) {
            return None;
        }
        if self.handler_of(f, atoms::ON_CLICK).is_none() || self.find_handler(f, atoms::ON_KEY).is_some() || !self.can_focus(f) {
            return None;
        }
        if space && self.access_role(f).as_deref() != Some("button") {
            return None;
        }
        Some(f)
    }

    /// The label that names `control`, if one does (for its accessible name).
    pub(crate) fn html_label_for(&self, control: NodeId) -> Option<NodeId> {
        self.html.as_ref()?.labels.iter().find(|l| l.1 == control).map(|l| l.0)
    }

    /// A click on `target` ended: when it is in a label (and not in the
    /// control the label names), focus or click that control.
    pub(crate) fn html_label_click(&mut self, target: NodeId, out: &mut Vec<Action>) {
        let Some(h) = self.html.as_ref().filter(|h| !h.labels.is_empty()) else { return };
        let mut at = Some(target);
        while let Some(n) = at {
            if let Some(&(_, control)) = h.labels.iter().find(|l| l.0 == n) {
                // (a click on the control itself is the control's; a legend
                // names its fieldset but does not work it)
                if control == target || self.ctx.tree().is_ancestor(control, target) || !self.is_control(control) {
                    return;
                }
                if self.is_input(control) {
                    self.focus(Some(control));
                } else {
                    out.extend(self.activate(control));
                }
                return;
            }
            at = self.ctx.node(n).and_then(|x| x.parent);
        }
    }

    /// After the tree's structure changed: the fields of forms send
    /// [`SUBMIT`] on Enter, submit buttons on a click, reset buttons
    /// [`RESET`]; the first values of the preset's forms are kept for a
    /// reset. Nothing is set that the markup or the app set. True when a
    /// node changed.
    pub(crate) fn html_wire_forms(&mut self) -> bool {
        let Some(h) = self.html.as_ref() else { return false };
        let Some(form) = h.form else { return false };
        let (own, button) = (h.own_form == Some(form), h.button);
        let forms: Vec<NodeId> = self.ctx.tree().iter().filter(|n| n.ty == form).map(|n| n.id).collect();
        let ty = self.ctx.intern("type");
        let mut changed = false;
        let mut first = Vec::new();
        for f in forms {
            let mut stack: Vec<NodeId> = self.ctx.node(f).map(|n| n.children.clone()).unwrap_or_default();
            while let Some(n) = stack.pop() {
                let Some(node) = self.ctx.node(n) else { continue };
                stack.extend(node.children.iter().copied());
                let node_ty = node.ty;
                if self.is_input(n) && !self.is_textarea(n) {
                    // (the field of a widget, a number-field's editor, has its own)
                    if self.ctx.get_set(n, atoms::ON_SUBMIT).is_none() && self.ctx.type_default(n, atoms::ON_SUBMIT).is_none_or(|v| v.as_str().is_none_or(str::is_empty)) {
                        changed |= self.ctx.set(n, atoms::ON_SUBMIT, SUBMIT).is_ok();
                    }
                } else if button == Some(node_ty) && self.ctx.get_set(n, atoms::ON_CLICK).is_none() {
                    let action = match self.ctx.get_set(n, ty).and_then(Value::as_str).unwrap_or("submit") {
                        "reset" => RESET,
                        "button" => continue,
                        _ => SUBMIT,
                    };
                    changed |= self.ctx.set(n, atoms::ON_CLICK, action).is_ok();
                }
                if own && let Some(v) = self.html_field_value(n) {
                    first.push((n, v));
                }
            }
        }
        if let Some(h) = self.html.as_mut() {
            for (n, v) in first {
                if !h.first.iter().any(|x| x.0 == n) {
                    h.first.push((n, v));
                }
            }
            h.first.retain(|x| self.ctx.node(x.0).is_some());
        }
        changed
    }

    /// The property that holds what the user entered in field `n`, and its value.
    pub(crate) fn html_field_value(&self, n: NodeId) -> Option<(Atom, Value)> {
        let value = self.ctx.intern("value");
        let declared = |p: Atom| self.ctx.type_info(n).is_some_and(|t| t.property(p).is_some());
        let prop = if self.is_input(n) {
            atoms::TEXT
        } else if !self.html_is_field(n) {
            return None;
        } else if self.html_checkable(n) {
            atoms::CHECKED
        } else if declared(value) {
            value
        } else if self.ctx.get_set(n, self.ctx.intern("files")).is_some() || declared(self.ctx.intern("files")) {
            self.ctx.intern("files")
        } else {
            return None;
        };
        Some((prop, self.ctx.get(n, prop).unwrap_or(Value::Null)))
    }

    /// A checkbox, toggle or radio: it sends its value only when checked.
    fn html_checkable(&self, n: NodeId) -> bool {
        ["checkbox", "toggle", "radio"].iter().any(|t| self.is_type(n, self.ctx.intern(t)))
    }

    /// A control whose value is part of a form's data (a widget with a value).
    fn html_is_field(&self, n: NodeId) -> bool {
        const FIELDS: &[&str] = &["checkbox", "toggle", "radio", "select", "slider", "number-field", "date-picker", "time-picker", "color-picker", "combo-box", "hidden-input", "file-input"];
        let Some(ty) = self.ctx.node(n).map(|x| x.ty) else { return false };
        FIELDS.iter().any(|f| self.ctx.registry().find(self.ctx.intern(f)) == Some(ty))
    }

    /// The data a form sends: (name, value) of each named field inside
    /// `form`, in tree order, as a browser sends it. Disabled fields are
    /// left out, and so are checkboxes and radios that are not checked
    /// (a checked one sends its `value`, or "on"). A text field sends its
    /// text, a widget its value (a color as #rrggbb), a file input each
    /// chosen path, a number input its value as written (`2.50`). The
    /// payload of a form's submit action is this data URL-encoded:
    /// `name=Ada+L&plan=pro`.
    pub fn form_data(&self, form: NodeId) -> Vec<(String, String)> {
        let name = self.ctx.intern("name");
        let value = self.ctx.intern("value");
        let files = self.ctx.intern("files");
        let written = self.ctx.intern("written");
        let text = |v: &Value| match v {
            Value::String(s) => s.to_string(),
            Value::Float(f) => f.to_string(),
            Value::Int(i) => i.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Color(c) => format!("#{:06x}", c & 0xFF_FFFF),
            Value::Atom(a) => self.ctx.atom_name(*a).map(|s| s.to_string()).unwrap_or_default(),
            _ => String::new(),
        };
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.ctx.node(form).map(|n| n.children.iter().rev().copied().collect()).unwrap_or_default();
        while let Some(n) = stack.pop() {
            let Some(node) = self.ctx.node(n) else { continue };
            if matches!(node.get_set(atoms::DISABLED), Some(Value::Bool(true))) {
                continue;
            }
            let key = node.get_set(name).and_then(Value::as_str).unwrap_or("");
            if !key.is_empty() && (self.is_input(n) || self.html_is_field(n)) {
                if self.html_checkable(n) {
                    if matches!(node.get_set(atoms::CHECKED), Some(Value::Bool(true))) {
                        let v = node.get_set(value).map(text).filter(|v| !v.is_empty()).unwrap_or_else(|| "on".into());
                        out.push((key.to_string(), v));
                    }
                } else if let Some(f) = node.get_set(files).and_then(Value::as_str) {
                    out.extend(f.lines().filter(|l| !l.is_empty()).map(|l| (key.to_string(), l.to_string())));
                } else {
                    let v = if self.is_input(n) { self.ctx.get(n, atoms::TEXT).ok() } else { self.ctx.get(n, value).ok() };
                    // (a number input sends its value as written: `2.50`)
                    let number = match v {
                        Some(Value::Float(f)) => Some(f),
                        Some(Value::Int(i)) => Some(i as f64),
                        _ => None,
                    };
                    let written = node.get_set(written).and_then(Value::as_str).map(str::trim).filter(|w| number.is_some() && w.parse::<f64>().ok() == number);
                    out.push((key.to_string(), written.map(str::to_string).unwrap_or_else(|| v.as_ref().map(text).unwrap_or_default())));
                }
                // (what is inside a widget is its parts)
                continue;
            }
            stack.extend(node.children.iter().rev().copied());
        }
        out
    }

    /// The preset's actions turned into what the app gets (see the module docs).
    pub(crate) fn html_actions(&mut self, actions: &mut Vec<Action>) {
        let mut k = 0;
        while k < actions.len() {
            let a = &actions[k];
            let new = match &*a.name {
                SUMMARY => self.html_toggle(a),
                DIALOG_CLOSE => self.html_dialog_close(a),
                SUBMIT | RESET => match self.html_submit(a) {
                    Some(s) => s,
                    None => {
                        k += 1;
                        continue;
                    }
                },
                "link" if a.payload == Value::Null => {
                    let href = self.ctx.get_set(a.node, self.ctx.intern("href")).cloned();
                    if let Some(h) = href {
                        actions[k].payload = h;
                    }
                    k += 1;
                    continue;
                }
                _ => {
                    k += 1;
                    continue;
                }
            };
            match new {
                Some(n) => {
                    actions[k] = n;
                    k += 1;
                }
                None => {
                    actions.remove(k);
                }
            }
        }
    }

    /// The name of an action from property `prop` of `node`, else `default`.
    fn action_name(&self, node: NodeId, prop: &str, default: &str) -> std::sync::Arc<str> {
        match self.ctx.get_set(node, self.ctx.intern(prop)).and_then(Value::as_str) {
            Some(s) if !s.is_empty() => s.into(),
            _ => default.into(),
        }
    }

    /// A click on a summary: open or close its details.
    fn html_toggle(&mut self, a: &Action) -> Option<Action> {
        let details = self.ctx.registry().find(self.ctx.intern("details"));
        let d = self.ctx.node(a.node)?.parent.filter(|&p| self.ctx.node(p).map(|n| n.ty) == details)?;
        let open = !matches!(self.ctx.get_set(d, self.ctx.intern("open")), Some(Value::Bool(true)));
        self.ctx.set(d, "open", open).ok()?;
        Some(Action { name: self.action_name(d, "on-toggle", "toggle"), event: "toggle", node: d, payload: Value::Bool(open), ..a.clone() })
    }

    /// Escape or a press outside the preset's dialog: close it when its
    /// `closedby` says so. As in a browser, a modal dialog (showModal)
    /// closes on Escape only (`closerequest`), one that is not modal on
    /// neither (`none`); `any` closes on both.
    fn html_dialog_close(&mut self, a: &Action) -> Option<Action> {
        let modal = matches!(self.ctx.get_set(a.node, atoms::MODAL), Some(Value::Bool(true)));
        let escape = a.key == Some(crate::Key::Escape);
        let closedby = self.ctx.get_set(a.node, self.ctx.intern("closedby")).and_then(Value::as_str).map(|s| s.trim().to_ascii_lowercase()).filter(|s| matches!(s.as_str(), "any" | "closerequest" | "none"));
        let close = match closedby.as_deref().unwrap_or(if modal { "closerequest" } else { "none" }) {
            "any" => true,
            "closerequest" => escape,
            _ => false,
        };
        if !close {
            return None;
        }
        self.ctx.set(a.node, "open", false).ok()?;
        Some(Action { name: self.action_name(a.node, "on-close", "close"), event: "close", payload: Value::Null, ..a.clone() })
    }

    /// The default button of `form`: its first submit button in tree order
    /// (a `button` whose `type` is not `button` or `reset`).
    fn html_default_button(&self, form: NodeId) -> Option<NodeId> {
        let button = self.html.as_ref()?.button?;
        let ty = self.ctx.intern("type");
        let mut stack: Vec<NodeId> = self.ctx.node(form)?.children.iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            let Some(node) = self.ctx.node(n) else { continue };
            if node.ty == button {
                if !matches!(node.get_set(ty).and_then(Value::as_str).map(str::to_ascii_lowercase).as_deref(), Some("button" | "reset")) {
                    return Some(n);
                }
                continue;
            }
            stack.extend(node.children.iter().rev().copied());
        }
        None
    }

    /// Enter in field `field`, as HTML's implicit submission: the action of
    /// the form of the preset that the field is in, after the rules (a
    /// disabled default button, more than one text field and no submit
    /// button, a wrong field: then None, and the wrong field gets the
    /// focus and its bubble). None as well when the field is in no such
    /// form. For a widget that takes Enter itself (a number input of a
    /// page): it calls this when its Enter has taken the typed value.
    pub fn implicit_submit(&mut self, field: NodeId) -> Option<Action> {
        // (without the HTML preset there is no such form)
        if !self.html_preset() {
            return None;
        }
        let (x, y) = self.layout(field).map_or((0.0, 0.0), |l| (l.rect.x, l.rect.y));
        let a = Action { name: SUBMIT.into(), event: "submit", node: field, target: field, x, y, key: Some(crate::Key::Enter), ..Default::default() };
        self.html_submit(&a).flatten()
    }

    /// Is `n` an `input` element of the page: a text field, or a widget
    /// made of an `<input>` (a number-field, a date-picker)?
    fn html_is_input_element(&self, n: NodeId) -> bool {
        let input = self.ctx.lookup_atom("input");
        (self.is_input(n) && !self.is_textarea(n)) || self.ctx.node(n).is_some_and(|x| input.is_some_and(|i| x.alias == i))
    }

    /// The fields of `form` that block implicit submission (HTML's term):
    /// the `input` elements whose type is text, search, url, tel, email,
    /// password, a date or time type, or number. A widget made of an
    /// `input` (a number-field, a date-picker) counts as its input; the
    /// parts inside a widget do not.
    fn html_blocking_fields(&self, form: NodeId) -> usize {
        // (the other types; no type, or one HTML does not know, is text)
        const OTHER: [&str; 10] = ["checkbox", "radio", "range", "color", "file", "hidden", "submit", "reset", "button", "image"];
        let ty = self.ctx.intern("type");
        let mut count = 0;
        let mut stack: Vec<NodeId> = self.ctx.node(form).map(|n| n.children.clone()).unwrap_or_default();
        while let Some(n) = stack.pop() {
            let Some(node) = self.ctx.node(n) else { continue };
            if self.html_is_input_element(n) && node.host.is_null() {
                let t = node.get_set(ty).and_then(Value::as_str).map(|t| t.trim().to_ascii_lowercase()).unwrap_or_default();
                if !OTHER.contains(&t.as_str()) {
                    count += 1;
                }
                // (what is inside a widget is its parts)
                continue;
            }
            stack.extend(node.children.iter().copied());
        }
        count
    }

    /// [`SUBMIT`] or [`RESET`] from inside a form of the preset: the form's
    /// own action, or Some(None) when a wrong field stops the submit.
    /// None: not in such a form (the action stays as it is).
    fn html_submit(&mut self, a: &Action) -> Option<Option<Action>> {
        let own = self.html.as_ref()?.own_form?;
        let form = std::iter::successors(Some(a.node), |&n| self.ctx.node(n).and_then(|x| x.parent)).find(|&n| self.ctx.node(n).map(|x| x.ty) == Some(own))?;
        if &*a.name == RESET {
            let first: Vec<(NodeId, (Atom, Value))> = self.html.as_ref().map(|h| h.first.iter().filter(|x| self.ctx.tree().is_ancestor(form, x.0)).cloned().collect()).unwrap_or_default();
            for (n, (p, v)) in first {
                let _ = self.ctx.set(n, p, v);
            }
            self.html_reset_validity(form);
            return Some(Some(Action { name: self.action_name(form, "on-reset", "reset"), event: "reset", node: form, payload: Value::Null, ..a.clone() }));
        }
        // Enter in a field (HTML's implicit submission): nothing happens
        // when the form's default button is disabled, or when the form has
        // no submit button and more than one field that blocks implicit
        // submission, as in a browser
        if a.node != form && self.html_is_input_element(a.node) {
            let stop = match self.html_default_button(form) {
                Some(b) => self.ctx.get_set(b, atoms::DISABLED) == Some(&Value::Bool(true)),
                None => self.html_blocking_fields(form) > 1,
            };
            if stop {
                return Some(None);
            }
        }
        // a wrong field: no submit, the field has the focus (as in a browser)
        if self.html_validate_form(form).is_some() {
            return Some(None);
        }
        let data = encode_form_data(&self.form_data(form));
        Some(Some(Action { name: self.action_name(form, "on-submit", "submit"), event: "submit", node: form, payload: Value::from(data), ..a.clone() }))
    }
}

/// `(name, value)` pairs as `application/x-www-form-urlencoded` text:
/// `name=Ada+L&plan=pro`.
pub fn encode_form_data(pairs: &[(String, String)]) -> String {
    let mut out = String::new();
    for (k, (n, v)) in pairs.iter().enumerate() {
        if k > 0 {
            out.push('&');
        }
        enc(n, &mut out);
        out.push('=');
        enc(v, &mut out);
    }
    out
}

fn enc(s: &str, out: &mut String) {
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => out.push(b as char),
            b' ' => out.push('+'),
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
}
