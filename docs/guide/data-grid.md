# Data grid

`data-grid` is a table for a lot of data, in the class of a spreadsheet: a sticky header, row numbers, frozen columns, a selection of cells, keys like a spreadsheet, editing in place, sorting, copy and paste.

It is a [native widget](native-widgets.md). One node paints the header, the cells in view, the selection and the scroll bars. A table of 1,000,000 rows and 200 columns costs the same as a small one. The only other node is the editor of the cell being edited.

```html
<box style="flex-direction: column; height: 240">
  <data-grid id="orders" frozen-columns="1" footer row-height="24"
             on-change="orders.edit" on-select="orders.select" on-sort="orders.sort"
             on-clipboard="orders.clipboard" on-column="orders.column" on-toggle="orders.group"
             style="flex-grow: 1"/>
</box>
```

`rf_widgets::register` adds the type. Size the grid with CSS (`flex-grow`, `width`, `height`); give it no padding.

| attribute | default | meaning |
|---|---|---|
| `row-height` | 24 | height of every row |
| `header-height` | 28 | height of the header row. 0: no header |
| `row-headers` | true | the column of row numbers at the left |
| `frozen-columns` | 0 | this many columns at the left do not scroll sideways |
| `footer` | false | a row at the bottom with a sum, average... per column |
| `on-change` | | action when a cell was edited (payload `change`) |
| `on-select` | | the selection or the active cell changed (`select`) |
| `on-sort` | | a header was clicked (`sort`) |
| `on-clipboard` | | Ctrl+C, Ctrl+X, Ctrl+V (`copy`, `cut`, `paste`) |
| `on-column` | | a column was resized or moved (`resize`, `move`) |
| `on-toggle` | | a group row was opened or closed (`toggle`) |

The actions have the event `"emit"`, like those of every native widget; `Action::payload` is the word in brackets. The details come from `datagrid::take_events`.

## The source

The cells come from a `GridSource`. Hand it over with `datagrid::set_source(&mut ui, grid, Box::new(source))`.

`VecSource` keeps a table in memory. It sorts itself when a header is clicked, works out the footer values and can group rows by a column.

```rust
// from: crates/renderfi/examples/guide_datagrid.rs#data-grid
const ORDERS: &str = r##"
<box class="app">
  <data-grid id="orders" class="grow" frozen-columns="1" footer
             on-change="orders.edit" on-select="orders.select" on-sort="orders.sort" on-clipboard="orders.clipboard"/>
  <text class="muted" text={orders.status}/>
</box>"##;

/// A table in memory. `VecSource` holds the cells, sorts them when a header
/// is clicked and works out the footer values.
pub fn orders() -> VecSource {
    let mut source = VecSource::new(vec![
        Column::text("Customer").width(130.0),
        Column::choice("State", &["new", "paid", "sent"]).width(80.0),
        Column::number("Items", 0).width(70.0).aggregate(Aggregate::Sum),
        Column::number("Total", 2).width(100.0).prefix("$").thousands().aggregate(Aggregate::Sum),
        Column::bool("Gift").width(50.0),
        Column::color("Label").width(110.0),
    ]);
    let rows: [(&str, &str, i32, f64, bool, u32); 5] = [
        ("Ada Lovelace", "paid", 3, 1299.5, false, 0xFF4A_8CFF),
        ("Grace Hopper", "new", 1, 49.0, true, 0xFF3F_B950),
        ("Alan Turing", "sent", 12, 20480.0, false, 0xFFE5_534B),
        ("Edsger Dijkstra", "paid", 2, 310.25, false, 0xFFD2_9922),
        ("Barbara Liskov", "new", 5, 742.8, true, 0xFF9A_A0AA),
    ];
    source.extend(rows.map(|(name, state, items, total, gift, label)| vec![name.into(), state.into(), items.into(), total.into(), gift.into(), CellValue::Color(label)]));
    source
}

/// Call it for every action. The grid has changed its source already; the
/// app hears what happened and owns the clipboard (here a `String`).
pub fn orders_action(ui: &mut Ui, grid: NodeId, a: &Action, clipboard: &mut String) {
    if !a.name.starts_with("orders.") {
        return;
    }
    for event in datagrid::take_events(ui, grid) {
        let status = match event {
            GridEvent::Change { row, col, new, .. } => format!("row {row}, column {col} is now {new:?}"),
            GridEvent::Sort { column, order } => format!("sorted by {column:?} {order:?}"),
            GridEvent::Select => format!("active cell: {:?}", datagrid::selection(ui, grid).active),
            // a real app calls window.set_clipboard(&text) here ...
            GridEvent::Copy(text) | GridEvent::Cut(text) => {
                *clipboard = text;
                continue;
            }
            // ... and window.request_clipboard(), then pastes when the text arrives
            GridEvent::Paste => format!("pasted {} cells", datagrid::paste(ui, grid, clipboard)),
            _ => continue,
        };
        ui.set_data("orders.status", status);
    }
}
```

