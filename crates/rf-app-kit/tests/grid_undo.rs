//! Undo and redo of what the user changed in a data grid's template
//! cells: a checkbox toggled in a cell is one step of the undo stack.

use renderfi::{Input, NodeId, PointerButton, Ui};
use rf_app_kit::undo::{Command, Owned, UndoStack};
use rf_widgets::Widgets;
use rf_widgets::datagrid::{self, CellTemplate, CellValue, Column, GridEvent, GridSource, VecSource};

/// A changed cell, undone and redone through `datagrid::set_cell`.
struct CellChange {
    grid: NodeId,
    row: usize,
    col: usize,
    old: CellValue,
    new: CellValue,
}

impl Command<Owned<Ui>> for CellChange {
    fn apply(&mut self, ui: &mut Ui) {
        datagrid::set_cell(ui, self.grid, self.row, self.col, self.new.clone());
    }
    fn revert(&mut self, ui: &mut Ui) {
        datagrid::set_cell(ui, self.grid, self.row, self.col, self.old.clone());
    }
    fn label(&self) -> &str {
        "Change cell"
    }
}

fn frame(ui: &mut Ui, w: &mut Widgets) {
    ui.update(400.0, 300.0);
    if w.frame(ui) {
        ui.update(400.0, 300.0);
    }
}

#[test]
fn a_checkbox_toggled_in_a_cell_undoes_and_redoes() {
    let mut ui = Ui::with_threads(1);
    rf_widgets::register(&mut ui).unwrap();
    ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
    let root = ui.load_markup(r#"<box style="width: 400; height: 300"><data-grid id="g" on-change="edit" style="flex-grow: 1"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let mut w = Widgets::new(&mut ui).unwrap();
    let grid = ui.find("g").unwrap();
    let mut source = VecSource::new(vec![Column::text("Task"), Column::bool("Done").template(CellTemplate::new("checkbox").props("checked:value"))]);
    source.extend((0..50).map(|i| vec![format!("task {i}").into(), false.into()]));
    datagrid::set_source(&mut ui, grid, Box::new(source));
    frame(&mut ui, &mut w);

    let mut stack: UndoStack<Owned<Ui>> = UndoStack::new();
    let check = datagrid::cell_node(&mut ui, grid, 2, 1).unwrap();
    let r = ui.layout(check).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    w.input(&mut ui, Input::PointerMove { x, y });
    w.input(&mut ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Default::default() });
    let actions = w.input(&mut ui, Input::PointerUp { x, y, button: PointerButton::Primary });
    // the app: on the grid's on-change, keep the changes as undo steps
    assert!(actions.iter().any(|a| &*a.name == "edit"));
    for e in datagrid::take_events(&mut ui, grid) {
        if let GridEvent::Change { row, col, old, new } = e {
            stack.record(CellChange { grid, row, col, old, new });
        }
    }
    frame(&mut ui, &mut w);
    let value = |ui: &mut Ui| datagrid::source::<VecSource, _>(ui, grid, |s| s.cell(2, 1)).unwrap();
    let checked = |ui: &Ui| match ui.get(check, "checked").unwrap() {
        renderfi::Value::Bool(b) => Some(b),
        _ => None,
    };
    assert_eq!((value(&mut ui), checked(&ui)), (CellValue::Bool(true), Some(true)));
    assert_eq!(stack.undo_count(), 1);

    stack.undo(&mut ui);
    frame(&mut ui, &mut w);
    assert_eq!((value(&mut ui), checked(&ui)), (CellValue::Bool(false), Some(false)));
    stack.redo(&mut ui);
    frame(&mut ui, &mut w);
    assert_eq!((value(&mut ui), checked(&ui)), (CellValue::Bool(true), Some(true)));
}
