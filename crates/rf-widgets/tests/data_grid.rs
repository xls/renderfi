//! The data-grid: virtualization, selection, keys, editing, sorting,
//! columns, groups, TSV and the accessibility tree. All input goes to the
//! headless `Ui`; the clipboard is only ever a string in the test.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Input, Key, Modifiers, NodeId, Region, PointerButton, Value};
use rf_widgets::datagrid::{self, Aggregate, CellValue, Column, GridEvent, GridSource, SortOrder, VecSource};

const MARKUP: &str = r#"<box style="flex-direction: column; width: 800; height: 600">
  <data-grid id="grid" frozen-columns="1" footer on-change="edit" on-select="select" on-sort="sort" on-clipboard="clip" on-column="column" on-toggle="toggle" style="flex-grow: 1"/>
  <input id="other" style="height: 24"/>
</box>"#;

const SHIFT: Modifiers = Modifiers { shift: true, ctrl: false, alt: false, logo: false };
const CTRL: Modifiers = Modifiers { shift: false, ctrl: true, alt: false, logo: false };

/// name | qty | price | done | kind | color, `rows` rows.
fn table(rows: usize) -> VecSource {
    let mut s = VecSource::new(vec![
        Column::text("Name").width(120.0),
        Column::number("Qty", 0).width(80.0).aggregate(Aggregate::Sum),
        Column::number("Price", 2).width(100.0).prefix("$").aggregate(Aggregate::Average),
        Column::bool("Done").width(60.0),
        Column::choice("Kind", &["bolt", "nut", "gear"]).width(90.0),
        Column::color("Color").width(110.0),
    ]);
    s.extend((0..rows).map(|i| {
        vec![
            format!("item {i}").into(),
            (((i * 7) % 10) as i32).into(),
            CellValue::Number(i as f64 * 1.5),
            (i % 2 == 0).into(),
            ["bolt", "nut", "gear"][i % 3].into(),
            CellValue::Color(0xFF00_0000 | (i as u32 * 0x10_2030)),
        ]
    }));
    s
}

fn grid(rows: usize) -> (Test, NodeId) {
    let mut t = Test::open(MARKUP);
    let g = t.by_id("grid");
    assert!(datagrid::set_source(&mut t.ui, g, Box::new(table(rows))));
    t.update();
    (t, g)
}

