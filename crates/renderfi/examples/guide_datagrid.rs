//! Guide: the data grid (docs/guide/data-grid.md).
//!
//!   cargo run --release -p renderfi --example guide_datagrid   # -> out/guide/data-grid.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, Input, Key, Modifiers, NodeId, PointerButton, Ui};
use rf_widgets::datagrid::{self, Aggregate, CellValue, Column, GridEvent, GridSource, SortOrder, VecSource};

pub fn main() {
    orders_table();
    million_rows();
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

fn center(r: renderfi::Rect) -> (f32, f32) {
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn orders_table() {
    let mut h = Harness::new(base_ui(), ORDERS, (620.0, 260.0));
    let grid = h.ui.find("orders").unwrap();
    datagrid::set_source(&mut h.ui, grid, Box::new(orders()));
    h.frame();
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
