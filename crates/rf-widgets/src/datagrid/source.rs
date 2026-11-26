//! Where a data grid gets its cells: the [`GridSource`] trait, the column
//! description, and [`VecSource`], a source that keeps all cells in memory.

use std::any::Any;
use std::cmp::Ordering;
use std::fmt::Write;
use std::ops::Range;

/// The value of one cell.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum CellValue {
    #[default]
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
    /// Straight alpha 0xAARRGGBB.
    Color(u32),
}

impl From<&str> for CellValue {
    fn from(s: &str) -> CellValue {
        CellValue::Text(s.to_string())
    }
}
impl From<String> for CellValue {
    fn from(s: String) -> CellValue {
        CellValue::Text(s)
    }
}
impl From<f64> for CellValue {
    fn from(v: f64) -> CellValue {
        CellValue::Number(v)
    }
}
impl From<i32> for CellValue {
    fn from(v: i32) -> CellValue {
        CellValue::Number(v as f64)
    }
}
impl From<bool> for CellValue {
    fn from(v: bool) -> CellValue {
        CellValue::Bool(v)
    }
}

/// What a column holds. It picks how cells are drawn and edited.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum ColumnKind {
    /// Text, edited in a text field.
    #[default]
    Text,
    /// Numbers, right aligned, edited in a text field that takes numbers.
    Number,
    /// A check box; a click or Space flips it.
    Bool,
    /// One of a few texts, edited with a drop-down list.
    Choice(Vec<String>),
    /// A color swatch, edited with the color picker.
    Color,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

/// How a number column shows its numbers.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct NumberFormat {
    /// Digits after the point.
    pub precision: u8,
    /// Group the digits before the point in threes: 1,234,567.
    pub thousands: bool,
    pub prefix: String,
    pub suffix: String,
}

/// A value shown in the footer under a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Aggregate {
    #[default]
    None,
    Sum,
    Average,
    Min,
    Max,
    /// The number of cells that are not empty.
    Count,
}

impl Aggregate {
    /// The word shown before the value.
    pub fn label(self) -> &'static str {
        match self {
            Aggregate::None => "",
            Aggregate::Sum => "Sum",
            Aggregate::Average => "Avg",
            Aggregate::Min => "Min",
            Aggregate::Max => "Max",
            Aggregate::Count => "Count",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortOrder {
    Ascending,
    Descending,
}

/// One column: its header, width, kind and looks.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub title: String,
    /// The first width in pixels; the user can drag it.
    pub width: f32,
    pub kind: ColumnKind,
    /// None: numbers at the end, check boxes in the middle, the rest at the start.
    pub align: Option<Align>,
    pub format: NumberFormat,
    /// Cells cannot be edited.
    pub read_only: bool,
    /// A click on the header sorts by this column.
    pub sortable: bool,
    pub aggregate: Aggregate,
}

impl Column {
    pub fn new(title: &str, kind: ColumnKind) -> Column {
        Column { title: title.to_string(), width: 110.0, kind, align: None, format: NumberFormat::default(), read_only: false, sortable: true, aggregate: Aggregate::None }
    }
    pub fn text(title: &str) -> Column {
        Column::new(title, ColumnKind::Text)
    }
    /// A number column with `precision` digits after the point.
    pub fn number(title: &str, precision: u8) -> Column {
        let mut c = Column::new(title, ColumnKind::Number);
        c.format.precision = precision;
        c
    }
    pub fn bool(title: &str) -> Column {
        Column::new(title, ColumnKind::Bool)
    }
    pub fn choice(title: &str, options: &[&str]) -> Column {
        Column::new(title, ColumnKind::Choice(options.iter().map(|s| s.to_string()).collect()))
    }
    pub fn color(title: &str) -> Column {
        Column::new(title, ColumnKind::Color)
    }
    pub fn width(mut self, width: f32) -> Column {
        self.width = width;
        self
    }
    pub fn align(mut self, align: Align) -> Column {
        self.align = Some(align);
        self
    }
    pub fn read_only(mut self) -> Column {
        self.read_only = true;
        self
    }
    pub fn not_sortable(mut self) -> Column {
        self.sortable = false;
        self
    }
    pub fn thousands(mut self) -> Column {
        self.format.thousands = true;
        self
    }
    pub fn prefix(mut self, prefix: &str) -> Column {
        self.format.prefix = prefix.to_string();
        self
    }
    pub fn suffix(mut self, suffix: &str) -> Column {
        self.format.suffix = suffix.to_string();
        self
    }
    pub fn aggregate(mut self, aggregate: Aggregate) -> Column {
        self.aggregate = aggregate;
        self
    }

