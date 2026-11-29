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

mod cells;
mod edit;
mod interact;
mod source;
pub mod tsv;
mod view;

pub(crate) use edit::{GridEditor, SUBMIT as EDITOR_SUBMIT};
pub use source::{Aggregate, Align, CellProps, CellTemplate, CellValue, Column, ColumnKind, FillProps, GridSource, Group, NumberFormat, PropFrom, SortOrder, VecSource, format_number, format_value, parse_props, parse_value};
pub use view::DataGrid;

use renderfi::native::{Rect, prop};
use renderfi::{Error, Kind, NodeId, TypeId, Ui, Value};
use std::any::Any;
use std::sync::Arc;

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
    /// The user changed a prop of a template cell that is bound to no
    /// column (a prop that a fill callback sets, or a constant). Columns
    /// change through [`GridEvent::Change`]. Action: `on-change`, payload
    /// "cell-edit".
    CellEdit { row: usize, col: usize, prop: Arc<str>, value: Value },
    /// A widget or component inside a template cell sent an action (a
    /// button's `on-click`): the app gets the action as usual, and this
    /// tells which cell it came from. No action of its own.
    CellAction { row: usize, col: usize, name: Arc<str>, event: &'static str },
}

/// Register the `data-grid` type. [`crate::install`] calls it.
pub(crate) fn register(ui: &mut Ui) -> Result<TypeId, Error> {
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
    // the grid places its children (template cells, the editor) and cuts them at its edges
    let defaults = [("focusable", Value::Bool(true)), ("role", Value::from("group")), ("label", Value::from("Data grid")), ("label-key", Value::from("rf.data-grid")), ("overflow", Value::from("hidden"))];
    let ty = ui.register_native("data-grid", "box", props, &defaults, |cx| Box::new(DataGrid::new(cx)))?;
    let p = |name: &str, kind: Kind, default: Value, doc: &str| crate::tree::prop(name, kind, default, doc);
    let template = crate::tree::add_type(
        ui.context_mut(),
        "grid-template",
        "box",
        "Inside a data-grid: the cells of one column are nodes. type names the node type (a component or a widget); without it the markup inside is the cell, with {item.prop} bindings. Not shown itself.",
        &[("display", "none")],
        vec![
            p("column", Kind::Int, Value::Int(0), "The source column (from 0)."),
            p("type", Kind::String, Value::from(""), "The node type of a cell: a markup component or a widget. Empty: the markup inside."),
            p("props", Kind::String, Value::from(""), "Where the props come from: 'name:col(0) done:col(2) progress:value index:row label:'Done''."),
        ],
    )?;
    ui.add_template_type(template);
    crate::tree::add_type(ui.context_mut(), "grid-cell", "box", "A template cell of a data-grid: the markup of a grid-template, or the class of a cell node. Made by the grid.", &[("flex-direction", "row"), ("align-items", "center")], vec![])?;
    Ok(ty)
}

fn with<R>(ui: &mut Ui, grid: NodeId, f: impl FnOnce(&mut DataGrid, &mut renderfi::WidgetCx) -> R) -> Option<R> {
    ui.with_native::<DataGrid, _>(grid, |g, cx| {
        // the answer counts with the metrics of the skin of the moment
        g.follow_skin(cx);
        f(g, cx)
    })
}

/// `with`, then bring the template cells in line with the new view.
fn with_sync<R>(ui: &mut Ui, grid: NodeId, f: impl FnOnce(&mut DataGrid, &mut renderfi::WidgetCx) -> R) -> Option<R> {
    let r = with(ui, grid, f)?;
    sync(ui, grid);
    Some(r)
}

/// Bring the template cells of a grid in line with its view and data now:
/// keep what the user changed in them, make nodes for a new view size,
/// give the cells their rows. The functions here that move the view do it,
/// and so do [`crate::Widgets::input`] and [`crate::Widgets::frame`]; call
/// it after changing a grid in other ways when the next frame must show
/// it. Returns the cell nodes that got new props.
pub fn sync(ui: &mut Ui, grid: NodeId) -> Vec<NodeId> {
    cells::sync(ui, grid).unwrap_or_default()
}

