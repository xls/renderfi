//! `data-grid`: a table for a lot of data, in the class of a spreadsheet.
//!
//! ```text
//! <data-grid id="table" row-height="24" frozen-columns="1" footer
//!            on-change="table.edit" on-select="table.select" on-sort="table.sort"
//!            on-clipboard="table.clipboard" style="flex-grow: 1"/>
//! ```
//!
//! It is a native widget (`renderfi::native`): one node paints the header,
//! the cells in view, the selection and the scroll bars. A table of a
//! million rows and two hundred columns costs the same as a small one. The
//! only other node is the editor of the cell being edited: a real `input`,
//! `select` or `color-picker` that [`crate::Widgets`] puts over the cell.
//!
//! The cells come from a [`GridSource`] that you hand over with
//! [`set_source`]. [`VecSource`] keeps a table in memory and sorts it; write
//! your own source for huge, computed or remote data.
//!
//! What the user did arrives as actions named by the `on-*` properties
//! (event "emit", the payload names what happened), and in detail from
//! [`take_events`]. The grid never touches the clipboard: on Ctrl+C it
//! gives the app the text ([`GridEvent::Copy`]), on Ctrl+V it asks
//! ([`GridEvent::Paste`]) and the app answers with [`paste`].
//!
//! Rows and columns in this API are the source's. A [`CellRange`] has
//! source rows and column *positions* (where a column is on screen; the
//! same as the source column until the user moves one, see
//! [`column_order`]).

mod edit;
mod source;
pub mod tsv;
mod view;

pub(crate) use edit::{GridEditor, SUBMIT as EDITOR_SUBMIT};
pub use source::{Aggregate, Align, CellValue, Column, ColumnKind, GridSource, Group, NumberFormat, SortOrder, VecSource, format_number, format_value, parse_value};
pub use view::DataGrid;

use renderfi::native::{Rect, prop};
use renderfi::{Error, Kind, NodeId, TypeId, Ui, Value};
use std::any::Any;

/// The action a grid sends to [`crate::Widgets`] to get an editor.
pub(crate) const INTERNAL_ACTION: &str = "widget:grid";

/// A block of cells, both ends included. Rows are source rows; columns
/// are positions on screen (see [`column_order`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellRange {
    pub row0: usize,
    pub row1: usize,
    pub col0: usize,
    pub col1: usize,
}

/// What is selected.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Selection {
    /// The active cell (source row, source column). None: the grid is
    /// empty or a group row is active.
    pub active: Option<(usize, usize)>,
    /// The selected blocks; the last one is the current one (it has the
    /// active cell, and copy and paste use it).
    pub ranges: Vec<CellRange>,
    /// The current block was picked as whole rows (in the row headers).
    pub rows: bool,
}

/// What the user did. Read them with [`take_events`] when an action of the
/// grid arrives.
#[derive(Clone, Debug, PartialEq)]
pub enum GridEvent {
    /// The selection or the active cell changed: see [`selection`].
    /// Action: `on-select`, payload "select".
    Select,
    /// A cell was edited (typed, toggled, pasted, cleared). The source has
    /// the new value already. Action: `on-change`, payload "change".
    Change { row: usize, col: usize, old: CellValue, new: CellValue },
    /// A header was clicked. A source that sorts itself has done it;
    /// else sort your data and call [`refresh`]. Action: `on-sort`, payload "sort".
    Sort { column: Option<usize>, order: Option<SortOrder> },
    /// Ctrl+C: put this text (TSV) on the clipboard. Action: `on-clipboard`, payload "copy".
    Copy(String),
    /// Ctrl+X: the same, and the cells were cleared. Payload "cut".
    Cut(String),
    /// Ctrl+V: get the clipboard text and call [`paste`]. Payload "paste".
    Paste,
    /// The user dragged a column edge. Action: `on-column`, payload "resize".
    ColumnResize { column: usize, width: f32 },
    /// The user dragged a column to position `to`. Payload "move".
    ColumnMove { column: usize, to: usize },
    /// A group row was opened or closed. Action: `on-toggle`, payload "toggle".
    GroupToggle { group: usize, collapsed: bool },
}

