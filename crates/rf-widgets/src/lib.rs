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
//!   [`tree_view`] outliner (100,000 items stay fast).
//!   See the [`widgets`] module for how to use them.
//! - [`Composite`]: write a widget like these in your own crate and
//!   register it with [`Widgets::register_composite`].
//! - [`nodegraph`]: a node editor written as a native widget (it draws and
//!   handles input itself; see `renderfi::native`).

pub mod dock;
pub mod nodegraph;
pub mod tree;
pub mod widgets;

pub use widgets::{ACTION_PREFIX, Anchor, Composite, CompositeCx, ListSpec, STYLE, TOOLTIP_DELAY, Widgets, check, color, menu, number, register, ruler, select, shortcut, slider, snap, tree_view};
