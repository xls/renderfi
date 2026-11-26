//! `checkbox` and `toggle` (a switch).
//!
//! ```text
//! <checkbox checked on-change="bevel" text-key="mod.bevel">Bevel</checkbox>
//! <toggle on-change="snap">Snap</toggle>
//! ```
//!
//! The state is the core `checked` property, so CSS can use `:checked`.
//! A click, or Space / Enter on a focused one, flips it and sends the
//! `on-change` action. Parts: `check-box` with an `svg.check-mark` (or
//! `toggle-track` with a `toggle-knob`) and a `text.check-label`.

use super::{Names, Widgets, parts};
use crate::tree::{copy_props, flag, is};
use renderfi::{Error, NodeId, Ui, atoms};

/// Is it checked (on)?
pub fn checked(ui: &Ui, node: NodeId) -> bool {
    flag(ui, node, atoms::CHECKED)
}

/// Check or uncheck it. Sends no action.
pub fn set_checked(ui: &mut Ui, node: NodeId, on: bool) -> Result<(), Error> {
    ui.set(node, atoms::CHECKED, on)
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, node: NodeId) -> Result<(), Error> {
    let toggle = is(ui, node, n.toggle);
    let first = if toggle { n.toggle_track } else { n.check_box };
    if !parts::built(ui, node, first) {
        if toggle {
            let track = parts::add(ui, node, 0, "toggle-track", "")?;
            parts::add(ui, track, 0, "toggle-knob", "")?;
        } else {
            let bx = parts::add(ui, node, 0, "check-box", "")?;
            parts::icon(ui, bx, 0, "rf-check", "check-mark")?;
        }
        parts::add(ui, node, 1, "text", "check-label")?;
    }
    let label = parts::part(ui, node, 1)?;
    copy_props(ui, node, label, &[(atoms::TEXT, atoms::TEXT), (atoms::TEXT_KEY, atoms::TEXT_KEY)])?;
    let has_text = ui.context().get_set(label, atoms::TEXT).is_some() || ui.context().get_set(label, atoms::TEXT_KEY).is_some();
    parts::show(ui, label, has_text)
}

impl Widgets {
    pub(crate) fn toggle_check(&mut self, ui: &mut Ui, node: NodeId) -> Result<(), Error> {
        set_checked(ui, node, !checked(ui, node))?;
        self.emit_change(ui, node);
        Ok(())
    }
}
