//! Autofill on the desktop (feature `autofill`): the suggestions of
//! rf-services' store in a small list under the focused field, as a
//! browser shows them.
//!
//! ```text
//! <form>
//!   <input autocomplete="shipping name"/>
//!   <input autocomplete="shipping street-address"/>
//!   <input autocomplete="shipping postal-code"/>
//!   <button>Send</button>
//! </form>
//! ```
//!
//! - When a form is submitted (the form's `submit` action, or rf-app-kit's
//!   `form:submit`) or a field sends `submit` (Enter, with `on-submit`),
//!   the values of its fields with an `autocomplete` field name go into the
//!   store, one entry per group (`section-*`, `shipping`, `billing`).
//!   Password fields and the field names that are never kept (passwords,
//!   one-time codes, card numbers and dates, security codes) are left out;
//!   so is a field with `autocomplete="off"`.
//! - While such a field is typed in, the values that fit what is typed
//!   show in a list under it. Up and Down move through it, Enter or a click
//!   takes one, Escape closes it, Shift+Delete takes the highlighted value
//!   out of the store.
//! - Taking one fills the field and the empty fields of the same form and
//!   group from the same entry (a whole address), sets their `autofilled`
//!   (CSS `:autofill`, until the user edits the field) and sends their
//!   `on-change`.
//!
//! Only on Linux, Windows and macOS: on iOS and Android the system
//! keyboard fills fields in (renderfi gives it the field name), and on the
//! web the browser has its own autofill. There [`Widgets::set_autofill`]
//! keeps the store, but nothing shows.

use super::list::List;
use super::{Anchor, Popup, PopupBody, Widgets};
use crate::tree::{ancestors, children, is_a, screen_rect, string};
use renderfi::{Action, Error, Key, Modifiers, NodeId, Ui, Value, atoms};
use rf_services::autofill::{Autofill, Suggestion};
use rf_util::autofill::{Autocomplete, Detail};

/// At most this many suggestions show.
const MAX_SHOWN: usize = 8;

/// The autofill part of [`Widgets`].
#[derive(Default)]
pub(crate) struct State {
    store: Option<Autofill>,
    /// The field and its text when the suggestions were last looked up:
    /// no change, no work.
    seen: Option<(NodeId, String)>,
    /// The field whose suggestions show, and the suggestions.
    open: Option<(NodeId, Vec<Suggestion>)>,
}

/// Autofill works on this system (see the module docs).
const HERE: bool = cfg!(not(any(target_arch = "wasm32", target_os = "ios", target_os = "android")));

impl Widgets {
    /// Turn desktop autofill on with a store (`rf_services::autofill`), or
    /// off with None. See the module docs of `widgets::autofill`.
    pub fn set_autofill(&mut self, ui: &mut Ui, store: Option<Autofill>) {
        self.autofill_close(ui);
        self.autofill.seen = None;
        self.autofill.store = store;
    }

    /// The store, to clear it, take values out, or give it the contact
    /// card (`Autofill::set_contact`).
    pub fn autofill(&mut self) -> Option<&mut Autofill> {
        self.autofill.store.as_mut()
    }

    /// Keys while a field with suggestions is typed in. True if used.
    pub(crate) fn autofill_key(&mut self, ui: &mut Ui, key: &Key, mods: Modifiers) -> bool {
        if !HERE || self.autofill.store.is_none() {
            return false;
        }
        let Some(field) = ui.editing() else { return false };
        let open = self.autofill_open_for(field);
        let highlight = match &self.popup {
            Some(Popup { body: PopupBody::List(list), .. }) if open => list.highlight,
            _ => None,
        };
        match key {
            // the list closed (Escape, a press outside): Down shows it again
            Key::Down | Key::Up if !open => {
                self.autofill.seen = None;
                self.autofill_refresh(ui);
                if !self.autofill_open_for(field) {
                    return false;
                }
                self.popup_key(ui, key, mods)
            }
            Key::Down | Key::Up | Key::Home | Key::End if open => self.popup_key(ui, key, mods),
            Key::Enter if open => match highlight {
                Some(i) => {
                    self.close_popup(ui);
                    let r = self.autofill_pick(ui, field, i);
                    debug_assert!(r.is_ok(), "autofill pick: {r:?}");
                    true
                }
                // nothing highlighted: Enter is the field's (a submit)
                None => {
                    self.autofill_close(ui);
                    false
                }
            },
            Key::Escape if open => {
                self.autofill_close(ui);
                true
            }
            Key::Delete if open && mods.shift => {
                let Some(i) = highlight else { return false };
                let value = self.autofill.open.as_ref().and_then(|(_, s)| s.get(i)).map(|s| s.value.clone());
                if let (Some(value), Some(d)) = (value, detail_of(ui, field))
                    && let Some(store) = self.autofill.store.as_mut()
                {
                    store.forget(d.field.token, &value);
                }
                self.autofill.seen = None;
                self.autofill_refresh(ui);
                true
            }
            _ => false,
        }
    }