/// Register the `data-grid` type. [`crate::register`] calls it.
pub fn register(ui: &mut Ui) -> Result<TypeId, Error> {
    let s = |name: &str| prop(name, Kind::String, "");
    let props = vec![
        prop("row-height", Kind::Float, 24.0),
        prop("header-height", Kind::Float, 28.0),
        prop("row-headers", Kind::Bool, true),
        prop("frozen-columns", Kind::Int, 0),
        prop("footer", Kind::Bool, false),
        s("on-change"),
        s("on-select"),
        s("on-sort"),
        s("on-clipboard"),
        s("on-column"),
        s("on-toggle"),
    ];
    // the editor of a cell is an absolutely placed child: cut it at the edge
    let defaults = [("focusable", Value::Bool(true)), ("role", Value::from("group")), ("label", Value::from("Data grid")), ("overflow", Value::from("hidden"))];
    ui.register_native("data-grid", "box", props, &defaults, |cx| Box::new(DataGrid::new(cx)))
}

fn with<R>(ui: &mut Ui, grid: NodeId, f: impl FnOnce(&mut DataGrid, &mut renderfi::WidgetCx) -> R) -> Option<R> {
    ui.with_native::<DataGrid, _>(grid, |g, cx| {
        // the answer counts with the metrics of the skin of the moment
        g.follow_skin(cx);
        f(g, cx)
    })
}

/// Show `source` in the `data-grid` node `grid`. False: not a data grid.
pub fn set_source(ui: &mut Ui, grid: NodeId, source: Box<dyn GridSource>) -> bool {
    with(ui, grid, |g, cx| g.set_source(source, cx)).is_some()
}

/// Read the source of a grid, as the type you gave it.
pub fn source<S: GridSource, R>(ui: &mut Ui, grid: NodeId, f: impl FnOnce(&S) -> R) -> Option<R> {
    with(ui, grid, |g, _| g.source().and_then(|s| (s as &dyn Any).downcast_ref::<S>()).map(f))?
}

/// Change the source of a grid (add rows, set cells). The grid reads its
/// shape again afterwards, like [`refresh`].
pub fn source_mut<S: GridSource, R>(ui: &mut Ui, grid: NodeId, f: impl FnOnce(&mut S) -> R) -> Option<R> {
    with(ui, grid, |g, cx| {
        let r = g.source_mut().and_then(|s| (s as &mut dyn Any).downcast_mut::<S>()).map(f);
        g.refresh(cx);
        r
    })?
}

/// The data behind the source changed (rows, cells, groups): show it.
pub fn refresh(ui: &mut Ui, grid: NodeId) {
    with(ui, grid, |g, cx| g.refresh(cx));
}

/// What the user did since the last call, oldest first.
pub fn take_events(ui: &mut Ui, grid: NodeId) -> Vec<GridEvent> {
    with(ui, grid, |g, _| g.take_events()).unwrap_or_default()
}

pub fn selection(ui: &mut Ui, grid: NodeId) -> Selection {
    with(ui, grid, |g, _| g.selection()).unwrap_or_default()
}

/// Select the block from one cell to another (source row, source column)
/// and scroll to it. `to` becomes the active cell. Sends no action.
/// False: a cell is not shown (a closed group) or does not exist.
pub fn select(ui: &mut Ui, grid: NodeId, from: (usize, usize), to: (usize, usize)) -> bool {
    with(ui, grid, |g, cx| g.select(cx, from, to)).unwrap_or(false)
}

/// The current block as tab separated text, as Ctrl+C gives it.
pub fn copy(ui: &mut Ui, grid: NodeId) -> Option<String> {
    with(ui, grid, |g, _| g.copy())?
}

