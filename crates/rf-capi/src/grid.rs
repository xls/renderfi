//! The C API of the data grid (`rf_widgets::datagrid`): columns and rows
//! in a `VecSource`, cells, events, the selection and template columns.
//!
//! Rows are grid rows (the order the grid shows), as in Rust; events also
//! carry the index into the rows the app gave (`VecSource::row_index`).

use crate::generated::*;
use crate::native::write_array;
use crate::{CContext, fail, guard, owner_ui, str_arg, value_to_c};
use renderfi::{NodeId, Ui};
use rf_util::FastMap;
use rf_widgets::datagrid::{self, CellTemplate, CellValue, Column, ColumnKind, GridEvent, SortOrder, VecSource};
use std::collections::VecDeque;
use std::ffi::c_char;

/// "No row" or "no column" in the C API.
const NONE: u32 = u32::MAX;

/// What a context keeps for its data grids (owner thread only).
#[derive(Default)]
pub(crate) struct Grids {
    /// Events taken from a grid but not handed out yet, by grid node.
    events: FastMap<u64, VecDeque<GridEvent>>,
    /// The event last handed out (it keeps its strings alive).
    last: Option<GridEvent>,
    /// The cell last read (it keeps its text alive).
    cell: CellValue,
}

#[allow(clippy::mut_from_ref)]
fn grids(c: &CContext) -> &mut Grids {
    unsafe { &mut *c.grids.get() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDataGridSetColumnTemplate(context: RfContext, grid: RfNode, column: u32, r#type: *const c_char, typeLength: usize, props: *const c_char, propsLength: usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(ty), Some(list)) = (unsafe { str_arg(r#type, typeLength) }, unsafe { str_arg(props, propsLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        let template = match (r#type.is_null(), CellTemplate::parse(ty, list)) {
            (true, _) => None,
            (false, Ok(t)) => Some(t),
            (false, Err(e)) => return fail(RF_ERROR_PARSE, format!("rfDataGridSetColumnTemplate: {e}")),
        };
        if datagrid::set_column_template(ui, NodeId(grid), column as usize, template) { RF_SUCCESS } else { not_a_grid() }
    })
}

fn not_a_grid() -> RfResult {
    fail(RF_ERROR_INVALID_HANDLE, "not a data-grid node (rfEnableWidgets first)")
}

/// The UI of a grid function, with the grid checked.
unsafe fn grid_ui<'a>(context: RfContext, grid: RfNode) -> Result<(&'a CContext, &'a mut Ui), RfResult> {
    let (c, ui) = unsafe { owner_ui(context) }?;
    if !is_grid(ui, grid) {
        return Err(not_a_grid());
    }
    Ok((c, ui))
}

fn is_grid(ui: &mut Ui, grid: RfNode) -> bool {
    ui.with_native::<datagrid::DataGrid, _>(NodeId(grid), |_, _| ()).is_some()
}

fn column_from_c(d: &RfGridColumn) -> Result<(String, Column), &'static str> {
    if d.sType != RF_STRUCTURE_TYPE_GRID_COLUMN {
        return Err("rfDataGridSetData: RfGridColumn.sType must be RF_STRUCTURE_TYPE_GRID_COLUMN");
    }
    let text = |p: *const c_char, n: usize| unsafe { str_arg(p, n) }.ok_or("rfDataGridSetData: strings must be UTF-8");
    let (key, title) = (text(d.key, d.keyLength)?, text(d.title, d.titleLength)?);
    let kind = match d.kind {
        RF_GRID_COLUMN_TEXT => ColumnKind::Text,
        RF_GRID_COLUMN_NUMBER => ColumnKind::Number,
        RF_GRID_COLUMN_BOOL => ColumnKind::Bool,
        RF_GRID_COLUMN_CHOICE => ColumnKind::Choice(text(d.options, d.optionsLength)?.split('|').filter(|o| !o.is_empty()).map(str::to_string).collect()),
        RF_GRID_COLUMN_COLOR => ColumnKind::Color,
        _ => return Err("rfDataGridSetData: unknown column kind"),
    };
    let mut col = Column::new(title, kind);
    if d.width > 0.0 {
        col.width = d.width;
    }
    col.format.precision = d.precision.clamp(0, 20) as u8;
    col.format.thousands = d.flags & RF_GRID_COLUMN_THOUSANDS_BIT != 0;
    col.format.prefix = text(d.prefix, d.prefixLength)?.to_string();
    col.format.suffix = text(d.suffix, d.suffixLength)?.to_string();
    col.read_only = d.flags & RF_GRID_COLUMN_READ_ONLY_BIT != 0;
    col.sortable = d.flags & RF_GRID_COLUMN_NOT_SORTABLE_BIT == 0;
    Ok((key.to_string(), col))
}

