# Data grid

`data-grid` is a table for a lot of data, in the class of a spreadsheet: a sticky header, row numbers, frozen columns, a selection of cells, keys like a spreadsheet, editing in place, sorting, copy and paste.

It is a [native widget](native-widgets.md). One node paints the header, the cells in view, the selection and the scroll bars. A table of 1,000,000 rows and 200 columns costs the same as a small one. The only other nodes are the editor of the cell being edited, and the cells of [template columns](#widgets-and-components-in-cells): real widgets and components, for the rows in view only.

```html
<box style="flex-direction: column; height: 240">
  <data-grid id="orders" frozen-columns="1" footer row-height="24"
             on-change="orders.edit" on-select="orders.select" on-sort="orders.sort"
             on-clipboard="orders.clipboard" on-column="orders.column" on-toggle="orders.group"
             style="flex-grow: 1"/>
</box>
```

`Widgets::install` adds the type. Size the grid with CSS (`flex-grow`, `width`, `height`); give it no padding.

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
| `on-clipboard` | | copy, cut, paste happened (`copy`, `cut`, `paste`). The keys are the platform's (Ctrl+C or Cmd+C, Ctrl+Insert, Shift+Insert, Shift+Delete), and in a window the clipboard works with no app code (TSV); an app that keeps the clipboard itself calls `ui.set_clipboard_keys(false)` and answers these, as below |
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
            // (in a window rf-app serves the clipboard by itself; this app
            // keeps it in a String: `ui.set_clipboard_keys(false)`)
            GridEvent::Copy(text) | GridEvent::Cut(text) => {
                *clipboard = text;
                continue;
            }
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
| `has_row_heights() -> bool`, `row_height(row) -> Option<f32>` | rows of their own heights. When the first says true, every row is asked once per refresh (None: `row-height`) |

| `Column` | |
|---|---|
| `Column::text(title)`, `number(title, precision)`, `bool(title)`, `choice(title, &options)`, `color(title)` | the kinds |
| `.width(px)` | the first width (the user can drag it) |
| `.align(Align::Start / Center / End)` | default: numbers at the end, check boxes in the middle |
| `.thousands()`, `.prefix("$")`, `.suffix(" kg")` | number format: `$1,234.50` |
| `.read_only()`, `.not_sortable()` | |
| `.aggregate(Aggregate::Sum / Average / Min / Max / Count)` | the footer value |
| `.template(CellTemplate::new("checkbox").props("checked:value"))` | the cells in view are nodes: see [Widgets and components in cells](#widgets-and-components-in-cells) |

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
| `CellEdit { row, col, prop, value }` | the user changed a prop of a template cell that no column holds (payload `cell-edit`) |
| `CellAction { row, col, name, event }` | a widget in a template cell sent an action: which cell it came from (no action of its own) |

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
| `set_column_template(ui, grid, col, Some(template))` | template cells for a column (None: the column's own paint) |
| `cell_node(ui, grid, row, col)`, `cell_of(ui, node)` | the node of a template cell; the grid, row and column of a node in one |
| `set_cell(ui, grid, row, col, value)` | set a cell as the user would (for undo); a template cell shows it |
| `sync(ui, grid)`, `template_cells_made(ui, grid)` | bring template cells up to date now; how many cell nodes were made |
| `datagrid::tsv::to_tsv`, `parse_tsv` | the text format on its own |

## Widgets and components in cells

A column can show its cells as real nodes: a widget such as `checkbox`, `slider` or `progress`, a [markup component](components.md), or markup of your own. The grid stays fast with a million rows, because only the rows in view have such nodes. The other columns keep the grid's own paint.

```html
<box style="flex-direction: column; height: 200">
  <data-grid id="people" style="flex-grow: 1">
    <grid-template column="1" type="checkbox" props="checked:value"/>
    <grid-template column="2" props="name:col(0) mail:value">
      <box style="flex-direction: column"><text text={item.name}/><text class="muted" text={item.mail}/></box>
    </grid-template>
  </data-grid>
</box>
```

- `<grid-template column="N">` is a child of the grid for source column N. With `type`, every cell is a node of that type: a widget or a component. Without `type`, the markup inside is the cell; `{item.prop}` in it shows a prop. The cell node is a `grid-cell` then.
- `props` says where each prop gets its value, from the row of the cell:

| word | the prop gets |
|---|---|
| `name:col(2)` | the value of source column 2 |
| `name:value`, or just `name` | the value of the template column's own cell |
| `name:row` | the source row number |
| `name:'text'`, `name:12`, `name:true` | always this value (a label, an action name) |

In Rust, a column of the source says it with `Column::template`, or the app sets it on the grid with `datagrid::set_column_template` (C: `rfDataGridSetColumnTemplate`). The column keeps its kind (`bool`, `number`...): that is the value that sorts, copies, pastes and shows while a cell has no node yet.

```rust
// from: crates/renderfi/examples/guide_datagrid.rs#template-cells
const TASKS: &str = r##"
<box class="app">
  <component name="task-progress" scoped props="value:float done:bool" style="flex-direction: row; align-items: center; gap: 6">
    <style scoped>
      /* the page's rules do not reach inside a component: the bar gets its look here */
      progress { flex-grow: 1; height: 6; border-radius: 3; background-color: var(--rf-line) }
      .pct { width: 34; font-size: 12 }
    </style>
    <progress value="{value}" max="100"/>
    <text class="pct">{value}%</text>
  </component>
  <data-grid id="tasks" class="grow" on-change="tasks.edit"/>
  <text class="muted" text={tasks.status}/>
</box>"##;

/// A checkbox and a component as the cells of two columns. The columns
/// keep their kinds (bool, number): that is what sorts, copies and pastes.
pub fn tasks() -> VecSource {
    let mut source = VecSource::new(vec![
        Column::text("Task").width(150.0),
        // a widget: its `checked` is the cell's value
        Column::bool("Done").width(56.0).template(CellTemplate::new("checkbox").props("checked:value")),
        // a component: `value` is the cell's value, `done` comes from column 1
        Column::number("Progress", 0).width(200.0).template(CellTemplate::new("task-progress").props("value:value done:col(1)")),
    ]);
    let rows = [("Write the spec", true, 100), ("Draw the icons", false, 35), ("Port the codecs", false, 80), ("Review", true, 100), ("Ship it", false, 0)];
    source.extend(rows.map(|(name, done, pct)| vec![name.into(), done.into(), (pct as f64).into()]));
    source
}

/// A click on a checkbox in a cell changes the source; the app hears it
/// as any other change.
pub fn tasks_action(ui: &mut Ui, grid: NodeId, a: &Action) {
    if &*a.name != "tasks.edit" {
        return;
    }
    for event in datagrid::take_events(ui, grid) {
        if let GridEvent::Change { row, col, new, .. } = event {
            ui.set_data("tasks.status", format!("row {row}, column {col} is now {new:?}"));
        }
    }
}
```

Props can also come from code: `CellTemplate::new("task-card").fill(|source, row, props| props.set("title", ...))` runs when a cell shows another row or the data changed, after the bound props.

### What the user can do

- **Pointer.** A press on a widget in a cell is the widget's: a checkbox flips, a slider moves. The cell becomes the active cell. A press on a part of a cell that takes no focus (a label, a bar) selects the cell like a press on any cell. The wheel over a cell scrolls the grid.
- **Keys.** The arrows, Home, End, PageUp, PageDown and the selection work over template cells as over others. Enter or F2 puts the keyboard into the first widget of the active cell (Enter on a cell with nothing to focus goes one row down). Tab and Shift+Tab step through the widgets of the cell, then go back to the grid, one cell to the side. Escape goes back to the grid. Space on the grid flips a bool column with a checkbox in it.

### Changes go back to the source

When the user changes a widget in a cell (a checkbox is checked, a slider moved), the grid writes the new value to the column the prop is bound to, with `GridSource::set_cell`. Then the cells of that row that show the column follow, and the app gets a `GridEvent::Change` with the `on-change` action, as for a typed edit.

- A prop that no column holds (from `fill`, or a constant) gives a `GridEvent::CellEdit` with the prop's name and value.
- An action from a widget inside a cell (a button's `on-click`, a component's action) reaches the app as usual. `GridEvent::CellAction` tells the row and the column it came from, and `datagrid::cell_of(ui, action.node)` finds them too.
- **Undo.** Keep the `Change` events in an undo stack ([app-kit](app-kit.md)); a command applies and reverts with `datagrid::set_cell(ui, grid, row, col, value)`, which also sends a `Change`: skip the events that come from your own undo.

Sorting, filtering in your source, frozen columns, copy, cut, paste and Delete work on the values of the source, not on the widgets: a template column sorts and copies like a column of its kind.

### Row heights

Rows have the grid's `row-height`, or heights of their own from the source (`has_row_heights`, `row_height`). Cells are as high as their rows. The grid does not measure the content of cells to find a row height: that would mean making and laying out a node for every row.

### Looks

Every cell node has the class `grid-cell` (the markup of a `<grid-template>` is inside a `grid-cell` node), so `.grid-cell` and `checkbox.grid-cell` style them. The default look gives them some padding and turns off the transitions of checkboxes, toggles and progress bars in them: a cell that scrolls shows another row at once, it must not animate there. The page's rules do not reach inside a component: style the widgets of a component with its `<style scoped>`.

The selection and the active cell are painted under the cells: a cell with no background shows them.

### Screen readers

A template cell's widgets are inside its `gridcell`: a screen reader finds the checkbox of row 5 in row 5. Cells out of view are not in the tree.

### How it works

The cells of a template column are a pool of nodes, children of the grid. Row `r` lives in node `r % n`, so a scroll by one row gives one node per column a new row and leaves the others. A node that shows another row gets only the props that differ, and the engine then styles and lays out only the nodes that show them. The grid places the nodes over their cells in its own layout (`Children::place_clipped`), cut at the header and the frozen columns; the layout of everything else stays. The pool grows with the height of the view, never while scrolling.

## Looks and accessibility

Colors come from the theme variables `--rf-field` (background), `--rf-header`, `--rf-line`, `--rf-muted`, `--rf-accent`, `--rf-accent-fg`, and the CSS `color` and font of the node. Style the editor with `.grid-editor`.

Screen readers see a `grid` with a `row` per row in view; rows hold `columnheader` and `gridcell` nodes with the cell text as value. The actions `select` and `edit` work on cells (`ui.access_action`). A template cell's widgets are inside its `gridcell`.

## How fast

Measured at 1600 x 1000 with 1,000,000 rows and 200 columns, about 900 cells in view (`cargo run --release -p rf-widgets --example big_table`):

| case | time |
|---|---|
| scroll to a new part of the table, whole frame (update and paint) | 0.2 to 0.9 ms |
| move the active cell or extend the selection (key and frame) | 0.2 ms |
| start an edit, commit an edit (key and frame) | 0.2 ms |
| nothing changed | 0.1 µs |
| nodes | the grid, plus one while a cell is edited |

With template columns: 1,000,000 tasks at 1200 x 800, a checkbox and a progress component per row, about 30 rows in view (`cargo run --release -p rf-widgets --example task_grid`):

| case | time |
|---|---|
| a frame of a fling (wheel step, update and paint), 2,430 frames | 0.09 ms median, 0.17 ms at 95%, 0.33 ms worst |
| the same flings with the grid's own paint in those columns | 0.03 ms median |
| jump to another part of the table (every cell shows another row) | 0.41 ms |
| click a checkbox in a cell (input and frame) | 0.15 ms |
| nothing changed | 0.2 µs |
| cell nodes | 80 for the whole run (two columns of 40): the pool does not grow |

Pictures: `cargo run --release -p rf-widgets --example grids` writes `out/grids-data-*.png`, `task_grid` writes `out/task-grid.png`.
