//! Popups of native widgets in the top layer.
//!
//! A native widget draws itself, and its drawing is cut at its own box
//! and at every scroll container around it. A completion list, a tooltip
//! or a list of choices must not be cut. So the widget does not draw
//! them: it describes them as [`OverlaySpec`]s, and the widgets
//! ([`crate::Widgets`]) make real nodes from them in the top layer, at a
//! place the widget gives in its own coordinates. The nodes are placed
//! below the place (above it when there is no room below) and kept
//! inside the window. Their look is CSS, and the owner's
//! `::part(popup)`, `::part(popup-row)`, ... reach them.
//!
//! A list is a scroll container with at most a few rows in view (CSS sets
//! how many: `max-height` of `native-popup-list`), with the normal scroll
//! bar; the selected row is kept in view. A popup can have a companion
//! window, `details`: a doc beside it (right of it, else left, else below)
//! with its own size limits and scrolling, so the popup never changes size
//! because of the doc. `doc` and `details` are Markdown-like text: code
//! spans, bold, italic, lists, links, code blocks and paragraphs.
//!
//! The widget keeps the keyboard: the popups never take the focus. A
//! click on a row calls the source's `pick`.
//!
//! To give a native widget popups, register an [`OverlaySource`] for its
//! type with `Widgets::register_overlays`. The code editor does this for
//! its completion list, signature help and hover tooltip.

use renderfi::native::Rect;
use renderfi::{NodeId, Ui};

/// One popup a native widget wants to show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverlaySpec {
    /// What it is: a class of the popup node, and so a part name of the
    /// owner (`code-editor::part(completion)`). Also the name `pick` gets.
    pub key: &'static str,
    /// The place it belongs to, in the owner's local coordinates (a
    /// caret's line): the popup goes below it, or above it when
    /// `above` is set or there is no room below.
    pub anchor: Rect,
    /// Prefer the room above the anchor (signature help, tooltips).
    pub above: bool,
    /// A role for screen readers: `listbox`, `tooltip`.
    pub role: &'static str,
    /// The rows of a list. Empty: no list.
    pub rows: Vec<OverlayRow>,
    /// The selected row (an index into `rows`).
    pub selected: Option<usize>,
    /// Text pieces in a line; a piece with a class gets it (`active`).
    pub text: Vec<(String, &'static str)>,
    /// More text under the line (a doc), Markdown-like.
    pub doc: String,
    /// The companion window beside the popup (the doc of the selected
    /// item), Markdown-like. Empty: none.
    pub details: String,
    /// The width of the popup in pixels (0: as wide as its content). Give
    /// a list one width for all its items, so it stays the same while
    /// the user types and scrolls.
    pub width: f32,
    /// A picture: an image or SVG name the UI has, and its size.
    pub picture: Option<OverlayPicture>,
    /// More classes for the popup node (`code` for a code font).
    pub class: &'static str,
}

/// A row of an [`OverlaySpec`] list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverlayRow {
    /// A short mark at the left (a letter for the kind of an item), in
    /// `icon_color` (0: the text color).
    pub icon: String,
    pub icon_color: u32,
    /// A color square in the place of the mark (0xAARRGGBB).
    pub swatch: Option<u32>,
    pub label: String,
    /// Shown at the right, dimmer.
    pub detail: String,
}

/// A picture in a popup.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayPicture {
    pub src: String,
    pub width: f32,
    pub height: f32,
    /// An SVG name (else an image).
    pub vector: bool,
}

/// How the widgets ask a native widget type for its popups.
#[derive(Clone, Copy)]
pub struct OverlaySource {
    /// The popups `node` wants now (none: an empty list). Called after
    /// each update while the node is in the tree; keep it cheap.
    pub fetch: fn(&mut Ui, NodeId) -> Vec<OverlaySpec>,
    /// A row of popup `key` was clicked.
    pub pick: fn(&mut Ui, NodeId, &str, usize),
}
