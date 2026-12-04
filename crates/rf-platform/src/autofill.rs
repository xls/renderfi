//! Autofill of a whole form by the system (iOS, Android, the web): the part with
//! no OS code, so its tests run on every OS.
//!
//! The app gives the window the form to fill in after each frame
//! ([`crate::Window::set_autofill`], a [`FormState`]). [`Sync`] compares it
//! with what the system has and says what to do, as a list of [`Op`]:
//!
//! - iOS keeps one hidden `UITextField` per field ([`Op::Add`]) at the
//!   field's box, with its content type, and makes the focused one the
//!   first responder ([`Op::Focus`]). So iOS sees a user name field and a
//!   password field, offers the saved logins above the keyboard, and
//!   offers to save a new one when the fields leave the view with their
//!   text ([`Op::End`] with `save`).
//! - Android gets the fields as the virtual children of one view
//!   ([`android_calls`]: the structure, and what to tell the
//!   `AutofillManager`).
//! - The web keeps one hidden `<input>` per field in a hidden `<form>` of
//!   the page ([`web_steps`]: what the page's loader does with them), and
//!   the focused one has the keyboard focus. So the browser and its
//!   password manager see a real sign-in form.
//!
//! Text goes both ways. What the system puts into a field comes to the app
//! as [`crate::Event::Autofill`]; the backend tells [`Sync::reported`]
//! first. What the app puts into a field goes to the system as
//! [`Op::Text`]. The app's answer to a report comes a frame later, so
//! [`Sync`] keeps the reports that the app has not answered yet: an app
//! text that is one of them is old news, not a change by the app, and is
//! not written back over what the user typed since.

use rf_util::autofill::{FormField, FormState};

use rf_util::json::Json;

use crate::{Capitalize, EnterKey, Key, Keyboard, Modifiers, TextInputHints};

/// One thing to do with the system's fields. `slot` names a field of the
/// system: a small number that is never used again (iOS: the view's tag,
/// Android: the id of the virtual child).
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// A new field. `readonly`: the system reads its text (a user name
    /// next to a password) and must not change it; it never takes the
    /// keyboard.
    Add { slot: i32, id: u64, rect: [f32; 4], text: String, hints: TextInputHints, readonly: bool },
    /// The field's box moved (logical pixels: x, y, width, height).
    Rect { slot: i32, rect: [f32; 4] },
    /// The field's keyboard or field name changed.
    Hints { slot: i32, hints: TextInputHints },
    /// The app changed the field's text.
    Text { slot: i32, text: String },
    /// The app moved the caret or the selection of the focused field
    /// (byte offsets in its text).
    Select { slot: i32, start: usize, end: usize },
    /// The field that takes the keyboard changed. `to` None: none of the
    /// system's fields has the focus (the app's own text input takes the
    /// keys, or nothing does).
    Focus { from: Option<i32>, to: Option<i32> },
    /// One field left the form. Its text is not offered for saving.
    Remove { slot: i32 },
    /// The form is over: every field goes. `save`: the values were sent,
    /// the system may offer to save them (iOS: the fields leave the view
    /// with their text; Android: `AutofillManager.commit`). Else they are
    /// forgotten (iOS: the fields are emptied first; Android: `cancel`).
    End { save: bool },
}

/// Most reports kept per field while the app has not answered.
const MAX_PENDING: usize = 32;

struct Live {
    slot: i32,
    /// The field as the system has it (`text`: the system's text).
    field: FormField,
    /// The texts the system reported that the app has not shown yet,
    /// oldest first.
    pending: Vec<String>,
    /// The last text the app and the system agreed on.
    base: String,
    /// The selection the system has, when known.
    selection: Option<(usize, usize)>,
}

/// What the system's fields are now, and the steps from one
/// [`FormState`] to the next. One per window.
#[derive(Default)]
pub struct Sync {
    form: Option<u64>,
    fields: Vec<Live>,
    focused: Option<i32>,
    last_slot: i32,
}