fn cell_from_c(v: &RfValue) -> Option<CellValue> {
    Some(match v.r#type {
        RF_VALUE_TYPE_NULL => CellValue::Empty,
        RF_VALUE_TYPE_STRING => CellValue::Text(unsafe { str_arg(v.string, v.stringLength) }?.to_string()),
        RF_VALUE_TYPE_FLOAT => CellValue::Number(v.number[0]),
        RF_VALUE_TYPE_INT => CellValue::Number(v.integer as f64),
        RF_VALUE_TYPE_BOOL => CellValue::Bool(v.integer != 0),
        RF_VALUE_TYPE_COLOR => CellValue::Color(v.integer as u32),
        _ => return None,
    })
}

/// The string points into `v`, which must live as long as the caller reads it.
fn cell_to_c(v: &CellValue) -> RfValue {
    let mut o = value_to_c(&renderfi::Value::Null);
    match v {
        CellValue::Empty => {}
        CellValue::Text(s) => {
            o.r#type = RF_VALUE_TYPE_STRING;
            (o.string, o.stringLength) = (s.as_ptr() as *const c_char, s.len());
        }
        CellValue::Number(n) => {
            o.r#type = RF_VALUE_TYPE_FLOAT;
            o.number[0] = *n;
        }
        CellValue::Bool(b) => {
            o.r#type = RF_VALUE_TYPE_BOOL;
            o.integer = *b as i64;
        }
        CellValue::Color(c) => {
            o.r#type = RF_VALUE_TYPE_COLOR;
            o.integer = *c as i64;
        }
    }
    o
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDataGridSetData(context: RfContext, grid: RfNode, pColumns: *const RfGridColumn, columnCount: u32, pRows: *const RfRow, rowCount: u32) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { grid_ui(context, grid) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if (pColumns.is_null() && columnCount > 0) || (pRows.is_null() && rowCount > 0) {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let descs = if columnCount == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(pColumns, columnCount as usize) } };
        let rows = if rowCount == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(pRows, rowCount as usize) } };
        let mut keys = Vec::with_capacity(descs.len());
        let mut columns = Vec::with_capacity(descs.len());
        for d in descs {
            match column_from_c(d) {
                Ok((k, col)) => {
                    keys.push(k);
                    columns.push(col);
                }
                Err(why) => return fail(RF_ERROR_INVALID_ARGUMENT, why),
            }
        }
        let mut cells = Vec::with_capacity(rows.len());
        for (i, r) in rows.iter().enumerate() {
            let mut row = vec![CellValue::Empty; keys.len()];
            let fields = if r.fieldCount == 0 || r.pFields.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(r.pFields, r.fieldCount as usize) } };
            for f in fields {
                let Some(name) = (unsafe { str_arg(f.name, f.nameLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
                let Some(col) = keys.iter().position(|k| k == name) else { continue };
                match cell_from_c(&f.value) {
                    Some(v) => row[col] = v,
                    None => return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfDataGridSetData: row {i}, field '{name}': unsupported value type")),
                }
            }
            cells.push(row);
        }
        let mut source = VecSource::new(columns);
        source.extend(cells);
        if !datagrid::set_source(ui, NodeId(grid), Box::new(source)) {
            return not_a_grid();
        }
        grids(c).events.remove(&grid);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDataGridSetCell(context: RfContext, grid: RfNode, row: u32, column: u32, pValue: *const RfValue) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { grid_ui(context, grid) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(value) = (unsafe { pValue.as_ref() }).and_then(cell_from_c) else { return RF_ERROR_INVALID_ARGUMENT };
        if datagrid::set_cell(ui, NodeId(grid), row as usize, column as usize, value) { RF_SUCCESS } else { fail(RF_ERROR_INVALID_ARGUMENT, "rfDataGridSetCell: no such cell, or the value does not fit") }
    })
}

