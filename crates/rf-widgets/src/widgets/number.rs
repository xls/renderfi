//! `number-field`: a Blender-style number editor.
//!
//! ```text
//! <number-field value="1.25" step="0.1" precision="3" unit=" m" on-change="loc.x"/>
//! ```
//!
//! - Drag left or right to change the value: `speed` per pixel (default
//!   `step / 4`); hold Shift for ten times finer steps.
//! - Click to type a number: the field turns into a text field with all
//!   text selected. Enter or a click elsewhere keeps the number, Escape
//!   throws it away. In a number input of a page (the HTML preset) Enter
//!   also submits the form, as in a browser (`Ui::implicit_submit`), and
//!   Enter on the field when not typing does only that.
//! - Tab or Shift+Tab into the field starts typing in the same way, so a
//!   new number can be typed at once, and the next Tab keeps it and goes
//!   on. The field and its text field are one Tab stop.
//! - A digit, a sign or a decimal separator typed on a focused field (after
//!   Enter or Escape) starts typing a new number with that key.
//! - The arrows at the sides (and Up/Down/Left/Right on a focused field)
//!   add or take away one `step`.
//!
//! The value is rounded to `precision` digits and kept in `[min, max]`.
//! `written` is the value as text (`2.50`): the field shows it in place
//! of the formatted number, as a web page's number input shows its value
//! as written. A step, a drag, typing or `set_value` replaces it, and so
//! does a new `value` from the app.
//! Every change sends the `on-change` action; read it with [`value`].
//!
//! Parts: `number-arrow.dec`, `number-label` (the `text`), `number-value`,
//! `number-arrow.inc`, and `number-editor` (an input, shown while typing).
//! The arrows have a room of their own at the ends, so no text ever lies
//! under them; the default look shows them only on hover, and hides them
//! while typing (the text field then gets the whole width).
//! The field has the class `editing` while typing.
//!
//! With `readonly` the field only shows the number, like a readonly input:
//! the user can select and copy its text (and the right-click menu has
//! Copy and Select All), but not drag, type or step it. It then has the
//! class `readonly` and no arrows.

use super::{Names, Widgets, parts};
use crate::tree::{copy_props, number, parent, string};
use renderfi::locale::{Digits, Locale};
use renderfi::{Action, Error, Key, Modifiers, NodeId, Ui, Value, atoms};

/// Part positions.
const DEC: usize = 0;
const LABEL: usize = 1;
const VALUE: usize = 2;
const INC: usize = 3;
const EDITOR: usize = 4;

/// A running drag.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Drag {
    field: NodeId,
    start: f64,
    /// The value before rounding, so slow drags add up.
    exact: f64,
    last_dx: f32,
}

/// The value of a number-field.
pub fn value(ui: &Ui, field: NodeId) -> f64 {
    number(ui, field, ui.context().intern("value"))
}

/// Set the value (rounded and kept in range) and show it. Sends no action.
pub fn set_value(ui: &mut Ui, field: NodeId, v: f64) -> Result<(), Error> {
    let n = Names::new(ui)?;
    let v = limit(ui, &n, field, v);
    if v != value(ui, field) {
        forget_written(ui, &n, field)?;
    }
    ui.set(field, n.value, v)?;
    sync(ui, &n, field)
}

/// The number as the field shows it, without the unit: the `written`
/// text when it is a number (`2.50`, as written), else the value with
/// `precision` digits. A written text that the field showed and that is
/// no longer the value (the app set another value) is forgotten.
fn digits_text(ui: &mut Ui, n: &Names, field: NodeId) -> Result<String, Error> {
    let v = number(ui, field, n.value);
    let written = string(ui, field, n.written);
    let written = written.trim();
    if let Some(w) = parse(written, "") {
        // (what the field shows now, if its parts are built)
        let shown = crate::tree::children(ui, field).get(VALUE).map(|&p| string(ui, p, atoms::TEXT));
        let stale = w != v && shown.is_some_and(|s| s.strip_suffix(string(ui, field, n.unit).as_str()).unwrap_or(&s) == written);
        if !stale {
            return Ok(written.to_string());
        }
        forget_written(ui, n, field)?;
    }
    Ok(format_digits(&ui.locale(), v, precision(ui, n, field), ""))
}