impl Sync {
    /// The steps that bring the system's fields to `state`. `usable` says
    /// which fields the system can fill in at all (iOS: the ones with a
    /// content type); the others stay the app's own.
    pub fn update(&mut self, state: &FormState, usable: impl Fn(&FormField) -> bool) -> Vec<Op> {
        let mut ops = Vec::new();
        if let Some(save) = state.finished
            && self.form.is_some()
        {
            ops.push(Op::End { save });
            self.clear();
        }
        let Some(form) = state.form.as_ref().filter(|f| f.fields.iter().any(&usable)) else {
            if self.form.is_some() {
                ops.push(Op::End { save: false });
                self.clear();
            }
            return ops;
        };
        // another form: the old one was not sent
        if self.form.is_some_and(|id| id != form.id) {
            ops.push(Op::End { save: false });
            self.clear();
        }
        self.form = Some(form.id);
        let mut removed = Vec::new();
        self.fields.retain(|l| {
            // (a field that turns read-only, or back, is a new field)
            let keep = form.fields.iter().any(|x| x.id == l.field.id && x.readonly == l.field.readonly && usable(x));
            if !keep {
                removed.push(Op::Remove { slot: l.slot });
            }
            keep
        });
        for x in form.fields.iter().filter(|x| usable(x)) {
            let Some(l) = self.fields.iter_mut().find(|l| l.field.id == x.id) else {
                self.last_slot += 1;
                ops.push(Op::Add { slot: self.last_slot, id: x.id, rect: x.rect, text: x.text.clone(), hints: x.hints.clone(), readonly: x.readonly });
                self.fields.push(Live { slot: self.last_slot, field: x.clone(), pending: Vec::new(), base: x.text.clone(), selection: None });
                continue;
            };
            if l.field.hints != x.hints {
                l.field.hints = x.hints.clone();
                ops.push(Op::Hints { slot: l.slot, hints: x.hints.clone() });
            }
            if l.field.rect != x.rect {
                l.field.rect = x.rect;
                ops.push(Op::Rect { slot: l.slot, rect: x.rect });
            }
            if l.field.text == x.text {
                // the app shows what the system has
                l.pending.clear();
                l.base.clone_from(&x.text);
            } else if x.text == l.base && !l.pending.is_empty() {
                // the app has not seen the reports yet
            } else if let Some(i) = l.pending.iter().position(|p| *p == x.text) {
                // the app shows an older report: the newer ones are on their way
                l.pending.drain(..=i);
                l.base.clone_from(&x.text);
            } else {
                // the app's own text (set by code, or the typed text changed
                // by the app: cut at max-length, a format)
                l.pending.clear();
                l.base.clone_from(&x.text);
                l.field.text.clone_from(&x.text);
                l.selection = None;
                ops.push(Op::Text { slot: l.slot, text: x.text.clone() });
            }
        }
        // (a read-only field has no keyboard of the system's: the app's own text input has it)
        let focus = form.focused.and_then(|i| form.fields.get(i)).and_then(|x| self.fields.iter().find(|l| l.field.id == x.id && !l.field.readonly)).map(|l| l.slot);
        if focus != self.focused {
            // (a field that is gone has no slot any more)
            let from = self.focused.filter(|s| self.fields.iter().any(|l| l.slot == *s));
            ops.push(Op::Focus { from, to: focus });
            self.focused = focus;
        }
        ops.append(&mut removed);
        if let Some(l) = self.fields.iter_mut().find(|l| Some(l.slot) == focus)
            && l.pending.is_empty()
        {
            let len = l.field.text.len();
            let sel = (form.selection.0.min(len), form.selection.1.min(len));
            if l.selection != Some(sel) {
                l.selection = Some(sel);
                ops.push(Op::Select { slot: l.slot, start: sel.0, end: sel.1 });
            }
        }
        ops
    }

    /// The system's field `slot` has this text (and selection) now: typed
    /// by the user or filled in by the system. The field's id when that is
    /// news: the backend then sends [`crate::Event::Autofill`].
    pub fn reported(&mut self, slot: i32, text: &str, selection: Option<(usize, usize)>) -> Option<u64> {
        let l = self.fields.iter_mut().find(|l| l.slot == slot)?;
        // a fill that aims at a read-only field is dropped
        if l.field.readonly {
            return None;
        }
        let mut news = false;
        if l.field.text != text {
            if l.pending.len() == MAX_PENDING {
                l.pending.remove(0);
            }
            l.pending.push(text.to_string());
            l.field.text = text.to_string();
            news = true;
        }
        if selection.is_some() && l.selection != selection {
            l.selection = selection;
            news = true;
        }
        news.then_some(l.field.id)
    }

    /// The system's fields: the slot and the field (with the system's
    /// text), in the order they were added.
    pub fn fields(&self) -> impl Iterator<Item = (i32, &FormField)> {
        self.fields.iter().map(|l| (l.slot, &l.field))
    }

    /// The text of field `slot` when it is read-only: what the system's
    /// field must hold, whatever the system put there.
    pub fn readonly_text(&self, slot: i32) -> Option<&str> {
        self.fields.iter().find(|l| l.slot == slot && l.field.readonly).map(|l| l.field.text.as_str())
    }

    /// The slot of the field that takes the keyboard.
    pub fn focused(&self) -> Option<i32> {
        self.focused
    }

    /// The slot of the field with this id.
    pub fn slot_of(&self, id: u64) -> Option<i32> {
        self.fields.iter().find(|l| l.field.id == id).map(|l| l.slot)
    }

    fn clear(&mut self) {
        self.form = None;
        self.fields.clear();
        self.focused = None;
    }
}

/// The UTF-16 offset in `text` of the byte offset `byte` (clamped; inside
/// a character: its start). UIKit and Android count in UTF-16.
pub fn utf16_offset(text: &str, byte: usize) -> usize {
    text.char_indices().take_while(|(i, c)| i + c.len_utf8() <= byte).map(|(_, c)| c.len_utf16()).sum()
}