    /// Where cells of this column put their content.
    pub fn alignment(&self) -> Align {
        self.align.unwrap_or(match self.kind {
            ColumnKind::Number => Align::End,
            ColumnKind::Bool => Align::Center,
            _ => Align::Start,
        })
    }
}

/// Rows that belong together. The grid shows a header row above them that
/// opens and closes the group.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub title: String,
    /// The rows of the group. Groups must come in row order and not overlap.
    pub rows: Range<usize>,
}

/// The data behind a grid. The grid asks only for the cells in view, so a
/// source can be huge, computed, or a window into a remote table.
///
/// Rows and columns are numbered from 0 in the source's own order; the grid
/// keeps track of where the user moved a column.
pub trait GridSource: Any + Send {
    fn row_count(&self) -> usize;
    fn column_count(&self) -> usize;
    /// Asked once per column when the source is set or refreshed.
    fn column(&self, col: usize) -> Column;
    fn cell(&self, row: usize, col: usize) -> CellValue;
    /// Write the text a cell shows into `out`. The default formats
    /// [`GridSource::cell`]; a source with ready-made text can skip that.
    fn text(&self, row: usize, col: usize, column: &Column, out: &mut String) {
        format_value(&self.cell(row, col), column, out);
    }
    /// The user edited a cell. Return false to refuse.
    fn set_cell(&mut self, row: usize, col: usize, value: CellValue) -> bool {
        let _ = (row, col, value);
        false
    }
    /// The user asked for a sort (None: back to the natural order). Return
    /// true if the source sorted itself. Either way the app gets a
    /// `GridEvent::Sort` and can sort a remote table itself.
    fn sort(&mut self, sort: Option<(usize, SortOrder)>) -> bool {
        let _ = sort;
        false
    }
    /// A footer value. Asked once per column and refresh, not per frame.
    fn aggregate(&self, col: usize, kind: Aggregate) -> Option<f64> {
        let _ = (col, kind);
        None
    }
    /// Groups of rows, in row order. Empty: no group rows.
    fn groups(&self) -> Vec<Group> {
        Vec::new()
    }
}

/// Write a number the way a column shows it.
pub fn format_number(v: f64, format: &NumberFormat, out: &mut String) {
    out.push_str(&format.prefix);
    let start = out.len();
    let _ = write!(out, "{:.*}", format.precision as usize, v + 0.0);
    if format.thousands {
        let digits_from = start + usize::from(out[start..].starts_with('-'));
        let digits_to = out[start..].find('.').map_or(out.len(), |i| start + i);
        let mut i = digits_to;
        while i > digits_from + 3 {
            i -= 3;
            out.insert(i, ',');
        }
    }
    out.push_str(&format.suffix);
}

/// Write the text of a value in a column (also what copy puts in TSV).
pub fn format_value(value: &CellValue, column: &Column, out: &mut String) {
    match value {
        CellValue::Empty => {}
        CellValue::Text(s) => out.push_str(s),
        CellValue::Number(v) => format_number(*v, &column.format, out),
        CellValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        CellValue::Color(c) => {
            let _ = write!(out, "#{:06x}", c & 0x00FF_FFFF);
        }
    }
}