/// Show `source` in the `data-grid` node `grid`. False: not a data grid.
pub fn set_source(ui: &mut Ui, grid: NodeId, source: Box<dyn GridSource>) -> bool {
    let found = with(ui, grid, |g, cx| g.set_source(source, cx)).is_some();
    if found {
        set_child_templates(ui, grid);
    }
    found
}

/// Read the `<grid-template>` children of a grid into its columns.
fn set_child_templates(ui: &mut Ui, grid: NodeId) {
    for (col, template) in cells::templates_of_children(ui, grid) {
        with(ui, grid, |g, cx| g.set_column_template(cx, col, template));
    }
    sync(ui, grid);
}

/// Show a source column with template cells: every cell in view is a node
/// made from `template` (a component, a widget, or the markup of a
/// `<grid-template>` child when its type is empty). None: no template
/// cells, the column's own paint. It wins over [`Column::template`] and
/// holds over [`set_source`] and [`refresh`].
pub fn set_column_template(ui: &mut Ui, grid: NodeId, col: usize, template: Option<CellTemplate>) -> bool {
    with_sync(ui, grid, |g, cx| g.set_column_template(cx, col, template.map(Arc::new))).is_some()
}

/// The template cell that holds `node` (a widget inside a cell, the cell
/// node itself): its grid, source row and source column.
pub fn cell_of(ui: &mut Ui, node: NodeId) -> Option<(NodeId, usize, usize)> {
    let grid_ty = crate::tree::type_id(ui, "data-grid").ok()?;
    // the child of a grid that holds the node
    let top = crate::tree::ancestors(ui, node).find(|&n| crate::tree::parent(ui, n).is_some_and(|p| crate::tree::is(ui, p, grid_ty)))?;
    let grid = crate::tree::parent(ui, top)?;
    let (row, col) = with(ui, grid, |g, _| g.cells.cell_of(top)).flatten()?;
    Some((grid, row, col))
}

/// The node of the template cell at a source row and column, while the
/// cell has one (it is in view).
pub fn cell_node(ui: &mut Ui, grid: NodeId, row: usize, col: usize) -> Option<NodeId> {
    with(ui, grid, |g, _| g.cell_node(row, col)).flatten()
}

/// Set a cell's value from code, as the user would: the source takes it,
/// a [`GridEvent::Change`] follows (with the `on-change` action), and a
/// template cell shows it. For undo and redo.
pub fn set_cell(ui: &mut Ui, grid: NodeId, row: usize, col: usize, value: CellValue) -> bool {
    with_sync(ui, grid, |g, cx| g.set_cell(cx, row, col, value)).unwrap_or(false)
}

/// How many template cell nodes a grid has made in all. With a fixed
/// view size it stops growing: scrolling reuses them.
pub fn template_cells_made(ui: &mut Ui, grid: NodeId) -> usize {
    with(ui, grid, |g, _| g.cells.made).unwrap_or(0)
}

/// Read the source of a grid, as the type you gave it.
pub fn source<S: GridSource, R>(ui: &mut Ui, grid: NodeId, f: impl FnOnce(&S) -> R) -> Option<R> {
    with(ui, grid, |g, _| g.source().and_then(|s| (s as &dyn Any).downcast_ref::<S>()).map(f))?
}

/// Change the source of a grid (add rows, set cells). The grid reads its
/// shape again afterwards, like [`refresh`].
pub fn source_mut<S: GridSource, R>(ui: &mut Ui, grid: NodeId, f: impl FnOnce(&mut S) -> R) -> Option<R> {
    with_sync(ui, grid, |g, cx| {
        let r = g.source_mut().and_then(|s| (s as &mut dyn Any).downcast_mut::<S>()).map(f);
        g.refresh(cx);
        r
    })?
}