fn cell(t: &mut Test, g: NodeId, row: usize, col: usize) -> (f32, f32) {
    let r = datagrid::cell_rect(&mut t.ui, g, row, col).expect("cell");
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn value(t: &mut Test, g: NodeId, row: usize, col: usize) -> CellValue {
    datagrid::source::<VecSource, _>(&mut t.ui, g, |s| s.cell(row, col)).unwrap()
}

fn active(t: &mut Test, g: NodeId) -> (usize, usize) {
    datagrid::selection(&mut t.ui, g).active.expect("an active cell")
}

fn type_text(t: &mut Test, text: &str) {
    for ch in text.chars() {
        t.input(Input::Text(ch.to_string()));
    }
}

fn node_count(t: &Test) -> usize {
    t.ui.context().tree().iter().count()
}

/// A source that makes its cells on the fly: nothing is stored.
struct Huge;
impl GridSource for Huge {
    fn row_count(&self) -> usize {
        1_000_000
    }
    fn column_count(&self) -> usize {
        200
    }
    fn column(&self, col: usize) -> Column {
        Column::number(&format!("C{col}"), 0).width(90.0)
    }
    fn cell(&self, row: usize, col: usize) -> CellValue {
        CellValue::Number((row * 200 + col) as f64)
    }
    fn set_cell(&mut self, _row: usize, _col: usize, _value: CellValue) -> bool {
        true
    }
}

#[test]
fn a_million_rows_cost_what_a_screen_costs() {
    let mut t = Test::open(MARKUP);
    let g = t.by_id("grid");
    let before = node_count(&t);
    datagrid::set_source(&mut t.ui, g, Box::new(Huge));
    t.update();
    t.ui.display_list();
    assert_eq!(node_count(&t), before, "the grid makes no nodes for cells");
    let small = t.ui.native_stats(g).unwrap().commands;
    assert!(small > 100 && small < 3000, "{small} commands");

    // far down and to the right: the same work
    datagrid::scroll_to(&mut t.ui, g, 999_999, 199);
    t.update();
    t.ui.display_list();
    let far = t.ui.native_stats(g).unwrap();
    assert!(far.commands < 3000, "{} commands", far.commands);
    let r = datagrid::cell_rect(&mut t.ui, g, 999_999, 199).unwrap();
    let view = t.rect_of(g);
    assert!(r.x >= view.x && r.x + r.width <= view.x + view.width + 0.5 && r.y >= view.y && r.y + r.height <= view.y + view.height + 0.5, "{r:?} in {view:?}");
    // the frozen first column stays at the left
    let frozen = datagrid::cell_rect(&mut t.ui, g, 999_999, 0).unwrap();
    assert!(frozen.x < view.x + 80.0, "{frozen:?}");

    // the wheel scrolls; a paint per scroll step, none when idle
    let paints = t.ui.native_stats(g).unwrap().paints;
    let at = t.center_of(g);
    t.input(Input::PointerMove { x: at.0, y: at.1 });
    t.input(Input::Wheel { dx: 0.0, dy: -480.0 });
    t.ui.display_list();
    assert!(datagrid::scroll(&mut t.ui, g).1 < 999_999.0 * 24.0);
    assert!(t.ui.native_stats(g).unwrap().paints > paints);
    let paints = t.ui.native_stats(g).unwrap().paints;
    t.update();
    t.ui.display_list();
    assert_eq!(t.ui.native_stats(g).unwrap().paints, paints, "an idle grid is not painted again");

    // selecting and editing there still makes one node only
    let at = cell(&mut t, g, 999_960, 198);
    t.click(at);
    assert_eq!(active(&mut t, g), (999_960, 198));
    type_text(&mut t, "5");
    assert_eq!(node_count(&t), before + 1, "only the editor");
}

#[test]
fn click_shift_ctrl_and_rows_select() {
    let (mut t, g) = grid(50);
    let at = cell(&mut t, g, 2, 1);
    let actions = t.click(at);
    assert!(Test::names(&actions).contains(&"select/emit".to_string()), "{:?}", Test::names(&actions));
    assert!(datagrid::take_events(&mut t.ui, g).contains(&GridEvent::Select));
    let s = datagrid::selection(&mut t.ui, g);
    assert_eq!((s.active, s.ranges.len()), (Some((2, 1)), 1));

    // shift+click: a block from the anchor
    let at = cell(&mut t, g, 5, 3);
    t.mouse_down_with(at, PointerButton::Primary, SHIFT);
    t.mouse_up(at);
    let s = datagrid::selection(&mut t.ui, g);
    let r = s.ranges[0];
    assert_eq!((r.row0, r.row1, r.col0, r.col1), (2, 5, 1, 3));
    assert_eq!(s.active, Some((5, 3)));

    // ctrl+click: a second block
    let at = cell(&mut t, g, 8, 0);
    t.mouse_down_with(at, PointerButton::Primary, CTRL);
    t.mouse_up(at);
    let s = datagrid::selection(&mut t.ui, g);
    assert_eq!(s.ranges.len(), 2);
    assert_eq!((s.ranges[1].row0, s.ranges[1].col0), (8, 0));

    // dragging selects a block
    let (from, to) = (cell(&mut t, g, 1, 1), cell(&mut t, g, 3, 2));
    t.drag_mods(from, to, Modifiers::default());
    let s = datagrid::selection(&mut t.ui, g);
    let r = s.ranges[0];
    assert_eq!((s.ranges.len(), r.row0, r.row1, r.col0, r.col1), (1, 1, 3, 1, 2));

    // a row header selects the whole row; shift extends
    let first = cell(&mut t, g, 4, 0);
    let view = t.rect_of(g);
    t.click((view.x + 10.0, first.1));
    let s = datagrid::selection(&mut t.ui, g);
    assert!(s.rows);
    assert_eq!((s.ranges[0].row0, s.ranges[0].col0, s.ranges[0].col1), (4, 0, 5));
    let sixth = cell(&mut t, g, 6, 0);
    t.mouse_down_with((view.x + 10.0, sixth.1), PointerButton::Primary, SHIFT);
    t.mouse_up((view.x + 10.0, sixth.1));
    let r = datagrid::selection(&mut t.ui, g).ranges[0];
    assert_eq!((r.row0, r.row1), (4, 6));
}

#[test]
fn keys_move_like_a_spreadsheet() {
    let (mut t, g) = grid(200);
    let at = cell(&mut t, g, 0, 0);
    t.click(at);
    t.key(Key::Right);
    t.key(Key::Down);
    assert_eq!(active(&mut t, g), (1, 1));
    t.key(Key::Tab);
    assert_eq!(active(&mut t, g), (1, 2));
    t.key_with(Key::Tab, SHIFT);
    assert_eq!(active(&mut t, g), (1, 1));
    t.key(Key::Enter);
    assert_eq!(active(&mut t, g), (2, 1));
    t.key(Key::End);
    assert_eq!(active(&mut t, g), (2, 5));
    t.key(Key::Tab); // past the last column: the next row
    assert_eq!(active(&mut t, g), (3, 0));
    t.key(Key::Home);
    t.key_with(Key::Down, CTRL);
    assert_eq!(active(&mut t, g), (199, 0));
    let r = datagrid::cell_rect(&mut t.ui, g, 199, 0).unwrap();
    let view = t.rect_of(g);
    assert!(r.y + r.height <= view.y + view.height, "the active cell scrolled into view");
    t.key_with(Key::Home, CTRL);
    assert_eq!(active(&mut t, g), (0, 0));
    t.key(Key::PageDown);
    let page = active(&mut t, g).0;
    assert!(page > 10 && page < 30, "{page}");
    t.key(Key::PageUp);
    assert_eq!(active(&mut t, g), (0, 0));

    // shift extends the block, Escape drops it
    t.key_with(Key::Down, SHIFT);
    t.key_with(Key::Right, SHIFT);
    let s = datagrid::selection(&mut t.ui, g);
    let r = s.ranges[0];
    assert_eq!((r.row0, r.row1, r.col0, r.col1), (0, 1, 0, 1));
    t.key(Key::Escape);
    let r = datagrid::selection(&mut t.ui, g).ranges[0];
    assert_eq!((r.row0, r.row1), (1, 1));
    // ctrl+A: everything
    t.key_with(Key::Char('a'), CTRL);
    let r = datagrid::selection(&mut t.ui, g).ranges[0];
    assert_eq!((r.row0, r.row1, r.col0, r.col1), (0, 199, 0, 5));

    // Tab at the very end leaves the grid
    t.key_with(Key::End, CTRL);
    t.key(Key::Tab);
    assert_ne!(t.ui.focused(), Some(g));
}

#[test]
fn typing_edits_and_enter_keeps() {
    let (mut t, g) = grid(20);
    let before = node_count(&t);
    let at = cell(&mut t, g, 1, 0);
    t.click(at);
    datagrid::take_events(&mut t.ui, g);
    type_text(&mut t, "bolt M8");
    let (editor, rect) = t.app.grid_editor(&t.ui).expect("an editor is open");
    assert_eq!(node_count(&t), before + 1);
    assert_eq!(t.ui.editing(), Some(editor));
    let cell_rect = datagrid::cell_rect(&mut t.ui, g, 1, 0).unwrap();
    assert_eq!((rect.x, rect.y), (cell_rect.x, cell_rect.y));
    let laid = t.rect_of(editor);
    assert!((laid.x - cell_rect.x).abs() < 0.5 && (laid.y - cell_rect.y).abs() < 0.5, "{laid:?} over {cell_rect:?}");
    assert_eq!(value(&mut t, g, 1, 0), "item 1".into(), "not changed while typing");

    let actions = t.key(Key::Enter);
    assert!(Test::names(&actions).contains(&"edit/emit".to_string()), "{:?}", Test::names(&actions));
    assert!(actions.iter().all(|a| !a.name.starts_with("widget:")), "{:?}", Test::names(&actions));
    assert_eq!(value(&mut t, g, 1, 0), "bolt M8".into());
    assert_eq!(node_count(&t), before, "the editor is gone");
    assert_eq!(t.ui.focused(), Some(g));
    assert_eq!(active(&mut t, g), (2, 0), "Enter goes one row down");
    let events = datagrid::take_events(&mut t.ui, g);
    assert!(events.contains(&GridEvent::Change { row: 1, col: 0, old: "item 1".into(), new: "bolt M8".into() }), "{events:?}");

    // F2 edits what is there; Escape throws the typing away
    t.key(Key::F(2));
    assert!(t.app.grid_editor(&t.ui).is_some());
    type_text(&mut t, "zzz");
    t.key(Key::Escape);
    assert!(t.app.grid_editor(&t.ui).is_none());
    assert_eq!(value(&mut t, g, 2, 0), "item 2".into());
    assert_eq!(t.ui.focused(), Some(g));

    // a double click edits (all text selected); Tab keeps and goes right
    let at = cell(&mut t, g, 3, 1);
    t.double_click(at);
    assert!(t.app.grid_editor(&t.ui).is_some(), "a double click opens the editor");
    type_text(&mut t, "42");
    t.key(Key::Tab);
    assert_eq!(value(&mut t, g, 3, 1), CellValue::Number(42.0));
    assert_eq!(active(&mut t, g), (3, 2));

    // numbers: text that is no number is dropped
    type_text(&mut t, "abc");
    t.key(Key::Enter);
    assert_eq!(value(&mut t, g, 3, 2), CellValue::Number(4.5));

    // a click elsewhere (blur) keeps what was typed
    let at = cell(&mut t, g, 5, 0);
    t.click(at);
    type_text(&mut t, "kept");
    let other = t.at("other");
    t.click(other);
    assert!(t.app.grid_editor(&t.ui).is_none());
    assert_eq!(value(&mut t, g, 5, 0), "kept".into());
    assert_eq!(t.ui.focused(), Some(t.by_id("other")));

    // a click on another cell keeps too, and selects that cell
    let at = cell(&mut t, g, 6, 0);
    t.click(at);
    type_text(&mut t, "six");
    let at = cell(&mut t, g, 8, 1);
    t.click(at);
    assert_eq!(value(&mut t, g, 6, 0), "six".into());
    assert_eq!(active(&mut t, g), (8, 1));
}

#[test]
fn check_boxes_choices_and_colors() {
    let (mut t, g) = grid(20);
    // a click on the box flips it; so does Space
    let at = cell(&mut t, g, 0, 3);
    t.click(at);
    assert_eq!(value(&mut t, g, 0, 3), false.into());
    t.key(Key::Char(' '));
    assert_eq!(value(&mut t, g, 0, 3), true.into());
    assert!(t.app.grid_editor(&t.ui).is_none());

    // a choice column: F2 opens a select with its list
    let at = cell(&mut t, g, 1, 4);
    t.click(at);
    t.key(Key::F(2));
    assert_eq!(t.row_texts(), ["bolt", "nut", "gear"]);
    let row = t.rows()[2];
    let at = t.center_of(row);
    let actions = t.click(at);
    assert!(actions.iter().all(|a| !a.name.starts_with("widget:")), "{:?}", Test::names(&actions));
    assert_eq!(value(&mut t, g, 1, 4), "gear".into());
    assert!(t.app.grid_editor(&t.ui).is_none() && t.popup().is_none());
    assert_eq!(t.ui.focused(), Some(g));
    // Escape in the list changes nothing
    t.key(Key::F(2));
    assert!(t.popup().is_some());
    t.key(Key::Escape);
    assert!(t.app.grid_editor(&t.ui).is_none() && t.popup().is_none());
    assert_eq!(value(&mut t, g, 1, 4), "gear".into());
    assert_eq!(t.ui.focused(), Some(g));

    // a color column: the picker; typing a hex color sets the cell
    let at = cell(&mut t, g, 2, 5);
    t.click(at);
    t.key(Key::F(2));
    let popup = t.popup().expect("the color popup is open");
    let hex = t.ui.context().tree().iter().find(|n| t.ui.context().tree().is_ancestor(popup, n.id) && t.ui.context().atom_name(t.ui.context().registry().get(n.ty).unwrap().name).as_deref() == Some("color-hex")).unwrap().id;
    t.ui.focus(Some(hex)); // all text selected
    type_text(&mut t, "#ff8000");
    t.key(Key::Enter);
    assert_eq!(value(&mut t, g, 2, 5), CellValue::Color(0xFFFF_8000));
    let outside = t.outside();
    t.click(outside);
    assert!(t.app.grid_editor(&t.ui).is_none() && t.popup().is_none());
}

#[test]
fn a_header_click_sorts() {
    let (mut t, g) = grid(30);
    let h = datagrid::header_rect(&mut t.ui, g, 1).unwrap();
    let at = (h.x + h.width / 2.0, h.y + h.height / 2.0);
    let actions = t.click(at);
    assert_eq!(Test::names(&actions), ["sort/emit"]);
    assert_eq!(datagrid::take_events(&mut t.ui, g), [GridEvent::Sort { column: Some(1), order: Some(SortOrder::Ascending) }]);
    assert_eq!(datagrid::sort(&mut t.ui, g), Some((1, SortOrder::Ascending)));
    // the built-in source sorted itself
    let qty: Vec<CellValue> = (0..30).map(|r| value(&mut t, g, r, 1)).collect();
    assert!(qty.windows(2).all(|w| matches!((&w[0], &w[1]), (CellValue::Number(a), CellValue::Number(b)) if a <= b)), "{qty:?}");
    t.click(at);
    assert_eq!(datagrid::sort(&mut t.ui, g), Some((1, SortOrder::Descending)));
    assert_eq!(value(&mut t, g, 0, 1), CellValue::Number(9.0));
    t.click(at);
    assert_eq!(datagrid::sort(&mut t.ui, g), None);
    assert_eq!(value(&mut t, g, 0, 0), "item 0".into());
}

#[test]
fn columns_resize_and_move() {
    let (mut t, g) = grid(10);
    let h = datagrid::header_rect(&mut t.ui, g, 1).unwrap();
    let edge = (h.x + h.width - 1.0, h.y + h.height / 2.0);
    t.input(Input::PointerMove { x: edge.0, y: edge.1 });
    assert_eq!(t.ui.context().atom_name(t.ui.cursor()).as_deref(), Some("ew-resize"));
    let actions = t.drag_mods(edge, (edge.0 + 40.0, edge.1), Modifiers::default());
    assert_eq!(datagrid::column_width(&mut t.ui, g, 1), Some(120.0));
    assert!(Test::names(&actions).contains(&"column/emit".to_string()));
    assert_eq!(datagrid::take_events(&mut t.ui, g), [GridEvent::ColumnResize { column: 1, width: 120.0 }]);
    assert_eq!(datagrid::sort(&mut t.ui, g), None, "a resize is no click");

    // drag the Qty header past Price
    let from = datagrid::header_rect(&mut t.ui, g, 1).unwrap();
    let to = datagrid::header_rect(&mut t.ui, g, 2).unwrap();
    t.drag_mods((from.x + 20.0, from.y + 10.0), (to.x + to.width - 10.0, to.y + 10.0), Modifiers::default());
    assert_eq!(datagrid::column_order(&mut t.ui, g), [0, 2, 1, 3, 4, 5]);
    assert_eq!(datagrid::take_events(&mut t.ui, g), [GridEvent::ColumnMove { column: 1, to: 2 }]);
    // cells follow their column
    let price = datagrid::cell_rect(&mut t.ui, g, 0, 2).unwrap();
    let qty = datagrid::cell_rect(&mut t.ui, g, 0, 1).unwrap();
    assert!(price.x < qty.x);
    assert!(datagrid::move_column(&mut t.ui, g, 2, 1));
    assert_eq!(datagrid::column_order(&mut t.ui, g), [0, 1, 2, 3, 4, 5]);
}

#[test]
fn frozen_columns_stay() {
    let (mut t, g) = grid(10);
    datagrid::set_column_width(&mut t.ui, g, 5, 900.0); // wider than the view: it must scroll
    t.update();
    let name = datagrid::cell_rect(&mut t.ui, g, 0, 0).unwrap();
    let qty = datagrid::cell_rect(&mut t.ui, g, 0, 1).unwrap();
    datagrid::scroll_to(&mut t.ui, g, 0, 5);
    t.update();
    assert!(datagrid::scroll(&mut t.ui, g).0 > 0.0);
    assert_eq!(datagrid::cell_rect(&mut t.ui, g, 0, 0).unwrap(), name, "the frozen column did not move");
    assert!(datagrid::cell_rect(&mut t.ui, g, 0, 1).unwrap().x < qty.x, "the others scrolled");
    // a click where a scrolled column lies under the frozen one hits the frozen one
    t.click((name.x + 5.0, name.y + 5.0));
    assert_eq!(active(&mut t, g), (0, 0));
}

#[test]
fn tsv_goes_out_and_in() {
    let (mut t, g) = grid(10);
    assert!(datagrid::select(&mut t.ui, g, (0, 0), (1, 2)));
    t.ui.focus(Some(g));
    let actions = t.key_with(Key::Char('c'), CTRL);
    assert_eq!(Test::names(&actions), ["clip/emit"]);
    assert_eq!(actions[0].payload.as_str(), Some("copy"));
    let events = datagrid::take_events(&mut t.ui, g);
    let [GridEvent::Copy(text)] = &events[..] else { panic!("{events:?}") };
    assert_eq!(text, "item 0\t0\t$0.00\nitem 1\t7\t$1.50\n");
    assert_eq!(datagrid::copy(&mut t.ui, g).as_deref(), Some(text.as_str()));

    // paste it five rows down: the app answers the paste event with the text
    let clipboard = text.clone();
    datagrid::select(&mut t.ui, g, (5, 0), (5, 0));
    let actions = t.key_with(Key::Char('v'), CTRL);
    assert_eq!(actions[0].payload.as_str(), Some("paste"));
    assert_eq!(datagrid::take_events(&mut t.ui, g), [GridEvent::Paste]);
    assert_eq!(datagrid::paste(&mut t.ui, g, &clipboard), 6);
    assert_eq!(value(&mut t, g, 5, 0), "item 0".into());
    assert_eq!(value(&mut t, g, 6, 1), CellValue::Number(7.0));
    assert_eq!(value(&mut t, g, 6, 2), CellValue::Number(1.5));
    assert_eq!(datagrid::take_events(&mut t.ui, g).len(), 6);
    let r = datagrid::selection(&mut t.ui, g).ranges[0];
    assert_eq!((r.row0, r.row1, r.col0, r.col1), (5, 6, 0, 2), "the pasted block is selected");
    assert_eq!(datagrid::copy(&mut t.ui, g).unwrap(), clipboard, "a round trip");

    // one value fills a block; text that does not fit a column is skipped
    datagrid::select(&mut t.ui, g, (0, 1), (2, 1));
    assert_eq!(datagrid::paste(&mut t.ui, g, "9"), 3);
    assert_eq!(datagrid::paste(&mut t.ui, g, "nine"), 0);
    assert_eq!(value(&mut t, g, 2, 1), CellValue::Number(9.0));

    // cut gives the text and clears; Delete clears
    datagrid::select(&mut t.ui, g, (0, 0), (0, 1));
    t.key_with(Key::Char('x'), CTRL);
    let events = datagrid::take_events(&mut t.ui, g);
    assert!(events.contains(&GridEvent::Cut("item 0\t9\n".into())), "{events:?}");
    assert_eq!(value(&mut t, g, 0, 0), CellValue::Empty);
    datagrid::select(&mut t.ui, g, (3, 0), (3, 0));
    t.key(Key::Delete);
    assert_eq!(value(&mut t, g, 3, 0), CellValue::Empty);
}

#[test]
fn groups_open_and_close() {
    let (mut t, g) = grid(12);
    datagrid::source_mut::<VecSource, _>(&mut t.ui, g, |s| s.group_by(Some(4)));
    t.update();
    assert_eq!(datagrid::shown_rows(&mut t.ui, g), 12 + 3);
    // a click on a group row closes it
    let band = datagrid::group_rect(&mut t.ui, g, 0).unwrap();
    let actions = t.click((band.x + 30.0, band.y + band.height / 2.0));
    assert!(Test::names(&actions).contains(&"toggle/emit".to_string()), "{:?}", Test::names(&actions));
    assert!(datagrid::take_events(&mut t.ui, g).contains(&GridEvent::GroupToggle { group: 0, collapsed: true }));
    assert_eq!(datagrid::shown_rows(&mut t.ui, g), 12 + 3 - 4);
    assert_eq!(datagrid::cell_rect(&mut t.ui, g, 0, 0), None, "rows of a closed group have no place");
    // keys: Right opens it again
    t.key(Key::Right);
    assert_eq!(datagrid::shown_rows(&mut t.ui, g), 15);
    datagrid::set_group_collapsed(&mut t.ui, g, 1, true);
    assert_eq!(datagrid::shown_rows(&mut t.ui, g), 11);
    // closed groups stay closed over a refresh
    datagrid::refresh(&mut t.ui, g);
    assert_eq!(datagrid::shown_rows(&mut t.ui, g), 11);
}

#[test]
fn screen_readers_see_a_grid() {
    let (mut t, g) = grid(100);
    let at = cell(&mut t, g, 1, 1);
    t.click(at);
    let tree = t.ui.accessibility_tree().unwrap();
    fn find<'a>(n: &'a renderfi::AccessNode, role: &str, out: &mut Vec<&'a renderfi::AccessNode>) {
        if n.role == role {
            out.push(n);
        }
        for c in &n.children {
            find(c, role, out);
        }
    }
    let mut grids = Vec::new();
    find(&tree, "grid", &mut grids);
    assert_eq!(grids.len(), 1);
    let (mut rows, mut headers, mut cells) = (Vec::new(), Vec::new(), Vec::new());
    find(grids[0], "row", &mut rows);
    find(grids[0], "columnheader", &mut headers);
    find(grids[0], "gridcell", &mut cells);
    assert_eq!(headers.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(), ["Name", "Qty", "Price", "Done", "Kind", "Color"]);
    assert!(rows.len() > 10 && rows.len() < 40, "only the rows in view: {}", rows.len());
    assert_eq!(cells.len(), (rows.len() - 1) * 6);
    let picked: Vec<_> = cells.iter().filter(|c| c.selected).collect();
    assert_eq!(picked.len(), 1);
    assert_eq!((picked[0].name.as_str(), picked[0].value.as_deref(), picked[0].focused), ("Qty", Some("7"), true));
    // a screen reader selects a cell
    let target = cells.iter().find(|c| c.name == "Name" && c.value.as_deref() == Some("item 4")).unwrap();
    assert!(t.ui.access_action(g, target.virtual_id, "select"));
    assert_eq!(active(&mut t, g), (4, 0));
}

