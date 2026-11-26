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
//!   [`tree_view`] outliner (100,000 items stay fast), and the
//!   [`property_grid`] inspector.
//!   See the [`widgets`] module for how to use them.
//! - [`datagrid`]: a table for a lot of data, in the class of a spreadsheet
//!   (a native widget; a million rows stay fast).
//! - [`nodegraph`]: a node editor written as a native widget (it draws and
//!   handles input itself; see `renderfi::native`).

pub mod datagrid;
pub mod dock;
pub mod nodegraph;
pub mod tree;
pub mod widgets;

pub use widgets::{ACTION_PREFIX, STYLE, TOOLTIP_DELAY, Widgets, check, color, menu, number, property_grid, register, ruler, select, shortcut, slider, snap, tree_view};
