//! What `search-field` and `password-field` share: a box around an
//! `input` part. The input's text is the truth; the field's `text`
//! follows it after every edit, and setting `text` from code sets the input's.

use super::{Names, Widgets};
use crate::tree::{children, copy_props, string};
use renderfi::{Error, NodeId, TypeId, Ui, atoms};

/// The input part of a field.
pub(crate) fn input_of(ui: &Ui, field: NodeId, input: TypeId) -> Option<NodeId> {
    children(ui, field).iter().copied().find(|&c| crate::tree::is(ui, c, input))
}

/// The text typed in an input.
pub(crate) fn text(ui: &Ui, input: NodeId) -> String {
    string(ui, input, atoms::TEXT)
}

/// Show the field's placeholder in the input, and its `text` when code
/// changed it (after an edit the two are the same).
pub(crate) fn sync_input(ui: &mut Ui, field: NodeId, input: NodeId) -> Result<(), Error> {
    copy_props(ui, field, input, &[(atoms::PLACEHOLDER, atoms::PLACEHOLDER), (atoms::PLACEHOLDER_KEY, atoms::PLACEHOLDER_KEY)])?;
    let v = string(ui, field, atoms::TEXT);
    if text(ui, input) != v {
        ui.set(input, atoms::TEXT, v)?;
    }
    Ok(())
}

/// The focus moved: a field whose input has it gets the class `focused`
/// (CSS has no `:focus-within`). So does the focused segment of a
/// time-picker: the picker has `:focus`, the segment has none (see
/// `Ui::focus_target`).
pub(crate) fn focus_moved(ui: &mut Ui, n: &Names, old: Option<NodeId>, new: Option<NodeId>) -> Result<(), Error> {
    for (node, on) in [(old, false), (new, true)] {
        if let Some(s) = node.filter(|&s| ui.context().node(s).is_some() && crate::tree::is(ui, s, n.time.segment)) {
            super::shared::class_if(ui, s, "focused", on)?;
        }
        let field = node.and_then(|f| crate::tree::parent(ui, f));
        if let Some(f) = field.filter(|&f| crate::tree::is(ui, f, n.pack.search) || crate::tree::is(ui, f, n.pack.password)) {
            super::shared::class_if(ui, f, "focused", on)?;
        }
    }
    Ok(())
}

impl Widgets {
    /// The input was edited: the field's `text` follows. Returns the field.
    pub(crate) fn field_typed(&mut self, ui: &mut Ui, input: NodeId) -> Result<Option<NodeId>, Error> {
        let Some(field) = crate::tree::parent(ui, input) else { return Ok(None) };
        let t = text(ui, input);
        ui.set(field, atoms::TEXT, t)?;
        Ok(Some(field))
    }

    /// A click on a field outside its input: type in the input.
    pub(crate) fn field_focus(&mut self, ui: &mut Ui, field: NodeId) -> Result<(), Error> {
        let input = children(ui, field).iter().copied().find(|&c| ui.context().node(c).is_some_and(|x| ui.context().registry().is_a(x.ty, self.n.pack.input)));
        if input.is_some() && ui.editing() != input {
            ui.focus(input);
        }
        Ok(())
    }
}
