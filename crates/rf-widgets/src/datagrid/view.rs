//! The `data-grid` native widget: geometry, selection, input, painting and
//! the accessibility subtree. Only what is in view is touched: columns are
//! found with prefix sums, rows have one height (or heights of their own,
//! kept in a `renderfi::Virtualizer`, as virtual lists keep theirs), group
//! rows are a short sorted list.

use super::cells::Cells;
use super::source::{Aggregate, Align, CellTemplate, CellValue, Column, ColumnKind, GridSource, SortOrder, format_number, parse_value};
use super::tsv;
use super::{CellRange, GridEvent, INTERNAL_ACTION, Selection};
use crate::reuse::Window;
use renderfi::native::{AccessBuilder, Children, Event, Handled, NativeWidget, Painter, Rect, Selectable, Size, WidgetCx};
use renderfi::scrollbar::{Axis, BarGeom, Scrollbar, ScrollbarStyle};
use renderfi::{Atom, Clip, EditCommand, Key, Modifiers, PathVerb, PointerButton};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// The parts for tools (`NativeWidget::inspect`).
#[path = "parts.rs"]
mod parts;

/// Room left and right of a cell's text (`--rf-grid-cell-padding`).
const PAD: f32 = 8.0;
/// The scroll bars at rest: the thumb's thickness (`--rf-grid-scrollbar-size`)
/// and the room between it and the edge. With the hover size (the size + 3)
/// the bars take a band of 10 px.
const BAR_SIZE: f32 = 5.0;
const BAR_GAP: f32 = 1.0;
const BAR: f32 = 10.0;
/// How near a column's edge a press starts a resize.
const EDGE: f32 = 4.0;
const MIN_COL: f32 = 24.0;
const DOUBLE_CLICK: f64 = 0.4;
/// At most this many events wait for the app.
const MAX_EVENTS: usize = 1024;

/// What a shown row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowRef {
    /// A row of the source.
    Data(usize),
    /// The header row of a group.
    Group(usize),
}

struct GroupRow {
    title: String,
    start: usize,
    len: usize,
    collapsed: bool,
    /// The shown row of the group's header.
    at: usize,
}

impl GroupRow {
    fn shown(&self) -> usize {
        if self.collapsed { 0 } else { self.len }
    }
}

/// Shown rows to source rows and back. Without groups both are the same.
#[derive(Default)]
struct RowMap {
    rows: usize,
    groups: Vec<GroupRow>,
    total: usize,
}

impl RowMap {
    fn set(&mut self, rows: usize, groups: Vec<super::Group>, collapsed: impl Fn(&str) -> bool) {
        self.rows = rows;
        self.groups = groups
            .into_iter()
            .filter(|g| g.rows.start <= g.rows.end && g.rows.end <= rows)
            .map(|g| GroupRow { collapsed: collapsed(&g.title), title: g.title, start: g.rows.start, len: g.rows.len(), at: 0 })
            .collect();
        self.place();
    }

    /// Find the shown row of every group header again.
    fn place(&mut self) {
        let (mut at, mut seen) = (0, 0);
        for g in &mut self.groups {
            at += g.start.saturating_sub(seen); // rows in no group, before this one
            g.at = at;
            at += 1 + g.shown();
            seen = g.start + g.len;
        }
        self.total = at + self.rows.saturating_sub(seen);
    }

    fn at(&self, shown: usize) -> RowRef {
        let i = self.groups.partition_point(|g| g.at <= shown);
        let Some(g) = i.checked_sub(1).map(|i| &self.groups[i]) else { return RowRef::Data(shown) };
        if shown == g.at {
            return RowRef::Group(i - 1);
        }
        let k = shown - g.at - 1;
        RowRef::Data(if k < g.shown() { g.start + k } else { g.start + g.len + (k - g.shown()) })
    }

    /// The shown row of a source row. None: inside a closed group.
    fn shown_of(&self, row: usize) -> Option<usize> {
        let i = self.groups.partition_point(|g| g.start <= row);
        let Some(g) = i.checked_sub(1).map(|i| &self.groups[i]) else { return Some(row) };
        if row < g.start + g.len {
            return (!g.collapsed).then(|| g.at + 1 + (row - g.start));
        }
        Some(g.at + 1 + g.shown() + (row - g.start - g.len))
    }
}

/// A block of cells in shown rows and column positions, both ends included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Block {
    r0: usize,
    r1: usize,
    c0: usize,
    c1: usize,
}