/// The data behind the source changed (rows, cells, groups): show it.
pub fn refresh(ui: &mut Ui, grid: NodeId) {
    with_sync(ui, grid, |g, cx| g.refresh(cx));
}

/// Cells of these source rows changed (the row count, the order and the
/// groups did not): cheaper than [`refresh`]. Rows out of view cost no
/// paint. Returns true if the grid paints again.
pub fn refresh_rows(ui: &mut Ui, grid: NodeId, rows: &[usize]) -> bool {
    let seen = with(ui, grid, |g, cx| g.rows_changed(cx, rows)).unwrap_or(false);
    if seen {
        sync(ui, grid);
    }
    seen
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
    with_sync(ui, grid, |g, cx| g.select(cx, from, to)).unwrap_or(false)
}

/// The current block as tab separated text, as Ctrl+C gives it.
pub fn copy(ui: &mut Ui, grid: NodeId) -> Option<String> {
    with(ui, grid, |g, _| g.copy_tsv())?
}

/// Put tab separated text into the cells, from the top left of the current
/// block (one value fills the block). Text that does not fit a column is
/// skipped. Returns how many cells changed; each one is a [`GridEvent::Change`].
pub fn paste(ui: &mut Ui, grid: NodeId, text: &str) -> usize {
    with_sync(ui, grid, |g, cx| g.paste(cx, text)).unwrap_or(0)
}

/// The source columns in the order they are on screen.
pub fn column_order(ui: &mut Ui, grid: NodeId) -> Vec<usize> {
    with(ui, grid, |g, _| g.column_order().to_vec()).unwrap_or_default()
}

/// Move the column at position `from` before the one at position `to`
/// (`to` = the column count: to the end). Sends no action.
pub fn move_column(ui: &mut Ui, grid: NodeId, from: usize, to: usize) -> bool {
    with_sync(ui, grid, |g, cx| g.move_column(cx, from, to)).unwrap_or(false)
}

pub fn column_width(ui: &mut Ui, grid: NodeId, col: usize) -> Option<f32> {
    with(ui, grid, |g, _| g.column_width(col))?
}

pub fn set_column_width(ui: &mut Ui, grid: NodeId, col: usize, width: f32) {
    with_sync(ui, grid, |g, cx| g.set_column_width(cx, col, width));
}

/// The column the grid is sorted by, as its header shows.
pub fn sort(ui: &mut Ui, grid: NodeId) -> Option<(usize, SortOrder)> {
    with(ui, grid, |g, _| g.sort())?
}

/// Sort by a source column (None: the natural order): the header shows
/// the arrow and a source that sorts itself does. Sends no action.
pub fn set_sort(ui: &mut Ui, grid: NodeId, sort: Option<(usize, SortOrder)>) {
    with_sync(ui, grid, |g, cx| g.set_sort(cx, sort, false));
}

/// Open or close a group (its index in [`GridSource::groups`]).
pub fn set_group_collapsed(ui: &mut Ui, grid: NodeId, group: usize, collapsed: bool) {
    with_sync(ui, grid, |g, cx| g.set_group_collapsed(cx, group, collapsed));
}

/// How far the grid is scrolled, in pixels (x, y).
pub fn scroll(ui: &mut Ui, grid: NodeId) -> (f64, f64) {
    with(ui, grid, |g, _| g.scroll()).unwrap_or_default()
}

pub fn set_scroll(ui: &mut Ui, grid: NodeId, x: f64, y: f64) {
    with_sync(ui, grid, |g, cx| g.set_scroll(cx, x, y));
}

/// Scroll so a cell is in view.
pub fn scroll_to(ui: &mut Ui, grid: NodeId, row: usize, col: usize) {
    with_sync(ui, grid, |g, cx| g.scroll_to(cx, row, col));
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
