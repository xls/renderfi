//! The parts of a data grid for tools (the inspector, `rf-inspect`,
//! tests): the header cells, the rows in view with their cells, the group
//! rows, the footer, the open editor and the scroll bar thumbs. Only what
//! is in view is described, and only when a tool asks.
//!
//! Ids are in the data: a row is its source row, a cell and a header are
//! their source column. So `row:12/cell:3` stays the same cell while the
//! user sorts, scrolls or moves columns.

use super::super::GridEvent;
use super::super::source::{CellValue, ColumnKind, SortOrder, from_prop, to_prop};
use super::{DataGrid, RowRef};
use renderfi::native::{Rect, WidgetCx};
use renderfi::{InspectBuilder, RegionPath, Value};

const HEADER_VARS: &[&str] = &["--rf-grid-header-bg", "--rf-grid-header-fg", "--rf-grid-header-height", "--rf-grid-header-font-weight", "--rf-grid-line", "--rf-grid-accent", "--rf-grid-icon-sort-asc", "--rf-grid-icon-sort-desc", "--rf-icon-size"];
const ROW_VARS: &[&str] = &["--rf-grid-row-height", "--rf-grid-bg", "--rf-grid-stripe", "--rf-grid-cell-line"];
const CELL_VARS: &[&str] = &["--rf-grid-fg", "--rf-grid-cell-padding", "--rf-grid-cell-line", "--rf-grid-selection", "--rf-grid-selection-inactive", "--rf-grid-selection-radius", "--rf-grid-accent"];
const CHECK_VARS: &[&str] = &["--rf-grid-check-size", "--rf-grid-check-radius", "--rf-grid-accent-fg", "--rf-grid-icon-check", "--rf-grid-muted"];
const GROUP_VARS: &[&str] = &["--rf-grid-header-bg", "--rf-grid-line", "--rf-grid-muted", "--rf-grid-selection", "--rf-grid-icon-group-open", "--rf-grid-icon-group-closed", "--rf-icon-size"];
const FOOTER_VARS: &[&str] = &["--rf-grid-header-bg", "--rf-grid-header-fg", "--rf-grid-muted", "--rf-grid-line"];
const THUMB_VARS: &[&str] = &[
    "--rf-grid-scrollbar-color",
    "--rf-grid-scrollbar-hover-color",
    "--rf-grid-scrollbar-active-color",
    "--rf-grid-scrollbar-track-color",
    "--rf-grid-scrollbar-size",
    "--rf-grid-scrollbar-hover-size",
    "--rf-grid-scrollbar-radius",
    "--rf-grid-scrollbar-thumb",
    "--rf-grid-scrollbar-thumb-active",
];
const SORTS: &[&str] = &["none", "ascending", "descending"];
const BARS: [&str; 2] = ["vertical", "horizontal"];

impl DataGrid {
    /// The column positions in view: the frozen ones, then the ones that scroll.
    fn positions_in_view(&self) -> impl Iterator<Item = usize> {
        let (c0, c1) = self.cols_in_view();
        (0..self.frozen()).chain(c0..(c1 + 1).min(self.ncols()))
    }