/// The byte offset in `text` of the UTF-16 offset `units` (clamped;
/// inside a surrogate pair: the pair's start).
pub fn byte_offset(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (i, c) in text.char_indices() {
        if seen + c.len_utf16() > units {
            return i;
        }
        seen += c.len_utf16();
    }
    text.len()
}

/// While a field of the system has the keyboard, the field does the
/// editing itself (letters, arrows, delete, copy and paste), and its new
/// text comes to the app as [`crate::Event::Autofill`]. Only the keys the
/// field does nothing with still go to the app as key events: this says
/// which.
pub fn key_is_the_apps(key: &Key) -> bool {
    matches!(key, Key::Tab | Key::Escape | Key::Enter | Key::Shift | Key::Control | Key::Alt | Key::Logo | Key::F(_))
}

/// The same for the web, where a hidden `<input>` of the page has the
/// keyboard ([`web_steps`]): the input does the editing itself, also the
/// editing shortcuts (select all, copy, cut, paste, undo, redo). Other
/// shortcuts (Ctrl or Command with a key) are the app's, as are the keys
/// of [`key_is_the_apps`].
pub fn web_key_is_the_apps(key: &Key, mods: Modifiers) -> bool {
    if key_is_the_apps(key) {
        return true;
    }
    let command = mods.ctrl || mods.logo;
    match key {
        Key::Char(c) if command => !matches!(c, 'a' | 'c' | 'v' | 'x' | 'z' | 'y'),
        Key::Char(_) | Key::Numpad(_) | Key::Space | Key::Backspace | Key::Delete | Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End | Key::Unknown(_) => false,
        _ => true,
    }
}

/// The web can fill this field in: one line, with a keyboard (the UI
/// gives only fields with a field name, and password fields).
pub fn web_usable(field: &FormField) -> bool {
    !field.hints.multiline && field.hints.keyboard != Keyboard::None
}

/// The HTML attributes of the hidden `<input>` of a field, as a JSON
/// object: `type`, `inputmode`, `autocomplete`, `name`, `autocapitalize`,
/// `autocorrect`, `spellcheck` and `enterkeyhint` (when not the default).
///
/// An e-mail field is `type="text"` with `inputmode="email"`, and a
/// number field `type="text"` with its `inputmode`: an `<input>` of type
/// `email` or `number` has no caret position for scripts
/// (`setSelectionRange` throws), and the caret must follow the app's.
fn web_attributes(h: &TextInputHints) -> Json {
    let ty = match h.keyboard {
        _ if h.secure => "password",
        Keyboard::Tel => "tel",
        Keyboard::Url => "url",
        Keyboard::Search => "search",
        _ => "text",
    };
    let inputmode = match h.keyboard {
        Keyboard::Text | Keyboard::None => "text",
        Keyboard::Search => "search",
        Keyboard::Email => "email",
        Keyboard::Url => "url",
        Keyboard::Tel => "tel",
        Keyboard::Numeric => "numeric",
        Keyboard::Decimal => "decimal",
    };
    let name = match h.autofill.as_str() {
        "" if h.secure => "password",
        "" => "text",
        n => n,
    };
    let capitalize = match h.capitalize {
        Capitalize::None => "none",
        Capitalize::Sentences => "sentences",
        Capitalize::Words => "words",
        Capitalize::Characters => "characters",
    };
    let enter = match h.enter {
        EnterKey::Default => "",
        EnterKey::Enter => "enter",
        EnterKey::Done => "done",
        EnterKey::Go => "go",
        EnterKey::Next => "next",
        EnterKey::Previous => "previous",
        EnterKey::Search => "search",
        EnterKey::Send => "send",
    };
    let mut a = Json::obj([
        ("type", Json::from(ty)),
        ("inputmode", inputmode.into()),
        // (a password without a field name: the browser guesses)
        ("autocomplete", if h.autofill.is_empty() { "on" } else { h.autofill.as_str() }.into()),
        ("name", name.into()),
        ("autocapitalize", capitalize.into()),
        ("autocorrect", if h.autocorrect { "on" } else { "off" }.into()),
        ("spellcheck", Json::Bool(h.autocorrect)),
    ]);
    if !enter.is_empty() {
        a.set("enterkeyhint", enter);
    }
    a
}

fn rect_json(rect: [f32; 4]) -> Json {
    Json::arr(rect.map(|v| Json::Num(if v.is_finite() { v as f64 } else { 0.0 })))
}