/// A new value that is not the written one: the field shows the number.
fn forget_written(ui: &mut Ui, n: &Names, field: NodeId) -> Result<(), Error> {
    if ui.context().get_set(field, n.written).is_some() {
        ui.set(field, n.written, Value::Null)?;
    }
    Ok(())
}

/// `v` with `precision` digits after the point and `unit` after it, the
/// English way (`1234.50`). The field itself uses [`format_number_in`]
/// with the active language (`ui.locale()`): `1234,50` in German.
pub fn format_number(v: f64, precision: usize, unit: &str) -> String {
    format_number_in(&Locale::ENGLISH, v, precision, unit)
}

/// `v` with `precision` digits after the point, the language's decimal
/// separator, no group separators, and `unit` after it.
pub fn format_number_in(locale: &Locale, v: f64, precision: usize, unit: &str) -> String {
    format_digits(locale, v, Some(precision), unit)
}

/// `v` with `precision` digits after the point, or (None) as many as it
/// needs (`5`, `0.25`), as a web page's number input shows its value.
fn format_digits(locale: &Locale, v: f64, precision: Option<usize>, unit: &str) -> String {
    let digits = match precision {
        Some(p) => Digits::Fixed(p.min(255) as u8),
        None => Digits::Significant(15),
    };
    let mut s = locale.format_plain(v, digits);
    s.push_str(unit);
    s
}

fn round_to(v: f64, precision: Option<usize>) -> f64 {
    let Some(p) = precision else { return v };
    let f = 10f64.powi(p.min(15) as i32);
    (v * f).round() / f
}

/// The digits after the point; None (`precision` below 0): as many as the
/// value needs.
fn precision(ui: &Ui, n: &Names, field: NodeId) -> Option<usize> {
    let p = number(ui, field, n.precision);
    (p >= 0.0).then_some(p as usize)
}

/// Round to the precision and keep in range.
fn limit(ui: &Ui, n: &Names, field: NodeId, v: f64) -> f64 {
    let (min, max) = (number(ui, field, n.min), number(ui, field, n.max));
    round_to(v, precision(ui, n, field)).clamp(min.min(max), max)
}

/// Read typed text: the unit and spaces are optional, a comma works as a point.
pub(crate) fn parse(text: &str, unit: &str) -> Option<f64> {
    let t = text.trim();
    let t = t.strip_suffix(unit.trim()).unwrap_or(t).trim().replace(',', ".");
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, field: NodeId) -> Result<(), Error> {
    if !parts::built(ui, field, n.number_arrow) {
        let dec = parts::add(ui, field, DEC, "number-arrow", "dec")?;
        parts::icon(ui, dec, 0, "rf-left", "")?;
        parts::add(ui, field, LABEL, "number-label", "")?;
        parts::add(ui, field, VALUE, "number-value", "")?;
        let inc = parts::add(ui, field, INC, "number-arrow", "inc")?;
        parts::icon(ui, inc, 0, "rf-right", "")?;
        parts::add(ui, field, EDITOR, "number-editor", "")?;
    }
    let label = parts::part(ui, field, LABEL)?;
    copy_props(ui, field, label, &[(atoms::TEXT, atoms::TEXT), (atoms::TEXT_KEY, atoms::TEXT_KEY)])?;
    let has_label = ui.context().get_set(label, atoms::TEXT).is_some() || ui.context().get_set(label, atoms::TEXT_KEY).is_some();
    let editing = ui.has_class(field, "editing");
    parts::show(ui, label, has_label && !editing)?;
    set_readonly(ui, n, field)?;
    // the keyboard on the screen: digits and the decimal separator, unless
    // the page asked for another (`inputmode` on the field)
    let editor = parts::part(ui, field, EDITOR)?;
    super::shared::keyboard_hint(ui, field, editor, "inputmode", "decimal")?;
    let text = digits_text(ui, n, field)? + &string(ui, field, n.unit);
    ui.set(parts::part(ui, field, VALUE)?, atoms::TEXT, text.as_str())?;
    ui.set(field, atoms::VALUE_TEXT, text)
}

