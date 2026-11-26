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
//!   throws it away.
//! - The arrows at the sides (and Up/Down/Left/Right on a focused field)
//!   add or take away one `step`.
//!
//! The value is rounded to `precision` digits and kept in `[min, max]`.
//! Every change sends the `on-change` action; read it with [`value`].
//!
//! Parts: `number-arrow.dec`, `number-label` (the `text`), `number-value`,
//! `number-arrow.inc`, and `number-editor` (an input, shown while typing).
//! The arrows lie over the ends of the field, so the number gets the whole
//! width; the default look shows them only on hover.
//! The field has the class `editing` while typing.

use super::{Names, Widgets, parts};
use crate::tree::{copy_props, number, parent, screen_rect, string};
use renderfi::{Action, Error, Input, Key, Modifiers, NodeId, PointerButton, Ui, Value, atoms};

/// Part positions.
const DEC: usize = 0;
const LABEL: usize = 1;
const VALUE: usize = 2;
const INC: usize = 3;
const EDITOR: usize = 4;

/// A number being typed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Edit {
    field: NodeId,
    editor: NodeId,
    /// The editor must still get the keyboard (it needs a layout first).
    focus_pending: bool,
}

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
    ui.set(field, n.value, limit(ui, &n, field, v))?;
    sync(ui, &n, field)
}

/// `v` with `precision` digits after the point and `unit` after it.
pub fn format_number(v: f64, precision: usize, unit: &str) -> String {
    // + 0.0 turns -0 into 0
    format!("{:.*}{unit}", precision, round_to(v, precision) + 0.0)
}

fn round_to(v: f64, precision: usize) -> f64 {
    let f = 10f64.powi(precision.min(15) as i32);
    (v * f).round() / f
}

fn precision(ui: &Ui, n: &Names, field: NodeId) -> usize {
    number(ui, field, n.precision).max(0.0) as usize
}

/// Round to the precision and keep in range.
fn limit(ui: &Ui, n: &Names, field: NodeId, v: f64) -> f64 {
    let (min, max) = (number(ui, field, n.min), number(ui, field, n.max));
    round_to(v, precision(ui, n, field)).clamp(min.min(max), max)
}

/// Read typed text: the unit and spaces are optional, a comma works as a point.
fn parse(text: &str, unit: &str) -> Option<f64> {
    let t = text.trim();
    let t = t.strip_suffix(unit.trim()).unwrap_or(t).trim().replace(',', ".");
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, field: NodeId) -> Result<(), Error> {
    if !parts::built(ui, field, n.number_arrow) {
        let dec = parts::add(ui, field, DEC, "number-arrow", "dec")?;
        ui.set(dec, atoms::LEFT, 0.0)?;
        parts::icon(ui, dec, 0, "rf-left", "")?;
        parts::add(ui, field, LABEL, "number-label", "")?;
        parts::add(ui, field, VALUE, "number-value", "")?;
        let inc = parts::add(ui, field, INC, "number-arrow", "inc")?;
        ui.set(inc, atoms::RIGHT, 0.0)?;
        parts::icon(ui, inc, 0, "rf-right", "")?;
        parts::add(ui, field, EDITOR, "number-editor", "")?;
        // the field itself is the slider; the arrows repeat what the keys do
        for i in [DEC, VALUE, INC] {
            ui.set(parts::part(ui, field, i)?, atoms::ROLE, atoms::NONE)?;
        }
    }
    let label = parts::part(ui, field, LABEL)?;
    copy_props(ui, field, label, &[(atoms::TEXT, atoms::TEXT), (atoms::TEXT_KEY, atoms::TEXT_KEY)])?;
    let has_label = ui.context().get_set(label, atoms::TEXT).is_some() || ui.context().get_set(label, atoms::TEXT_KEY).is_some();
    let editing = ui.has_class(field, "editing");
    parts::show(ui, label, has_label && !editing)?;
    let text = format_number(number(ui, field, n.value), precision(ui, n, field), &string(ui, field, n.unit));
    // no-break spaces: "1.25 m" stays on one line in a narrow field
    ui.set(parts::part(ui, field, VALUE)?, atoms::TEXT, text.replace(' ', "\u{a0}"))
}

impl Widgets {
    /// Change the value from the user: round, show, send `on-change` if it changed.
    fn set_number(&mut self, ui: &mut Ui, field: NodeId, v: f64) -> Result<(), Error> {
        let v = limit(ui, &self.n, field, v);
        if v == value(ui, field) {
            return Ok(());
        }
        ui.set(field, self.n.value, v)?;
        sync(ui, &self.n, field)?;
        self.emit_change(ui, field);
        Ok(())
    }

    fn step_of(&self, ui: &Ui, field: NodeId) -> f64 {
        number(ui, field, self.n.step)
    }