For huge, computed or remote data write your own source. The grid asks only for what is in view:

```rust
// from: crates/renderfi/examples/guide_datagrid.rs#grid-source
/// A source of your own: the grid asks only for the cells in view, so this
/// table of a million rows stores nothing.
pub struct Squares;

impl GridSource for Squares {
    fn row_count(&self) -> usize {
        1_000_000
    }
    fn column_count(&self) -> usize {
        3
    }
    fn column(&self, col: usize) -> Column {
        match col {
            0 => Column::number("n", 0).width(90.0).read_only(),
            1 => Column::number("n squared", 0).width(140.0).thousands().read_only(),
            _ => Column::number("square root", 4).width(120.0).read_only(),
        }
    }
    fn cell(&self, row: usize, col: usize) -> CellValue {
        let n = row as f64 + 1.0;
        CellValue::Number(match col {
            0 => n,
            1 => n * n,
            _ => n.sqrt(),
        })
    }
}
```

| `GridSource` | what it does |
|---|---|
| `row_count()`, `column_count()` | the size |
| `column(col) -> Column` | header, width, kind, format. Asked once per column and refresh |
| `cell(row, col) -> CellValue` | `Empty`, `Text`, `Number`, `Bool` or `Color` |
| `text(row, col, &column, &mut String)` | the text to show. The default formats `cell`; a source with ready text skips that |
| `set_cell(row, col, value) -> bool` | the user edited a cell. The default refuses (false) |
| `sort(Option<(col, SortOrder)>) -> bool` | sort yourself and return true, or return false and let the app do it |
| `aggregate(col, kind) -> Option<f64>` | a footer value. Asked once per refresh, not per frame |
| `groups() -> Vec<Group>` | group rows: a title and a range of rows each |

| `Column` | |
|---|---|
| `Column::text(title)`, `number(title, precision)`, `bool(title)`, `choice(title, &options)`, `color(title)` | the kinds |
| `.width(px)` | the first width (the user can drag it) |
| `.align(Align::Start / Center / End)` | default: numbers at the end, check boxes in the middle |
| `.thousands()`, `.prefix("$")`, `.suffix(" kg")` | number format: `$1,234.50` |
| `.read_only()`, `.not_sortable()` | |
| `.aggregate(Aggregate::Sum / Average / Min / Max / Count)` | the footer value |

After you change the data yourself, call `datagrid::refresh(&mut ui, grid)`. `datagrid::source_mut::<VecSource, _>(&mut ui, grid, |s| ...)` changes the source and refreshes; `datagrid::source::<VecSource, _>` reads it.

## What the user can do