/// True when the field has `readonly`.
pub(crate) fn is_readonly(ui: &Ui, n: &Names, field: NodeId) -> bool {
    ui.get(field, n.readonly) == Ok(Value::Bool(true))
}

/// Follow `readonly`: the field takes no drags and clicks, its arrows
/// hide, and its number is text the user can select (the text cursor
/// shows over it). Only a change touches the nodes.
fn set_readonly(ui: &mut Ui, n: &Names, field: NodeId) -> Result<(), Error> {
    let on = is_readonly(ui, n, field);
    if ui.has_class(field, "readonly") == on {
        return Ok(());
    }
    ui.set_class(field, "readonly", on)?;
    // set: the type's handlers and cursor are off; unset: the type's again
    let off = |v: &'static str| if on { Value::from(v) } else { Value::Null };
    ui.set(field, atoms::ON_CLICK, off(""))?;
    ui.set(field, atoms::ON_DRAG, off(""))?;
    ui.set(field, atoms::CURSOR, off("auto"))?;
    ui.set(field, atoms::USER_SELECT, off("text"))?;
    for i in [DEC, INC] {
        parts::show(ui, parts::part(ui, field, i)?, !on)?;
    }
    ui.set(parts::part(ui, field, VALUE)?, atoms::POINTER_EVENTS, off("auto"))
}

/// Show `text` in place of the number (a property grid shows "—" for a
/// value that differs between objects). The next change shows the number again.
pub(crate) fn show_text(ui: &mut Ui, field: NodeId, text: &str) -> Result<(), Error> {
    ui.set(parts::part(ui, field, VALUE)?, atoms::TEXT, text)?;
    ui.set(field, atoms::VALUE_TEXT, text)
}

impl Widgets {
    /// Change the value from the user: round, show, send `on-change` if it changed.
    pub(crate) fn set_number(&mut self, ui: &mut Ui, field: NodeId, v: f64) -> Result<(), Error> {
        let v = limit(ui, &self.n, field, v);
        if v == value(ui, field) {
            return Ok(());
        }
        forget_written(ui, &self.n, field)?;
        ui.set(field, self.n.value, v)?;
        sync(ui, &self.n, field)?;
        self.emit_change(ui, field);
        Ok(())
    }

    fn step_of(&self, ui: &Ui, field: NodeId) -> f64 {
        number(ui, field, self.n.step)
    }

    pub(crate) fn number_arrow(&mut self, ui: &mut Ui, arrow: NodeId) -> Result<(), Error> {
        let field = parent(ui, arrow).ok_or(Error::InvalidHandle { node: arrow })?;
        let sign = if ui.has_class(arrow, "dec") { -1.0 } else { 1.0 };
        let v = value(ui, field) + sign * self.step_of(ui, field);
        self.set_number(ui, field, v)
    }