    pub(crate) fn number_arrow(&mut self, ui: &mut Ui, arrow: NodeId) -> Result<(), Error> {
        let field = parent(ui, arrow).ok_or(Error::InvalidHandle)?;
        let sign = if ui.has_class(arrow, "dec") { -1.0 } else { 1.0 };
        let v = value(ui, field) + sign * self.step_of(ui, field);
        self.set_number(ui, field, v)
    }

    pub(crate) fn number_key(&mut self, ui: &mut Ui, field: NodeId, key: &Key) -> Result<bool, Error> {
        let step = self.step_of(ui, field);
        let v = value(ui, field);
        match key {
            Key::Up | Key::Right => self.set_number(ui, field, v + step)?,
            Key::Down | Key::Left => self.set_number(ui, field, v - step)?,
            Key::Enter => self.start_edit(ui, field)?,
            _ => return Ok(false),
        }
        Ok(true)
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
        let fine = if self.mods.shift { 0.1 } else { 1.0 };
        // add up the movement since the last event, so Shift can change mid-drag
        d.exact += (a.dx - d.last_dx) as f64 * speed * fine;
        d.last_dx = a.dx;
        self.drag = (a.event != "drag-end").then_some(d);
        self.set_number(ui, field, d.exact)
    }

    // ---- typing -----------------------------------------------------------

    /// Turn the field into a text field.
    pub(crate) fn start_edit(&mut self, ui: &mut Ui, field: NodeId) -> Result<(), Error> {
        if self.edit.is_some_and(|e| e.field == field) {
            return Ok(());
        }
        self.commit_edit(ui)?;
        let editor = parts::part(ui, field, EDITOR)?;
        let text = format_number(value(ui, field), precision(ui, &self.n, field), "");
        ui.set(editor, atoms::TEXT, text)?;
        ui.add_class(field, "editing")?;
        self.show_editor(ui, field, true)?;
        self.edit = Some(Edit { field, editor, focus_pending: true });
        Ok(())
    }

    fn show_editor(&self, ui: &mut Ui, field: NodeId, on: bool) -> Result<(), Error> {
        for i in [DEC, VALUE, INC] {
            parts::show(ui, parts::part(ui, field, i)?, !on)?;
        }
        parts::show(ui, parts::part(ui, field, EDITOR)?, on)?;
        sync(ui, &self.n, field) // the label
    }

    /// Keep the typed number (Enter, or a click elsewhere).
    pub(crate) fn commit_edit(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let Some(e) = self.edit else { return Ok(()) };
        let typed = ui.get(e.editor, atoms::TEXT)?;
        let unit = string(ui, e.field, self.n.unit);
        self.end_edit(ui)?;
        match typed.as_str().and_then(|t| parse(t, &unit)) {
            Some(v) => self.set_number(ui, e.field, v),
            None => Ok(()),
        }
    }

    /// Throw the typed text away (Escape).
    pub(crate) fn cancel_edit(&mut self, ui: &mut Ui) {
        let r = self.end_edit(ui);
        debug_assert!(r.is_ok(), "cancel edit: {r:?}");
    }

    fn end_edit(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let Some(e) = self.edit.take() else { return Ok(()) };
        if ui.editing() == Some(e.editor) {
            // there is no API to stop editing: Escape does it
            ui.input(Input::Key { key: Key::Escape, pressed: true, mods: Modifiers::default() });
        }
        ui.remove_class(e.field, "editing")?;
        self.show_editor(ui, e.field, false)
    }

    /// Per frame: give the new editor the keyboard, and keep the number
    /// when the user clicked elsewhere. Returns true if something changed.
    pub(crate) fn edit_frame(&mut self, ui: &mut Ui) -> bool {
        let Some(mut e) = self.edit else { return false };
        if ui.context().node(e.editor).is_none() {
            self.edit = None;
            return false;
        }
        if e.focus_pending {
            // there is no API to start editing: click into the field and
            // select all, like the user would
            let Some(r) = screen_rect(ui, e.editor).filter(|r| r.width > 0.0) else { return false };
            let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
            ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
            ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
            ui.input(Input::Key { key: Key::Char('a'), pressed: true, mods: Modifiers { ctrl: true, ..Modifiers::default() } });
            e.focus_pending = false;
            self.edit = Some(e);
            return true;
        }
        if ui.editing() != Some(e.editor) {
            let r = self.commit_edit(ui);
            debug_assert!(r.is_ok(), "commit edit: {r:?}");
            return true;
        }
        false
    }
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
        assert_eq!(parse(" 12,5 m", " m"), Some(12.5));
        assert_eq!(parse("90°", "°"), Some(90.0));
        assert_eq!(parse("abc", ""), None);
        assert_eq!(parse("inf", ""), None);
    }
}
