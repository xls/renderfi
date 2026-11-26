//! The child nodes a widget shows (arrows, thumbs, labels), and keeping
//! them in sync with the widget's properties.

use super::{Names, WidgetKind, check, color, menu, number, ruler, select, slider};
use crate::tree::{children, is};
use renderfi::{Error, NodeId, TypeId, Ui, atoms};

/// Build the parts of a widget if it has none yet, then show its state.
pub(crate) fn sync(ui: &mut Ui, n: &Names, node: NodeId, kind: WidgetKind) -> Result<(), Error> {
    match kind {
        WidgetKind::Select => select::sync(ui, n, node),
        WidgetKind::Menu => menu::sync(ui, n, node),
        WidgetKind::Check => check::sync(ui, n, node),
        WidgetKind::Slider => slider::sync(ui, n, node),
        WidgetKind::Number => number::sync(ui, n, node),
        WidgetKind::Color => color::sync(ui, n, node),
        WidgetKind::Ruler => ruler::sync(ui, n, node),
        // a tree-view's rows follow its model (see tree_view)
        WidgetKind::Tree => Ok(()),
    }
}

/// True if the parts are there: the first child has the type of the first part.
pub(crate) fn built(ui: &Ui, node: NodeId, first: TypeId) -> bool {
    children(ui, node).first().is_some_and(|&c| is(ui, c, first))
}

/// Add a part of type `ty` with `class` (may be empty) at position `index` of `parent`.
pub(crate) fn add(ui: &mut Ui, parent: NodeId, index: usize, ty: &str, class: &str) -> Result<NodeId, Error> {
    let node = ui.add(None, ty, "")?;
    if !class.is_empty() {
        ui.set(node, atoms::CLASS, class)?;
    }
    ui.insert_child(parent, index, node)?;
    Ok(node)
}

/// Add an icon (an svg registered by `register`) to `parent`. A press on
/// it goes to the nearest handler above it, like on any other child.
pub(crate) fn icon(ui: &mut Ui, parent: NodeId, index: usize, src: &str, class: &str) -> Result<NodeId, Error> {
    let node = add(ui, parent, index, "svg", class)?;
    ui.set(node, atoms::SRC, src)?;
    Ok(node)
}

/// The `i`-th child of `node` (parts come first).
pub(crate) fn part(ui: &Ui, node: NodeId, i: usize) -> Result<NodeId, Error> {
    children(ui, node).get(i).copied().ok_or(Error::InvalidHandle)
}

/// Show or hide a node (`display: none`).
/// Showing goes back to the stylesheet's display, or to `flex` when the
/// type hides the node by default.
pub(crate) fn show(ui: &mut Ui, node: NodeId, on: bool) -> Result<(), Error> {
    use renderfi::Value;
    if !on {
        return ui.set(node, atoms::DISPLAY, atoms::NONE);
    }
    ui.set(node, atoms::DISPLAY, Value::Null)?;
    if ui.get(node, atoms::DISPLAY)? == Value::Atom(atoms::NONE) {
        ui.set(node, atoms::DISPLAY, atoms::FLEX)?;
    }
    Ok(())
}