- **Select.** Click a cell; drag or Shift+click for a block; Ctrl+click adds a block. A row number selects the row, the corner everything.
- **Keys.** Arrows, Tab and Shift+Tab (through the cells, then out of the grid), Enter and Shift+Enter (down, up), Home and End (first and last column), Ctrl+arrows and Ctrl+Home/End (to the edges), PageUp and PageDown. Shift extends the block. Ctrl+A selects all, Escape drops the block.
- **Edit.** Type to replace a cell, F2 or a double click to change it. Enter keeps the text and goes down, Tab keeps and goes right, a click elsewhere keeps, Escape cancels. Text that does not fit the column (letters in a number) is dropped. Space or a click flips a check box. A choice column opens a `select`, a color column the `color-picker`. Delete clears the selected cells.
- **Columns.** Drag a header edge to resize, drag a header to move the column, click it to sort (up, down, off).
- **Clipboard.** Ctrl+C, Ctrl+X and Ctrl+V copy and paste blocks as tab separated text, the format of spreadsheets.
- **Groups.** Click a group row (or Left/Right, Enter on it) to close and open it.

The editor is a real widget (`input`, `select`, `color-picker`) with the class `grid-editor`, placed over the cell by `Widgets`. So use `widgets.input` and `widgets.frame` as for every widget.

## Events

`datagrid::take_events(&mut ui, grid)` gives what happened since the last call:

| `GridEvent` | meaning |
|---|---|
| `Select` | read `datagrid::selection` |
| `Change { row, col, old, new }` | a cell was edited. The source has the new value |
| `Sort { column, order }` | a header was clicked. A source that sorts itself has done it |
| `Copy(text)`, `Cut(text)` | put the text on the clipboard (after a cut the cells are empty) |
| `Paste` | get the clipboard text and call `datagrid::paste(&mut ui, grid, &text)` |
| `ColumnResize { column, width }`, `ColumnMove { column, to }` | |
| `GroupToggle { group, collapsed }` | |

The grid never touches the clipboard. Your app does, as for text fields (see [app-loop.md](app-loop.md)): on `Copy` call `window.set_clipboard(&text)`, on `Paste` call `window.request_clipboard()` and paste when the text arrives.

Rows and columns in events are the source's. A `CellRange` of the selection has source rows and column positions on screen (`datagrid::column_order` maps positions to source columns; they are the same until the user moves a column).

| function | what it does |
|---|---|
| `selection(ui, grid) -> Selection` | the active cell and the blocks |
| `select(ui, grid, from, to)` | select a block and scroll to it |
| `copy(ui, grid) -> Option<String>`, `paste(ui, grid, text) -> usize` | the current block as TSV; put TSV in (returns the cells changed) |
| `sort(ui, grid)`, `set_sort(ui, grid, Some((col, SortOrder::Ascending)))` | the sorted column |
| `column_order`, `move_column`, `column_width`, `set_column_width` | the columns |
| `set_group_collapsed(ui, grid, group, on)`, `shown_rows` | groups |
| `scroll`, `set_scroll`, `scroll_to(ui, grid, row, col)` | the view |
| `cell_rect`, `header_rect`, `group_rect` | where things are in the window (tests, popups of your own) |
| `datagrid::tsv::to_tsv`, `parse_tsv` | the text format on its own |

## Looks and accessibility

Colors come from the theme variables `--field` (background), `--header`, `--line`, `--muted`, `--accent`, `--accent-fg`, and the CSS `color` and font of the node. Style the editor with `.grid-editor`.

Screen readers see a `grid` with a `row` per row in view; rows hold `columnheader` and `gridcell` nodes with the cell text as value. The actions `select` and `edit` work on cells (`ui.access_action`).

## How fast

Measured at 1600 x 1000 with 1,000,000 rows and 200 columns, about 900 cells in view (`cargo run --release -p rf-widgets --example big_table`):

| case | time |
|---|---|
| scroll to a new part of the table, whole frame (update and paint) | 0.2 to 0.9 ms |
| move the active cell or extend the selection (key and frame) | 0.2 ms |
| start an edit, commit an edit (key and frame) | 0.2 ms |
| nothing changed | 0.1 µs |
| nodes | the grid, plus one while a cell is edited |

Pictures: `cargo run --release -p rf-widgets --example grids` writes `out/grids-data-*.png`.
