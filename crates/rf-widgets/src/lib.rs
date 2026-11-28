//! Widgets for renderfi, built only on its public API.
//!
//! A widget here has no special access to the engine. It registers node
//! types, creates nodes, sets properties and classes, reads layout rects,
//! and reacts to the [`renderfi::Action`]s that `Ui::input` returns. Anyone
//! can write widgets like these in their own crate.
//!
//! - [`dock`]: splits, tab groups and panels you can drag around
//!   (Blender / VS Code style).
//! - [`Widgets`]: form and editor widgets: [`select`], [`menu`]s and
//!   context menus, [`check`]box and toggle, [`slider`], [`number`] field
//!   (Blender style), [`color`] picker, tooltips and `button`, and the
//!   [`tree_view`] outliner (100,000 items stay fast), the [`property_grid`]
//!   inspector, [`dialog`]s (modal or not, with `confirm` and `prompt`),
//!   [`drawer`]s (sheets that slide in from an edge),
//!   [`toast`] notifications, the [`combo`]-box, the [`date_picker`] and
//!   [`time_picker`] ([`date`] has the calendar math); [`toolbar`]s, [`tabs`],
//!   [`accordion`], [`radio`] groups and segmented controls, [`progress`]
//!   bars and spinners, [`breadcrumbs`], [`search`] and [`password`] fields.
//!   See the [`widgets`] module for how to use them.
//! - [`datagrid`]: a table for a lot of data, in the class of a spreadsheet
//!   (a native widget; a million rows stay fast).
//! - [`Composite`]: write a widget like these in your own crate and
//!   register it with [`Widgets::register_composite`].
//! - [`code`]: a code editor for IDEs and shader editors (a native widget
//!   on `rf_text::TextBuffer`, highlighted by `rf-syntax`; a million lines
//!   stay fast).
//! - [`carousel`]: slides moved by a swipe, keys, arrows and dots or by
//!   themselves, with slide, fade, coverflow and cube effects (a native
//!   widget that places its children with transforms).
//! - [`nodegraph`]: a node editor written as a native widget (it draws and
//!   handles input itself; see `renderfi::native`).
//! - [`skin`]: whole looks for all of the above as plain CSS files, to
//!   switch at run time.

// Helpers that only some groups use are unused when those groups are off.
#![cfg_attr(
    not(all(
        feature = "basic", feature = "tree-view", feature = "data-grid", feature = "property-grid", feature = "dock", feature = "pickers",
        feature = "code-editor", feature = "node-graph", feature = "skins"
    )),
    allow(dead_code, unused_imports)
)]

#[cfg(feature = "basic")]
pub mod carousel;
#[cfg(feature = "code-editor")]
pub mod code;
#[cfg(feature = "data-grid")]
pub mod datagrid;
#[cfg(feature = "dock")]
pub mod dock;
mod missing;
#[cfg(feature = "basic")]
mod off;
#[cfg(all(feature = "basic", not(feature = "data-grid")))]
use off::datagrid;
#[cfg(feature = "node-graph")]
pub mod nodegraph;
#[cfg(any(feature = "tree-view", feature = "data-grid"))]
mod reuse;
pub mod skin;
pub mod tree;
#[cfg(feature = "basic")]
pub mod widgets;

#[cfg(feature = "basic")]
pub use widgets::{
    ACTION_PREFIX, Anchor, Composite, CompositeCx, LANG_DE, LANG_EN, ListSpec, STYLE, Syncer, TOOLTIP_DELAY, Widgets, accordion, icon_names, breadcrumbs, check, combo, dialog, drawer, menu, number,
    password, progress, radio, ruler, search, select, shortcut, slider, snap, tabs, toast, toolbar,
};
#[cfg(feature = "pickers")]
pub use widgets::{color, date, date_picker, time_picker};
#[cfg(feature = "property-grid")]
pub use widgets::property_grid;
#[cfg(feature = "tree-view")]
pub use widgets::tree_view;

/// Register the node types and icons of every widget group this build has
/// (see the crate's Cargo features). Call it once, before loading markup
/// that uses them. Markup that uses a widget of a group that is off gets
/// an error that names the feature to turn on.
pub fn register(ui: &mut renderfi::Ui) -> Result<(), renderfi::Error> {
    #[cfg(feature = "basic")]
    widgets::register(ui)?;
    #[cfg(feature = "data-grid")]
    datagrid::register(ui)?;
    #[cfg(feature = "code-editor")]
    code::register(ui)?;
    missing::explain(ui);
    Ok(())
}