/// Read typed or pasted text as a value of a column. None: it does not fit
/// (letters in a number column, a text that is not one of the choices).
pub fn parse_value(text: &str, column: &Column) -> Option<CellValue> {
    let t = text.trim();
    if t.is_empty() {
        return Some(CellValue::Empty);
    }
    match &column.kind {
        ColumnKind::Text => Some(CellValue::Text(text.to_string())),
        ColumnKind::Number => {
            let f = &column.format;
            let t = t.strip_prefix(f.prefix.trim()).unwrap_or(t);
            let unit = f.suffix.trim();
            // the number-field's reading: unit optional, a comma as a point
            let plain: String = if f.thousands { t.replace(',', "") } else { t.to_string() };
            crate::widgets::number::parse(&plain, unit).map(CellValue::Number)
        }
        ColumnKind::Bool => match t.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "x" => Some(CellValue::Bool(true)),
            "false" | "0" | "no" => Some(CellValue::Bool(false)),
            _ => None,
        },
        ColumnKind::Choice(options) => options.iter().find(|o| o.eq_ignore_ascii_case(t)).map(|o| CellValue::Text(o.clone())),
        ColumnKind::Color => crate::widgets::color::parse_hex(t).map(CellValue::Color),
    }
}

fn compare(a: &CellValue, b: &CellValue) -> Ordering {
    use CellValue::*;
    fn rank(v: &CellValue) -> u8 {
        match v {
            Number(_) => 0,
            Bool(_) => 1,
            Text(_) => 2,
            Color(_) => 3,
            Empty => 4, // empty cells last
        }
    }
    match (a, b) {
        (Number(x), Number(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Text(x), Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()).then_with(|| x.cmp(y)),
        (Bool(x), Bool(y)) => x.cmp(y),
        (Color(x), Color(y)) => x.cmp(y),
        _ => rank(a).cmp(&rank(b)),
    }
}

/// A source that holds every cell: the simple choice for tables that fit
/// in memory. It sorts itself and can group rows by a column.
#[derive(Clone, Debug, Default)]
pub struct VecSource {
    columns: Vec<Column>,
    rows: Vec<Vec<CellValue>>,
    /// Shown row -> index in `rows`.
    order: Vec<u32>,
    sort: Option<(usize, SortOrder)>,
    group_by: Option<usize>,
    groups: Vec<Group>,
}

impl VecSource {
    pub fn new(columns: Vec<Column>) -> VecSource {
        VecSource { columns, ..Default::default() }
    }

    /// Add a row at the end. Missing cells are empty.
    pub fn push(&mut self, mut row: Vec<CellValue>) {
        row.resize(self.columns.len(), CellValue::Empty);
        self.rows.push(row);
        self.arrange();
    }

    /// Add many rows at once (one sort at the end).
    pub fn extend(&mut self, rows: impl IntoIterator<Item = Vec<CellValue>>) {
        let n = self.columns.len();
        self.rows.extend(rows.into_iter().map(|mut r| {
            r.resize(n, CellValue::Empty);
            r
        }));
        self.arrange();
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The rows in the order they were added (sorting does not move them).
    pub fn rows(&self) -> &[Vec<CellValue>] {
        &self.rows
    }

    /// Which added row is shown as row `row`.
    pub fn row_index(&self, row: usize) -> usize {
        self.order[row] as usize
    }

    /// Put rows with the same value in `col` under one group row
    /// (None: no groups).
    pub fn group_by(&mut self, col: Option<usize>) {
        self.group_by = col;
        self.arrange();
    }

    /// Sort and group again.
    fn arrange(&mut self) {
        self.order = (0..self.rows.len() as u32).collect();
        let rows = &self.rows;
        let by = |col: usize, a: u32, b: u32| compare(&rows[a as usize][col], &rows[b as usize][col]);
        if let Some((col, order)) = self.sort.filter(|s| s.0 < self.columns.len()) {
            self.order.sort_by(|&a, &b| if order == SortOrder::Ascending { by(col, a, b) } else { by(col, b, a) });
        }
        self.groups.clear();
        if let Some(col) = self.group_by.filter(|&c| c < self.columns.len()) {
            self.order.sort_by(|&a, &b| by(col, a, b)); // stable: keeps the sort inside a group
            let mut start = 0;
            for i in 1..=self.order.len() {
                if i == self.order.len() || by(col, self.order[start], self.order[i]) != Ordering::Equal {
                    let mut title = String::new();
                    format_value(&rows[self.order[start] as usize][col], &self.columns[col], &mut title);
                    self.groups.push(Group { title: format!("{}: {title}", self.columns[col].title), rows: start..i });
                    start = i;
                }
            }
        }
    }
}

impl GridSource for VecSource {
    fn row_count(&self) -> usize {
        self.rows.len()
    }
    fn column_count(&self) -> usize {
        self.columns.len()
    }
    fn column(&self, col: usize) -> Column {
        self.columns[col].clone()
    }
    fn cell(&self, row: usize, col: usize) -> CellValue {
        self.rows[self.order[row] as usize][col].clone()
    }
    fn set_cell(&mut self, row: usize, col: usize, value: CellValue) -> bool {
        // the row stays where it is until the next sort
        self.rows[self.order[row] as usize][col] = value;
        true
    }
    fn sort(&mut self, sort: Option<(usize, SortOrder)>) -> bool {
        self.sort = sort;
        self.arrange();
        true
    }
    fn aggregate(&self, col: usize, kind: Aggregate) -> Option<f64> {
        let numbers = self.rows.iter().filter_map(|r| match r[col] {
            CellValue::Number(v) => Some(v),
            _ => None,
        });
        match kind {
            Aggregate::None => None,
            Aggregate::Sum => Some(numbers.sum()),
            Aggregate::Average => {
                let (n, sum) = numbers.fold((0usize, 0.0), |(n, s), v| (n + 1, s + v));
                (n > 0).then(|| sum / n as f64)
            }
            Aggregate::Min => numbers.reduce(f64::min),
            Aggregate::Max => numbers.reduce(f64::max),
            Aggregate::Count => Some(self.rows.iter().filter(|r| r[col] != CellValue::Empty).count() as f64),
        }
    }
    fn groups(&self) -> Vec<Group> {
        self.groups.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        let mut c = Column::number("Price", 2).thousands().prefix("$");
        let mut s = String::new();
        format_number(1234567.891, &c.format, &mut s);
        assert_eq!(s, "$1,234,567.89");
        s.clear();
        format_number(-1234.5, &c.format, &mut s);
        assert_eq!(s, "$-1,234.50");
        assert_eq!(parse_value("$1,234.5", &c), Some(CellValue::Number(1234.5)));
        assert_eq!(parse_value("abc", &c), None);
        assert_eq!(parse_value("", &c), Some(CellValue::Empty));
        c.format.suffix = " kg".into();
        assert_eq!(parse_value("12 kg", &Column::number("W", 0).suffix(" kg")), Some(CellValue::Number(12.0)));
    }

    #[test]
    fn sorts_and_groups() {
        let mut s = VecSource::new(vec![Column::text("Name"), Column::number("N", 0)]);
        s.extend([vec!["b".into(), 2.into()], vec!["a".into(), 2.into()], vec!["c".into(), 1.into()]]);
        s.sort(Some((0, SortOrder::Descending)));
        assert_eq!(s.cell(0, 0), "c".into());
        s.group_by(Some(1));
        let g = s.groups();
        assert_eq!((g.len(), g[0].rows.clone(), g[1].rows.clone()), (2, 0..1, 1..3));
        assert_eq!(s.cell(1, 0), "b".into()); // still sorted inside the group
        assert_eq!(s.aggregate(1, Aggregate::Sum), Some(5.0));
    }
}
