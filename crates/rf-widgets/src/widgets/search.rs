//! `search-field`: a text field with a search icon and a clear button.
//!
//! ```text
//! <search-field placeholder="Search…" delay="0.3" on-change="find" on-submit="find.go"/>
//! ```
//!
//! The field's `text` is the typed text (as on an `input`). `on-change` is sent once typing
//! stops for `delay` seconds (debounced; 0: after every edit), so a slow
//! search does not run for every key. Enter sends a pending change at
//! once, then `on-submit`. The clear button (it shows while there is
//! text) empties the field and sends `on-change` at once.
//!
//! A debounced change comes from time passing, not from an input event:
//! read it with [`Widgets::take_actions`] after [`Widgets::frame`] (the
//! next [`Widgets::input`] also returns it). [`Widgets::wake_at`] tells
//! when the next frame must run.
//!
//! Parts: `search-icon`, `search-input` (role searchbox) and
//! `search-clear`.

use super::field::{input_of, sync_input, text as input_text};
use super::pack::action;
use super::shared::{keyboard_hint, show_if};
use super::{Names, Widgets, parts};
use crate::tree::{add_type, number, parent, prop};
use renderfi::{Context, Error, Kind, NodeId, Ui, atoms};

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    add_type(ctx, "search-field", "box", "A text field with a search icon, a clear button and a debounced on-change.",
        &[("on-click", action::FIELD), ("focusable", "false"), ("cursor", "text"), ("flex-direction", "row"), ("align-items", "center"), ("overflow", "hidden")],
        vec![
            s("text", "The typed text (as on an input)."),
            s("placeholder", "Shown while the field is empty."),
            s("placeholder-key", "Language key of the placeholder."),
            prop("delay", Kind::Float, 0.3, "Seconds without typing before on-change is sent. 0: after every edit."),
            s("on-change", "Action name sent when typing stopped for delay seconds, or the field was cleared."),
            s("on-submit", "Action name sent when Enter is pressed."),
        ])?;
    add_type(ctx, "search-icon", "svg", "The magnifier of a search-field. Made by the widget.", &[("flex-shrink", "0")], vec![])?;
    add_type(ctx, "search-input", "input", "The text of a search-field. Made by the widget.",
        &[("role", "searchbox"), ("on-change", action::SEARCH_INPUT), ("on-submit", action::SEARCH_SUBMIT), ("flex-grow", "1"), ("min-width", "0"), ("overflow", "hidden"), ("justify-content", "center")], vec![])?;
    add_type(ctx, "search-clear", "box", "The button that empties a search-field. Made by the widget.",
        &[("role", "button"), ("label", "Clear"), ("label-key", "rf.clear"), ("on-click", action::SEARCH_CLEAR), ("focusable", "false"), ("cursor", "pointer"), ("display", "none"), ("flex-shrink", "0"),
          ("justify-content", "center"), ("align-items", "center")], vec![])?;
    Ok(())
}

/// The typed text of a search-field.
pub fn text(ui: &Ui, field: NodeId) -> String {
    crate::tree::string(ui, field, atoms::TEXT)
}

/// Set the text of a search-field. Sends no action.
pub fn set_text(ui: &mut Ui, field: NodeId, v: &str) -> Result<(), Error> {
    ui.set(field, atoms::TEXT, v)?;
    sync(ui, &Names::new(ui)?, field)
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, field: NodeId) -> Result<(), Error> {
    if !parts::built(ui, field, n.pack.search_icon) {
        let icon = parts::add(ui, field, 0, "search-icon", "")?;
        ui.set(icon, atoms::SRC, "rf-search")?;
        parts::add(ui, field, 1, "search-input", "")?;
        let clear = parts::add(ui, field, 2, "search-clear", "")?;
        parts::icon(ui, clear, 0, "rf-close", "")?;
    }
    let input = parts::part(ui, field, 1)?;
    sync_input(ui, field, input)?;
    // the keyboard on the screen: a Search key, and no capital letters
    // (unless the page set these on the field)
    keyboard_hint(ui, field, input, "inputmode", "search")?;
    keyboard_hint(ui, field, input, "autocapitalize", "off")?;
    let has_text = !input_text(ui, input).is_empty();
    show_if(ui, parts::part(ui, field, 2)?, has_text)
}

impl Widgets {
    /// Text was typed: wait for the pause, then send the change.
    pub(crate) fn search_typed(&mut self, ui: &mut Ui, input: NodeId) -> Result<(), Error> {
        let Some(field) = self.field_typed(ui, input)? else { return Ok(()) };
        sync(ui, &self.n, field)?;
        let delay = number(ui, field, self.n.pack.delay);
        self.pack.debounce.retain(|d| d.0 != field);
        if delay > 0.0 {
            self.pack.debounce.push((field, ui.now() + delay));
        } else {
            self.emit_change(ui, field);
        }
        Ok(())
    }

    /// Send the change of a field now if it waits. True if it did.
    fn search_flush(&mut self, ui: &Ui, field: NodeId) -> bool {
        let waiting = self.pack.debounce.iter().any(|d| d.0 == field);
        self.pack.debounce.retain(|d| d.0 != field);
        if waiting {
            self.emit_change(ui, field);
        }
        waiting
    }

    /// Per frame: send the changes whose pause is over. True if any.
    pub(crate) fn search_due(&mut self, ui: &Ui) -> bool {
        let now = ui.now();
        let due: Vec<NodeId> = self.pack.debounce.iter().filter(|d| d.1 <= now).map(|d| d.0).collect();
        for &field in &due {
            if ui.context().node(field).is_some() {
                self.search_flush(ui, field);
            }
        }
        self.pack.debounce.retain(|d| d.1 > now);
        !due.is_empty()
    }

    /// Enter: the pending change, then `on-submit`.
    pub(crate) fn search_submit(&mut self, ui: &mut Ui, input: NodeId) -> Result<(), Error> {
        let Some(field) = parent(ui, input) else { return Ok(()) };
        self.search_flush(ui, field);
        self.emit(ui, field, atoms::ON_SUBMIT, "submit");
        Ok(())
    }

    /// The clear button: empty the field, send the change now, type on.
    pub(crate) fn search_clear(&mut self, ui: &mut Ui, clear: NodeId) -> Result<(), Error> {
        let Some(field) = parent(ui, clear) else { return Ok(()) };
        self.pack.debounce.retain(|d| d.0 != field);
        ui.set(field, atoms::TEXT, "")?;
        sync(ui, &self.n, field)?;
        self.emit_change(ui, field);
        if let Some(input) = input_of(ui, field, self.n.pack.search_input) {
            ui.focus(Some(input));
        }
        Ok(())
    }
}