    /// Describe the parts (see the module docs).
    pub(super) fn regions(&self, cx: &WidgetCx, b: &mut InspectBuilder) {
        let w = self.size.width;
        let body = Rect::new(0.0, self.header_h, w, self.body_h());
        let blocks = self.blocks();
        let empty = self.empty();
        // ---- the header cells
        if self.header_h > 0.0 {
            for pos in self.positions_in_view() {
                let (left, right) = self.side(pos);
                let rect = Rect::new(self.col_x(pos), 0.0, self.col_w(pos), self.header_h).intersect(&Rect::new(left, 0.0, right - left, self.header_h));
                if rect.is_empty() {
                    continue;
                }
                let col = self.order[pos];
                let column = &self.cols[col];
                b.begin("header", col, rect);
                b.label(&column.title);
                b.selected(!empty && blocks.iter().any(|k| pos >= k.c0 && pos <= k.c1));
                b.prop("position", pos as i64);
                b.edit("width", self.widths[col] as f64);
                let sort = match self.sort {
                    Some((c, SortOrder::Ascending)) if c == col => "ascending",
                    Some((c, SortOrder::Descending)) if c == col => "descending",
                    _ => "none",
                };
                b.choice("sort", sort, SORTS, column.sortable);
                b.vars(HEADER_VARS);
                b.access(super::ACCESS_HEADERS + pos as u64);
                b.end();
            }
        }
        // ---- the rows in view and their cells
        let (r0, r1) = self.rows_in_view();
        let per_row = self.ncols() as u64 + 1;
        let mut text = String::new();
        for r in r0..r1 {
            let rect = Rect::new(0.0, self.row_y(r), w, self.row_height(r)).intersect(&body);
            if rect.is_empty() {
                continue;
            }
            let row_id = super::ACCESS_CELLS + r as u64 * per_row;
            match self.rows.at(r) {
                RowRef::Group(g) => {
                    let group = &self.rows.groups[g];
                    b.begin("group", g, rect);
                    b.label(&group.title);
                    b.selected(self.active.0 == r);
                    b.edit("collapsed", group.collapsed);
                    b.prop("rows", group.len as i64);
                    b.vars(GROUP_VARS);
                    b.access(row_id);
                    b.end();
                }
                RowRef::Data(row) => {
                    b.begin("row", row, rect);
                    b.label(&format!("Row {}", row + 1));
                    b.selected(!empty && blocks.iter().any(|k| r >= k.r0 && r <= k.r1));
                    b.vars(ROW_VARS);
                    b.access(row_id);
                    for pos in self.positions_in_view() {
                        let cell = self.cell_rect(r, pos).intersect(&self.body_clip(pos));
                        if cell.is_empty() {
                            continue;
                        }
                        let col = self.order[pos];
                        let column = &self.cols[col];
                        b.begin("cell", col, cell);
                        b.label(&column.title);
                        b.selected(self.selected(r, pos));
                        b.focused(self.active == (r, pos) && cx.is_focused());
                        text.clear();
                        self.cell_text(row, pos, &mut text);
                        b.prop("text", text.as_str());
                        let value = self.source.as_ref().map(|s| s.cell(row, col)).unwrap_or_default();
                        let editable = !column.read_only && column.template.is_none();
                        if let ColumnKind::Choice(options) = &column.kind {
                            let words: Vec<&str> = options.iter().map(String::as_str).collect();
                            b.choice("value", &text, &words, editable);
                        } else {
                            // an empty cell is edited as text ("" stays empty)
                            let v = if value == CellValue::Empty { Value::from("") } else { to_prop(&value) };
                            if editable {
                                b.edit("value", v);
                            } else {
                                b.prop("value", v);
                            }
                        }
                        b.vars(CELL_VARS);
                        if column.kind == ColumnKind::Bool {
                            b.vars(CHECK_VARS);
                        }
                        b.access(row_id + 1 + pos as u64);
                        // a template cell: its widgets are real nodes inside the cell
                        if let Some(node) = self.cells.node_at(r, col) {
                            b.node(node);
                        }
                        b.end();
                    }
                    b.end();
                }
            }
        }
        // ---- the footer with the totals
        if self.footer {
            let y = self.header_h + self.body_h();
            b.begin("footer", "", Rect::new(0.0, y, w, self.footer_h()));
            b.vars(FOOTER_VARS);
            for pos in self.positions_in_view() {
                let (left, right) = self.side(pos);
                let rect = Rect::new(self.col_x(pos), y, self.col_w(pos), self.footer_h()).intersect(&Rect::new(left, y, right - left, self.footer_h()));
                let col = self.order[pos];
                let Some(total) = self.totals.get(col).filter(|t| !t.is_empty() && !rect.is_empty()) else { continue };
                b.begin("total", col, rect);
                b.label(self.cols[col].aggregate.label());
                b.prop("value", total.as_str());
                b.end();
            }
            b.end();
        }
        // ---- the open cell editor (a child node of the grid; this is its place)
        if let Some((r, pos)) = self.editing {
            let rect = self.cell_rect(r, pos).intersect(&self.body_clip(pos));
            if let (RowRef::Data(row), false) = (self.rows.at(r), rect.is_empty()) {
                b.begin("editor", "", rect);
                b.prop("row", row as i64);
                b.prop("column", self.order[pos] as i64);
                b.focused(true);
                b.end();
            }
        }
        // ---- the scroll bar thumbs
        for (i, name) in BARS.into_iter().enumerate() {
            let Some(g) = self.bar_geom(i) else { continue };
            let Some((rect, _, _)) = self.bars[i].paint(&g, &self.bar_style).thumb else { continue };
            b.begin("thumb", name, rect);
            b.hover(self.bars[i].is_hovered());
            b.edit("scroll", self.bar_pos(i));
            b.prop("max", g.max);
            b.vars(THUMB_VARS);
            b.access(if i == 0 { super::ACCESS_VBAR } else { super::ACCESS_HBAR });
            b.end();
        }
    }