/// The number of rows and columns of a grid's `VecSource` (None: another source).
fn shape(ui: &mut Ui, grid: RfNode) -> Option<(usize, usize)> {
    datagrid::source::<VecSource, _>(ui, NodeId(grid), |s| (s.rows().len(), s.columns().len()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDataGridGetCell(context: RfContext, grid: RfNode, row: u32, column: u32, pValue: *mut RfValue) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { grid_ui(context, grid) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pValue.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        let (row, col) = (row as usize, column as usize);
        let cell = datagrid::source::<VecSource, _>(ui, NodeId(grid), |s| (row < s.rows().len() && col < s.columns().len()).then(|| s.rows()[s.row_index(row)][col].clone())).flatten();
        let Some(cell) = cell else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfDataGridGetCell: no such cell (or the grid's data is not from rfDataGridSetData)") };
        let g = grids(c);
        g.cell = cell;
        *out = cell_to_c(&g.cell);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDataGridGetDataRow(context: RfContext, grid: RfNode, row: u32, pDataRow: *mut u32) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { grid_ui(context, grid) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pDataRow.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        match data_row(ui, grid, row as usize) {
            NONE => fail(RF_ERROR_INVALID_ARGUMENT, "rfDataGridGetDataRow: no such row"),
            r => {
                *out = r;
                RF_SUCCESS
            }
        }
    })
}

/// The index in the given rows of grid row `row`, or NONE.
fn data_row(ui: &mut Ui, grid: RfNode, row: usize) -> u32 {
    if shape(ui, grid).is_none_or(|(rows, _)| row >= rows) {
        return NONE;
    }
    datagrid::source::<VecSource, _>(ui, NodeId(grid), |s| s.row_index(row) as u32).unwrap_or(NONE)
}

fn empty_event() -> RfGridEvent {
    let null = value_to_c(&renderfi::Value::Null);
    RfGridEvent {
        sType: RF_STRUCTURE_TYPE_GRID_EVENT,
        pNext: std::ptr::null(),
        r#type: RF_GRID_EVENT_SELECT,
        row: NONE,
        dataRow: NONE,
        column: NONE,
        index: 0,
        collapsed: 0,
        sortOrder: RF_GRID_SORT_NONE,
        value: null,
        oldValue: null,
        name: std::ptr::null(),
        nameLength: 0,
    }
}

/// The C form of an event; its strings point into `e`.
fn event_to_c(e: &GridEvent, data_row: u32) -> RfGridEvent {
    let mut o = empty_event();
    let at = |o: &mut RfGridEvent, row: usize, col: usize| {
        (o.row, o.column, o.dataRow) = (row as u32, col as u32, data_row);
    };
    let text = |s: &String| cell_to_c_text(s);
    match e {
        GridEvent::Select => {}
        GridEvent::Change { row, col, old, new } => {
            o.r#type = RF_GRID_EVENT_CHANGE;
            at(&mut o, *row, *col);
            (o.value, o.oldValue) = (cell_to_c(new), cell_to_c(old));
        }
        GridEvent::Sort { column, order } => {
            o.r#type = RF_GRID_EVENT_SORT;
            o.column = column.map_or(NONE, |c| c as u32);
            o.sortOrder = match order {
                Some(SortOrder::Ascending) => RF_GRID_SORT_ASCENDING,
                Some(SortOrder::Descending) => RF_GRID_SORT_DESCENDING,
                None => RF_GRID_SORT_NONE,
            };
        }
        GridEvent::Copy(s) => {
            o.r#type = RF_GRID_EVENT_COPY;
            o.value = text(s);
        }
        GridEvent::Cut(s) => {
            o.r#type = RF_GRID_EVENT_CUT;
            o.value = text(s);
        }
        GridEvent::Paste => o.r#type = RF_GRID_EVENT_PASTE,
        GridEvent::ColumnResize { column, width } => {
            o.r#type = RF_GRID_EVENT_COLUMN_RESIZE;
            o.column = *column as u32;
            o.value = value_to_c(&renderfi::Value::Float(*width as f64));
        }
        GridEvent::ColumnMove { column, to } => {
            o.r#type = RF_GRID_EVENT_COLUMN_MOVE;
            (o.column, o.index) = (*column as u32, *to as u32);
        }
        GridEvent::GroupToggle { group, collapsed } => {
            o.r#type = RF_GRID_EVENT_GROUP_TOGGLE;
            (o.index, o.collapsed) = (*group as u32, *collapsed as RfBool32);
        }
        GridEvent::CellEdit { row, col, prop, value } => {
            o.r#type = RF_GRID_EVENT_CELL_EDIT;
            at(&mut o, *row, *col);
            o.value = value_to_c(value);
            (o.name, o.nameLength) = (prop.as_ptr() as *const c_char, prop.len());
        }
        GridEvent::CellAction { row, col, name, .. } => {
            o.r#type = RF_GRID_EVENT_CELL_ACTION;
            at(&mut o, *row, *col);
            (o.name, o.nameLength) = (name.as_ptr() as *const c_char, name.len());
        }
    }
    o
}

fn cell_to_c_text(s: &str) -> RfValue {
    let mut o = value_to_c(&renderfi::Value::Null);
    o.r#type = RF_VALUE_TYPE_STRING;
    (o.string, o.stringLength) = (s.as_ptr() as *const c_char, s.len());
    o
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDataGridNextEvent(context: RfContext, grid: RfNode, pEvent: *mut RfGridEvent) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { grid_ui(context, grid) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pEvent.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        let g = grids(c);
        let queue = g.events.entry(grid).or_default();
        queue.extend(datagrid::take_events(ui, NodeId(grid)));
        let Some(e) = queue.pop_front() else { return RF_EMPTY };
        let row = match &e {
            GridEvent::Change { row, .. } | GridEvent::CellEdit { row, .. } | GridEvent::CellAction { row, .. } => data_row(ui, grid, *row),
            _ => NONE,
        };
        let g = grids(c);
        g.last = Some(e);
        *out = event_to_c(g.last.as_ref().expect("just set"), row);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDataGridGetSelection(context: RfContext, grid: RfNode, pActiveRow: *mut u32, pActiveColumn: *mut u32, pCount: *mut u32, pRanges: *mut RfGridRange) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { grid_ui(context, grid) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let sel = datagrid::selection(ui, NodeId(grid));
        let (row, col) = sel.active.map_or((NONE, NONE), |(r, c)| (r as u32, c as u32));
        unsafe {
            if let Some(p) = pActiveRow.as_mut() {
                *p = row;
            }
            if let Some(p) = pActiveColumn.as_mut() {
                *p = col;
            }
        }
        let ranges = sel.ranges.iter().map(|r| RfGridRange { row0: r.row0 as u32, row1: r.row1 as u32, column0: r.col0 as u32, column1: r.col1 as u32 });
        unsafe { write_array(ranges, pCount, pRanges) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDataGridPaste(context: RfContext, grid: RfNode, text: *const c_char, textLength: usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { grid_ui(context, grid) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(text) = (unsafe { str_arg(text, textLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        datagrid::paste(ui, NodeId(grid), text);
        RF_SUCCESS
    })
}
