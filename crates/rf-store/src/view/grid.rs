//! A live query as the source of a data grid.

use crate::live::{Diff, LiveQuery, Subscription};
use crate::model::FieldId;
use crate::query::Order;
use crate::store::{Op, Writer};
use crate::StoreError;
use renderfi::{NodeId, Ui, Value};
use rf_widgets::datagrid::{self, CellValue, Column, GridSource, SortOrder};
use std::sync::Arc;

/// The grid's source: it reads the live query's rows directly (only the
/// rows the grid shows), and sends the user's edits to the store.
struct QuerySource {
    live: LiveQuery,
    columns: Vec<(FieldId, Column)>,
    writer: Writer,
    collection: Arc<str>,
    names: Arc<[Arc<str>]>,
    /// The query's own order, for "no sort" (a third click on a header).
    natural: Vec<(FieldId, Order)>,
}

fn to_cell(v: &Value) -> CellValue {
    match v {
        Value::Null => CellValue::Empty,
        Value::Bool(b) => CellValue::Bool(*b),
        Value::Int(i) => CellValue::Number(*i as f64),
        Value::Float(f) => CellValue::Number(*f),
        Value::String(s) => CellValue::Text(s.to_string()),
        Value::Color(c) => CellValue::Color(*c),
        _ => CellValue::Empty,
    }
}

fn from_cell(c: CellValue) -> Value {
    match c {
        CellValue::Empty => Value::Null,
        CellValue::Bool(b) => Value::Bool(b),
        CellValue::Number(n) => Value::Float(n),
        CellValue::Text(s) => Value::from(s),
        CellValue::Color(c) => Value::Color(c),
    }
}

impl GridSource for QuerySource {
    fn row_count(&self) -> usize {
        self.live.len()
    }
    fn column_count(&self) -> usize {
        self.columns.len()
    }
    fn column(&self, col: usize) -> Column {
        self.columns[col].1.clone()
    }
    fn cell(&self, row: usize, col: usize) -> CellValue {
        let rows = self.live.read();
        rows.get(row).map_or(CellValue::Empty, |r| to_cell(r.get(self.columns[col].0)))
    }
    fn set_cell(&mut self, row: usize, col: usize, value: CellValue) -> bool {
        let Some(r) = self.live.get(row) else { return false };
        let field = self.names[self.columns[col].0.0 as usize].clone();
        // the store checks the value at its next apply; the grid shows the
        // stored value from then on
        let mut tx = crate::Transaction::new();
        tx.ops.push(Op::Patch { collection: self.collection.clone(), key: r.key().clone(), fields: vec![(field, from_cell(value))] });
        self.writer.submit(tx);
        true
    }
    fn sort(&mut self, sort: Option<(usize, SortOrder)>) -> bool {
        let keys = match sort {
            Some((col, o)) => vec![(self.columns[col].0, if o == SortOrder::Ascending { Order::Ascending } else { Order::Descending })],
            None => self.natural.clone(),
        };
        self.live.request_sort(keys);
        true
    }
}

/// Shows a live query in a `data-grid` node: one column per named field.
///
/// The grid's source is the live query, so nothing is copied: the grid
/// asks for the cells it paints. [`GridView::sync`] tells the grid what
/// changed: values of rows (a paint, and only when one is in view) or rows
/// that came, went or moved (the grid reads the row count again). A click
/// on a header sorts the query (at the store's next `apply`); an edit in a
/// cell becomes a patch of the record.
pub struct GridView {
    sub: Subscription,
    grid: NodeId,
}

impl GridView {
    /// Show `live` in `grid`. `columns`: the field of each column and how
    /// it looks.
    pub fn new(ui: &mut Ui, grid: NodeId, live: &LiveQuery, writer: Writer, columns: Vec<(&str, Column)>) -> Result<GridView, StoreError> {
        let collection = live.collection();
        let cols = columns
            .into_iter()
            .map(|(name, c)| live.field(name).map(|f| (f, c)).ok_or_else(|| StoreError::UnknownField(collection.clone(), name.into())))
            .collect::<Result<Vec<_>, _>>()?;
        let source = QuerySource { live: live.clone(), columns: cols, writer, collection, names: live.field_names(), natural: live.sort_keys() };
        let sub = live.subscribe();
        if !datagrid::set_source(ui, grid, Box::new(source)) {
            return Err(StoreError::Invalid("GridView: the node is not a data-grid".into()));
        }
        Ok(GridView { sub, grid })
    }

    /// Tell the grid what changed since the last sync. Returns true if the
    /// grid paints again.
    pub fn sync(&mut self, ui: &mut Ui) -> bool {
        let diffs = self.sub.take();
        if diffs.is_empty() {
            return false;
        }
        if diffs.iter().any(|d| !matches!(d, Diff::Update { .. })) {
            // rows came, went or moved: read the shape again (cheap: the
            // grid reads the row count and the cells in view only)
            datagrid::refresh(ui, self.grid);
            return true;
        }
        let rows: Vec<usize> = diffs.iter().filter_map(|d| if let Diff::Update { index, .. } = d { Some(*index) } else { None }).collect();
        datagrid::refresh_rows(ui, self.grid, &rows)
    }

    pub fn grid(&self) -> NodeId {
        self.grid
    }
}
