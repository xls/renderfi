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

pub mod carousel;
pub mod code;
pub mod datagrid;
pub mod dock;
pub mod nodegraph;
mod reuse;
pub mod skin;
pub mod tree;
pub mod widgets;

pub use widgets::{
    ACTION_PREFIX, Anchor, Composite, CompositeCx, LANG_DE, LANG_EN, ListSpec, STYLE, TOOLTIP_DELAY, Widgets, accordion, breadcrumbs, check, color, combo, date,
    date_picker, dialog, menu, number, password, property_grid, progress, radio, register, ruler, search, select, shortcut, slider, snap, tabs, time_picker, toast, toolbar,
    tree_view,
};