/// The steps `ops` (from [`Sync::update`]; `sync` is the state after
/// them) as the page's loader takes them (`form` in `web/renderfi.js`):
/// a JSON array of objects, each with an `op`:
///
/// - `add`: `slot`, `rect` (CSS pixels in the canvas), `text`, `readonly`
///   and `attrs` (the HTML attributes);
/// - `rect`, `hints` (`attrs`), `text`, `select` (`start` and `end` in
///   UTF-16 units, as the DOM counts), `remove`: of one `slot`;
/// - `focus`: the `slot` that takes the keyboard focus, or null;
/// - `end`: the form is over; `save`: submit the `<form>` first (the
///   browser offers to save the password), else empty the inputs.
///
/// None when there is nothing to do.
pub fn web_steps(ops: &[Op], sync: &Sync) -> Option<String> {
    if ops.is_empty() {
        return None;
    }
    let text_of = |slot: i32| sync.fields().find(|(s, _)| *s == slot).map_or("", |(_, f)| f.text.as_str());
    let step = |op: &str, slot: i32| Json::obj([("op", Json::from(op)), ("slot", Json::Int(slot as i64))]);
    let mut out = Vec::new();
    for op in ops {
        out.push(match op {
            Op::Add { slot, rect, text, hints, readonly, .. } => {
                let mut s = step("add", *slot);
                s.set("rect", rect_json(*rect)).set("text", text.as_str()).set("readonly", *readonly).set("attrs", web_attributes(hints));
                s
            }
            Op::Rect { slot, rect } => {
                let mut s = step("rect", *slot);
                s.set("rect", rect_json(*rect));
                s
            }
            Op::Hints { slot, hints } => {
                let mut s = step("hints", *slot);
                s.set("attrs", web_attributes(hints));
                s
            }
            Op::Text { slot, text } => {
                let mut s = step("text", *slot);
                s.set("text", text.as_str());
                s
            }
            Op::Select { slot, start, end } => {
                let text = text_of(*slot);
                let mut s = step("select", *slot);
                s.set("start", utf16_offset(text, *start)).set("end", utf16_offset(text, *end));
                s
            }
            Op::Focus { to, .. } => Json::obj([("op", Json::from("focus")), ("slot", to.map_or(Json::Null, |t| Json::Int(t as i64)))]),
            Op::Remove { slot } => step("remove", *slot),
            Op::End { save } => Json::obj([("op", Json::from("end")), ("save", Json::Bool(*save))]),
        });
    }
    Some(Json::Arr(out).to_string())
}

/// The number the Android activity knows a keyboard by
/// (`RenderfiActivity.inputType`).
pub fn android_keyboard(keyboard: Keyboard) -> i32 {
    match keyboard {
        Keyboard::Text | Keyboard::None => 0,
        Keyboard::Search => 1,
        Keyboard::Email => 2,
        Keyboard::Url => 3,
        Keyboard::Tel => 4,
        Keyboard::Numeric => 5,
        Keyboard::Decimal => 6,
    }
}

/// One virtual child of the Android view that stands for the window's
/// fields (`View.onProvideAutofillVirtualStructure`).
#[derive(Clone, Debug, PartialEq)]
pub struct VirtualField {
    /// The id of the virtual child (the field's slot).
    pub id: i32,
    /// The autofill hint (`rf_util::autofill::android_hint`).
    pub hint: &'static str,
    pub text: String,
    /// The box in the view, in pixels: left, top, right, bottom.
    pub rect: [i32; 4],
    /// See [`android_keyboard`].
    pub keyboard: i32,
    /// A password: the value is sensitive.
    pub secure: bool,
    pub multiline: bool,
    pub focused: bool,
    /// The service reads the value (to save a user name with its
    /// password) and does not fill it in.
    pub readonly: bool,
}

/// What to tell Android: the calls of `RenderfiActivity`, in the order to
/// make them.
#[derive(Clone, Debug, PartialEq)]
pub enum AndroidCall {
    /// `AutofillManager.commit()`: the form was sent, Android may offer to
    /// save its values.
    Commit,
    /// `AutofillManager.cancel()`: the form is over, nothing is saved.
    Cancel,
    /// The virtual children now (empty: none).
    Structure(Vec<VirtualField>),
    /// `notifyValueChanged`: the text of a child changed.
    Value { id: i32, text: String },
    /// `notifyViewExited`: the child lost the focus.
    Exited { id: i32 },
    /// `notifyViewEntered`: the child has the focus, with its box in
    /// pixels (left, top, right, bottom). Android asks the autofill
    /// service for values then, and shows them next to the box.
    Entered { id: i32, rect: [i32; 4] },
}

/// Android can fill this field in: it has an autofill hint.
pub fn android_usable(field: &FormField) -> bool {
    rf_util::autofill::android_hint(&field.hints).is_some()
}

fn pixels(rect: [f32; 4], scale: f32) -> [i32; 4] {
    let p = |v: f32| (v * scale).round() as i32;
    [p(rect[0]), p(rect[1]), p(rect[0] + rect[2]), p(rect[1] + rect[3])]
}

/// The virtual children for the fields `sync` has, at the window's scale.
pub fn android_structure(sync: &Sync, scale: f32) -> Vec<VirtualField> {
    sync.fields()
        .map(|(slot, f)| VirtualField {
            id: slot,
            hint: rf_util::autofill::android_hint(&f.hints).unwrap_or(""),
            text: f.text.clone(),
            rect: pixels(f.rect, scale),
            keyboard: android_keyboard(f.hints.keyboard),
            secure: f.hints.secure,
            multiline: f.hints.multiline,
            focused: sync.focused() == Some(slot),
            readonly: f.readonly,
        })
        .collect()
}