impl Block {
    fn has(&self, r: usize, c: usize) -> bool {
        r >= self.r0 && r <= self.r1 && c >= self.c0 && c <= self.c1
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    None,
    /// Dragging over cells (or row headers) to select.
    Select,
    Resize { col: usize, start_x: f32, start_w: f32 },
    /// A press on a column header: a click sorts, a drag moves the column
    /// to before position `to`.
    Header { col: usize, start_x: f32, to: Option<usize> },
    /// A scroll bar holds the pointer (0 vertical, 1 horizontal).
    Bar(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    None,
    Corner,
    Header(usize),
    /// The right edge of a column's header.
    Edge(usize),
    RowHeader(usize),
    Cell(usize, usize),
    VBar,
    HBar,
}

/// What the editor controller needs to open an editor for a cell.
pub(crate) struct EditStart {
    /// The cell in local coordinates.
    pub rect: Rect,
    pub column: Column,
    pub value: CellValue,
    /// The text for the editor: what the user typed to start, else the cell's.
    pub text: String,
    /// The user started by typing: the caret goes after the text.
    pub typed: bool,
}

/// What a skin sets, from the CSS variables at the grid (see the guide:
/// "Skinning widgets"). Read when the variables change, not at every paint.
struct Skin {
    bg: u32,
    header: u32,
    /// Text of the header and footer. None: the grid's CSS `color`.
    header_fg: Option<u32>,
    /// Strong lines (around the headers) and the lines between cells.
    line: u32,
    cell_line: u32,
    /// Text of the cells. None: the grid's CSS `color`.
    fg: Option<u32>,
    muted: u32,
    accent: u32,
    accent_fg: u32,
    stripe: u32,
    /// The selection behind the cells, with and without the focus.
    selection: (u32, u32),
    /// The corners of a block of selected cells (`--rf-grid-selection-radius`).
    selection_radius: f32,
    pad: f32,
    /// The scroll bars (the shared look, see renderfi::scrollbar).
    scrollbar: ScrollbarStyle,
    check_size: f32,
    check_radius: f32,
    /// The box of the sort arrows and the group arrows: `--rf-icon-size`
    /// (the icon slots of the widgets), 12 when it is not set in px.
    icon_size: f32,
    header_bold: bool,
    row_h: Option<f32>,
    header_h: Option<f32>,
    icons: Icons,
}

/// Icons a skin gives (names or inline SVG). None: the built-in shape.
#[derive(Default)]
struct Icons {
    sort_asc: Option<std::sync::Arc<str>>,
    sort_desc: Option<std::sync::Arc<str>>,
    group_open: Option<std::sync::Arc<str>>,
    group_closed: Option<std::sync::Arc<str>>,
    check: Option<std::sync::Arc<str>>,
}

impl Skin {
    fn read(cx: &WidgetCx) -> Skin {
        use crate::skin::{bold, color, color_or, icon, px, px_or};
        let bg = color_or(cx, &["--rf-grid-bg", "--rf-field"], 0xFF1B_1D21);
        // light themes get dark stripes, dark themes light ones
        let light = (bg >> 16 & 0xFF) + (bg >> 8 & 0xFF) + (bg & 0xFF) > 384;
        let line = color_or(cx, &["--rf-grid-line", "--rf-line"], 0xFF3A_3D44);
        let muted = color_or(cx, &["--rf-grid-muted", "--rf-muted"], 0xFF9A_A0AA);
        let accent = color_or(cx, &["--rf-grid-accent", "--rf-accent"], 0xFF4A_8CFF);
        Skin {
            bg,
            header: color_or(cx, &["--rf-grid-header-bg", "--rf-header"], 0xFF2F_3238),
            header_fg: color(cx, &["--rf-grid-header-fg"]),
            line,
            cell_line: color_or(cx, &["--rf-grid-cell-line"], alpha(line, 0x90)),
            fg: color(cx, &["--rf-grid-fg"]),
            muted,
            accent,
            accent_fg: color_or(cx, &["--rf-grid-accent-fg", "--rf-accent-fg"], 0xFFFF_FFFF),
            stripe: color_or(cx, &["--rf-grid-stripe"], if light { 0x0600_0000 } else { 0x06FF_FFFF }),
            selection: (color_or(cx, &["--rf-grid-selection"], alpha(accent, 0x38)), color_or(cx, &["--rf-grid-selection-inactive"], alpha(accent, 0x22))),
            selection_radius: px_or(cx, "--rf-grid-selection-radius", 0.0).max(0.0),
            pad: px_or(cx, "--rf-grid-cell-padding", PAD).max(0.0),
            scrollbar: {
                // (`--rf-grid-scrollbar-thumb` and `-thumb-active` are the old names of the colors)
                let mut base = ScrollbarStyle::from_color_size(color_or(cx, &["--rf-grid-scrollbar-thumb"], alpha(muted, 0x80)), BAR_SIZE, Some(3.0), BAR_GAP, 24.0);
                base.active_color = color_or(cx, &["--rf-grid-scrollbar-thumb-active"], alpha(muted, 0xD0));
                cx.scrollbar_style("grid-", base)
            },
            check_size: px_or(cx, "--rf-grid-check-size", 14.0).max(4.0),
            check_radius: px_or(cx, "--rf-grid-check-radius", 3.0).max(0.0),
            icon_size: px_or(cx, "--rf-icon-size", 12.0).clamp(4.0, 64.0),
            header_bold: bold(cx, "--rf-grid-header-font-weight", true),
            row_h: px(cx, "--rf-grid-row-height"),
            header_h: px(cx, "--rf-grid-header-height"),
            icons: Icons {
                sort_asc: icon(cx, "--rf-grid-icon-sort-asc"),
                sort_desc: icon(cx, "--rf-grid-icon-sort-desc"),
                group_open: icon(cx, "--rf-grid-icon-group-open"),
                group_closed: icon(cx, "--rf-grid-icon-group-closed"),
                check: icon(cx, "--rf-grid-icon-check"),
            },
        }
    }
}

use crate::skin::alpha;

/// The native widget behind `<data-grid>`. Apps use the functions of
/// [`crate::datagrid`]; this type is public so `Ui::with_native` can name it.
pub struct DataGrid {
    source: Option<Box<dyn GridSource>>,
    /// By source column.
    cols: Vec<Column>,
    widths: Vec<f32>,
    totals: Vec<String>,
    totals_stale: bool,
    /// Column position -> source column.
    order: Vec<usize>,
    /// Left edge of every position, and the full width at the end.
    xs: Vec<f32>,
    rows: RowMap,
    /// Titles of closed groups: they stay closed over a refresh.
    closed: Vec<String>,
    sort: Option<(usize, SortOrder)>,

    row_h: f32,
    header_h: f32,
    /// Room at the sides of a cell's text and the band the scroll bars
    /// take: from the skin.
    pad: f32,
    bar: f32,
    bar_style: ScrollbarStyle,
    /// The vertical and the horizontal scroll bar.
    bars: [Scrollbar; 2],
    skin: crate::skin::Kept<Skin>,
    row_headers: bool,
    frozen: usize,
    footer: bool,
    hdr_w: f32,

    size: Size,
    scroll_x: f32,
    scroll_y: f64,

    anchor: (usize, usize),
    active: (usize, usize),
    /// The current block covers whole rows (picked in the row headers).
    whole_rows: bool,
    /// Blocks kept with Ctrl.
    extra: Vec<Block>,

    drag: Drag,
    last_click: Option<(f64, usize, usize)>,
    /// The user asked to edit the active cell: `Some(typed text)`.
    edit_request: Option<Option<String>>,
    /// The cell that has an editor node over it.
    editing: Option<(usize, usize)>,
    /// What that cell is in the source: the key of its row
    /// (`GridSource::row_key`) and its source column. The edit follows
    /// them when the rows or columns get another order.
    edit_of: (Option<u64>, usize),
    events: Vec<GridEvent>,
    buf: String,
    prop_atoms: [Atom; 5],

    /// Template columns set on the grid (by source column), over the
    /// source's: `datagrid::set_column_template` and `<grid-template>`.
    overrides: Vec<(usize, Option<Arc<CellTemplate>>)>,
    /// The template cells (cells.rs). Taken out while `cells::sync` runs.
    pub(crate) cells: Cells,
    /// Changes whenever a cell value or the order of rows may have changed.
    data_version: u64,
    /// `place_key` at the last `layout`: the children are where it says.
    placed_key: u64,
    /// Rows of their own heights (`GridSource::row_height`): the height
    /// of every shown row, with their tops in a Fenwick tree (the same
    /// math as virtual lists); None when all rows are `row_h` high. And
    /// the lowest row.
    heights: Option<renderfi::Virtualizer>,
    min_row_h: f32,
}

impl DataGrid {
    pub(crate) fn new(cx: &WidgetCx) -> DataGrid {
        let mut g = DataGrid {
            source: None,
            cols: Vec::new(),
            widths: Vec::new(),
            totals: Vec::new(),
            totals_stale: false,
            order: Vec::new(),
            xs: vec![0.0],
            rows: RowMap::default(),
            closed: Vec::new(),
            sort: None,
            row_h: 24.0,
            header_h: 28.0,
            pad: PAD,
            bar: BAR,
            bar_style: ScrollbarStyle::from_color_size(0x80_9AA0AA, BAR_SIZE, Some(3.0), BAR_GAP, 24.0),
            bars: [Scrollbar::default(); 2],
            skin: Default::default(),
            row_headers: true,
            frozen: 0,
            footer: false,
            hdr_w: 0.0,
            size: Size::default(),
            scroll_x: 0.0,
            scroll_y: 0.0,
            anchor: (0, 0),
            active: (0, 0),
            whole_rows: false,
            extra: Vec::new(),
            drag: Drag::None,
            last_click: None,
            edit_request: None,
            editing: None,
            edit_of: (None, 0),
            events: Vec::new(),
            buf: String::new(),
            prop_atoms: ["row-height", "header-height", "row-headers", "frozen-columns", "footer"].map(|n| cx.atom(n)),
            overrides: Vec::new(),
            cells: Cells::default(),
            data_version: 0,
            placed_key: 0,
            heights: None,
            min_row_h: 24.0,
        };
        g.read_props(cx);
        g
    }

    /// Read the skin again if the CSS variables at the grid changed: its
    /// metrics move the rows and columns. A pointer comparison when
    /// nothing changed.
    pub(crate) fn follow_skin(&mut self, cx: &WidgetCx) {
        if self.skin.refresh(cx, Skin::read) {
            self.read_props(cx);
        }
    }

    fn read_props(&mut self, cx: &WidgetCx) {
        // set on the node, else the skin's variable, else the type's default
        self.skin.refresh(cx, Skin::read);
        let skin = self.skin.get();
        let set = |i: usize| cx.context().get_set(cx.node(), self.prop_atoms[i]).is_some();
        let (skin_row, skin_header) = skin.map_or((None, None), |s| (s.row_h, s.header_h));
        self.row_h = skin_row.filter(|_| !set(0)).unwrap_or_else(|| cx.prop_f32("row-height")).max(8.0);
        self.header_h = skin_header.filter(|_| !set(1)).unwrap_or_else(|| cx.prop_f32("header-height")).max(0.0);
        if let Some(s) = skin {
            (self.pad, self.bar, self.bar_style) = (s.pad, s.scrollbar.strip(), s.scrollbar);
        }
        self.row_headers = cx.prop_bool("row-headers");
        self.frozen = cx.prop_f32("frozen-columns").max(0.0) as usize;
        self.footer = cx.prop_bool("footer");
        self.layout_columns();
        self.layout_rows();
    }

    /// The tops of the rows, when the source gives rows heights of their own.
    fn layout_rows(&mut self) {
        self.heights = None;
        self.min_row_h = self.row_h;
        let Some(src) = self.source.as_ref().filter(|s| s.has_row_heights()) else { return };
        let mut sizes = Vec::with_capacity(self.rows.total);
        for r in 0..self.rows.total {
            let h = match self.rows.at(r) {
                RowRef::Data(row) => src.row_height(row).filter(|h| h.is_finite() && *h > 0.0).unwrap_or(self.row_h).max(4.0),
                RowRef::Group(_) => self.row_h,
            };
            self.min_row_h = self.min_row_h.min(h);
            sizes.push(Some(h));
        }
        let mut v = renderfi::Virtualizer::new(0, self.row_h, 0.0);
        v.splice(0, 0, sizes);
        self.heights = Some(v);
    }

    // ---- the source ---------------------------------------------------------

    pub(crate) fn set_source(&mut self, source: Box<dyn GridSource>, cx: &mut WidgetCx) {
        self.source = Some(source);
        self.cols.clear();
        self.order.clear();
        self.sort = None;
        self.closed.clear();
        self.extra.clear();
        (self.anchor, self.active, self.whole_rows) = ((0, 0), (0, 0), false);
        (self.scroll_x, self.scroll_y) = (0.0, 0.0);
        self.editing = None;
        self.refresh(cx);
    }

    pub(crate) fn source(&self) -> Option<&dyn GridSource> {
        self.source.as_deref()
    }

    pub(crate) fn source_mut(&mut self) -> Option<&mut (dyn GridSource + 'static)> {
        self.source.as_deref_mut()
    }

    /// The source changed (rows, cells, columns, groups): read its shape
    /// again. Column widths and places stay while the column count does.
    pub(crate) fn refresh(&mut self, cx: &mut WidgetCx) {
        let Some(src) = &self.source else { return };
        let n = src.column_count();
        let fresh = self.cols.len() != n;
        self.cols = (0..n).map(|c| src.column(c)).collect();
        for (c, t) in &self.overrides {
            if let Some(col) = self.cols.get_mut(*c) {
                col.template = t.clone();
            }
        }
        self.data_version += 1;
        if fresh {
            self.widths = self.cols.iter().map(|c| c.width.max(MIN_COL)).collect();
            self.order = (0..n).collect();
        }
        let closed = &self.closed;
        self.rows.set(src.row_count(), src.groups(), |title| closed.iter().any(|t| t == title));
        self.layout_rows();
        let Some(src) = &self.source else { return };
        let digits = src.row_count().max(1).ilog10() + 1;
        self.hdr_w = if self.row_headers { (digits as f32 * 7.5 + 18.0).max(36.0) } else { 0.0 };
        self.totals_stale = true;
        self.layout_columns();
        self.follow_edit(false);
        self.clamp_selection();
        self.clamp_scroll();
        self.changed(cx);
    }

    /// Values of some source rows changed; the row count, the order and
    /// the groups did not. Rows out of view cost nothing: the grid paints
    /// again only when one of them is in view (or a footer adds them up).
    /// Returns true if the grid repaints.
    pub(crate) fn rows_changed(&mut self, cx: &mut WidgetCx, rows: &[usize]) -> bool {
        let (first, last) = self.rows_in_view();
        let seen = rows.iter().any(|&r| self.rows.shown_of(r).is_some_and(|s| s >= first && s < last));
        let totals = self.footer && self.cols.iter().any(|c| c.aggregate != Aggregate::None);
        if totals {
            self.totals_stale = true;
        }
        if !seen && !totals {
            return false;
        }
        self.data_version += 1;
        self.changed(cx);
        true
    }

    fn layout_columns(&mut self) {
        self.hdr_w = if self.row_headers { self.hdr_w.max(36.0) } else { 0.0 };
        self.xs.clear();
        let mut x = 0.0;
        self.xs.push(x);
        for &c in &self.order {
            x += self.widths[c];
            self.xs.push(x);
        }
    }

    fn update_totals(&mut self) {
        if !self.totals_stale {
            return;
        }
        self.totals_stale = false;
        self.totals.clear();
        let Some(src) = &self.source else { return };
        for (i, col) in self.cols.iter().enumerate() {
            let mut text = String::new();
            if let Some(v) = (col.aggregate != Aggregate::None).then(|| src.aggregate(i, col.aggregate)).flatten() {
                if col.aggregate == Aggregate::Count {
                    text = format!("{v:.0}");
                } else {
                    format_number(v, &col.format, &mut text);
                }
            }
            self.totals.push(text);
        }
    }

    // ---- geometry -------------------------------------------------------------

    fn ncols(&self) -> usize {
        self.order.len()
    }

    fn nrows(&self) -> usize {
        self.rows.total
    }

    fn frozen(&self) -> usize {
        self.frozen.min(self.ncols())
    }

    fn footer_h(&self) -> f32 {
        if self.footer { self.row_h + 2.0 } else { 0.0 }
    }

    fn body_h(&self) -> f32 {
        (self.size.height - self.header_h - self.footer_h()).max(0.0)
    }

    /// Where the columns that scroll begin.
    fn scroll_left(&self) -> f32 {
        self.hdr_w + self.xs[self.frozen()]
    }

    fn max_scroll_x(&self) -> f32 {
        let room = (self.size.width - self.scroll_left()).max(0.0);
        (self.xs[self.ncols()] - self.xs[self.frozen()] - room).max(0.0)
    }

    fn max_scroll_y(&self) -> f64 {
        (self.content_h() - self.body_h() as f64).max(0.0)
    }

    /// The height of all rows.
    fn content_h(&self) -> f64 {
        self.heights.as_ref().map_or(self.nrows() as f64 * self.row_h as f64, |v| v.total())
    }

    /// The top of shown row `r` in the rows (not scrolled).
    fn row_top(&self, r: usize) -> f64 {
        self.heights.as_ref().map_or(r as f64 * self.row_h as f64, |v| v.start(r))
    }

    fn row_height(&self, r: usize) -> f32 {
        self.heights.as_ref().map_or(self.row_h, |v| v.size(r))
    }

    /// The shown row at `offset` pixels below the top of the rows (it may
    /// be past the last one).
    fn row_index(&self, offset: f64) -> usize {
        match &self.heights {
            None => (offset.max(0.0) / self.row_h as f64) as usize,
            Some(v) if offset >= v.total() => v.len(),
            Some(v) => v.index_at(offset),
        }
    }

    fn clamp_scroll(&mut self) {
        if self.size.width > 0.0 {
            self.scroll_x = self.scroll_x.clamp(0.0, self.max_scroll_x());
            self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y());
        }
    }

    /// Left edge of a column position, in local pixels.
    fn col_x(&self, c: usize) -> f32 {
        self.hdr_w + self.xs[c] - if c < self.frozen() { 0.0 } else { self.scroll_x }
    }

    fn col_w(&self, c: usize) -> f32 {
        self.xs[c + 1] - self.xs[c]
    }

    fn row_y(&self, r: usize) -> f32 {
        (self.header_h as f64 + self.row_top(r) - self.scroll_y) as f32
    }

    /// A cell in local pixels (maybe out of view).
    fn cell_rect(&self, r: usize, c: usize) -> Rect {
        Rect::new(self.col_x(c), self.row_y(r), self.col_w(c), self.row_height(r))
    }

    fn col_at(&self, x: f32) -> Option<usize> {
        if x < self.hdr_w {
            return None;
        }
        let inner = if x < self.scroll_left() { x - self.hdr_w } else { x - self.hdr_w + self.scroll_x };
        let c = self.xs.partition_point(|&e| e <= inner);
        (c >= 1 && c <= self.ncols()).then(|| c - 1)
    }

    fn row_at(&self, y: f32) -> Option<usize> {
        if y < self.header_h || y >= self.header_h + self.body_h() {
            return None;
        }
        let r = self.row_index((y - self.header_h) as f64 + self.scroll_y);
        (r < self.nrows()).then_some(r)
    }

    /// The first and one past the last shown row in view.
    fn rows_in_view(&self) -> (usize, usize) {
        let first = self.row_index(self.scroll_y);
        let bottom = self.scroll_y + self.body_h() as f64;
        let last = self.row_index(bottom) + usize::from(self.row_top(self.row_index(bottom)) < bottom);
        (first.min(self.nrows()), last.min(self.nrows()))
    }

    /// The first and one past the last scrolling column position in view.
    fn cols_in_view(&self) -> (usize, usize) {
        let f = self.frozen();
        let left = self.xs[f] + self.scroll_x;
        let right = left + (self.size.width - self.scroll_left()).max(0.0);
        let first = self.xs.partition_point(|&e| e <= left).saturating_sub(1).max(f);
        let last = self.xs.partition_point(|&e| e < right).saturating_sub(1).max(f);
        (first.min(self.ncols()), last.min(self.ncols()))
    }

    /// Scroll bar `i` (0 vertical, 1 horizontal), when there is something
    /// to scroll that way. With both, the vertical one stops above the
    /// horizontal one.
    fn bar_geom(&self, i: usize) -> Option<BarGeom> {
        let (my, mx) = (self.max_scroll_y(), self.max_scroll_x());
        let w = self.size.width;
        if i == 0 {
            if my <= 0.0 {
                return None;
            }
            let h = self.body_h() - if mx > 0.0 { self.bar } else { 0.0 };
            BarGeom::new(Axis::Vertical, Rect::new(w - self.bar, self.header_h, self.bar, h), false, self.body_h() as f64, my, self.scroll_y)
        } else {
            if mx <= 0.0 {
                return None;
            }
            let x0 = self.scroll_left();
            let width = (w - x0 - if my > 0.0 { self.bar } else { 0.0 }).max(0.0);
            let room = (w - x0).max(0.0);
            BarGeom::new(Axis::Horizontal, Rect::new(x0, self.header_h + self.body_h() - self.bar, width, self.bar), false, room as f64, mx as f64, self.scroll_x as f64)
        }
    }

    fn vbar(&self) -> Option<BarGeom> {
        self.bar_geom(0)
    }

    fn hbar(&self) -> Option<BarGeom> {
        self.bar_geom(1)
    }

    /// The scroll position bar `i` moves.
    fn bar_pos(&self, i: usize) -> f64 {
        if i == 0 { self.scroll_y } else { self.scroll_x as f64 }
    }

    fn set_bar_pos(&mut self, i: usize, p: f64) {
        if i == 0 {
            self.scroll_y = p;
        } else {
            self.scroll_x = p as f32;
        }
        self.clamp_scroll();
    }

    /// The pointer moved to `at` (None: it left): the bar under it is drawn hovered.
    fn hover_bars(&mut self, cx: &mut WidgetCx, at: Option<(f32, f32)>) {
        for i in 0..2 {
            let g = self.bar_geom(i);
            self.bars[i].widget_hover(cx, g.as_ref(), &self.bar_style, at);
        }
    }

    fn hit(&self, x: f32, y: f32) -> Hit {
        let inside = |r: Rect| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height;
        if self.vbar().is_some_and(|b| inside(b.area)) {
            return Hit::VBar;
        }
        if self.hbar().is_some_and(|b| inside(b.area)) {
            return Hit::HBar;
        }
        if y < self.header_h {
            if x < self.hdr_w {
                return Hit::Corner;
            }
            // the edge of the column left of the pointer wins near a border
            for probe in [x - EDGE, x + EDGE] {
                if let Some(c) = self.col_at(probe) {
                    let right = self.col_x(c) + self.col_w(c);
                    // a scrolled column's edge under the frozen ones cannot be grabbed
                    if (right - x).abs() <= EDGE && (c < self.frozen() || right >= self.scroll_left()) {
                        return Hit::Edge(c);
                    }
                }
            }
            return self.col_at(x).map_or(Hit::None, Hit::Header);
        }
        match (self.row_at(y), self.col_at(x)) {
            (Some(r), _) if x < self.hdr_w => Hit::RowHeader(r),
            (Some(r), Some(c)) => Hit::Cell(r, c),
            // right of the last column: a group row is as wide as the grid
            (Some(r), None) if matches!(self.rows.at(r), RowRef::Group(_)) && self.ncols() > 0 => Hit::Cell(r, self.ncols() - 1),
            _ => Hit::None,
        }
    }

    /// Scroll so the cell is in view.
    fn reveal(&mut self, r: usize, c: usize) {
        if self.size.width <= 0.0 || self.ncols() == 0 {
            return;
        }
        let (h, top) = (self.row_height(r) as f64, self.row_top(r));
        let view = self.body_h() as f64 - if self.max_scroll_x() > 0.0 { self.bar as f64 } else { 0.0 };
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if top + h > self.scroll_y + view {
            self.scroll_y = top + h - view;
        }
        let f = self.frozen();
        if c >= f {
            let (left, right) = (self.xs[c] - self.xs[f], self.xs[c + 1] - self.xs[f]);
            let view = (self.size.width - self.scroll_left() - if self.max_scroll_y() > 0.0 { self.bar } else { 0.0 }).max(0.0);
            if left < self.scroll_x {
                self.scroll_x = left;
            } else if right > self.scroll_x + view {
                self.scroll_x = (right - view).min(left);
            }
        }
        self.clamp_scroll();
    }

    // ---- selection -------------------------------------------------------------

    fn current(&self) -> Block {
        let (a, b) = (self.anchor, self.active);
        let (c0, c1) = if self.whole_rows { (0, self.ncols().saturating_sub(1)) } else { (a.1.min(b.1), a.1.max(b.1)) };
        Block { r0: a.0.min(b.0), r1: a.0.max(b.0), c0, c1 }
    }

    fn selected(&self, r: usize, c: usize) -> bool {
        self.current().has(r, c) || self.extra.iter().any(|b| b.has(r, c))
    }

    fn clamp_selection(&mut self) {
        let (rows, cols) = (self.nrows().saturating_sub(1), self.ncols().saturating_sub(1));
        let fit = |p: (usize, usize)| (p.0.min(rows), p.1.min(cols));
        (self.anchor, self.active) = (fit(self.anchor), fit(self.active));
        self.extra.retain(|b| b.r0 <= rows && b.c0 <= cols);
        for b in &mut self.extra {
            (b.r1, b.c1) = (b.r1.min(rows), b.c1.min(cols));
        }
    }

    fn empty(&self) -> bool {
        self.nrows() == 0 || self.ncols() == 0
    }

    /// Move the active cell. `extend` keeps the anchor (Shift).
    fn go(&mut self, cx: &mut WidgetCx, to: (usize, usize), extend: bool) {
        if self.empty() {
            return;
        }
        let to = (to.0.min(self.nrows() - 1), to.1.min(self.ncols() - 1));
        self.active = to;
        if !extend {
            self.anchor = to;
            self.extra.clear();
            self.whole_rows = false;
        }
        self.reveal(to.0, to.1);
        self.notify(cx, "on-select", "select", GridEvent::Select);
        self.changed(cx);
    }

    fn block_out(&self, b: Block) -> CellRange {
        // the source rows at the ends (a group row stands for its first row)
        let row = |r: usize| match self.rows.at(r) {
            RowRef::Data(row) => row,
            RowRef::Group(g) => self.rows.groups[g].start,
        };
        CellRange { row0: row(b.r0), row1: row(b.r1), col0: b.c0, col1: b.c1 }
    }

    pub(crate) fn selection(&self) -> Selection {
        if self.empty() {
            return Selection::default();
        }
        let active = match self.rows.at(self.active.0) {
            RowRef::Data(row) => Some((row, self.order[self.active.1])),
            RowRef::Group(_) => None,
        };
        let mut ranges: Vec<CellRange> = self.extra.iter().map(|&b| self.block_out(b)).collect();
        ranges.push(self.block_out(self.current()));
        Selection { active, ranges, rows: self.whole_rows }
    }

    /// The position of a source column.
    fn position(&self, col: usize) -> Option<usize> {
        self.order.iter().position(|&c| c == col)
    }

    /// Select from one cell to another (source rows and columns). The
    /// second one becomes the active cell.
    pub(crate) fn select(&mut self, cx: &mut WidgetCx, from: (usize, usize), to: (usize, usize)) -> bool {
        let find = |g: &DataGrid, (row, col): (usize, usize)| Some((g.rows.shown_of(row)?, g.position(col)?));
        let (Some(a), Some(b)) = (find(self, from), find(self, to)) else { return false };
        if a.0 >= self.nrows() || b.0 >= self.nrows() {
            return false;
        }
        (self.anchor, self.active, self.whole_rows) = (a, b, false);
        self.extra.clear();
        self.reveal(b.0, b.1);
        self.changed(cx);
        true
    }

    // ---- events for the app -----------------------------------------------------

    /// Keep an event for `take_events` and send the action named by the
    /// property `prop` (when set), with `kind` as its payload.
    fn notify(&mut self, cx: &mut WidgetCx, prop: &str, kind: &str, event: GridEvent) {
        if matches!(event, GridEvent::Select) {
            cx.selection_changed(); // (the primary selection on Linux)
        }
        self.push_event(event);
        let name = cx.prop_string(prop);
        if !name.is_empty() {
            cx.emit(&name, kind);
        }
    }

    pub(crate) fn take_events(&mut self) -> Vec<GridEvent> {
        std::mem::take(&mut self.events)
    }

    // ---- changing cells ----------------------------------------------------------

    fn column_at(&self, c: usize) -> &Column {
        &self.cols[self.order[c]]
    }

    fn cell_text(&self, row: usize, c: usize, out: &mut String) {
        if let Some(src) = &self.source {
            let col = self.order[c];
            src.text(row, col, &self.cols[col], out);
        }
    }

    /// Set a cell from the user (shown row, column position). False: a
    /// group row, a read-only column, the same value, or the source refused.
    fn set_value(&mut self, cx: &mut WidgetCx, r: usize, c: usize, value: CellValue) -> bool {
        let RowRef::Data(row) = self.rows.at(r) else { return false };
        let col = self.order[c];
        !self.cols[col].read_only && self.set_cell(cx, row, col, value)
    }

    /// Set a cell (source row and column). False: the same value, or the
    /// source refused.
    pub(crate) fn set_cell(&mut self, cx: &mut WidgetCx, row: usize, col: usize, value: CellValue) -> bool {
        let Some(src) = self.source.as_mut().filter(|s| row < s.row_count() && col < s.column_count()) else { return false };
        let old = src.cell(row, col);
        if old == value || !src.set_cell(row, col, value.clone()) {
            return false;
        }
        self.totals_stale = true;
        self.data_version += 1;
        self.notify(cx, "on-change", "change", GridEvent::Change { row, col, old, new: value });
        self.changed(cx);
        true
    }

    /// The node of the template cell at a source row and column, if it has one.
    pub(crate) fn cell_node(&self, row: usize, col: usize) -> Option<renderfi::NodeId> {
        self.cells.node_at(self.rows.shown_of(row)?, col)
    }

    fn toggle_bool(&mut self, cx: &mut WidgetCx, r: usize, c: usize) -> bool {
        let RowRef::Data(row) = self.rows.at(r) else { return false };
        if self.column_at(c).kind != ColumnKind::Bool {
            return false;
        }
        let on = self.source.as_ref().is_some_and(|s| s.cell(row, self.order[c]) == CellValue::Bool(true));
        self.set_value(cx, r, c, CellValue::Bool(!on));
        true
    }

    /// Every selected block, the current one last.
    fn blocks(&self) -> Vec<Block> {
        let mut all = self.extra.clone();
        all.push(self.current());
        all
    }

    fn clear_selected(&mut self, cx: &mut WidgetCx) {
        for b in self.blocks() {
            for r in b.r0..=b.r1.min(self.nrows().saturating_sub(1)) {
                for c in b.c0..=b.c1 {
                    self.set_value(cx, r, c, CellValue::Empty);
                }
            }
        }
    }

    /// The current block as TSV.
    pub(crate) fn copy_tsv(&self) -> Option<String> {
        if self.empty() {
            return None;
        }
        let b = self.current();
        let mut out = String::new();
        let mut cell = String::new();
        for r in b.r0..=b.r1 {
            let RowRef::Data(row) = self.rows.at(r) else { continue };
            for c in b.c0..=b.c1 {
                if c > b.c0 {
                    out.push('\t');
                }
                cell.clear();
                self.cell_text(row, c, &mut cell);
                tsv::push_cell(&mut out, &cell);
            }
            out.push('\n');
        }
        Some(out)
    }

    /// Put TSV into the cells, from the top left of the current block. One
    /// value fills the whole block. Returns how many cells changed.
    pub(crate) fn paste(&mut self, cx: &mut WidgetCx, text: &str) -> usize {
        let data = tsv::parse_tsv(text);
        if data.is_empty() || self.empty() {
            return 0;
        }
        let b = self.current();
        let one = data.len() == 1 && data[0].len() == 1;
        let (height, width) = if one { (b.r1 - b.r0 + 1, b.c1 - b.c0 + 1) } else { (data.len(), data.iter().map(Vec::len).max().unwrap_or(0)) };
        let mut changed = 0;
        let mut r = b.r0;
        let mut last = b.r0;
        for i in 0..height {
            // group rows take no pasted line
            while r < self.nrows() && matches!(self.rows.at(r), RowRef::Group(_)) {
                r += 1;
            }
            if r >= self.nrows() {
                break;
            }
            for j in 0..width {
                let c = b.c0 + j;
                let Some(text) = (if one { Some(&data[0][0]) } else { data[i].get(j) }) else { continue };
                if c >= self.ncols() {
                    break;
                }
                if let Some(v) = parse_value(text, self.column_at(c)) {
                    changed += usize::from(self.set_value(cx, r, c, v));
                }
            }
            last = r;
            r += 1;
        }
        // show what was pasted as the selection
        self.anchor = (b.r0, b.c0);
        self.active = (last, (b.c0 + width.max(1) - 1).min(self.ncols() - 1));
        self.whole_rows = false;
        self.extra.clear();
        self.changed(cx);
        changed
    }

    // ---- columns -------------------------------------------------------------

    pub(crate) fn column_order(&self) -> &[usize] {
        &self.order
    }

    pub(crate) fn column_width(&self, col: usize) -> Option<f32> {
        self.widths.get(col).copied()
    }

    pub(crate) fn set_column_width(&mut self, cx: &mut WidgetCx, col: usize, width: f32) {
        if let Some(w) = self.widths.get_mut(col) {
            *w = width.max(MIN_COL);
            self.layout_columns();
            self.clamp_scroll();
            self.changed(cx);
        }
    }

    /// Move the column at position `from` so it sits before what is now at
    /// position `to` (`to` = the column count: to the end).
    pub(crate) fn move_column(&mut self, cx: &mut WidgetCx, from: usize, to: usize) -> bool {
        if from >= self.ncols() || to > self.ncols() || to == from || to == from + 1 {
            return false;
        }
        let active = self.order.get(self.active.1).copied();
        let col = self.order.remove(from);
        let at = if to > from { to - 1 } else { to };
        self.order.insert(at, col);
        self.layout_columns();
        self.follow_edit(false);
        // the selection is in positions: keep only the active cell, on its column
        // (every column between the two places moved by one)
        if let Some(p) = self.order.iter().position(|&c| Some(c) == active) {
            self.active.1 = p;
        }
        self.anchor = self.active;
        self.extra.clear();
        self.changed(cx);
        true
    }

    pub(crate) fn sort(&self) -> Option<(usize, SortOrder)> {
        self.sort
    }

    /// Sort by a source column: shows the arrow, asks the source to sort,
    /// and tells the app.
    pub(crate) fn set_sort(&mut self, cx: &mut WidgetCx, sort: Option<(usize, SortOrder)>, tell: bool) {
        self.sort = sort;
        if self.source.as_mut().is_some_and(|s| s.sort(sort)) {
            self.refresh(cx);
            self.follow_edit(true);
        }
        self.data_version += 1;
        if tell {
            self.notify(cx, "on-sort", "sort", GridEvent::Sort { column: sort.map(|s| s.0), order: sort.map(|s| s.1) });
        }
        self.changed(cx);
    }

    fn toggle_group(&mut self, cx: &mut WidgetCx, g: usize) {
        let group = &mut self.rows.groups[g];
        group.collapsed = !group.collapsed;
        let (title, collapsed) = (group.title.clone(), group.collapsed);
        self.closed.retain(|t| *t != title);
        if collapsed {
            self.closed.push(title);
        }
        let at = self.rows.groups[g].at;
        self.rows.place();
        self.layout_rows();
        self.data_version += 1;
        // keep the active cell on the group row it was toggled from
        self.active.0 = at;
        self.anchor = self.active;
        self.extra.clear();
        self.clamp_selection();
        self.clamp_scroll();
        self.notify(cx, "on-toggle", "toggle", GridEvent::GroupToggle { group: g, collapsed });
        self.changed(cx);
    }

    pub(crate) fn set_group_collapsed(&mut self, cx: &mut WidgetCx, g: usize, collapsed: bool) {
        if self.rows.groups.get(g).is_some_and(|x| x.collapsed != collapsed) {
            self.toggle_group(cx, g);
        }
    }

    // ---- the view, for the app and tests ----------------------------------------

    pub(crate) fn scroll(&self) -> (f64, f64) {
        (self.scroll_x as f64, self.scroll_y)
    }

    pub(crate) fn set_scroll(&mut self, cx: &mut WidgetCx, x: f64, y: f64) {
        self.size = cx.size();
        (self.scroll_x, self.scroll_y) = (x as f32, y);
        self.clamp_scroll();
        self.changed(cx);
    }

    pub(crate) fn scroll_to(&mut self, cx: &mut WidgetCx, row: usize, col: usize) {
        self.size = cx.size();
        if let (Some(r), Some(c)) = (self.rows.shown_of(row), self.position(col)) {
            self.reveal(r, c);
            self.changed(cx);
        }
    }

    /// Where a cell is, in local pixels. None: not shown (a closed group).
    pub(crate) fn rect_of(&self, row: usize, col: usize) -> Option<Rect> {
        Some(self.cell_rect(self.rows.shown_of(row)?, self.position(col)?))
    }

    /// The header of a source column, in local pixels.
    pub(crate) fn header_rect(&self, col: usize) -> Option<Rect> {
        let c = self.position(col)?;
        Some(Rect::new(self.col_x(c), 0.0, self.col_w(c), self.header_h))
    }

    /// The header row of a group, in local pixels.
    pub(crate) fn group_rect(&self, g: usize) -> Option<Rect> {
        let at = self.rows.groups.get(g)?.at;
        Some(Rect::new(self.hdr_w, self.row_y(at), (self.size.width - self.hdr_w).max(0.0), self.row_height(at)))
    }

    /// How many rows are shown (group rows too, rows of closed groups not).
    pub(crate) fn shown_rows(&self) -> usize {
        self.nrows()
    }

    // ---- editing (the editor node belongs to the controller in edit.rs) ------------

    /// Ask the controller for an editor on the active cell.
    pub(crate) fn request_edit(&mut self, cx: &mut WidgetCx, typed: Option<String>) -> bool {
        if self.empty() || self.editing.is_some() {
            return false;
        }
        let (r, c) = self.active;
        let RowRef::Data(_) = self.rows.at(r) else { return false };
        if self.column_at(c).read_only {
            return false;
        }
        if self.column_at(c).template.is_some() {
            // the cell's own widgets edit it; text typed on the grid means nothing there
            if typed.is_none() {
                self.enter_cell(cx, false);
            }
            return typed.is_none();
        }
        if self.column_at(c).kind == ColumnKind::Bool {
            return self.toggle_bool(cx, r, c);
        }
        self.reveal(r, c);
        self.edit_request = Some(typed);
        cx.emit(INTERNAL_ACTION, "edit");
        self.changed(cx);
        true
    }

    /// The controller takes the request and puts an editor over the cell.
    pub(crate) fn take_edit(&mut self, cx: &mut WidgetCx) -> Option<EditStart> {
        let typed = self.edit_request.take()?;
        let (r, c) = self.active;
        let RowRef::Data(row) = self.rows.at(r) else { return None };
        let col = self.order[c];
        let value = self.source.as_ref()?.cell(row, col);
        let mut text = String::new();
        let is_typed = typed.is_some();
        match typed {
            Some(t) => text = t,
            None => match &value {
                // a number is edited without its prefix, suffix and grouping
                CellValue::Number(v) => text = v.to_string(),
                _ => self.cell_text(row, c, &mut text),
            },
        }
        self.editing = Some((r, c));
        self.edit_of = (self.source.as_ref()?.row_key(row), col);
        self.changed(cx);
        Some(EditStart { rect: self.cell_rect(r, c), column: self.cols[col].clone(), value, text, typed: is_typed })
    }

    /// The rows or the columns may have another order now: find the cell
    /// of the open editor again, by the key of its row and by its source
    /// column. The edit ends without a commit when the cell is gone. It
    /// also ends when the rows moved (`rows_moved`) and the source gives
    /// its rows no keys: the typed text must not go into another record.
    fn follow_edit(&mut self, rows_moved: bool) {
        let Some((r, _)) = self.editing else { return };
        let (key, col) = self.edit_of;
        let is_data = |r: usize| r < self.rows.total && matches!(self.rows.at(r), RowRef::Data(_));
        let row = match (key, &self.source) {
            (Some(key), Some(src)) => {
                // most often the row is where it was
                let here = is_data(r) && matches!(self.rows.at(r), RowRef::Data(row) if src.row_key(row) == Some(key));
                if here { Some(r) } else { (0..src.row_count()).find(|&row| src.row_key(row) == Some(key)).and_then(|row| self.rows.shown_of(row)) }
            }
            _ => (!rows_moved && is_data(r)).then_some(r),
        };
        match (row, self.order.iter().position(|&x| x == col)) {
            (Some(r), Some(c)) if self.editing == Some((r, c)) => {}
            (Some(r), Some(c)) => {
                // the active cell is the edited one
                self.editing = Some((r, c));
                (self.active, self.anchor) = ((r, c), (r, c));
                self.extra.clear();
            }
            _ => self.editing = None,
        }
    }

    /// What names the record of a row: its key, or the row number for a
    /// source without keys.
    pub(crate) fn record_of(&self, row: usize) -> (Option<u64>, usize) {
        match self.source.as_ref().and_then(|s| s.row_key(row)) {
            Some(key) => (Some(key), 0),
            None => (None, row),
        }
    }

    /// Where the editor belongs now (the grid may have scrolled).
    pub(crate) fn editor_rect(&self) -> Option<Rect> {
        self.editing.map(|(r, c)| self.cell_rect(r, c))
    }

    /// Put a value from the editor into the cell being edited.
    pub(crate) fn commit(&mut self, cx: &mut WidgetCx, value: CellValue) -> bool {
        match self.editing {
            Some((r, c)) => self.set_value(cx, r, c, value),
            None => false,
        }
    }

    /// The editor is gone. `step` moves the active cell from the edited
    /// one (Enter: one down, Tab: one right); `focus` takes the keyboard back.
    pub(crate) fn end_edit(&mut self, cx: &mut WidgetCx, step: (i32, i32), focus: bool) {
        let Some((r, c)) = self.editing.take() else { return };
        if step != (0, 0) {
            let to = ((r as i64 + step.0 as i64).max(0) as usize, (c as i64 + step.1 as i64).max(0) as usize);
            self.go(cx, to, false);
        }
        if focus {
            cx.focus();
        }
        self.changed(cx);
    }

    // ---- template cells (the nodes belong to cells.rs) ------------------------------

    /// Something changed: paint again, and place the children again when
    /// their places moved (scrolled, resized columns...).
    fn changed(&mut self, cx: &mut WidgetCx) {
        cx.request_repaint();
        if self.places_any() && self.place_key() != self.placed_key {
            cx.request_layout();
        }
    }

    /// Does the grid have children to place (template cells, an editor)?
    fn places_any(&self) -> bool {
        !self.cells.is_empty() || self.editing.is_some() || self.has_templates()
    }

    fn has_templates(&self) -> bool {
        self.cols.iter().any(|c| c.template.is_some())
    }

    /// Everything the places of the children depend on.
    fn place_key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.scroll_x.to_bits(), self.scroll_y.to_bits(), self.size.width.to_bits(), self.size.height.to_bits()).hash(&mut h);
        (self.hdr_w.to_bits(), self.header_h.to_bits(), self.row_h.to_bits(), self.footer, self.frozen, self.rows.total, self.editing).hash(&mut h);
        self.xs.iter().for_each(|x| x.to_bits().hash(&mut h));
        self.order.hash(&mut h);
        self.data_version.hash(&mut h);
        self.content_h().to_bits().hash(&mut h);
        h.finish()
    }

    /// For `cells::sync`: the template cells, taken out of the grid (None:
    /// the grid has no template column and no cells).
    pub(crate) fn take_cells(&mut self) -> Option<Cells> {
        (self.has_templates() || !self.cells.is_empty()).then(|| std::mem::take(&mut self.cells))
    }

    /// The cells are back. `moved`: slots show other rows (or there are
    /// new ones): place them again.
    pub(crate) fn put_cells(&mut self, cells: Cells, moved: bool, cx: &mut WidgetCx) {
        self.cells = cells;
        if moved {
            self.placed_key = 0;
            self.changed(cx);
        }
    }

    /// The template columns: (source column, template), in source order.
    pub(crate) fn template_columns(&self) -> Vec<(usize, Arc<CellTemplate>)> {
        self.cols.iter().enumerate().filter_map(|(c, col)| Some((c, col.template.clone()?))).collect()
    }

    /// The rows that have template cells, and how many slots that takes.
    pub(crate) fn cell_window(&self) -> Window {
        let (first, last) = self.rows_in_view();
        Window::new(first, last, (self.body_h() / self.min_row_h).ceil() as usize, self.nrows())
    }

    pub(crate) fn data_version(&self) -> u64 {
        self.data_version
    }

    pub(crate) fn row_ref(&self, shown: usize) -> RowRef {
        self.rows.at(shown)
    }

    /// A source column.
    pub(crate) fn column(&self, col: usize) -> Option<&Column> {
        self.cols.get(col)
    }

    /// Set a cell from a template cell (shown row, source column).
    pub(crate) fn set_source_cell(&mut self, cx: &mut WidgetCx, r: usize, col: usize, value: CellValue) -> bool {
        self.position(col).is_some_and(|c| self.set_value(cx, r, c, value))
    }

    /// The user changed a prop of a template cell that no column holds.
    pub(crate) fn cell_edit(&mut self, cx: &mut WidgetCx, event: GridEvent) {
        self.notify(cx, "on-change", "cell-edit", event);
    }

    /// Show a source column with template cells (None: without).
    pub(crate) fn set_column_template(&mut self, cx: &mut WidgetCx, col: usize, template: Option<Arc<CellTemplate>>) {
        self.overrides.retain(|o| o.0 != col);
        self.overrides.push((col, template.clone()));
        if let Some(c) = self.cols.get_mut(col) {
            c.template = template;
            self.data_version += 1;
        }
        self.changed(cx);
    }

    /// Where the template cell of shown row `r`, column position `c` goes,
    /// and where it is cut: the body, the side the column scrolls on.
    fn cell_place(&self, r: usize, c: usize) -> (Rect, Rect) {
        let cell = self.cell_rect(r, c);
        (Rect::new(cell.x, cell.y, (cell.width - 1.0).max(1.0), (cell.height - 1.0).max(1.0)), self.body_clip(c))
    }

    /// The left and right edge of the side column position `c` shows on:
    /// the frozen columns or the ones that scroll.
    fn side(&self, c: usize) -> (f32, f32) {
        if c < self.frozen() { (self.hdr_w, self.scroll_left()) } else { (self.scroll_left(), self.size.width) }
    }

    /// The part of the body where the cells of column position `c` show.
    fn body_clip(&self, c: usize) -> Rect {
        let (left, right) = self.side(c);
        let right = right.min(self.size.width - if self.vbar().is_some() { self.bar } else { 0.0 });
        let bottom = self.header_h + self.body_h() - if self.hbar().is_some() { self.bar } else { 0.0 };
        Rect::new(left, self.header_h, (right - left).max(0.0), (bottom - self.header_h).max(0.0))
    }

    /// Enter or F2 on a template cell: the widgets controller puts the
    /// keyboard into it ("cell-enter": Enter, which goes one row down when
    /// the cell has nothing to focus; "cell-focus": F2).
    fn enter_cell(&mut self, cx: &mut WidgetCx, enter: bool) {
        let (r, c) = self.active;
        self.reveal(r, c);
        cx.emit(INTERNAL_ACTION, if enter { "cell-enter" } else { "cell-focus" });
        self.changed(cx);
    }

    /// The active cell, as (shown row, source column), if it has a node.
    pub(crate) fn active_cell(&self) -> (usize, usize) {
        (self.active.0, self.order.get(self.active.1).copied().unwrap_or(0))
    }

    /// The shown row of a source row (None: in a closed group).
    pub(crate) fn shown_row(&self, row: usize) -> Option<usize> {
        self.rows.shown_of(row)
    }

    /// Keep an event for `take_events` without an action.
    pub(crate) fn push_event(&mut self, event: GridEvent) {
        if self.events.len() >= MAX_EVENTS {
            self.events.remove(0);
        }
        self.events.push(event);
    }

    /// Make a cell the active one (a press inside its template cell).
    pub(crate) fn activate(&mut self, cx: &mut WidgetCx, r: usize, col: usize) {
        let Some(c) = self.position(col) else { return };
        if self.active != (r, c) || self.anchor != (r, c) || !self.extra.is_empty() {
            self.go(cx, (r, c), false);
        }
    }

    /// Move the active cell by (rows, columns), as Tab and Enter do.
    pub(crate) fn step(&mut self, cx: &mut WidgetCx, step: (i32, i32)) {
        let (r, c) = self.active;
        let last_c = self.ncols().saturating_sub(1) as i64;
        let mut to = (r as i64 + step.0 as i64, c as i64 + step.1 as i64);
        // Tab goes on to the next row at the end of one
        if to.1 > last_c && to.0 + 1 < self.nrows() as i64 {
            to = (to.0 + 1, 0);
        } else if to.1 < 0 && to.0 > 0 {
            to = (to.0 - 1, last_c);
        }
        self.go(cx, (to.0.max(0) as usize, to.1.clamp(0, last_c) as usize), false);
    }

    // ---- input -----------------------------------------------------------------

    fn pointer_down(&mut self, cx: &mut WidgetCx, x: f32, y: f32, mods: Modifiers) {
        match self.hit(x, y) {
            // the scroll bars (renderfi::scrollbar): drag the thumb, page on the track
            hit @ (Hit::VBar | Hit::HBar) => {
                let i = (hit == Hit::HBar) as usize;
                let Some(g) = self.bar_geom(i) else { return };
                if let Some(p) = self.bars[i].widget_press(cx, &g, &self.bar_style, x, y, mods, self.bar_pos(i)) {
                    self.drag = Drag::Bar(i);
                    self.set_bar_pos(i, p);
                }
            }
            Hit::Edge(c) => self.drag = Drag::Resize { col: c, start_x: x, start_w: self.col_w(c) },
            Hit::Header(c) => self.drag = Drag::Header { col: c, start_x: x, to: None },
            Hit::Corner => self.select_all(cx),
            Hit::RowHeader(r) => {
                let col = self.active.1;
                if mods.ctrl && !self.empty() {
                    let kept = self.current();
                    self.extra.push(kept);
                    (self.anchor, self.active) = ((r, col), (r, col));
                } else if mods.shift {
                    self.active.0 = r;
                } else {
                    self.extra.clear();
                    (self.anchor, self.active) = ((r, col), (r, col));
                }
                self.whole_rows = true;
                self.drag = Drag::Select;
                self.notify(cx, "on-select", "select", GridEvent::Select);
            }
            Hit::Cell(r, c) => {
                if let RowRef::Group(g) = self.rows.at(r) {
                    self.toggle_group(cx, g);
                    return;
                }
                let plain = !mods.ctrl && !mods.shift;
                let now = cx.time();
                let double = plain && self.last_click.is_some_and(|(t, lr, lc)| (lr, lc) == (r, c) && now - t <= DOUBLE_CLICK);
                self.last_click = Some((now, r, c));
                if mods.ctrl {
                    let kept = self.current();
                    self.extra.push(kept);
                    (self.anchor, self.active) = ((r, c), (r, c));
                    self.whole_rows = false;
                } else if mods.shift {
                    self.active = (r, c);
                } else {
                    self.extra.clear();
                    (self.anchor, self.active, self.whole_rows) = ((r, c), (r, c), false);
                }
                self.reveal(r, c);
                self.notify(cx, "on-select", "select", GridEvent::Select);
                if plain && self.column_at(c).kind == ColumnKind::Bool {
                    // a click on the box flips it
                    let mid = self.col_x(c) + self.col_w(c) / 2.0;
                    if (x - mid).abs() <= 10.0 {
                        self.toggle_bool(cx, r, c);
                    }
                } else if double {
                    self.last_click = None;
                    self.request_edit(cx, None);
                } else {
                    self.drag = Drag::Select;
                }
            }
            Hit::None => {}
        }
        self.changed(cx);
    }

    fn pointer_move(&mut self, cx: &mut WidgetCx, x: f32, y: f32) {
        match self.drag {
            Drag::None => return,
            Drag::Select => {
                if self.empty() {
                    return;
                }
                // the cell under the pointer, or the nearest one when it is outside
                let yy = y.clamp(self.header_h, self.header_h + (self.body_h() - 1.0).max(0.0));
                let r = self.row_at(yy).unwrap_or(self.nrows() - 1);
                let r = if y < self.header_h { r.saturating_sub(1) } else if y > self.header_h + self.body_h() { (r + 1).min(self.nrows() - 1) } else { r };
                let c = if self.whole_rows {
                    self.active.1
                } else {
                    let xx = x.clamp(self.hdr_w, (self.size.width - 1.0).max(self.hdr_w));
                    self.col_at(xx).unwrap_or(self.ncols() - 1)
                };
                if (r, c) != self.active {
                    self.active = (r, c);
                    self.reveal(r, c);
                    self.notify(cx, "on-select", "select", GridEvent::Select);
                }
            }
            Drag::Resize { col, start_x, start_w } => {
                let source_col = self.order[col];
                self.widths[source_col] = (start_w + x - start_x).max(MIN_COL);
                self.layout_columns();
                self.clamp_scroll();
            }
            Drag::Header { col, start_x, to } => {
                if to.is_none() && (x - start_x).abs() < 4.0 {
                    return;
                }
                // before the column whose middle is right of the pointer
                let target = (0..self.ncols()).find(|&c| x < self.col_x(c) + self.col_w(c) / 2.0).unwrap_or(self.ncols());
                self.drag = Drag::Header { col, start_x, to: Some(target) };
            }
            Drag::Bar(i) => {
                if let Some(g) = self.bar_geom(i)
                    && let Some(p) = self.bars[i].widget_drag(cx, &g, &self.bar_style, x, y, self.bar_pos(i))
                {
                    self.set_bar_pos(i, p);
                }
            }
        }
        self.changed(cx);
    }

    fn pointer_up(&mut self, cx: &mut WidgetCx) {
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Bar(i) => {
                self.bars[i].release();
            }
            Drag::Resize { col, .. } => {
                let column = self.order[col];
                self.notify(cx, "on-column", "resize", GridEvent::ColumnResize { column, width: self.widths[column] });
            }
            Drag::Header { col, to: Some(to), .. } => {
                let column = self.order[col];
                if self.move_column(cx, col, to) {
                    let to = self.position(column).unwrap_or(0);
                    self.notify(cx, "on-column", "move", GridEvent::ColumnMove { column, to });
                }
            }
            Drag::Header { col, to: None, .. } => {
                let column = self.order[col];
                if self.cols[column].sortable {
                    let next = match self.sort {
                        Some((c, SortOrder::Ascending)) if c == column => Some((column, SortOrder::Descending)),
                        Some((c, SortOrder::Descending)) if c == column => None,
                        _ => Some((column, SortOrder::Ascending)),
                    };
                    self.set_sort(cx, next, true);
                }
            }
            _ => {}
        }
        self.changed(cx);
    }

    fn select_all(&mut self, cx: &mut WidgetCx) {
        if self.empty() {
            return;
        }
        self.extra.clear();
        self.anchor = (0, 0);
        self.active = (self.nrows() - 1, self.ncols() - 1);
        self.whole_rows = false;
        self.notify(cx, "on-select", "select", GridEvent::Select);
        self.changed(cx);
    }

    /// Copy (TSV), cut (the cells are cleared), paste and select all; the
    /// clipboard goes through the host (`WidgetCx::copy_to_clipboard`).
    fn edit_command(&mut self, cx: &mut WidgetCx, command: EditCommand) -> Handled {
        match command {
            EditCommand::Copy | EditCommand::Cut => {
                let Some(text) = self.copy_tsv() else { return Handled::Yes };
                cx.copy_to_clipboard(text.clone());
                if command == EditCommand::Cut {
                    self.clear_selected(cx);
                    self.notify(cx, "on-clipboard", "cut", GridEvent::Cut(text));
                } else {
                    self.notify(cx, "on-clipboard", "copy", GridEvent::Copy(text));
                }
            }
            EditCommand::Paste => {
                cx.request_paste();
                self.notify(cx, "on-clipboard", "paste", GridEvent::Paste);
            }
            EditCommand::SelectAll => self.select_all(cx),
            EditCommand::Undo | EditCommand::Redo => return Handled::No,
        }
        Handled::Yes
    }

    fn key(&mut self, cx: &mut WidgetCx, key: &Key, mods: Modifiers) -> Handled {
        if self.empty() {
            return Handled::No;
        }
        let (r, c) = self.active;
        let (last_r, last_c) = (self.nrows() - 1, self.ncols() - 1);
        let page = ((self.body_h() / self.row_height(r)) as usize).max(2) - 1;
        let group = match self.rows.at(r) {
            RowRef::Group(g) => Some(g),
            RowRef::Data(_) => None,
        };
        // (copy, cut, paste and select all: the engine maps these keys for
        // every widget and they come as `command`)
        match key {
            Key::Up => self.go(cx, (if mods.ctrl { 0 } else { r.saturating_sub(1) }, c), mods.shift),
            Key::Down => self.go(cx, (if mods.ctrl { last_r } else { r + 1 }, c), mods.shift),
            Key::Left if group.is_some() && !self.rows.groups[group.unwrap()].collapsed => self.toggle_group(cx, group.unwrap()),
            Key::Right if group.is_some() && self.rows.groups[group.unwrap()].collapsed => self.toggle_group(cx, group.unwrap()),
            Key::Left => self.go(cx, (r, if mods.ctrl { 0 } else { c.saturating_sub(1) }), mods.shift),
            Key::Right => self.go(cx, (r, if mods.ctrl { last_c } else { c + 1 }), mods.shift),
            Key::Home => self.go(cx, (if mods.ctrl { 0 } else { r }, 0), mods.shift),
            Key::End => self.go(cx, (if mods.ctrl { last_r } else { r }, last_c), mods.shift),
            Key::PageUp => self.go(cx, (r.saturating_sub(page), c), mods.shift),
            Key::PageDown => self.go(cx, (r + page, c), mods.shift),
            Key::Tab => {
                // through the cells in reading order; out of the grid at the ends
                let to = match (mods.shift, c, r) {
                    (false, c, _) if c < last_c => (r, c + 1),
                    (false, _, r) if r < last_r => (r + 1, 0),
                    (true, c, _) if c > 0 => (r, c - 1),
                    (true, _, r) if r > 0 => (r - 1, last_c),
                    _ => return Handled::No,
                };
                self.go(cx, to, false);
            }
            Key::Enter | Key::Char(' ') if group.is_some() => self.toggle_group(cx, group.unwrap()),
            Key::Enter if !mods.shift && self.column_at(c).template.is_some() => self.enter_cell(cx, true),
            Key::Enter => self.go(cx, (if mods.shift { r.saturating_sub(1) } else { r + 1 }, c), false),
            Key::Char(' ') if self.column_at(c).kind == ColumnKind::Bool => {
                self.toggle_bool(cx, r, c);
            }
            Key::F(2) => {
                self.request_edit(cx, None);
            }
            Key::Delete | Key::Backspace => self.clear_selected(cx),
            Key::Escape if self.anchor != self.active || !self.extra.is_empty() || self.whole_rows => {
                self.extra.clear();
                self.anchor = self.active;
                self.whole_rows = false;
                self.notify(cx, "on-select", "select", GridEvent::Select);
                self.changed(cx);
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    // ---- painting ------------------------------------------------------------------

}

/// An icon of the skin in a square of `size` around (cx, cy). False: the
/// skin has none, the caller draws the built-in shape.
fn skin_icon(p: &mut Painter, icon: &Option<std::sync::Arc<str>>, cx: f32, cy: f32, size: f32, color: u32) -> bool {
    icon.as_ref().is_some_and(|src| p.svg(src, Rect::new((cx - size / 2.0).round(), (cy - size / 2.0).round(), size, size), color))
}

/// Text in a box: aligned, in the middle of its height, cut at the edges.
#[allow(clippy::too_many_arguments)]
fn draw_text(p: &mut Painter, text: &str, style: &renderfi::style::TextStyle, r: Rect, align: Align, line_h: f32, color: u32, pad: f32) {
    if text.is_empty() || r.width <= 2.0 * pad {
        return;
    }
    let layout = p.text_layout(text, style, None);
    let (w, room) = (layout.width(), r.width - 2.0 * pad);
    let y = r.y + ((r.height - line_h) / 2.0).round();
    if w > room {
        p.push_clip(Rect::new(r.x + pad, r.y, room, r.height), 0.0);
        p.draw_text(&layout, r.x + pad, y, color);
        p.pop_clip();
        return;
    }
    let x = match align {
        Align::Start => r.x + pad,
        Align::Center => r.x + (r.width - w) / 2.0,
        Align::End => r.x + r.width - pad - w,
    };
    p.draw_text(&layout, x.round(), y, color);
}

fn triangle(p: &mut Painter, cx: f32, cy: f32, size: f32, dir: u8, color: u32) {
    // dir: 0 up, 1 down, 2 right
    let s = size;
    let pts = match dir {
        0 => [(cx - s, cy + s * 0.6), (cx + s, cy + s * 0.6), (cx, cy - s * 0.6)],
        1 => [(cx - s, cy - s * 0.6), (cx + s, cy - s * 0.6), (cx, cy + s * 0.6)],
        _ => [(cx - s * 0.6, cy - s), (cx - s * 0.6, cy + s), (cx + s * 0.6, cy)],
    };
    p.fill(vec![PathVerb::MoveTo(pts[0].0, pts[0].1), PathVerb::LineTo(pts[1].0, pts[1].1), PathVerb::LineTo(pts[2].0, pts[2].1), PathVerb::Close], color);
}

impl NativeWidget for DataGrid {
    /// Typing starts an edit of the active cell.
    fn takes_text(&self) -> bool {
        true
    }

    fn places_children(&self) -> bool {
        true
    }

    /// The grid's own tables (the rows are the app's source, not counted).
    fn heap_bytes(&self) -> usize {
        use renderfi::mem::vec_bytes;
        let texts = self.totals.iter().chain(&self.closed).map(String::capacity).sum::<usize>();
        vec_bytes(&self.cols) + vec_bytes(&self.widths) + vec_bytes(&self.totals) + vec_bytes(&self.order) + vec_bytes(&self.xs) + vec_bytes(&self.rows.groups) + vec_bytes(&self.closed) + texts
    }

    /// The children: template cells over their cells, the editor over
    /// the cell being edited. The rest (`<grid-template>`) is hidden.
    fn layout(&mut self, cx: &mut WidgetCx, size: Size, children: &mut Children) {
        self.size = size;
        self.follow_skin(cx);
        self.clamp_scroll();
        self.placed_key = self.place_key();
        let (c0, c1) = self.cols_in_view();
        let shown = |c: usize| c < self.frozen() || (c >= c0 && c <= c1);
        let nodes: &[renderfi::NodeId] = cx.children();
        for (i, node) in nodes.iter().enumerate() {
            if let Some(&(p, s)) = self.cells.index.get(node) {
                let pool = &self.cells.pools[p];
                let (Some((r, _)), Some(c)) = (pool.slots[s].shown, self.position(pool.col)) else { continue };
                if shown(c) && self.editing != Some((r, c)) {
                    let (rect, clip) = self.cell_place(r, c);
                    children.place_clipped(i, rect, clip);
                }
            } else if let Some((r, c)) = self.editing {
                let (rect, clip) = self.cell_place(r, c);
                children.place_clipped(i, rect, clip);
            }
        }
    }

    fn measure(&mut self, _cx: &mut WidgetCx, available: Size) -> Option<Size> {
        // as large as offered; a fixed size when the room has no end
        let pick = |room: f32, fallback: f32| if room.is_finite() && room > 0.0 { room } else { fallback };
        Some(Size::new(pick(available.width, 480.0), pick(available.height, 320.0)))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        self.size = cx.size();
        self.follow_skin(cx);
        // a skin with other metrics moves the cells: place the children again
        if self.places_any() && self.place_key() != self.placed_key {
            cx.request_layout();
        }
        self.clamp_scroll();
        if self.footer {
            self.update_totals();
        }
        // (taken out while painting: the code below borrows `self`)
        let Some(c) = self.skin.take() else { return };
        let fg = c.fg.unwrap_or(cx.text_style().color);
        let header_fg = c.header_fg.unwrap_or(fg);
        let pad = c.pad;
        let Size { width: w, height: h } = self.size;
        let mut style = cx.text_style();
        style.nowrap = true;
        let line_h = p.text_layout("0", &style, None).height();
        let mut small = style;
        small.font_size = (style.font_size - 1.0).max(8.0);
        let small_h = p.text_layout("0", &small, None).height();
        let mut bold = style;
        bold.weight = 700;
        // the header and footer text
        let mut head = style;
        head.weight = if c.header_bold { 700 } else { 400 };

        p.rect(Rect::new(0.0, 0.0, w, h), c.bg);
        let (top, body_h) = (self.header_h, self.body_h());
        let (r0, r1) = self.rows_in_view();
        let (c0, c1) = self.cols_in_view();
        let f = self.frozen();
        let split = self.scroll_left();
        // the frozen columns and the ones that scroll: (positions, left, right)
        let parts = [(0..f, self.hdr_w, split), (c0..(c1 + 1).min(self.ncols()), split, w)];
        let grid_right = (self.hdr_w + self.xs[self.ncols()] - if f < self.ncols() { self.scroll_x } else { 0.0 }).min(w);
        let focused = cx.is_focused() || self.editing.is_some();
        let blocks = self.blocks();
        let mut text = std::mem::take(&mut self.buf);

        // ---- cells
        for r in r0..r1 {
            if r % 2 == 1 {
                p.rect(Rect::new(self.hdr_w, self.row_y(r), grid_right - self.hdr_w, self.row_height(r)), c.stripe);
            }
        }
        for (cols, left, right) in parts.clone() {
            if cols.is_empty() || right <= left {
                continue;
            }
            p.push_clip(Rect::new(left, top, right - left, body_h), 0.0);
            // the selection behind the text
            if r1 > r0 {
                for b in &blocks {
                    let (br0, br1) = (b.r0.max(r0), b.r1.min(r1 - 1));
                    let (bc0, bc1) = (b.c0.max(cols.start), b.c1.min(cols.end - 1));
                    if br0 <= br1 && bc0 <= bc1 && cols.end > 0 {
                        let (x0, x1) = (self.col_x(bc0), self.col_x(bc1) + self.col_w(bc1));
                        let block = Rect::new(x0, self.row_y(br0), x1 - x0, self.row_y(br1) + self.row_height(br1) - self.row_y(br0));
                        let color = if focused { c.selection.0 } else { c.selection.1 };
                        if c.selection_radius > 0.0 {
                            p.rounded_rect(block, c.selection_radius.min(block.height / 2.0).min(block.width / 2.0), color);
                        } else {
                            p.rect(block, color);
                        }
                    }
                }
            }
            for r in r0..r1 {
                let RowRef::Data(row) = self.rows.at(r) else { continue };
                let (y, row_h) = (self.row_y(r), self.row_height(r));
                for pos in cols.clone() {
                    if self.editing == Some((r, pos)) || self.cells.covers(r, self.order[pos]) {
                        continue;
                    }
                    let col = &self.cols[self.order[pos]];
                    let cell = Rect::new(self.col_x(pos), y, self.col_w(pos), row_h);
                    let Some(src) = &self.source else { continue };
                    match col.kind {
                        ColumnKind::Bool => {
                            let on = match src.cell(row, self.order[pos]) {
                                CellValue::Bool(b) => b,
                                CellValue::Empty => continue,
                                _ => false,
                            };
                            let cs = c.check_size.min(row_h);
                            let bx = Rect::new((cell.x + (cell.width - cs) / 2.0).round(), (y + (row_h - cs) / 2.0).round(), cs, cs);
                            if on {
                                p.rounded_rect(bx, c.check_radius, c.accent);
                                if !skin_icon(p, &c.icons.check, bx.x + cs / 2.0, bx.y + cs / 2.0, cs, c.accent_fg) {
                                    // the built-in mark, drawn for a box of 14
                                    let k = cs / 14.0;
                                    p.line(bx.x + 3.5 * k, bx.y + 7.5 * k, bx.x + 6.0 * k, bx.y + 10.0 * k, c.accent_fg, 1.6 * k);
                                    p.line(bx.x + 6.0 * k, bx.y + 10.0 * k, bx.x + 10.5 * k, bx.y + 4.5 * k, c.accent_fg, 1.6 * k);
                                }
                            } else {
                                p.border(bx, c.check_radius, 1.0, c.muted);
                            }
                        }
                        ColumnKind::Color => {
                            if let CellValue::Color(color) = src.cell(row, self.order[pos]) {
                                let sw = Rect::new(cell.x + pad, (y + (row_h - 12.0) / 2.0).round(), 20.0, 12.0);
                                p.rounded_rect(sw, 2.0, color | 0xFF00_0000);
                                p.border(sw, 2.0, 1.0, alpha(fg, 0x40));
                                text.clear();
                                src.text(row, self.order[pos], col, &mut text);
                                let rest = Rect::new(sw.x + sw.width - 2.0, y, cell.width - sw.width - pad + 2.0, row_h);
                                draw_text(p, &text, &style, rest, Align::Start, line_h, fg, pad);
                            }
                        }
                        _ => {
                            text.clear();
                            src.text(row, self.order[pos], col, &mut text);
                            draw_text(p, &text, &style, cell, col.alignment(), line_h, fg, pad);
                        }
                    }
                }
            }
            // lines between the columns
            let rows_bottom = (self.row_y(r1.max(1) - 1) + self.row_height(r1.max(1) - 1)).min(top + body_h);
            if r1 > r0 {
                for pos in cols.clone() {
                    p.rect(Rect::new(self.col_x(pos) + self.col_w(pos) - 1.0, top, 1.0, rows_bottom - top), c.cell_line);
                }
            }
            p.pop_clip();
        }
        // the frozen columns end with a stronger line (under the group rows)
        if f > 0 && self.max_scroll_x() > 0.0 {
            p.rect(Rect::new(split - 1.0, top, 1.0, body_h), c.line);
            if self.scroll_x > 0.0 {
                p.rect(Rect::new(split, top, 1.0, body_h), alpha(fg, 0x30));
            }
        }
        p.push_clip(Rect::new(self.hdr_w, top, w - self.hdr_w, body_h), 0.0);
        for r in r0..r1 {
            let (y, row_h) = (self.row_y(r), self.row_height(r));
            match self.rows.at(r) {
                RowRef::Data(_) => p.rect(Rect::new(self.hdr_w, y + row_h - 1.0, grid_right - self.hdr_w, 1.0), c.cell_line),
                RowRef::Group(g) => {
                    // a band as wide as the grid, over the cells
                    let group = &self.rows.groups[g];
                    let band = Rect::new(self.hdr_w, y, w - self.hdr_w, row_h);
                    p.rect(band, c.header);
                    p.rect(Rect::new(band.x, y + row_h - 1.0, band.width, 1.0), c.line);
                    if self.active.0 == r {
                        p.rect(band, if focused { c.selection.0 } else { c.selection.1 });
                    }
                    let twisty = if group.collapsed { &c.icons.group_closed } else { &c.icons.group_open };
                    if !skin_icon(p, twisty, band.x + 12.0, y + row_h / 2.0, c.icon_size, c.muted) {
                        triangle(p, band.x + 12.0, y + row_h / 2.0, 4.0, if group.collapsed { 2 } else { 1 }, c.muted);
                    }
                    let title_w = p.text_layout(&group.title, &bold, None).width();
                    draw_text(p, &group.title, &bold, Rect::new(band.x + 14.0, y, band.width - 14.0, row_h), Align::Start, line_h, fg, pad);
                    text.clear();
                    use std::fmt::Write;
                    let _ = write!(text, "{} rows", group.len);
                    let after = band.x + 14.0 + pad + title_w;
                    draw_text(p, &text, &small, Rect::new(after, y, (band.x + band.width - after).max(0.0), row_h), Align::Start, small_h, c.muted, pad);
                }
            }
        }
        p.pop_clip();

        // ---- the active cell and the outline of the current block
        if !self.empty() && r1 > r0 {
            let b = self.current();
            for (cols, left, right) in parts.clone() {
                if cols.is_empty() || right <= left {
                    continue;
                }
                p.push_clip(Rect::new(left, top, right - left, body_h), 0.0);
                let (ar, ac) = self.active;
                if (b.r0 != b.r1 || b.c0 != b.c1) && b.r1 >= r0 && b.r0 < r1 && b.c1 >= cols.start && b.c0 < cols.end {
                    let (br0, br1) = (b.r0.max(r0), b.r1.min(r1 - 1));
                    let (bc0, bc1) = (b.c0.max(cols.start), b.c1.min(cols.end - 1));
                    // edges cut by the view or the frozen split lie outside the clip
                    let x0 = if bc0 == b.c0 { self.col_x(bc0) } else { left - 4.0 };
                    let x1 = if bc1 == b.c1 { self.col_x(bc1) + self.col_w(bc1) } else { right + 4.0 };
                    let y0 = if br0 == b.r0 { self.row_y(br0) } else { top - 4.0 };
                    let y1 = if br1 == b.r1 { self.row_y(br1) + self.row_height(br1) } else { top + body_h + 4.0 };
                    p.border(Rect::new(x0 - 1.0, y0 - 1.0, x1 - x0 + 1.0, y1 - y0 + 1.0), 0.0, 1.0, alpha(c.accent, if focused { 0xFF } else { 0x80 }));
                }
                if cols.contains(&ac) && ar >= r0 && ar < r1 && matches!(self.rows.at(ar), RowRef::Data(_)) && self.editing.is_none() {
                    let cell = self.cell_rect(ar, ac);
                    p.border(Rect::new(cell.x - 1.0, cell.y - 1.0, cell.width + 1.0, cell.height + 1.0), 0.0, 2.0, if focused { c.accent } else { c.muted });
                }
                p.pop_clip();
            }
        }

        // ---- row headers
        if self.hdr_w > 0.0 {
            p.push_clip(Rect::new(0.0, top, self.hdr_w, body_h), 0.0);
            p.rect(Rect::new(0.0, top, self.hdr_w, body_h), c.header);
            for r in r0..r1 {
                let (y, row_h) = (self.row_y(r), self.row_height(r));
                let cell = Rect::new(0.0, y, self.hdr_w, row_h);
                let picked = blocks.iter().any(|b| r >= b.r0 && r <= b.r1);
                if picked {
                    p.rect(cell, alpha(c.accent, if self.whole_rows { 0x50 } else { 0x28 }));
                }
                p.rect(Rect::new(0.0, y + row_h - 1.0, self.hdr_w, 1.0), c.line);
                if let RowRef::Data(row) = self.rows.at(r) {
                    text.clear();
                    use std::fmt::Write;
                    let _ = write!(text, "{}", row + 1);
                    draw_text(p, &text, &small, cell, Align::End, small_h, if picked { fg } else { c.muted }, 6.0);
                }
            }
            p.pop_clip();
            p.rect(Rect::new(self.hdr_w - 1.0, 0.0, 1.0, h), c.line);
        }

        // ---- the header row and the footer: the same columns, other text
        let bands = [(0.0, self.header_h, true), (top + body_h, self.footer_h(), false)];
        for (y, band_h, is_header) in bands {
            if band_h <= 0.0 {
                continue;
            }
            p.rect(Rect::new(0.0, y, w, band_h), c.header);
            for (cols, left, right) in parts.clone() {
                if cols.is_empty() || right <= left {
                    continue;
                }
                p.push_clip(Rect::new(left, y, right - left, band_h), 0.0);
                for pos in cols {
                    let source_col = self.order[pos];
                    let col = &self.cols[source_col];
                    let cell = Rect::new(self.col_x(pos), y, self.col_w(pos), band_h);
                    if is_header {
                        if blocks.iter().any(|b| pos >= b.c0 && pos <= b.c1) && !self.empty() {
                            p.rect(Rect::new(cell.x, y + band_h - 2.0, cell.width, 2.0), alpha(c.accent, 0xB0));
                        }
                        let sorted = self.sort.filter(|s| s.0 == source_col);
                        // the arrow sits at the side the text does not use
                        let arrow_w = if sorted.is_some() { 14.0 } else { 0.0 };
                        let at_end = col.alignment() == Align::End;
                        let text_rect = Rect::new(cell.x + if at_end { arrow_w } else { 0.0 }, y, cell.width - arrow_w, band_h);
                        draw_text(p, &col.title, &head, text_rect, col.alignment(), line_h, header_fg, pad);
                        if let Some((_, order)) = sorted {
                            let ax = if at_end { cell.x + 10.0 } else { cell.x + cell.width - 10.0 };
                            let up = order == SortOrder::Ascending;
                            if !skin_icon(p, if up { &c.icons.sort_asc } else { &c.icons.sort_desc }, ax, y + band_h / 2.0, c.icon_size, c.accent) {
                                triangle(p, ax, y + band_h / 2.0, 3.5, if up { 0 } else { 1 }, c.accent);
                            }
                        }
                    } else if let Some(total) = self.totals.get(source_col).filter(|t| !t.is_empty()) {
                        text.clear();
                        text.push_str(col.aggregate.label());
                        let label_w = p.text_layout(&text, &small, None).width() + pad;
                        draw_text(p, total, &head, cell, Align::End, line_h, header_fg, pad);
                        let total_w = p.text_layout(total, &head, None).width();
                        if label_w + total_w + 2.0 * pad <= cell.width {
                            draw_text(p, &text, &small, cell, Align::Start, small_h, c.muted, pad);
                        }
                    }
                    p.rect(Rect::new(cell.x + cell.width - 1.0, y + 4.0, 1.0, band_h - 8.0), c.line);
                }
                p.pop_clip();
            }
            let edge = if is_header { y + band_h - 1.0 } else { y };
            p.rect(Rect::new(0.0, edge, w, 1.0), c.line);
        }
        // ---- scroll bars
        for i in 0..2 {
            if let Some(g) = self.bar_geom(i) {
                for (r, radius, color) in self.bars[i].paint(&g, &c.scrollbar).rects() {
                    p.rounded_rect(r, radius, color);
                }
            }
        }

        // ---- what a drag will do
        match self.drag {
            Drag::Header { col, to: Some(to), .. } => {
                let x = if to >= self.ncols() { self.col_x(self.ncols() - 1) + self.col_w(self.ncols() - 1) } else { self.col_x(to) };
                p.rect(Rect::new(self.col_x(col), 0.0, self.col_w(col), self.header_h), alpha(c.accent, 0x40));
                p.rect(Rect::new(x - 1.0, 0.0, 2.0, h - self.footer_h()), c.accent);
            }
            Drag::Resize { col, .. } => {
                let x = self.col_x(col) + self.col_w(col);
                p.rect(Rect::new(x - 1.0, 0.0, 1.0, h), c.accent);
            }
            _ => {}
        }
        // a grid with no rows has no active cell to show the focus: the
        // ring goes around the grid (drawn only while the focus shows)
        if self.empty() {
            cx.focus_ring(p, Rect::new(0.0, 0.0, w, h), 0.0);
        }
        self.buf = text;
        self.skin.put(c);
    }

    fn command(&mut self, cx: &mut WidgetCx, command: EditCommand) -> Handled {
        if self.empty() { Handled::No } else { self.edit_command(cx, command) }
    }

    /// The grid keeps its own selection (cells).
    fn selectable(&self) -> Selectable<'_> {
        Selectable::Own
    }

    /// The selected cells as TSV (the primary selection on Linux, `Ui::selected_text`).
    fn copy(&self, _cx: &WidgetCx, _range: std::ops::Range<usize>) -> Option<Clip> {
        self.copy_tsv().map(|text| Clip { text, html: None })
    }

    fn paste(&mut self, cx: &mut WidgetCx, text: &str) -> Handled {
        self.paste(cx, text);
        Handled::Yes
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        self.size = cx.size();
        self.follow_skin(cx);
        match event {
            Event::PointerDown { x, y, button: PointerButton::Primary, mods } => {
                self.pointer_down(cx, *x, *y, *mods);
                Handled::Yes
            }
            Event::PointerMove { x, y, .. } if self.drag != Drag::None => {
                self.pointer_move(cx, *x, *y);
                Handled::Yes
            }
            // the scroll bar under the pointer is drawn hovered
            Event::PointerMove { x, y, .. } => {
                self.hover_bars(cx, Some((*x, *y)));
                Handled::No
            }
            Event::PointerLeave => {
                self.hover_bars(cx, None);
                Handled::No
            }
            Event::Frame { .. } => {
                for i in 0..2 {
                    let g = self.bar_geom(i);
                    if let Some(p) = self.bars[i].widget_frame(cx, g.as_ref(), &self.bar_style, self.bar_pos(i)) {
                        self.set_bar_pos(i, p);
                        self.changed(cx);
                    }
                }
                Handled::Yes
            }
            Event::AccessSetValue { id, value } if matches!(*id, ACCESS_VBAR | ACCESS_HBAR) => {
                let i = (*id == ACCESS_HBAR) as usize;
                self.bars[i].stop();
                self.set_bar_pos(i, *value);
                self.changed(cx);
                Handled::Yes
            }
            Event::PointerUp { button: PointerButton::Primary, .. } => {
                self.pointer_up(cx);
                Handled::Yes
            }
            Event::Wheel { dx, dy, mods, .. } => {
                let before = (self.scroll_x, self.scroll_y);
                self.bars.iter_mut().for_each(Scrollbar::stop);
                // Shift turns the wheel sideways
                let (dx, dy) = if mods.shift && *dx == 0.0 { (*dy, 0.0) } else { (*dx, *dy) };
                self.scroll_x += dx;
                self.scroll_y += dy as f64;
                self.clamp_scroll();
                if before == (self.scroll_x, self.scroll_y) {
                    return Handled::No; // at the end: the page may scroll
                }
                self.changed(cx);
                Handled::Yes
            }
            Event::Key { key, pressed: true, mods } => self.key(cx, key, *mods),
            Event::Text(typed) => {
                let printable = !typed.is_empty() && !typed.chars().any(char::is_control);
                if !printable || self.empty() {
                    return Handled::No;
                }
                match self.column_at(self.active.1).kind {
                    // Space flips a check box (as a key); other text means nothing there
                    ColumnKind::Bool => Handled::Yes,
                    _ if typed == " " && matches!(self.rows.at(self.active.0), RowRef::Group(_)) => Handled::Yes,
                    _ => {
                        self.request_edit(cx, Some(typed.clone()));
                        Handled::Yes
                    }
                }
            }
            // (the engine paints the grid again when the focus moves)
            Event::AccessAction { id, action } => {
                let per_row = self.ncols() as u64 + 1;
                let Some(n) = id.checked_sub(ACCESS_CELLS) else { return Handled::No };
                let (r, c) = ((n / per_row) as usize, (n % per_row) as usize);
                if c == 0 || r >= self.nrows() {
                    return Handled::No;
                }
                self.go(cx, (r, c - 1), false);
                if action == "edit" {
                    self.request_edit(cx, None);
                }
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn cursor(&self, x: f32, y: f32) -> Option<&str> {
        match (self.drag, self.hit(x, y)) {
            (Drag::Resize { .. }, _) | (Drag::None, Hit::Edge(_)) => Some("ew-resize"),
            (Drag::Header { to: Some(_), .. }, _) => Some("grabbing"),
            (_, Hit::Header(c)) if self.column_at(c).sortable => Some("pointer"),
            (Drag::Bar(_), _) | (_, Hit::VBar | Hit::HBar) => Some("default"),
            _ => None,
        }
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        if changed.iter().any(|a| self.prop_atoms.contains(a)) {
            self.read_props(cx);
            self.size = cx.size();
            self.clamp_scroll();
            self.changed(cx);
        }
    }

    /// A grid with the header row and the rows in view; every row holds its
    /// cells in view. Rows and cells say where they are in the whole grid,
    /// so screen readers count the rows and columns not in view too.
    fn inspect(&self, cx: &WidgetCx, b: &mut renderfi::InspectBuilder) {
        self.regions(cx, b);
    }

    fn set_region(&mut self, cx: &mut WidgetCx, part: &renderfi::RegionPath, name: &str, value: &renderfi::Value) -> Result<(), String> {
        self.size = cx.size();
        self.follow_skin(cx);
        self.set_part_value(cx, part, name, value)
    }

    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let size = cx.size();
        b.begin(1, "grid", &cx.prop_string("label"), Rect::new(0.0, 0.0, size.width, size.height));
        b.table(self.nrows() as u32, self.ncols() as u32);
        let (c0, c1) = self.cols_in_view();
        let cols: Vec<usize> = (0..self.frozen()).chain(c0..(c1 + 1).min(self.ncols())).collect();
        let per_row = self.ncols() as u64 + 1;
        if self.header_h > 0.0 {
            b.begin(2, "row", "", Rect::new(0.0, 0.0, size.width, self.header_h));
            for &pos in &cols {
                let col = self.column_at(pos);
                b.begin(ACCESS_HEADERS + pos as u64, "columnheader", &col.title, Rect::new(self.col_x(pos), 0.0, self.col_w(pos), self.header_h));
                b.cell(None, Some(pos as u32));
                if let Some((_, order)) = self.sort.filter(|s| s.0 == self.order[pos]) {
                    b.value(if order == SortOrder::Ascending { "ascending" } else { "descending" });
                }
                b.end();
            }
            b.end();
        }
        let (r0, r1) = self.rows_in_view();
        let mut text = String::new();
        for r in r0..r1 {
            let y = self.row_y(r);
            let row_id = ACCESS_CELLS + r as u64 * per_row;
            match self.rows.at(r) {
                RowRef::Group(g) => {
                    let group = &self.rows.groups[g];
                    b.begin(row_id, "row", &group.title, Rect::new(0.0, y, size.width, self.row_height(r)));
                    b.cell(Some(r as u32), None);
                    b.value(if group.collapsed { "collapsed" } else { "expanded" });
                    b.end();
                }
                RowRef::Data(row) => {
                    b.begin(row_id, "row", &format!("{}", row + 1), Rect::new(0.0, y, size.width, self.row_height(r)));
                    b.cell(Some(r as u32), None);
                    for &pos in &cols {
                        let col = self.column_at(pos);
                        b.begin(row_id + 1 + pos as u64, "gridcell", &col.title, self.cell_rect(r, pos));
                        b.cell(Some(r as u32), Some(pos as u32));
                        text.clear();
                        self.cell_text(row, pos, &mut text);
                        b.value(&text);
                        b.selected(self.selected(r, pos));
                        b.focused(self.active == (r, pos) && cx.is_focused());
                        // a template cell: its widgets are inside the cell
                        if let Some(node) = self.cells.node_at(r, self.order[pos]) {
                            b.embed(node);
                        }
                        b.action("select");
                        if !col.read_only {
                            b.action("edit");
                        }
                        b.end();
                    }
                    b.end();
                }
            }
        }
        // the scroll bars: a screen reader can set where they are
        for (i, id) in [ACCESS_VBAR, ACCESS_HBAR].into_iter().enumerate() {
            if let Some(g) = self.bar_geom(i) {
                g.describe(b, id);
            }
        }
        b.end();
    }
}

/// Accessibility ids: the scroll bars, column headers, then rows and cells
/// (`ACCESS_CELLS + shown row * (columns + 1) + position + 1`).
const ACCESS_VBAR: u64 = 3;
const ACCESS_HBAR: u64 = 4;
const ACCESS_HEADERS: u64 = 16;
const ACCESS_CELLS: u64 = 1 << 20;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_map() {
        let mut m = RowMap::default();
        m.set(10, Vec::new(), |_| false);
        assert_eq!((m.total, m.at(7), m.shown_of(7)), (10, RowRef::Data(7), Some(7)));
        // rows 0..2 in no group, 2..5 "a" (closed), 5..9 "b", row 9 in no group
        let groups = vec![super::super::Group { title: "a".into(), rows: 2..5 }, super::super::Group { title: "b".into(), rows: 5..9 }];
        m.set(10, groups, |t| t == "a");
        assert_eq!(m.total, 2 + 1 + 1 + 4 + 1);
        let shown: Vec<RowRef> = (0..m.total).map(|i| m.at(i)).collect();
        use RowRef::*;
        assert_eq!(shown, [Data(0), Data(1), Group(0), Group(1), Data(5), Data(6), Data(7), Data(8), Data(9)]);
        assert_eq!((m.shown_of(3), m.shown_of(5), m.shown_of(9), m.shown_of(1)), (None, Some(4), Some(8), Some(1)));
    }
}
