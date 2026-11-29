//! rf-editor: the engine of the run-time layout editor.
//!
//! An app in editor mode (`Ui::is_editor`) can be changed while it runs:
//! elements moved, added, deleted and wrapped, attributes and styles set.
//! The [`Editor`] does each change twice, as one undo step:
//!
//! - in the **running UI**: the same nodes stay, so the app keeps its
//!   state and its node ids;
//! - in the **text of the markup file** the element came from: only the
//!   bytes of the change, with the author's comments, layout and
//!   indentation kept (source.rs).
//!
//! [`Editor::diff`] shows what would be written, [`Editor::save`] writes
//! it, [`Editor::undo`] and [`Editor::redo`] go through the steps
//! (`rf_app_kit::undo::UndoStack`). CSS rule edits are the engine's live
//! style edits until the save writes them into the stylesheet files
//! (css.rs).
//!
//! The crate has no UI. The inspection protocol (rf-inspect) has a method
//! for every operation, the inspector (rf-inspector) shows the panels,
//! and [`Canvas`] is editing with the pointer in the app's own picture:
//! selection, handles, drag and drop (`Canvas::wants` keeps it to the
//! handles and the drops while the app keeps its input).
//!
//! ```
//! use renderfi::{Mode, Ui};
//! let mut ui = Ui::new();
//! ui.set_mode(Mode::Editor); // (debug mode too) keeps source positions and the text of markup
//! let root = ui.load_markup("<box id=\"page\">\n  <text>One</text>\n</box>").unwrap();
//! ui.set_root(root).unwrap();
//! let mut editor = rf_editor::Editor::new();
//! let two = editor.insert(&mut ui, root, None, "<text>Two</text>").unwrap();
//! editor.set_attribute(&mut ui, two, "class", Some("big")).unwrap();
//! let (diffs, _) = editor.diff(&ui);
//! assert!(diffs[0].diff.contains("+  <text class=\"big\">Two</text>"));
//! editor.undo(&mut ui);
//! editor.undo(&mut ui);
//! assert!(editor.diff(&ui).0.is_empty());
//! ```

mod canvas;
pub mod css;
mod editor;
mod palette;
pub mod lang;
pub mod source;

pub use canvas::{Canvas, Drop, Handle, HandleKind, handle_at, handles};
pub use editor::{Editor, FileDiff, SaveReport, Status};
pub use palette::{PaletteEntry, PaletteProp, palette};
