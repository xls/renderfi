//! Guide: the data grid (docs/guide/data-grid.md).
//!
//!   cargo run --release -p renderfi --example guide_datagrid   # -> out/guide/data-grid.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, Input, Key, Modifiers, NodeId, PointerButton, Ui};
use rf_widgets::datagrid::{self, Aggregate, CellTemplate, CellValue, Column, GridEvent, GridSource, SortOrder, VecSource};

pub fn main() {
    orders_table();
    million_rows();
    task_list();
}

// region: data-grid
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
// endregion

// region: grid-source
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
// endregion

// region: template-cells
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
// endregion

fn task_list() {
    let mut h = Harness::new(base_ui(), TASKS, (500.0, 220.0));
    let grid = h.ui.find("tasks").unwrap();
    datagrid::set_source(&mut h.ui, grid, Box::new(tasks()));
    h.frame();
    // a click on the checkbox of row 2 writes the source
    let check = datagrid::cell_node(&mut h.ui, grid, 2, 1).unwrap();
    let at = h.center_of(check);
    let actions = h.click_at(at, PointerButton::Primary);
    for a in &actions {
        tasks_action(&mut h.ui, grid, a);
    }
    h.frame();
    assert_eq!(datagrid::source::<VecSource, _>(&mut h.ui, grid, |s| s.cell(2, 1)).unwrap(), CellValue::Bool(true));
    assert_eq!(h.ui.data("tasks.status"), Some(&renderfi::Value::from("row 2, column 1 is now Bool(true)")));
    // the cells sort by their values
    datagrid::set_sort(&mut h.ui, grid, Some((2, SortOrder::Descending)));
    h.frame();
    assert_eq!(datagrid::source::<VecSource, _>(&mut h.ui, grid, |s| s.cell(4, 0)).unwrap(), "Ship it".into());
    h.png("data-grid-templates");
}

fn center(r: renderfi::Rect) -> (f32, f32) {
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn orders_table() {
    let mut h = Harness::new(base_ui(), ORDERS, (620.0, 260.0));
    let grid = h.ui.find("orders").unwrap();
    datagrid::set_source(&mut h.ui, grid, Box::new(orders()));
    h.frame();
    // the app keeps the clipboard itself (see orders_action)
    h.ui.set_clipboard_keys(false);
    let mut clipboard = String::new();
    let none = Modifiers::default();
    let ctrl = Modifiers { ctrl: true, ..Default::default() };
    let run = |h: &mut Harness, actions: Vec<Action>, clipboard: &mut String| {
        for a in &actions {
            orders_action(&mut h.ui, grid, a, clipboard);
        }
        h.frame();
    };

    // click a cell, type a number, Enter: the source has it and the app hears about it
    let at = center(datagrid::cell_rect(&mut h.ui, grid, 1, 2).unwrap());
    let actions = h.click_at(at, PointerButton::Primary);
    run(&mut h, actions, &mut clipboard);
    assert_eq!(h.ui.data("orders.status"), Some(&renderfi::Value::from("active cell: Some((1, 2))")));
    let mut actions = h.input(Input::Text("4".into()));
    actions.extend(h.press(Key::Enter, none));
    run(&mut h, actions, &mut clipboard);
    let items = datagrid::source::<VecSource, _>(&mut h.ui, grid, |s| s.cell(1, 2)).unwrap();
    assert_eq!(items, CellValue::Number(4.0));

    // copy two cells, paste them one row down: the clipboard is the app's
    datagrid::select(&mut h.ui, grid, (0, 2), (0, 3));
    let actions = h.press(Key::Char('c'), ctrl);
    run(&mut h, actions, &mut clipboard);
    assert_eq!(clipboard, "3\t$1,299.50\n");
    datagrid::select(&mut h.ui, grid, (4, 2), (4, 2));
    let actions = h.press(Key::Char('v'), ctrl);
    run(&mut h, actions, &mut clipboard);
    assert_eq!(datagrid::source::<VecSource, _>(&mut h.ui, grid, |s| s.cell(4, 3)).unwrap(), CellValue::Number(1299.5));

    // a click on a header sorts
    let at = center(datagrid::header_rect(&mut h.ui, grid, 3).unwrap());
    let actions = h.click_at(at, PointerButton::Primary);
    run(&mut h, actions, &mut clipboard);
    assert_eq!(datagrid::sort(&mut h.ui, grid), Some((3, SortOrder::Ascending)));
    assert_eq!(datagrid::source::<VecSource, _>(&mut h.ui, grid, |s| s.cell(0, 0)).unwrap(), "Grace Hopper".into());

    datagrid::select(&mut h.ui, grid, (1, 2), (3, 3));
    h.frame();
    h.png("data-grid");
}

fn million_rows() {
    let mut h = Harness::new(base_ui(), r#"<box class="app"><data-grid id="squares" class="grow"/></box>"#, (420.0, 220.0));
    let grid = h.ui.find("squares").unwrap();
    let nodes = h.ui.context().tree().iter().count();
    datagrid::set_source(&mut h.ui, grid, Box::new(Squares));
    datagrid::scroll_to(&mut h.ui, grid, 999_999, 0);
    h.frame();
    assert_eq!(h.ui.context().tree().iter().count(), nodes, "cells are painted, not nodes");
    assert!(datagrid::cell_rect(&mut h.ui, grid, 999_999, 0).is_some());
    h.png("data-grid-million");
}
