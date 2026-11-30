//! `select`: a drop-down list.
//!
//! ```text
//! <select id="shading" value="solid" on-change="shading">
//!   <option value="solid" text-key="shading.solid">Solid</option>
//!   <option value="wire">Wire</option>
//! </select>
//! ```
//!
//! The options can also come from a data list:
//! `<select><repeat each={modes}><option value={item.id} text={item.name}/></repeat></select>`.
//!
//! A click opens the list under the select (above it when there is no
//! room). Keys on a focused select: Up/Down choose the option before or
//! after; Enter or Space open the list. In the list: Up/Down, Home/End,
//! Enter, Escape. A change sends the select's `on-change` action; read it
//! with [`value`] and [`index`].
//!
//! As on the web, a select whose `value` is not set and that has no
//! `placeholder` chooses its first option that is not disabled.
//!
//! Parts: `select-text` (the chosen option's text) and an `svg.select-arrow`.

use super::list::ListSpec;
use super::{Anchor, Names, Widgets, parts};
use crate::tree::{children, copy_props, flag, is, screen_rect, string, type_id};
use renderfi::{Error, Key, NodeId, TypeId, Ui, atoms};

/// The value of the chosen option ("" when none). A select whose `value`
/// is not set chooses its first option that is not disabled.
pub fn value(ui: &Ui, select: NodeId) -> String {
    let ctx = ui.context();
    let (value, placeholder) = (ctx.intern("value"), ctx.intern("placeholder"));
    match first_choice(ui, select, &options(ui, select), value, placeholder) {
        Some(o) => option_value(ui, o),
        None => string(ui, select, value),
    }
}

/// As on the web: a select whose value was never set (and that has no
/// placeholder to show) chooses its first option that is not disabled.
/// It is shown and read, not written: a value bound to data stays the
/// data's.
fn first_choice(ui: &Ui, select: NodeId, options: &[NodeId], value: renderfi::Atom, placeholder: renderfi::Atom) -> Option<NodeId> {
    if ui.context().get_set(select, value).is_some() || !string(ui, select, placeholder).is_empty() {
        return None;
    }
    options.iter().copied().find(|&o| !flag(ui, o, atoms::DISABLED))
}

/// The index of the chosen option among [`options`].
pub fn index(ui: &Ui, select: NodeId) -> Option<usize> {
    let v = value(ui, select);
    options(ui, select).iter().position(|&o| option_value(ui, o) == v)
}

/// The `option` nodes of a select, in order (also those inside a `repeat`).
pub fn options(ui: &Ui, select: NodeId) -> Vec<NodeId> {
    type_id(ui, "option").map_or_else(|_| Vec::new(), |ty| options_of(ui, select, ty))
}

/// Choose the option with this value and show it. Sends no action.
pub fn set_value(ui: &mut Ui, select: NodeId, value: &str) -> Result<(), Error> {
    ui.set(select, "value", value)?;
    let n = Names::new(ui)?;
    sync(ui, &n, select)
}

/// The value of an option: its `value`, else its text. A `value` that is
/// set and empty is the value "" (as in HTML: `<option value="">Size</option>`
/// is the choice of a select whose value is "").
pub(crate) fn option_value(ui: &Ui, option: NodeId) -> String {
    let ctx = ui.context();
    match ctx.get_set(option, ctx.intern("value")) {
        Some(renderfi::Value::String(v)) => v.to_string(),
        _ => string(ui, option, atoms::TEXT),
    }
}

pub(crate) fn options_of(ui: &Ui, select: NodeId, option: TypeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = children(ui, select).iter().rev().copied().collect();
    while let Some(n) = stack.pop() {
        if is(ui, n, option) {
            out.push(n);
        } else {
            stack.extend(children(ui, n).iter().rev());
        }
    }
    out
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, select: NodeId) -> Result<(), Error> {
    if !parts::built(ui, select, n.select_text) {
        parts::add(ui, select, 0, "select-text", "")?;
        parts::icon(ui, select, 1, "rf-down", "select-arrow")?;
    }
    let text = parts::part(ui, select, 0)?;
    let options = options_of(ui, select, n.option);
    // as in browsers, the select is as wide as its widest option, not as
    // the chosen one: the text part is measured with all of them
    let all: Vec<String> = options.iter().map(|&o| ui.shown_text(o).replace('\n', " ")).collect();
    let all = all.join("\n");
    if string(ui, text, atoms::SIZE_TEXT) != all {
        ui.set(text, atoms::SIZE_TEXT, all.as_str())?;
    }
    let chosen = first_choice(ui, select, &options, n.value, n.placeholder).or_else(|| {
        let value = string(ui, select, n.value);
        options.iter().copied().find(|&o| option_value(ui, o) == value)
    });
    match chosen {
        Some(o) => copy_props(ui, o, text, &[(atoms::TEXT, atoms::TEXT), (atoms::TEXT_KEY, atoms::TEXT_KEY)]),
        None => {
            ui.set(text, atoms::TEXT_KEY, renderfi::Value::Null)?;
            ui.set(text, atoms::TEXT, string(ui, select, n.placeholder))
        }
    }
}

impl Widgets {
    pub(crate) fn open_select(&mut self, ui: &mut Ui, select: NodeId) -> Result<(), Error> {
        let sources = options_of(ui, select, self.n.option);
        let current = index(ui, select);
        let anchor = Anchor::Below(screen_rect(ui, select).ok_or(Error::InvalidHandle { node: select })?);
        self.open_list(ui, select, anchor, ListSpec { sources: &sources, class: "select-popup", role: "listbox", item_role: "option", current, keep_focus: false })
    }

    /// Set the value from the user: show it and send `on-change` if it changed.
    pub(crate) fn set_select(&mut self, ui: &mut Ui, select: NodeId, v: &str) -> Result<(), Error> {
        if value(ui, select) == v {
            return Ok(());
        }
        ui.set(select, self.n.value, v)?;
        sync(ui, &self.n, select)?;
        self.emit_change(ui, select);
        Ok(())
    }

    pub(crate) fn select_key(&mut self, ui: &mut Ui, select: NodeId, key: &Key) -> Result<bool, Error> {
        match key {
            Key::Enter | Key::Char(' ') => self.open_select(ui, select).map(|_| true),
            Key::Up | Key::Down => {
                let opts = options_of(ui, select, self.n.option);
                if opts.is_empty() {
                    return Ok(true);
                }
                let i = match (index(ui, select), key) {
                    (None, _) => 0,
                    (Some(i), Key::Up) => i.saturating_sub(1),
                    (Some(i), _) => (i + 1).min(opts.len() - 1),
                };
                let v = option_value(ui, opts[i]);
                self.set_select(ui, select, &v).map(|_| true)
            }
            _ => Ok(false),
        }
    }
}