#[test]
fn tools_see_the_parts_and_change_cells() {
    let (mut t, g) = grid(100);
    // no tool asks: the grid is never asked for its parts
    for _ in 0..5 {
        t.update();
        t.ui.display_list();
    }
    assert_eq!(t.ui.native_stats(g).unwrap().inspects, 0);

    let at = cell(&mut t, g, 2, 1);
    t.click(at);
    t.ui.display_list();
    let parts = t.ui.regions(g).unwrap();
    assert_eq!(t.ui.native_stats(g).unwrap().inspects, 1);
    common::check_regions(&parts, t.rect_of(g), true);
    let headers: Vec<&str> = parts.iter().filter(|p| p.kind == "header").map(|p| p.label.as_str()).collect();
    assert_eq!(headers, ["Name", "Qty", "Price", "Done", "Kind", "Color"]);
    let rows = parts.iter().filter(|p| p.kind == "row").count();
    assert!(rows > 10 && rows < 40, "only the rows in view: {rows}");
    assert!(parts.iter().any(|p| p.kind == "thumb" && p.id == "vertical"));
    let footer = Region::find(&parts, "footer:0").expect("a footer");
    assert_eq!(footer.children.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(), ["Sum", "Avg"]);
    // the active cell: selected, focused, its value typed
    let qty = Region::find(&parts, "row:2/cell:1").unwrap();
    assert!(qty.state.selected && qty.state.focused, "{:?}", qty.state);
    assert_eq!(qty.prop("value").map(|p| (&p.value, p.editable)), Some((&Value::Float(4.0), true)));
    assert!(Region::find(&parts, "row:2").unwrap().state.selected);
    assert_eq!(Region::find(&parts, "row:2/cell:4").unwrap().prop("value").unwrap().type_name(), "choice");
    // a point finds the part
    assert_eq!(common::part_at_middle(&t.ui, g, qty.rect).as_deref(), Some("row:2/cell:1"));
    let name = Region::find(&parts, "header:0").unwrap();
    assert_eq!(common::part_at_middle(&t.ui, g, name.rect).as_deref(), Some("header:0"));

    // a tool edits cells as the user does: the same events and actions
    datagrid::take_events(&mut t.ui, g);
    t.ui.take_actions();
    t.ui.set_region_property(g, "row:3/cell:0", "value", "renamed".into()).unwrap();
    assert_eq!(value(&mut t, g, 3, 0), "renamed".into());
    t.ui.set_region_property(g, "row:3/cell:1", "value", "12".into()).unwrap();
    assert_eq!(value(&mut t, g, 3, 1), CellValue::Number(12.0));
    let events = datagrid::take_events(&mut t.ui, g);
    assert!(events.contains(&GridEvent::Change { row: 3, col: 0, old: "item 3".into(), new: "renamed".into() }), "{events:?}");
    let actions = t.ui.take_actions();
    assert_eq!(actions.iter().filter(|a| &*a.name == "edit").count(), 2, "{:?}", Test::names(&actions));
    assert!(t.ui.set_region_property(g, "row:3/cell:1", "value", "lots".into()).is_err(), "no number");
    assert!(t.ui.set_region_property(g, "row:3/cell:4", "value", "spring".into()).is_err(), "not a choice");
    t.ui.set_region_property(g, "row:3/cell:4", "value", "gear".into()).unwrap();
    assert_eq!(value(&mut t, g, 3, 4), "gear".into());

    // the scroll bar and the column width
    t.ui.set_region_property(g, "thumb:vertical", "scroll", Value::Float(240.0)).unwrap();
    assert_eq!(datagrid::scroll(&mut t.ui, g).1, 240.0);
    t.ui.set_region_property(g, "header:0", "width", Value::Float(150.0)).unwrap();
    assert_eq!(datagrid::column_width(&mut t.ui, g, 0), Some(150.0));
    assert!(datagrid::take_events(&mut t.ui, g).contains(&GridEvent::ColumnResize { column: 0, width: 150.0 }));

    // the open editor is a part too
    let at = cell(&mut t, g, 12, 0);
    t.click(at);
    type_text(&mut t, "x");
    let parts = t.ui.regions(g).unwrap();
    let editor = parts.iter().find(|p| p.kind == "editor").expect("the editor");
    assert_eq!(editor.prop("row").unwrap().value, Value::Int(12));
    t.key(Key::Escape);

    // sorting from a tool, as a header click does
    t.ui.set_region_property(g, "header:1", "sort", "descending".into()).unwrap();
    assert_eq!(datagrid::sort(&mut t.ui, g), Some((1, SortOrder::Descending)));
}