    /// A tool changes a property, as the user would: the same events and
    /// actions follow.
    pub(super) fn set_part_value(&mut self, cx: &mut WidgetCx, part: &RegionPath, name: &str, value: &Value) -> Result<(), String> {
        let number = || match value {
            Value::Float(f) => Ok(*f),
            Value::Int(i) => Ok(*i as f64),
            _ => Err(format!("{name}: give a number")),
        };
        match (part.kind(), name) {
            ("cell", "value") => {
                let (Some(row), Some(col)) = (part.index("row"), part.index("cell")) else { return Err("give row:N/cell:N".into()) };
                let r = self.rows.shown_of(row).ok_or("the row is not shown")?;
                let pos = self.position(col).ok_or("no such column")?;
                let column = &self.cols[col];
                if column.read_only || column.template.is_some() {
                    return Err(format!("the column '{}' cannot be changed here", column.title));
                }
                let new = from_prop(value, column).ok_or_else(|| format!("not a value for the column '{}'", column.title))?;
                if self.source.as_ref().is_some_and(|s| s.cell(row, col) == new) {
                    return Ok(());
                }
                if !self.set_value(cx, r, pos, new) {
                    return Err("the source did not take the value".into());
                }
            }
            ("header", "width") => {
                let col = part.index("header").filter(|&c| c < self.cols.len()).ok_or("no such column")?;
                self.set_column_width(cx, col, number()? as f32);
                self.notify(cx, "on-column", "resize", GridEvent::ColumnResize { column: col, width: self.widths[col] });
            }
            ("header", "sort") => {
                let col = part.index("header").filter(|&c| c < self.cols.len()).ok_or("no such column")?;
                if !self.cols[col].sortable {
                    return Err("the column cannot be sorted".into());
                }
                let sort = match value.as_str() {
                    Some("ascending") => Some((col, SortOrder::Ascending)),
                    Some("descending") => Some((col, SortOrder::Descending)),
                    Some("none") => None,
                    _ => return Err("sort: give none, ascending or descending".into()),
                };
                self.set_sort(cx, sort, true);
            }
            ("group", "collapsed") => {
                let g = part.index("group").filter(|&g| g < self.rows.groups.len()).ok_or("no such group")?;
                let Value::Bool(on) = value else { return Err("collapsed: give true or false".into()) };
                self.set_group_collapsed(cx, g, *on);
            }
            ("thumb", "scroll") => {
                let i = BARS.iter().position(|n| Some(*n) == part.id("thumb")).ok_or("no such scroll bar")?;
                self.bars[i].stop();
                self.set_bar_pos(i, number()?);
            }
            _ => return Err(format!("the grid does not change '{name}' of '{part}'")),
        }
        self.changed(cx);
        Ok(())
    }
}
