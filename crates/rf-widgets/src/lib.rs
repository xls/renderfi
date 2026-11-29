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
pub mod overlay;
#[cfg(feature = "basic")]
mod off;
#[cfg(all(feature = "basic", not(feature = "data-grid")))]
use off::datagrid;
#[cfg(feature = "node-graph")]
pub mod nodegraph;
#[cfg(any(feature = "tree-view", feature = "data-grid"))]
mod reuse;
pub mod skin;
pub mod sort;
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
#[cfg(all(feature = "basic", feature = "code-editor"))]
pub use widgets::{FindBarNodes, FindMode};
#[cfg(feature = "property-grid")]
pub use widgets::property_grid;
#[cfg(feature = "tree-view")]
pub use widgets::tree_view;

/// What [`install`] puts into a UI. The default is everything this build
/// has (see the crate's Cargo features). A group that the build leaves
/// out is skipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WidgetsInfo {
    /// The default look: the stylesheet `widgets` ([`STYLE`]). It reads
    /// theme variables with fallbacks. Your own stylesheets come after it
    /// and can change it. `false`: the widgets have no look (a test of
    /// structure, or a look of your own).
    pub style: bool,
    /// The docking types (`dock`, `dock-split`, `dock-area`, `dock-panel`).
    pub dock: bool,
    /// The `code-editor`.
    pub code_editor: bool,
    /// The `data-grid`.
    pub data_grid: bool,
    /// The `node-graph`.
    pub node_graph: bool,
}

impl Default for WidgetsInfo {
    fn default() -> WidgetsInfo {
        WidgetsInfo { style: true, dock: true, code_editor: true, data_grid: true, node_graph: true }
    }
}

impl WidgetsInfo {
    /// Everything, without the default look.
    pub fn unstyled() -> WidgetsInfo {
        WidgetsInfo { style: false, ..WidgetsInfo::default() }
    }
}

fn has_type(ui: &renderfi::Ui, name: &str) -> bool {
    let ctx = ui.context();
    ctx.lookup_atom(name).is_some_and(|a| ctx.registry().find(a).is_some())
}

/// Put the widgets into a UI: the node types and icons of every widget
/// group that this build has and `info` asks for, and the default look.
/// Call it before you load markup that uses the widgets. A second call
/// adds only what is not there yet, so it is safe to call it again.
///
/// Markup that uses a widget of a group that is off gets an error that
/// names the Cargo feature to turn on.
///
/// This makes the types and the look, which is all that code needs that
/// only draws. An app also needs the widgets' behaviour: use
/// [`Widgets::install`], which calls this and returns the [`Widgets`].
pub fn install(ui: &mut renderfi::Ui, info: &WidgetsInfo) -> Result<(), renderfi::Error> {
    #[cfg(feature = "basic")]
    if !has_type(ui, "slider") {
        widgets::register(ui)?;
    }
    #[cfg(feature = "data-grid")]
    if info.data_grid && !has_type(ui, "data-grid") {
        datagrid::register(ui)?;
    }
    #[cfg(feature = "code-editor")]
    if info.code_editor && !has_type(ui, "code-editor") {
        code::register(ui)?;
    }
    #[cfg(feature = "dock")]
    if info.dock && !has_type(ui, "dock-split") {
        dock::register(ui)?;
    }
    #[cfg(feature = "node-graph")]
    if info.node_graph && !has_type(ui, "node-graph") {
        nodegraph::register(ui)?;
    }
    missing::explain(ui);
    #[cfg(feature = "basic")]
    if info.style && !ui.stylesheet_names().any(|n| n == skin::STYLE_SHEET) {
        ui.set_stylesheet(skin::STYLE_SHEET, STYLE).map_err(|_| renderfi::Error::InvalidArgument("the default widget stylesheet does not parse"))?;
    }
    let _ = info;
    Ok(())
}