/// Put tab separated text into the cells, from the top left of the current
/// block (one value fills the block). Text that does not fit a column is
/// skipped. Returns how many cells changed; each one is a [`GridEvent::Change`].
pub fn paste(ui: &mut Ui, grid: NodeId, text: &str) -> usize {
    with(ui, grid, |g, cx| g.paste(cx, text)).unwrap_or(0)
}

/// The source columns in the order they are on screen.
pub fn column_order(ui: &mut Ui, grid: NodeId) -> Vec<usize> {
    with(ui, grid, |g, _| g.column_order().to_vec()).unwrap_or_default()
}

/// Move the column at position `from` before the one at position `to`
/// (`to` = the column count: to the end). Sends no action.
pub fn move_column(ui: &mut Ui, grid: NodeId, from: usize, to: usize) -> bool {
    with(ui, grid, |g, cx| g.move_column(cx, from, to)).unwrap_or(false)
}

pub fn column_width(ui: &mut Ui, grid: NodeId, col: usize) -> Option<f32> {
    with(ui, grid, |g, _| g.column_width(col))?
}

pub fn set_column_width(ui: &mut Ui, grid: NodeId, col: usize, width: f32) {
    with(ui, grid, |g, cx| g.set_column_width(cx, col, width));
}

/// The column the grid is sorted by, as its header shows.
pub fn sort(ui: &mut Ui, grid: NodeId) -> Option<(usize, SortOrder)> {
    with(ui, grid, |g, _| g.sort())?
}

/// Sort by a source column (None: the natural order): the header shows
/// the arrow and a source that sorts itself does. Sends no action.
pub fn set_sort(ui: &mut Ui, grid: NodeId, sort: Option<(usize, SortOrder)>) {
    with(ui, grid, |g, cx| g.set_sort(cx, sort, false));
}

/// Open or close a group (its index in [`GridSource::groups`]).
pub fn set_group_collapsed(ui: &mut Ui, grid: NodeId, group: usize, collapsed: bool) {
    with(ui, grid, |g, cx| g.set_group_collapsed(cx, group, collapsed));
}

/// How far the grid is scrolled, in pixels (x, y).
pub fn scroll(ui: &mut Ui, grid: NodeId) -> (f64, f64) {
    with(ui, grid, |g, _| g.scroll()).unwrap_or_default()
}

pub fn set_scroll(ui: &mut Ui, grid: NodeId, x: f64, y: f64) {
    with(ui, grid, |g, cx| g.set_scroll(cx, x, y));
}

/// Scroll so a cell is in view.
pub fn scroll_to(ui: &mut Ui, grid: NodeId, row: usize, col: usize) {
    with(ui, grid, |g, cx| g.scroll_to(cx, row, col));
}

/// How many rows are shown: source rows and group rows, without the rows
/// of closed groups.
pub fn shown_rows(ui: &mut Ui, grid: NodeId) -> usize {
    with(ui, grid, |g, _| g.shown_rows()).unwrap_or(0)
}

/// A rect of the grid's own coordinates in window coordinates.
pub(crate) fn to_window(ui: &Ui, grid: NodeId, local: Option<Rect>) -> Option<Rect> {
    let (r, o) = (local?, crate::tree::screen_rect(ui, grid)?);
    Some(Rect::new(r.x + o.x, r.y + o.y, r.width, r.height))
}

/// Where a cell is in the window (it may be scrolled out of view).
pub fn cell_rect(ui: &mut Ui, grid: NodeId, row: usize, col: usize) -> Option<Rect> {
    let local = with(ui, grid, |g, _| g.rect_of(row, col))?;
    to_window(ui, grid, local)
}

/// Where the header of a source column is in the window.
pub fn header_rect(ui: &mut Ui, grid: NodeId, col: usize) -> Option<Rect> {
    let local = with(ui, grid, |g, _| g.header_rect(col))?;
    to_window(ui, grid, local)
}

/// Where the header row of a group is in the window.
pub fn group_rect(ui: &mut Ui, grid: NodeId, group: usize) -> Option<Rect> {
    let local = with(ui, grid, |g, _| g.group_rect(group))?;
    to_window(ui, grid, local)
}