/// The calls for the steps `ops` that [`Sync::update`] gave (`sync` is the
/// state after them). The end of a form comes first, then the new
/// structure, then the values, then the focus: Android asks the service
/// when a child gets the focus, and reads the structure then.
pub fn android_calls(ops: &[Op], sync: &Sync, scale: f32) -> Vec<AndroidCall> {
    let mut calls = Vec::new();
    let mut structure = false;
    let mut values = Vec::new();
    let mut focus = None;
    let mut entered = None;
    for op in ops {
        match op {
            Op::End { save } => {
                calls.push(if *save { AndroidCall::Commit } else { AndroidCall::Cancel });
                structure = true;
                // (what came before was of the form that is over)
                values.clear();
                focus = None;
                entered = None;
            }
            Op::Add { .. } | Op::Remove { .. } | Op::Hints { .. } => structure = true,
            Op::Rect { slot, .. } => {
                structure = true;
                // the box of the focused child moved: Android's list follows
                if sync.focused() == Some(*slot) {
                    entered = Some(*slot);
                }
            }
            Op::Text { slot, text } => {
                structure = true;
                values.push(AndroidCall::Value { id: *slot, text: text.clone() });
            }
            Op::Focus { from, to } => {
                structure = true;
                focus = *from;
                entered = *to;
            }
            Op::Select { .. } => {}
        }
    }
    if structure {
        calls.push(AndroidCall::Structure(android_structure(sync, scale)));
    }
    calls.append(&mut values);
    if let Some(id) = focus {
        calls.push(AndroidCall::Exited { id });
    }
    if let Some(id) = entered
        && let Some((_, f)) = sync.fields().find(|(slot, _)| *slot == id)
    {
        calls.push(AndroidCall::Entered { id, rect: pixels(f.rect, scale) });
    }
    calls
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_util::autofill::Form;

    fn field(id: u64, token: &str, text: &str) -> FormField {
        let secure = token.ends_with("password");
        FormField { id, rect: [10.0, 20.0 * id as f32, 200.0, 18.0], text: text.into(), hints: TextInputHints { secure, autofill: token.into(), ..TextInputHints::default() }, readonly: false }
    }

    fn login(user: &str, pass: &str, focused: Option<usize>) -> FormState {
        let caret = focused.map_or(0, |i| [user, pass][i].len());
        FormState { finished: None, form: Some(Form { id: 100, fields: vec![field(1, "username", user), field(2, "current-password", pass)], focused, selection: (caret, caret) }) }
    }

    fn all(_: &FormField) -> bool {
        true
    }

    #[test]
    fn a_focused_field_brings_every_field_of_its_form() {
        let mut s = Sync::default();
        let ops = s.update(&login("", "", Some(0)), all);
        assert!(matches!(&ops[0], Op::Add { slot: 1, id: 1, hints, .. } if hints.autofill == "username"), "{ops:?}");
        assert!(matches!(&ops[1], Op::Add { slot: 2, id: 2, hints, .. } if hints.secure), "{ops:?}");
        assert_eq!(ops[2..], [Op::Focus { from: None, to: Some(1) }, Op::Select { slot: 1, start: 0, end: 0 }]);
        // the same again: nothing to do
        assert_eq!(s.update(&login("", "", Some(0)), all), []);
        // the focus moves to the password, then off the fields: they stay
        assert_eq!(s.update(&login("", "", Some(1)), all), [Op::Focus { from: Some(1), to: Some(2) }, Op::Select { slot: 2, start: 0, end: 0 }]);
        assert_eq!(s.update(&login("", "", None), all), [Op::Focus { from: Some(2), to: None }]);
        assert_eq!(s.fields().count(), 2);
    }

    #[test]
    fn only_usable_fields_get_a_field_of_the_system() {
        let mut s = Sync::default();
        let ops = s.update(&login("", "", Some(0)), |f| f.hints.secure);
        // the user name is the app's own: no field has the focus
        assert!(matches!(ops.as_slice(), [Op::Add { id: 2, .. }]), "{ops:?}");
        assert_eq!(s.focused(), None);
        // no usable field at all: no form
        let mut s = Sync::default();
        assert_eq!(s.update(&login("", "", Some(0)), |_| false), []);
    }

    #[test]
    fn what_the_user_types_is_not_written_back() {
        let mut s = Sync::default();
        s.update(&login("", "", Some(0)), all);
        // two keys before the app drew a frame
        assert_eq!(s.reported(1, "a", Some((1, 1))), Some(1));
        assert_eq!(s.reported(1, "ab", Some((2, 2))), Some(1));
        assert_eq!(s.reported(1, "ab", Some((2, 2))), None, "the same again is no news");
        // the app still shows the text from before, then the first key
        assert_eq!(s.update(&login("", "", Some(0)), all), []);
        assert_eq!(s.update(&login("a", "", Some(0)), all), []);
        assert_eq!(s.fields().next().unwrap().1.text, "ab");
        // then all of it, with the caret where the system has it
        assert_eq!(s.update(&login("ab", "", Some(0)), all), []);
    }

    #[test]
    fn what_the_app_changes_is_written() {
        let mut s = Sync::default();
        s.update(&login("", "", Some(0)), all);
        s.reported(1, "ab", Some((2, 2)));
        // the app made capitals of it
        assert_eq!(s.update(&login("AB", "", Some(0)), all), [Op::Text { slot: 1, text: "AB".into() }, Op::Select { slot: 1, start: 2, end: 2 }]);
        // the app empties the password by code
        let mut s = Sync::default();
        s.update(&login("me", "secret", Some(0)), all);
        assert_eq!(s.update(&login("me", "", Some(0)), all), [Op::Text { slot: 2, text: String::new() }]);
    }

    #[test]
    fn the_app_moves_the_caret() {
        let mut s = Sync::default();
        s.update(&login("abc", "", Some(0)), all);
        let mut state = login("abc", "", Some(0));
        state.form.as_mut().unwrap().selection = (1, 2);
        assert_eq!(s.update(&state, all), [Op::Select { slot: 1, start: 1, end: 2 }]);
        // the system moved it: the app's echo of that is nothing new
        s.reported(1, "abc", Some((0, 3)));
        state.form.as_mut().unwrap().selection = (0, 3);
        assert_eq!(s.update(&state, all), []);
    }

    #[test]
    fn a_sent_form_that_goes_away_is_saved_and_any_other_is_not() {
        // sent, then gone
        let mut s = Sync::default();
        s.update(&login("me", "secret", Some(1)), all);
        assert_eq!(s.update(&FormState { finished: Some(true), form: None }, all), [Op::End { save: true }]);
        assert_eq!(s.fields().count(), 0);
        assert_eq!(s.update(&FormState::default(), all), [], "said once");
        // gone without a word: not saved
        let mut s = Sync::default();
        s.update(&login("me", "secret", Some(1)), all);
        assert_eq!(s.update(&FormState::default(), all), [Op::End { save: false }]);
        // the app says no
        let mut s = Sync::default();
        s.update(&login("me", "secret", Some(1)), all);
        assert_eq!(s.update(&FormState { finished: Some(false), form: None }, all), [Op::End { save: false }]);
        // an end with no form: nothing
        assert_eq!(Sync::default().update(&FormState { finished: Some(true), form: None }, all), []);
    }

    #[test]
    fn the_next_form_comes_after_the_end_of_the_one_before() {
        let mut s = Sync::default();
        s.update(&login("me", "", Some(0)), all);
        // step two of a sign-in: the first form was sent, the next has the focus
        let next = FormState { finished: Some(true), form: Some(Form { id: 200, fields: vec![field(7, "current-password", "")], focused: Some(0), selection: (0, 0) }) };
        let ops = s.update(&next, all);
        assert_eq!(ops[0], Op::End { save: true });
        assert!(matches!(ops[1], Op::Add { slot: 3, id: 7, .. }), "a slot is never used again: {ops:?}");
        assert_eq!(ops[2], Op::Focus { from: None, to: Some(3) });
        // another form without an end: the old one is forgotten
        let other = FormState { finished: None, form: Some(Form { id: 300, fields: vec![field(9, "email", "")], focused: Some(0), selection: (0, 0) }) };
        assert_eq!(s.update(&other, all)[0], Op::End { save: false });
    }

    #[test]
    fn fields_come_and_go_inside_a_form() {
        let mut s = Sync::default();
        s.update(&login("me", "", Some(0)), all);
        let mut state = login("me", "", Some(0));
        let form = state.form.as_mut().unwrap();
        form.fields.remove(1);
        form.fields.push(field(3, "one-time-code", ""));
        form.fields[0].rect[1] = 99.0;
        form.focused = Some(1);
        let ops = s.update(&state, all);
        assert!(matches!(ops.as_slice(), [Op::Rect { slot: 1, .. }, Op::Add { slot: 3, id: 3, .. }, Op::Focus { from: Some(1), to: Some(3) }, Op::Remove { slot: 2 }, Op::Select { slot: 3, .. }]), "{ops:?}");
        assert_eq!(s.slot_of(3), Some(3));
        assert_eq!(s.slot_of(2), None);
    }

    /// The password page of a sign-in in two steps: the user name is
    /// there, read-only (and not shown), next to the password.
    #[test]
    fn a_read_only_field_is_read_and_never_filled_in() {
        let mut state = login("ada@example.org", "", Some(1));
        state.form.as_mut().unwrap().fields[0].readonly = true;
        state.form.as_mut().unwrap().fields[0].rect = [0.0; 4];
        let mut s = Sync::default();
        let ops = s.update(&state, all);
        assert!(matches!(&ops[0], Op::Add { slot: 1, text, readonly: true, .. } if text == "ada@example.org"), "{ops:?}");
        assert!(matches!(&ops[1], Op::Add { slot: 2, readonly: false, .. }), "{ops:?}");
        assert_eq!(ops[2], Op::Focus { from: None, to: Some(2) });
        // a fill that aims at it is dropped, and its text stays the app's
        assert_eq!(s.reported(1, "someone@else.org", None), None);
        assert_eq!(s.readonly_text(1), Some("ada@example.org"));
        assert_eq!(s.readonly_text(2), None);
        assert_eq!(s.reported(2, "secret", Some((6, 6))), Some(2));
        // the focus on it: no field of the system has the keyboard
        state.form.as_mut().unwrap().focused = Some(0);
        assert_eq!(s.update(&state, all), [Op::Focus { from: Some(2), to: None }]);
        // Android: the value is there for the service, marked read-only
        let fields = android_structure(&s, 1.0);
        assert_eq!((fields[0].hint, fields[0].text.as_str(), fields[0].readonly, fields[1].readonly), ("username", "ada@example.org", true, false));
        // it becomes a field the user can change: a new field of the system
        state.form.as_mut().unwrap().fields[0].readonly = false;
        let ops = s.update(&state, all);
        assert!(matches!(ops.as_slice(), [Op::Add { slot: 3, id: 1, readonly: false, .. }, Op::Focus { from: None, to: Some(3) }, Op::Remove { slot: 1 }, Op::Select { slot: 3, .. }]), "{ops:?}");
        // sent and gone: both leave with their text
        assert_eq!(s.update(&FormState { finished: Some(true), form: None }, all), [Op::End { save: true }]);
    }

    #[test]
    fn utf16_and_byte_offsets() {
        let t = "a\u{e9}\u{1F600}z"; // 1, 2 and 4 bytes; 1, 1 and 2 units
        assert_eq!([0, 1, 3, 7, 8].map(|b| utf16_offset(t, b)), [0, 1, 2, 4, 5]);
        assert_eq!(utf16_offset(t, 5), 2, "inside the emoji: its start");
        assert_eq!(utf16_offset(t, 99), 5);
        assert_eq!([0, 1, 2, 4, 5].map(|u| byte_offset(t, u)), [0, 1, 3, 7, 8]);
        assert_eq!(byte_offset(t, 3), 3, "inside the pair: its start");
        assert_eq!(byte_offset(t, 99), 8);
    }

    #[test]
    fn the_field_of_the_system_keeps_the_editing_keys() {
        assert!(key_is_the_apps(&Key::Tab) && key_is_the_apps(&Key::Escape) && key_is_the_apps(&Key::Enter));
        for k in [Key::Backspace, Key::Left, Key::Char('v'), Key::Delete, Key::Home] {
            assert!(!key_is_the_apps(&k), "{k:?}");
        }
    }

    #[test]
    fn the_web_input_keeps_the_editing_keys() {
        let none = Modifiers::default();
        let ctrl = Modifiers { ctrl: true, ..none };
        for k in [Key::Tab, Key::Enter, Key::Escape, Key::F(5)] {
            assert!(web_key_is_the_apps(&k, none), "{k:?}");
        }
        for k in [Key::Char('a'), Key::Backspace, Key::Left, Key::Home, Key::Space, Key::Unknown(229)] {
            assert!(!web_key_is_the_apps(&k, none), "{k:?}");
        }
        // editing shortcuts are the input's, the others the app's
        for c in ['a', 'c', 'v', 'x', 'z', 'y'] {
            assert!(!web_key_is_the_apps(&Key::Char(c), ctrl), "{c}");
        }
        assert!(web_key_is_the_apps(&Key::Char('s'), ctrl));
        assert!(web_key_is_the_apps(&Key::Char('k'), Modifiers { logo: true, ..none }));
        assert!(web_key_is_the_apps(&Key::PageDown, none));
    }

    #[test]
    fn the_web_gets_inputs_with_their_attributes() {
        let mut state = login("ada@example.org", "", Some(1));
        let user = &mut state.form.as_mut().unwrap().fields[0];
        user.readonly = true;
        user.hints.keyboard = Keyboard::Email;
        user.hints.capitalize = Capitalize::None;
        state.form.as_mut().unwrap().fields[1].hints.enter = EnterKey::Go;
        let mut s = Sync::default();
        let ops = s.update(&state, web_usable);
        let steps = Json::parse(&web_steps(&ops, &s).unwrap()).unwrap();
        let steps = steps.items();
        assert_eq!(steps.len(), 4, "{steps:?}");
        let (u, p) = (&steps[0], &steps[1]);
        assert_eq!((u.get("op").as_str(), u.get("slot").as_i64(), u.get("text").as_str(), u.get("readonly").as_bool()), (Some("add"), Some(1), Some("ada@example.org"), Some(true)));
        let a = u.get("attrs");
        assert_eq!([a.get("type"), a.get("inputmode"), a.get("autocomplete"), a.get("name"), a.get("autocapitalize")].map(|v| v.as_str().unwrap()), ["text", "email", "username", "username", "none"]);
        assert!(a.get("enterkeyhint").is_null());
        let a = p.get("attrs");
        assert_eq!([a.get("type"), a.get("autocomplete"), a.get("autocorrect"), a.get("enterkeyhint")].map(|v| v.as_str().unwrap()), ["password", "current-password", "off", "go"]);
        assert_eq!(a.get("spellcheck").as_bool(), Some(false));
        assert_eq!((steps[2].get("op").as_str(), steps[2].get("slot").as_i64()), (Some("focus"), Some(2)));
        assert_eq!((steps[3].get("op").as_str(), steps[3].get("start").as_i64()), (Some("select"), Some(0)));
        // the caret in UTF-16 units; the focus off the fields; the end
        let mut state = login("", "\u{1F600}x", Some(1));
        state.form.as_mut().unwrap().selection = (4, 5);
        let mut s = Sync::default();
        let ops = s.update(&state, web_usable);
        let last = Json::parse(&web_steps(&ops, &s).unwrap()).unwrap().items().last().cloned().unwrap();
        assert_eq!((last.get("start").as_i64(), last.get("end").as_i64()), (Some(2), Some(3)));
        let ops = s.update(&login("", "", None), web_usable);
        assert!(web_steps(&ops, &s).unwrap().contains(r#""op":"focus","slot":null"#), "{ops:?}");
        let ops = s.update(&FormState { finished: Some(true), form: None }, web_usable);
        assert_eq!(web_steps(&ops, &s).unwrap(), r#"[{"op":"end","save":true}]"#);
        assert_eq!(web_steps(&[], &s), None);
    }

    #[test]
    fn android_gets_the_structure_then_the_focus() {
        let mut s = Sync::default();
        let ops = s.update(&login("me", "", Some(0)), android_usable);
        let calls = android_calls(&ops, &s, 2.0);
        let user = VirtualField { id: 1, hint: "username", text: "me".into(), rect: [20, 40, 420, 76], keyboard: 0, secure: false, multiline: false, focused: true, readonly: false };
        let pass = VirtualField { id: 2, hint: "password", text: String::new(), rect: [20, 80, 420, 116], keyboard: 0, secure: true, multiline: false, focused: false, readonly: false };
        assert_eq!(calls, [AndroidCall::Structure(vec![user, pass]), AndroidCall::Entered { id: 1, rect: [20, 40, 420, 76] }]);
        // typing in the app: the value, and the structure with it
        let ops = s.update(&login("me2", "", Some(0)), android_usable);
        let calls = android_calls(&ops, &s, 2.0);
        assert!(matches!(calls.as_slice(), [AndroidCall::Structure(f), AndroidCall::Value { id: 1, text }] if text == "me2" && f[0].text == "me2"), "{calls:?}");
        // the focus moves to the password
        let ops = s.update(&login("me2", "", Some(1)), android_usable);
        let calls = android_calls(&ops, &s, 2.0);
        assert!(matches!(calls.as_slice(), [AndroidCall::Structure(f), AndroidCall::Exited { id: 1 }, AndroidCall::Entered { id: 2, .. }] if f[1].focused && !f[0].focused), "{calls:?}");
        // Android fills both in: told to `reported`, the app's echo is no call
        s.reported(1, "ada", None);
        s.reported(2, "secret", None);
        assert_eq!(android_calls(&s.update(&login("ada", "secret", Some(1)), android_usable), &s, 2.0), []);
        assert_eq!(android_structure(&s, 1.0)[1].text, "secret");
    }

    #[test]
    fn android_commits_a_sent_form_and_cancels_any_other() {
        let mut s = Sync::default();
        s.update(&login("me", "pw", Some(1)), android_usable);
        let ops = s.update(&FormState { finished: Some(true), form: None }, android_usable);
        assert_eq!(android_calls(&ops, &s, 1.0), [AndroidCall::Commit, AndroidCall::Structure(vec![])]);
        s.update(&login("me", "pw", Some(1)), android_usable);
        let ops = s.update(&FormState::default(), android_usable);
        assert_eq!(android_calls(&ops, &s, 1.0), [AndroidCall::Cancel, AndroidCall::Structure(vec![])]);
    }

    #[test]
    fn android_has_no_field_for_a_name_without_a_hint() {
        // (`nickname` has an iOS type and no Android hint)
        let state = FormState { finished: None, form: Some(Form { id: 1, fields: vec![field(1, "nickname", ""), field(2, "email", "")], focused: Some(0), selection: (0, 0) }) };
        let mut s = Sync::default();
        let ops = s.update(&state, android_usable);
        let calls = android_calls(&ops, &s, 1.0);
        assert!(matches!(calls.as_slice(), [AndroidCall::Structure(f)] if f.len() == 1 && f[0].hint == "emailAddress"), "{calls:?}");
    }

    #[test]
    fn a_moved_box_of_the_focused_field_is_entered_again() {
        let mut s = Sync::default();
        s.update(&login("", "", Some(0)), android_usable);
        let mut state = login("", "", Some(0));
        state.form.as_mut().unwrap().fields[0].rect = [10.0, 300.0, 200.0, 18.0];
        let ops = s.update(&state, android_usable);
        assert_eq!(android_calls(&ops, &s, 1.0).last(), Some(&AndroidCall::Entered { id: 1, rect: [10, 300, 210, 318] }));
    }
}
