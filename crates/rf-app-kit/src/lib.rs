//! rf-app-kit: pieces most apps need, on top of renderfi.
//!
//! - [`undo`]: an [`UndoStack`] of [`Command`]s with merging, transactions,
//!   limits and a saved ("clean") state. It knows nothing about the UI, so
//!   it works for any document.
//! - [`history`]: undo for a renderfi UI: [`SetValue`] commands for
//!   properties and data, a [`ValueTracker`] that records the user's widget
//!   changes for free, and an [`UndoMenu`] that keeps the Edit menu's
//!   Undo and Redo items right ("Undo Move Cube", disabled when empty).
//! - [`form`]: form validation. Rules in the markup (`required`,
//!   `min-length`, `pattern`, ...), `:invalid` / `:user-invalid` states for
//!   CSS, error messages from the language table, and a submit action only
//!   when every field is right.
//! - [`pattern`]: the small, safe regex subset behind the `pattern` rule.
//!
//! Number and date formatting per language is in the engine itself
//! (`renderfi::locale`), because `text-args` placeholders use it.
//!
//! Why a crate of its own: none of this needs engine internals. Like
//! rf-widgets, it uses only the public renderfi API, so apps that do not
//! want it do not pay for it.

pub mod form;
pub mod history;
pub use renderfi::pattern;
pub mod undo;

pub use form::{Forms, Message};
pub use history::{HasUi, SetValue, Target, UndoMenu, ValueTracker};
pub use pattern::Pattern;
pub use undo::{Command, Context, Group, Limit, Owned, UndoStack};

/// Register the node types of this crate (`form`, `field-error`). Call it
/// once before loading markup that uses them.
pub fn register(ui: &mut renderfi::Ui) -> Result<(), renderfi::Error> {
    form::register(ui)
}