    pub(crate) fn number_key(&mut self, ui: &mut Ui, field: NodeId, key: &Key, mods: Modifiers) -> Result<bool, Error> {
        if is_readonly(ui, &self.n, field) {
            return Ok(false);
        }
        let step = self.step_of(ui, field);
        let v = value(ui, field);
        match key {
            Key::Up | Key::Right => self.set_number(ui, field, v + step)?,
            Key::Down | Key::Left => self.set_number(ui, field, v - step)?,
            // (a number input of a page: Enter submits its form, as in a browser)
            Key::Enter if is_page_input(ui, field) => self.submit_form(ui, field),
            Key::Enter => self.start_edit(ui, field)?,
            // the whole number is selected: the text event of this key
            // (it comes after the key) takes its place
            _ if self.starts_number(ui, field, key, mods) => self.start_edit(ui, field)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// True if `key` on the focused number-field `node` starts typing a
    /// new number: a digit, a sign or a decimal separator. Letters stay
    /// free for the app's shortcuts, as a number has none.
    pub(crate) fn starts_number(&self, ui: &Ui, node: NodeId, key: &Key, mods: Modifiers) -> bool {
        let typed = matches!(key, Key::Char(c) if c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | ',')) && !mods.ctrl && !mods.alt && !mods.logo;
        typed && crate::tree::is(ui, node, self.n.number) && !is_readonly(ui, &self.n, node)
    }

    /// The focus came to a widget by Tab or Shift+Tab. A widget whose text
    /// is in an inner field (a number-field) gives the keyboard to that
    /// field, with the whole text selected, so typing replaces the value
    /// at once (like a number input in a browser). The field is no Tab
    /// stop of its own (`focusable: false`), so the widget and its field
    /// are one stop.
    pub(crate) fn enter_field(&mut self, ui: &mut Ui) {
        let Some(node) = ui.focused().filter(|&f| crate::tree::is(ui, f, self.n.number)) else { return };
        let r = self.start_edit(ui, node);
        debug_assert!(r.is_ok(), "enter field: {r:?}");
    }

    // ---- dragging ---------------------------------------------------------

    pub(crate) fn number_drag(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let field = a.node;
        if a.event == "drag-start" {
            let v = value(ui, field);
            self.drag = Some(Drag { field, start: v, exact: v, last_dx: 0.0 });
        }
        let Some(mut d) = self.drag.filter(|d| d.field == field) else { return Ok(()) };
        if a.event == "drag-cancel" {
            self.drag = None;
            return self.set_number(ui, field, d.start);
        }
        let speed = match number(ui, field, self.n.speed) {
            s if s > 0.0 => s,
            _ => self.step_of(ui, field) / 4.0,
        };
        let fine = if a.mods.shift { 0.1 } else { 1.0 };
        // add up the movement since the last event, so Shift can change mid-drag
        d.exact += (a.dx - d.last_dx) as f64 * speed * fine;
        d.last_dx = a.dx;
        self.drag = (a.event != "drag-end").then_some(d);
        self.set_number(ui, field, d.exact)
    }

    // ---- typing -----------------------------------------------------------

    /// Turn the field into a text field with the whole number selected.
    pub(crate) fn start_edit(&mut self, ui: &mut Ui, field: NodeId) -> Result<(), Error> {
        if self.edit == Some(field) || is_readonly(ui, &self.n, field) {
            return Ok(());
        }
        self.commit_edit(ui)?;
        let editor = parts::part(ui, field, EDITOR)?;
        let text = digits_text(ui, &self.n, field)?;
        ui.set(editor, atoms::TEXT, text)?;
        ui.add_class(field, "editing")?;
        self.show_editor(ui, field, true)?;
        ui.focus(Some(editor));
        self.edit = Some(field);
        Ok(())
    }

    fn show_editor(&self, ui: &mut Ui, field: NodeId, on: bool) -> Result<(), Error> {
        for i in [DEC, VALUE, INC] {
            parts::show(ui, parts::part(ui, field, i)?, !on)?;
        }
        parts::show(ui, parts::part(ui, field, EDITOR)?, on)?;
        sync(ui, &self.n, field) // the label
    }

    /// Enter in the editor: keep the typed number, then submit the form of
    /// a number input of a page (HTML's implicit submission).
    pub(crate) fn submit_edit(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let field = self.edit;
        self.commit_edit(ui)?;
        if let Some(field) = field.filter(|&f| is_page_input(ui, f)) {
            self.submit_form(ui, field);
        }
        Ok(())
    }

    /// The form's submit action, when the field is in a form of the HTML
    /// preset and the rules let it go (see `Ui::implicit_submit`).
    fn submit_form(&mut self, ui: &mut Ui, field: NodeId) {
        if let Some(a) = ui.implicit_submit(field) {
            self.out.push(a);
        }
    }

    /// Keep the typed number (Enter, or a click elsewhere).
    pub(crate) fn commit_edit(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let Some(field) = self.edit else { return Ok(()) };
        let typed = ui.get(parts::part(ui, field, EDITOR)?, atoms::TEXT)?;
        let unit = string(ui, field, self.n.unit);
        self.end_edit(ui)?;
        let Some(text) = typed.as_str() else { return Ok(()) };
        let Some(v) = parse(text, &unit) else { return Ok(()) };
        self.set_number(ui, field, v)?;
        // a number input of a web page keeps the text as typed (`2.50`)
        if precision(ui, &self.n, field).is_none() {
            let t = text.trim();
            let t = t.strip_suffix(unit.trim()).unwrap_or(t).trim();
            ui.set(field, self.n.written, t)?;
            sync(ui, &self.n, field)?;
        }
        Ok(())
    }

    /// Throw the typed text away (Escape).
    pub(crate) fn cancel_edit(&mut self, ui: &mut Ui) {
        let r = self.end_edit(ui);
        debug_assert!(r.is_ok(), "cancel edit: {r:?}");
    }

    /// Show the number again. The keyboard goes back to the field, unless
    /// the user moved it elsewhere.
    fn end_edit(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let Some(field) = self.edit.take() else { return Ok(()) };
        let editor = parts::part(ui, field, EDITOR)?;
        if ui.focused() == Some(editor) || ui.editing() == Some(editor) {
            ui.focus(Some(field));
        }
        ui.remove_class(field, "editing")?;
        self.show_editor(ui, field, false)
    }

    /// Keep the typed number when the editor lost the keyboard (a click
    /// elsewhere, Tab, `Ui::focus`). Returns true if typing ended.
    pub(crate) fn edit_ended(&mut self, ui: &mut Ui) -> bool {
        let Some(field) = self.edit else { return false };
        let editor = crate::tree::children(ui, field).get(EDITOR).copied();
        if editor.is_none() {
            // the field is gone
            self.edit = None;
            return false;
        }
        if ui.editing() == editor {
            return false;
        }
        let r = self.commit_edit(ui);
        debug_assert!(r.is_ok(), "commit edit: {r:?}");
        true
    }
}

/// Is the field an `<input type="number">` of a page (the HTML preset)?
fn is_page_input(ui: &Ui, field: NodeId) -> bool {
    let ctx = ui.context();
    ctx.lookup_atom("input").is_some_and(|i| ctx.node(field).is_some_and(|n| n.alias == i))
}

/// The text in a field's editor while typing (for tests and tools).
pub fn editor_text(ui: &Ui, field: NodeId) -> Option<String> {
    let editor = *crate::tree::children(ui, field).get(EDITOR)?;
    let shown = ui.layout(editor).is_some_and(|l| l.rect.width > 0.0);
    match ui.get(editor, atoms::TEXT) {
        Ok(Value::String(s)) if shown => Some(s.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_parses() {
        assert_eq!(format_number(1.23456, 3, ""), "1.235");
        assert_eq!(format_number(-0.0001, 2, "°"), "0.00°");
        assert_eq!(format_number(45.0, 0, "°"), "45°");
        assert_eq!(format_number(1234.5, 1, ""), "1234.5"); // no group separators in a field
        let table = std::collections::HashMap::from([("locale.decimal".to_string(), ",".to_string()), ("locale.group".to_string(), ".".to_string())]);
        assert_eq!(format_number_in(&Locale::from_table(&table), 1234.5, 2, " m"), "1234,50 m");
        assert_eq!(parse(" 12,5 m", " m"), Some(12.5));
        assert_eq!(parse("90°", "°"), Some(90.0));
        assert_eq!(parse("abc", ""), None);
        assert_eq!(parse("inf", ""), None);
    }
}
