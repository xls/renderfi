//! The child nodes a widget shows (arrows, thumbs, labels), and keeping
//! them in sync with the widget's properties.

use super::{Names, WidgetKind, check, color, combo, date_picker, dialog, menu, number, ruler, select, slider, time_picker};
pub(crate) use crate::tree::{add, icon, part, show};
use crate::tree::{children, is};
use renderfi::{Error, NodeId, TypeId, Ui};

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
        // synced by `Widgets::sync_kind`, which has the widget's code
        WidgetKind::Custom(_) => Ok(()),
        WidgetKind::Dialog => dialog::sync(ui, n, node),
        WidgetKind::Combo => combo::sync(ui, n, node),
        WidgetKind::Date => date_picker::sync(ui, n, node),
        WidgetKind::Time => time_picker::sync(ui, n, node),
        // a property-grid's rows follow its schema (see property_grid)
        WidgetKind::Grid => Ok(()),
    }
}

/// True if the parts are there: the first child has the type of the first part.
pub(crate) fn built(ui: &Ui, node: NodeId, first: TypeId) -> bool {
    children(ui, node).first().is_some_and(|&c| is(ui, c, first))
}
