//! `password-field`: a text field that shows dots, with a show/hide button.
//!
//! ```text
//! <password-field placeholder="Password" on-change="pw" on-submit="login"/>
//! ```
//!
//! The field's `text` is the typed text (as on an `input`); `on-change` is sent after every
//! edit, `on-submit` on Enter. The input has the core `password` flag:
//! it shows a dot per character, and its text cannot be copied. The eye
//! button (or Enter or Space on it) sets `revealed`, which shows the text.
//!
//! Parts: `password-input` and `password-toggle` (role button, `checked`
//! while revealed) with an svg.

use super::field::{input_of, sync_input};
use super::pack::action;
use super::{Names, Widgets, action as core_action, parts};
use crate::tree::{add_type, flag, parent, prop};
use renderfi::{Context, Error, Key, Kind, NodeId, Ui, atoms};

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    add_type(ctx, "password-field", "box", "A text field that shows dots, with a button that shows the text.",
        &[("on-click", action::FIELD), ("on-key", core_action::KEY), ("focusable", "false"), ("cursor", "text"), ("flex-direction", "row"), ("align-items", "center"), ("overflow", "hidden")],
        vec![
            s("text", "The typed text (as on an input)."),
            s("placeholder", "Shown while the field is empty."),
            s("placeholder-key", "Language key of the placeholder."),
            prop("revealed", Kind::Bool, false, "The text shows instead of dots."),
            s("on-change", "Action name sent after every edit."),
            s("on-submit", "Action name sent when Enter is pressed."),
        ])?;
    add_type(ctx, "password-input", "input", "The text of a password-field. Made by the widget.",
        &[("on-change", action::PASSWORD_INPUT), ("on-submit", action::PASSWORD_SUBMIT), ("flex-grow", "1"), ("min-width", "0"), ("overflow", "hidden"), ("justify-content", "center")], vec![])?;
    add_type(ctx, "password-toggle", "box", "The button that shows or hides the text of a password-field. Made by the widget.",
        &[("role", "button"), ("on-click", action::PASSWORD_TOGGLE), ("cursor", "pointer"), ("flex-shrink", "0"), ("justify-content", "center"), ("align-items", "center")], vec![])?;
    Ok(())
}

/// The typed text of a password-field.
pub fn text(ui: &Ui, field: NodeId) -> String {
    crate::tree::string(ui, field, atoms::TEXT)
}

/// Set the text of a password-field. Sends no action.
pub fn set_text(ui: &mut Ui, field: NodeId, v: &str) -> Result<(), Error> {
    ui.set(field, atoms::TEXT, v)?;
    sync(ui, &Names::new(ui)?, field)
}

/// Show the text (true) or dots. Sends no action.
pub fn set_revealed(ui: &mut Ui, field: NodeId, on: bool) -> Result<(), Error> {
    ui.set(field, "revealed", on)?;
    sync(ui, &Names::new(ui)?, field)
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, field: NodeId) -> Result<(), Error> {
    if !parts::built(ui, field, n.pack.password_input) {
        parts::add(ui, field, 0, "password-input", "")?;
        let toggle = parts::add(ui, field, 1, "password-toggle", "")?;
        parts::icon(ui, toggle, 0, "rf-eye", "")?;
    }
    let input = parts::part(ui, field, 0)?;
    let toggle = parts::part(ui, field, 1)?;
    sync_input(ui, field, input)?;
    let shown = flag(ui, field, n.pack.revealed);
    ui.set(input, atoms::PASSWORD, !shown)?;
    ui.set(toggle, atoms::CHECKED, shown)?;
    // the label in the language on show (a switch syncs every widget again)
    let key = if shown { "rf.password.hide" } else { "rf.password.show" };
    let label = ui.translate(key).unwrap_or(super::lang::english(key)).to_string();
    ui.set(toggle, atoms::LABEL, label)?;
    ui.set(parts::part(ui, toggle, 0)?, atoms::SRC, if shown { "rf-eye-slash" } else { "rf-eye" })
}

impl Widgets {
    pub(crate) fn password_typed(&mut self, ui: &mut Ui, input: NodeId) -> Result<(), Error> {
        if let Some(field) = self.field_typed(ui, input)? {
            self.emit_change(ui, field);
        }
        Ok(())
    }

    pub(crate) fn password_submit(&mut self, ui: &mut Ui, input: NodeId) -> Result<(), Error> {
        if let Some(field) = parent(ui, input) {
            self.emit(ui, field, atoms::ON_SUBMIT, "submit");
        }
        Ok(())
    }

    /// Flip `revealed`.
    fn password_flip(&mut self, ui: &mut Ui, field: NodeId) -> Result<(), Error> {
        let on = !flag(ui, field, self.n.pack.revealed);
        ui.set(field, self.n.pack.revealed, on)?;
        sync(ui, &self.n, field)
    }

    /// A click on the eye: flip, and type on in the field.
    pub(crate) fn password_toggle(&mut self, ui: &mut Ui, toggle: NodeId) -> Result<(), Error> {
        let Some(field) = parent(ui, toggle) else { return Ok(()) };
        self.password_flip(ui, field)?;
        if let Some(input) = input_of(ui, field, self.n.pack.password_input) {
            ui.focus(Some(input));
        }
        Ok(())
    }

    /// Enter or Space on the focused eye button flips (the focus stays).
    pub(crate) fn password_key(&mut self, ui: &mut Ui, field: NodeId, key: &Key) -> Result<bool, Error> {
        let on_toggle = ui.focused() == parts::part(ui, field, 1).ok();
        if on_toggle && matches!(key, Key::Enter | Key::Char(' ')) {
            self.password_flip(ui, field)?;
            return Ok(true);
        }
        Ok(false)
    }
}