    /// After the input of one event: keep what was submitted, and show,
    /// change or close the suggestions of the field typed in.
    pub(crate) fn autofill_after_input(&mut self, ui: &mut Ui, actions: &[Action]) {
        if !HERE || self.autofill.store.is_none() {
            return;
        }
        for a in actions {
            let form = if &*a.name == renderfi::FORM_SUBMIT { ancestors(ui, a.node).find(|&n| is_a(ui, n, "form")) } else { (a.event == "submit").then_some(a.node) };
            if let Some(scope) = form {
                self.autofill_remember(ui, scope);
            }
        }
        self.autofill_refresh(ui);
    }

    /// Each frame: a field the app focused (not the user) shows its
    /// suggestions too. Nothing to do without a store.
    pub(crate) fn autofill_frame(&mut self, ui: &mut Ui) {
        if HERE && self.autofill.store.is_some() {
            self.autofill_refresh(ui);
        }
    }

    /// Keep the values of the autofill fields at or inside `scope` (a form,
    /// or one field).
    fn autofill_remember(&mut self, ui: &Ui, scope: NodeId) {
        let mut groups: Vec<(String, Vec<(&'static str, String)>)> = Vec::new();
        for (n, d) in fields_in(ui, scope) {
            let text = string(ui, n, atoms::TEXT);
            let g = d.group();
            match groups.iter_mut().find(|x| x.0 == g) {
                Some(x) => x.1.push((d.field.token, text)),
                None => groups.push((g, vec![(d.field.token, text)])),
            }
        }
        let Some(store) = self.autofill.store.as_mut() else { return };
        for (g, values) in groups {
            let pairs: Vec<(&str, &str)> = values.iter().map(|(t, v)| (*t, v.as_str())).collect();
            store.remember(&g, &pairs);
        }
    }

    /// Show the suggestions for the field typed in, when its text changed
    /// since the last look; close them when no field with a field name is
    /// typed in.
    fn autofill_refresh(&mut self, ui: &mut Ui) {
        // a press on a row of the list: the click that takes it comes next
        let in_list = self.autofill.open.as_ref().is_some_and(|o| self.popup.as_ref().is_some_and(|p| p.owner == o.0 && ui.focused().is_some_and(|f| crate::tree::inside(ui, f, p.node))));
        if in_list {
            return;
        }
        let field = ui.editing().and_then(|f| detail_of(ui, f).map(|d| (f, d)));
        let Some((field, d)) = field else {
            self.autofill.seen = None;
            self.autofill_close(ui);
            return;
        };
        let text = string(ui, field, atoms::TEXT);
        if self.autofill.seen.as_ref().is_some_and(|(f, t)| *f == field && *t == text) {
            return;
        }
        self.autofill.seen = Some((field, text.clone()));
        let Some(store) = self.autofill.store.as_ref() else { return };
        let suggestions = store.suggest(&d.group(), d.field.token, &text, MAX_SHOWN);
        // nothing to offer, or only what is there already
        if suggestions.is_empty() || (suggestions.len() == 1 && suggestions[0].value == text) {
            self.autofill_close(ui);
            return;
        }
        // another popup of the field's own (a combo-box list) wins
        if self.popup.as_ref().is_some_and(|p| p.owner != field && inside_owner(ui, field, p.owner)) {
            return;
        }
        let r = self.autofill_show(ui, field, suggestions);
        debug_assert!(r.is_ok(), "autofill list: {r:?}");
    }

    fn autofill_show(&mut self, ui: &mut Ui, field: NodeId, suggestions: Vec<Suggestion>) -> Result<(), Error> {
        let rect = screen_rect(ui, field).ok_or(Error::InvalidHandle { node: field })?;
        let anchor = Anchor::Below(rect);
        let popup = self.new_popup(ui, field, "select-popup autofill-popup ui-font", "listbox", anchor)?;
        // (`.open` is for widgets that open; the field keeps `expanded`)
        ui.remove_class(field, "open")?;
        ui.set(popup, atoms::MIN_WIDTH, rect.width)?;
        let mut rows = Vec::new();
        for (i, s) in suggestions.iter().enumerate() {
            let row = ui.add(Some(popup), "popup-item", "")?;
            ui.set(row, atoms::ROLE, "option")?;
            ui.set(row, atoms::ID, format!("rf-popup-row-{i}"))?;
            let text = ui.add(Some(row), "popup-text", "")?;
            ui.set(text, atoms::TEXT, s.value.lines().next().unwrap_or_default())?;
            if !s.detail.is_empty() {
                ui.add(Some(row), "box", "flex-grow: 1")?;
                let detail = ui.add(Some(row), "popup-text", "")?;
                ui.set(detail, atoms::TEXT, s.detail.as_str())?;
                ui.set(detail, atoms::CLASS, "popup-shortcut autofill-detail")?;
            }
            rows.push((row, row));
        }
        self.popup = Some(Popup { node: popup, owner: field, back: Some(field), anchor, placed: false, body: PopupBody::List(List::plain(rows, Some(field))) });
        self.autofill.open = Some((field, suggestions));
        Ok(())
    }

    /// The suggestions of `field` show.
    fn autofill_open_for(&self, field: NodeId) -> bool {
        self.autofill.open.as_ref().is_some_and(|o| o.0 == field) && self.popup.as_ref().is_some_and(|p| p.owner == field)
    }

    /// The list `owner` opened is autofill's: [`Widgets::autofill_pick`]
    /// takes its rows.
    pub(crate) fn autofill_owns(&self, owner: NodeId) -> bool {
        self.autofill.open.as_ref().is_some_and(|o| o.0 == owner)
    }

    /// Close the suggestions, if they show.
    fn autofill_close(&mut self, ui: &mut Ui) {
        if let Some((field, _)) = self.autofill.open.take()
            && self.popup.as_ref().is_some_and(|p| p.owner == field)
        {
            self.close_popup(ui);
        }
    }

    /// Suggestion `i` of the open list was taken (Enter, a click): fill
    /// the field, and the empty fields of its form and group.
    pub(crate) fn autofill_pick(&mut self, ui: &mut Ui, field: NodeId, i: usize) -> Result<(), Error> {
        let Some((_, suggestions)) = self.autofill.open.take() else { return Ok(()) };
        let (Some(s), Some(d)) = (suggestions.into_iter().nth(i), detail_of(ui, field)) else { return Ok(()) };
        let group = d.group();
        let form = ancestors(ui, field).find(|&n| is_a(ui, n, "form"));
        let fields = match form {
            Some(f) => fields_in(ui, f).into_iter().filter(|(_, x)| x.group() == group).collect(),
            None => vec![(field, d)],
        };
        let autofilled = ui.context().intern("autofilled");
        for (n, x) in fields {
            let value = if n == field { Some(s.value.clone()) } else { s.fill.value(x.field.token) };
            let Some(mut value) = value else { continue };
            // a field the user filled stays as it is
            let filled = ui.get(n, autofilled) == Ok(Value::Bool(true));
            if n != field && !string(ui, n, atoms::TEXT).is_empty() && !filled {
                continue;
            }
            // a street of more lines in a one-line field
            if !is_a(ui, n, "textarea") {
                value = value.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(", ");
            }
            ui.set(n, atoms::TEXT, value.as_str())?;
            ui.set(n, autofilled, true)?;
            self.emit_change(ui, n);
            if n == field {
                self.autofill.seen = Some((field, value));
            }
        }
        if ui.editing() == Some(field) {
            // the caret after the new text
            let end = string(ui, field, atoms::TEXT).len();
            ui.select_text(field, end, end);
        }
        Ok(())
    }
}

/// The `autocomplete` field name of a text field that autofill serves:
/// not a password, not read-only or disabled, not a field with its own
/// list (`list`, a combo-box's input).
fn detail_of(ui: &Ui, n: NodeId) -> Option<Detail> {
    let ctx = ui.context();
    if !is_a(ui, n, "input") || is_a(ui, n, "combo-input") {
        return None;
    }
    let attr = |name: &str| ctx.lookup_atom(name).and_then(|a| ctx.get_set(n, a)).and_then(Value::as_str);
    let on = |a| ctx.get_set(n, a) == Some(&Value::Bool(true));
    if on(atoms::DISABLED) || on(atoms::READONLY) || on(atoms::PASSWORD) || attr("type").is_some_and(|t| t.eq_ignore_ascii_case("password")) || attr("list").is_some_and(|l| !l.is_empty()) {
        return None;
    }
    match rf_util::autofill::parse(attr("autocomplete")?) {
        Autocomplete::Field(d) => Some(d),
        _ => None,
    }
}

/// The autofill fields at or inside `scope`, in tree order.
fn fields_in(ui: &Ui, scope: NodeId) -> Vec<(NodeId, Detail)> {
    let mut out = Vec::new();
    let mut stack = vec![scope];
    while let Some(n) = stack.pop() {
        if let Some(d) = detail_of(ui, n) {
            out.push((n, d));
        }
        stack.extend(children(ui, n).iter().rev());
    }
    out
}

/// `field` is inside the widget `owner` (a combo-box around its input).
fn inside_owner(ui: &Ui, field: NodeId, owner: NodeId) -> bool {
    ancestors(ui, field).any(|n| n == owner)
}
