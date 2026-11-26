//! Widgets for renderfi, built only on its public API.
//!
//! A widget here has no special access to the engine. It creates nodes,
//! sets properties and classes, reads layout rects, and reacts to the
//! [`renderfi::Action`]s that `Ui::input` returns. Anyone can write widgets
//! like these in their own crate.
//!
//! - [`dock`]: splits, tab groups and panels you can drag around
//!   (Blender / VS Code style).

pub mod dock;
mod tree;
