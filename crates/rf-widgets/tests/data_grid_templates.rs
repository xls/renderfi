//! Template cells of the data-grid: real widgets and components in the
//! cells of a column, for the rows in view only. Pooling, props, writing
//! back, keys, sorting, copying and the accessibility tree.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Input, Key, Modifiers, NodeId, Picked, Value};
use rf_widgets::datagrid::{self, CellTemplate, CellValue, Column, GridEvent, GridSource, SortOrder, VecSource};
use rf_testkit::Golden;
use std::collections::HashMap;
use std::path::PathBuf;

const MARKUP: &str = r#"<box style="flex-direction: column; width: 800; height: 600">
  <component name="task-progress" scoped props="value:float done:bool" style="flex-direction: row; align-items: center; gap: 4; padding: 0 6">
    <progress value="{value}" max="100" style="flex-grow: 1; height: 6"/>
  </component>
  <data-grid id="grid" row-height="24" on-change="edit" on-select="select" on-sort="sort" on-clipboard="clip" style="flex-grow: 1"/>
  <input id="after" style="height: 24"/>
</box>"#;

/// A million tasks made from the row number; only edits are kept.
struct Tasks {
    edits: HashMap<(usize, usize), CellValue>,
    rows: usize,
}

impl Tasks {
    fn new(rows: usize) -> Tasks {
        Tasks { edits: HashMap::new(), rows }
    }
}

impl GridSource for Tasks {
    fn row_count(&self) -> usize {
        self.rows
    }
    fn column_count(&self) -> usize {
        4
    }
    fn column(&self, col: usize) -> Column {
        match col {
            0 => Column::text("Task").width(160.0),
            1 => Column::bool("Done").width(60.0).template(CellTemplate::new("checkbox").props("checked:value")),
            2 => Column::number("Progress", 0).width(180.0).template(CellTemplate::new("task-progress").props("value:value done:col(1)")),
            _ => Column::number("Hours", 1).width(90.0),
        }
    }
    fn cell(&self, row: usize, col: usize) -> CellValue {
        if let Some(v) = self.edits.get(&(row, col)) {
            return v.clone();
        }
        match col {
            0 => CellValue::Text(format!("Task {row}")),
            1 => row.is_multiple_of(3).into(),
            2 => CellValue::Number(((row * 37) % 101) as f64),
            _ => CellValue::Number(row as f64 / 10.0),
        }
    }
    fn set_cell(&mut self, row: usize, col: usize, value: CellValue) -> bool {
        self.edits.insert((row, col), value);
        true
    }
}

fn open(rows: usize) -> (Test, NodeId) {
    let mut t = Test::open(MARKUP);
    let g = t.by_id("grid");
    assert!(datagrid::set_source(&mut t.ui, g, Box::new(Tasks::new(rows))));
    t.update();
    (t, g)
}

fn nodes(t: &Test) -> usize {
    t.ui.context().tree().iter().count()
}

fn prop(t: &Test, node: NodeId, name: &str) -> Value {
    t.ui.get(node, name).unwrap()
}

/// A prop of the node of a template cell.
fn cell_prop(t: &mut Test, g: NodeId, row: usize, col: usize, name: &str) -> Value {
    let node = datagrid::cell_node(&mut t.ui, g, row, col).unwrap_or_else(|| panic!("no node for row {row}, column {col}"));
    prop(t, node, name)
}


fn source_value(t: &mut Test, g: NodeId, row: usize, col: usize) -> CellValue {
    datagrid::source::<Tasks, _>(&mut t.ui, g, |s| s.cell(row, col)).unwrap()
}

#[test]
fn cells_in_view_are_nodes_from_a_pool_that_stops_growing() {
    let (mut t, g) = open(1_000_000);
    let made = datagrid::template_cells_made(&mut t.ui, g);
    // two template columns, about 23 rows in view plus a few around them
    assert!(made > 40 && made < 80, "{made} cells");
    let before = nodes(&t);
    // the cells in view show their rows
    let node = datagrid::cell_node(&mut t.ui, g, 5, 2).expect("a node for row 5");
    assert_eq!(prop(&t, node, "value"), Value::Float(((5 * 37) % 101) as f64));
    assert_eq!(cell_prop(&mut t, g, 6, 1, "checked"), Value::Bool(true));
    assert_eq!(datagrid::cell_rect(&mut t.ui, g, 5, 2).map(|r| (r.x, r.y)), Some((t.rect_of(node).x, t.rect_of(node).y)));

    // far jumps, small steps and the wheel: the same nodes, other rows
    for i in 0..60 {
        datagrid::set_scroll(&mut t.ui, g, 0.0, (i * 7919 % 1000) as f64 * 23_456.0 + i as f64 * 5.0);
        t.update();
    }
    let at = t.center_of(g);
    t.input(Input::PointerMove { x: at.0, y: at.1 });
    for _ in 0..20 {
        t.input(Input::Wheel { dx: 0.0, dy: 37.0 });
        t.update();
    }
    assert_eq!(datagrid::template_cells_made(&mut t.ui, g), made, "the pool does not grow while scrolling");
    assert_eq!(nodes(&t), before);
    // the cells show the rows they are over now
    datagrid::scroll_to(&mut t.ui, g, 777_777, 2);
    t.update();
    let node = datagrid::cell_node(&mut t.ui, g, 777_777, 2).expect("in view");
    assert_eq!(prop(&t, node, "value"), Value::Float(((777_777usize * 37) % 101) as f64));
    assert_eq!(prop(&t, node, "done"), Value::Bool(777_777 % 3 == 0));
    let r = datagrid::cell_rect(&mut t.ui, g, 777_777, 2).unwrap();
    assert_eq!((t.rect_of(node).x, t.rect_of(node).y), (r.x, r.y));
    // a row out of view has no node
    assert_eq!(datagrid::cell_node(&mut t.ui, g, 5, 2), None);
}

#[test]
fn a_reused_cell_gets_only_the_props_that_differ() {
    let (mut t, g) = open(1000);
    // scroll by one row: one slot per column shows a new row; the others keep theirs
    let before: Vec<(usize, Value)> = (0..20).map(|r| (r, cell_prop(&mut t, g, r, 2, "value"))).collect();
    datagrid::set_scroll(&mut t.ui, g, 0.0, 24.0);
    let touched = datagrid::sync(&mut t.ui, g);
    assert!(touched.is_empty(), "nothing left to do after set_scroll: {touched:?}");
    // the frame styles only the nodes of the slots that show a new row
    t.ui.update(800.0, 600.0);
    let styled = t.ui.stats().styled;
    assert!(styled < 24, "{styled} nodes styled");
    t.update();
    for (r, v) in before.into_iter().skip(1) {
        let node = datagrid::cell_node(&mut t.ui, g, r, 2).unwrap();
        assert_eq!(prop(&t, node, "value"), v);
    }
    // a changed value reaches the cell that shows it
    datagrid::set_cell(&mut t.ui, g, 3, 2, CellValue::Number(99.0));
    t.update();
    assert_eq!(cell_prop(&mut t, g, 3, 2, "value"), Value::Float(99.0));
}

#[test]
fn a_checkbox_in_a_cell_writes_back_to_the_source() {
    let (mut t, g) = open(1000);
    let check = datagrid::cell_node(&mut t.ui, g, 4, 1).expect("a checkbox for row 4");
    assert_eq!(prop(&t, check, "checked"), Value::Bool(false));
    let at = t.center_of(check);
    let actions = t.click(at).0;
    assert_eq!(source_value(&mut t, g, 4, 1), CellValue::Bool(true));
    assert!(Test::names(&actions).contains(&"edit/emit".to_string()), "{:?}", Test::names(&actions));
    let events = datagrid::take_events(&mut t.ui, g);
    assert!(events.contains(&GridEvent::Change { row: 4, col: 1, old: CellValue::Bool(false), new: CellValue::Bool(true) }), "{events:?}");
    // the click made row 4 the active cell; the checkbox keeps the keyboard
    assert_eq!(datagrid::selection(&mut t.ui, g).active, Some((4, 1)));
    assert_eq!(t.ui.focused(), Some(check));
    // the other cells of the row follow the new value (done is bound to column 1)
    let progress = datagrid::cell_node(&mut t.ui, g, 4, 2).unwrap();
    assert_eq!(prop(&t, progress, "done"), Value::Bool(true));
    // undo from code: the cell shows the old value again
    datagrid::set_cell(&mut t.ui, g, 4, 1, CellValue::Bool(false));
    t.update();
    assert_eq!(prop(&t, check, "checked"), Value::Bool(false));
    // Space on the grid flips a bool template cell like a plain one
    t.ui.focus(Some(g));
    t.key(Key::Char(' '));
    t.update();
    assert_eq!(source_value(&mut t, g, 4, 1), CellValue::Bool(true));
    assert_eq!(prop(&t, check, "checked"), Value::Bool(true));
}

#[test]
fn a_press_on_a_cell_part_that_takes_no_focus_selects_the_cell() {
    let (mut t, g) = open(1000);
    let cell = datagrid::cell_node(&mut t.ui, g, 7, 2).unwrap();
    t.ui.focus(Some(t.by_id("after")));
    let at = t.center_of(cell);
    t.click(at);
    assert_eq!(datagrid::selection(&mut t.ui, g).active, Some((7, 2)));
    assert_eq!(t.ui.focused(), Some(g));
    // the wheel over a cell scrolls the grid
    t.input(Input::PointerMove { x: at.0, y: at.1 });
    t.input(Input::Wheel { dx: 0.0, dy: 48.0 });
    t.update();
    assert_eq!(datagrid::scroll(&mut t.ui, g).1, 48.0);
}

#[test]
fn keys_go_into_a_cell_and_back_to_the_grid() {
    let (mut t, g) = open(1000);
    datagrid::select(&mut t.ui, g, (2, 1), (2, 1));
    t.ui.focus(Some(g));
    t.update();
    let check = datagrid::cell_node(&mut t.ui, g, 2, 1).unwrap();
    // Enter: into the checkbox; Space flips it there; Escape: back to the grid
    t.key(Key::Enter);
    assert_eq!(t.ui.focused(), Some(check));
    t.key(Key::Char(' '));
    t.update();
    assert_eq!(source_value(&mut t, g, 2, 1), CellValue::Bool(true), "Space in the checkbox flipped it on and the source has it");
    t.key(Key::Escape);
    assert_eq!(t.ui.focused(), Some(g));
    assert_eq!(datagrid::selection(&mut t.ui, g).active, Some((2, 1)));
    // F2 goes in too; Tab past the last widget of the cell: the grid, one cell to the right
    t.key(Key::F(2));
    assert_eq!(t.ui.focused(), Some(check));
    t.key(Key::Tab);
    assert_eq!(t.ui.focused(), Some(g));
    assert_eq!(datagrid::selection(&mut t.ui, g).active, Some((2, 2)));
    // Enter on a cell with nothing to focus goes one row down
    t.key(Key::Enter);
    assert_eq!(t.ui.focused(), Some(g));
    assert_eq!(datagrid::selection(&mut t.ui, g).active, Some((3, 2)));
    // the arrows still move over template cells
    t.key(Key::Left);
    assert_eq!(datagrid::selection(&mut t.ui, g).active, Some((3, 1)));
    // Tab at the last cell of the grid leaves it, past the cells' widgets
    datagrid::select(&mut t.ui, g, (999, 3), (999, 3));
    t.update();
    t.key(Key::Tab);
    assert_eq!(t.ui.focused(), Some(t.by_id("after")));
}

#[test]
fn template_cells_sort_and_copy_by_their_values() {
    let mut t = Test::open(MARKUP);
    let g = t.by_id("grid");
    let mut s = VecSource::new(vec![
        Column::text("Task"),
        Column::number("Progress", 0).template(CellTemplate::new("task-progress").props("value:value")),
    ]);
    s.extend([vec!["a".into(), 50.into()], vec!["b".into(), 10.into()], vec!["c".into(), 90.into()]]);
    datagrid::set_source(&mut t.ui, g, Box::new(s));
    t.update();
    datagrid::set_sort(&mut t.ui, g, Some((1, SortOrder::Ascending)));
    t.update();
    let shown = |t: &mut Test, row| cell_prop(t, g, row, 1, "value");
    assert_eq!((shown(&mut t, 0), shown(&mut t, 1), shown(&mut t, 2)), (Value::Float(10.0), Value::Float(50.0), Value::Float(90.0)));
    datagrid::select(&mut t.ui, g, (0, 0), (2, 1));
    assert_eq!(datagrid::copy(&mut t.ui, g).unwrap(), "b\t10\na\t50\nc\t90\n");
    // pasting into a template cell sets the value under it
    datagrid::select(&mut t.ui, g, (0, 1), (0, 1));
    assert_eq!(datagrid::paste(&mut t.ui, g, "75"), 1);
    t.update();
    assert_eq!(shown(&mut t, 0), Value::Float(75.0));
}

#[test]
fn screen_readers_find_the_widgets_inside_their_cells() {
    let (mut t, g) = open(1000);
    t.update();
    let dump = t.ui.dump_accessibility();
    // a gridcell "Done" holds a checkbox; the grid has no stray checkboxes after its rows
    let lines: Vec<&str> = dump.lines().collect();
    let cell = lines.iter().position(|l| l.trim_start().starts_with("gridcell \"Done\"")).expect(&dump);
    let indent = |l: &str| l.len() - l.trim_start().len();
    assert!(lines[cell + 1].trim_start().starts_with("checkbox") && indent(lines[cell + 1]) > indent(lines[cell]), "{dump}");
    let grid_line = lines.iter().position(|l| l.trim_start().starts_with("grid ")).unwrap();
    let grid_indent = indent(lines[grid_line]);
    let direct_checks = lines.iter().filter(|l| l.trim_start().starts_with("checkbox") && indent(l) <= grid_indent + 2).count();
    assert_eq!(direct_checks, 0, "{dump}");
    let _ = g;
}

#[test]
fn markup_templates_and_typed_children_of_the_grid() {
    let mut t = Test::open(
        r#"<box style="flex-direction: column; width: 600; height: 400">
  <data-grid id="grid" style="flex-grow: 1">
    <grid-template column="0" props="name:value n:row">
      <box class="who"><text text={item.name}/></box>
    </grid-template>
    <grid-template column="1" type="checkbox" props="checked:value label:'ok'"/>
  </data-grid>
</box>"#,
    );
    let g = t.by_id("grid");
    let mut s = VecSource::new(vec![Column::text("Name"), Column::bool("Ok")]);
    s.extend((0..100).map(|i| vec![format!("n{i}").into(), (i % 2 == 0).into()]));
    datagrid::set_source(&mut t.ui, g, Box::new(s));
    t.update();
    let cell = datagrid::cell_node(&mut t.ui, g, 3, 0).expect("a markup cell");
    let text = t.ui.context().node(cell).unwrap().children[0];
    let text = t.ui.context().node(text).unwrap().children[0];
    assert_eq!(prop(&t, text, "text"), Value::from("n3"));
    let check = datagrid::cell_node(&mut t.ui, g, 3, 1).expect("a checkbox cell");
    assert_eq!((prop(&t, check, "checked"), prop(&t, check, "label")), (Value::Bool(false), Value::from("ok")));
    // an action from inside a cell says which cell it came from
    let at = t.center_of(check);
    t.click(at);
    let events = datagrid::take_events(&mut t.ui, g);
    assert!(events.iter().any(|e| matches!(e, GridEvent::Change { row: 3, col: 1, .. })), "{events:?}");
    assert_eq!(datagrid::cell_of(&mut t.ui, check), Some((g, 3, 1)));
    t.expect_no_problems();
    let _ = Modifiers::default();
}

/// Rows of their own heights: every third row is three times as high.
struct Tall(Tasks);

impl GridSource for Tall {
    fn row_count(&self) -> usize {
        self.0.row_count()
    }
    fn column_count(&self) -> usize {
        self.0.column_count()
    }
    fn column(&self, col: usize) -> Column {
        self.0.column(col)
    }
    fn cell(&self, row: usize, col: usize) -> CellValue {
        self.0.cell(row, col)
    }
    fn has_row_heights(&self) -> bool {
        true
    }
    fn row_height(&self, row: usize) -> Option<f32> {
        row.is_multiple_of(3).then_some(72.0)
    }
}

#[test]
fn rows_of_their_own_heights_hold_their_cells() {
    let (mut t, g) = open(10);
    datagrid::set_source(&mut t.ui, g, Box::new(Tall(Tasks::new(100_000))));
    t.update();
    let r3 = datagrid::cell_rect(&mut t.ui, g, 3, 2).unwrap();
    let r4 = datagrid::cell_rect(&mut t.ui, g, 4, 2).unwrap();
    let r0 = datagrid::cell_rect(&mut t.ui, g, 0, 2).unwrap();
    assert_eq!((r0.height, r3.height, r4.height), (72.0, 72.0, 24.0));
    assert_eq!(r3.y - r0.y, 72.0 + 24.0 + 24.0);
    let node = datagrid::cell_node(&mut t.ui, g, 3, 2).unwrap();
    assert_eq!((t.rect_of(node).y, t.rect_of(node).height), (r3.y, 71.0));
    // far down: rows and cells still meet
    datagrid::scroll_to(&mut t.ui, g, 99_999, 1);
    t.update();
    let r = datagrid::cell_rect(&mut t.ui, g, 99_999, 1).unwrap();
    let node = datagrid::cell_node(&mut t.ui, g, 99_999, 1).expect("the last row is in view");
    assert_eq!(t.rect_of(node).y, r.y);
    let view = t.rect_of(g);
    assert!(r.y + r.height <= view.y + view.height + 0.5, "{r:?} {view:?}");
}


const PICTURE: &str = r#"<box style="flex-direction: column; width: 800; height: 600; padding: 10">
  <component name="task-progress" scoped props="value:float" style="flex-direction: row; align-items: center; gap: 6">
    <style scoped>
      progress { height: 6; border-radius: 3; flex-grow: 1; background-color: var(--rf-line, #3a3d44) }
      .pct { width: 34; font-size: 12 }
    </style>
    <progress value="{value}" max="100"/>
    <text class="pct">{value}%</text>
  </component>
  <data-grid id="grid" style="width: 520; height: 230"/>
</box>"#;

#[test]
fn golden_template_cells() {
    let mut t = Test::open(PICTURE);
    let g = t.by_id("grid");
    let mut s = VecSource::new(vec![
        Column::text("Task").width(150.0),
        Column::bool("Done").width(56.0).template(CellTemplate::new("checkbox").props("checked:value")),
        Column::number("Progress", 0).width(200.0).template(CellTemplate::new("task-progress").props("value:value")),
        Column::number("Hours", 1).width(70.0),
    ]);
    let tasks = [("Write the spec", true, 100, 4.5), ("Draw the icons", false, 35, 2.0), ("Port the codecs", false, 80, 12.5), ("Review", true, 100, 1.0), ("Benchmarks", false, 10, 3.5), ("Fix the build", false, 55, 0.5), ("Ship it", false, 0, 0.0)];
    s.extend(tasks.map(|(name, done, pct, hours)| vec![name.into(), done.into(), (pct as f64).into(), hours.into()]));
    datagrid::set_source(&mut t.ui, g, Box::new(s));
    datagrid::select(&mut t.ui, g, (2, 0), (2, 0));
    t.ui.focus(Some(g));
    t.update();
    let golden = Golden::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden"), PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/golden"));
    // the tree dump and a hash of the pixels (a PNG goes to out/golden only on a mismatch)
    let picture = t.screenshot_of(&rf_testkit::id("grid"));
    golden.check("data-grid-templates").text("txt", &t.ui.dump_tree()).hash(&picture).finish();
}

#[test]
fn a_pick_on_a_template_cell_gets_its_widget() {
    let (mut t, g) = open(1000);
    let _ = t.ui.regions(g).expect("the grid has parts");
    let tree = |t: &Test, a: NodeId, n: NodeId| t.ui.context().tree().is_ancestor(a, n);
    // the cell part holds the node of its template cell
    let check = datagrid::cell_node(&mut t.ui, g, 4, 1).unwrap();
    assert_eq!(t.ui.region_holding(check), Some((g, "row:4/cell:1".to_string())));
    // a pick on the checkbox gets it, not the cell
    let (x, y) = t.center_of(check);
    match t.ui.pick_at(x, y) {
        Some(Picked::Node(n)) => assert!(tree(&t, check, n), "picked {n:?}"),
        other => panic!("picked {other:?}"),
    }
    // the progress bar inside a component cell: a node inside the cell's node
    let progress = datagrid::cell_node(&mut t.ui, g, 5, 2).unwrap();
    let (x, y) = t.center_of(progress);
    match t.ui.pick_at(x, y) {
        Some(Picked::Node(n)) => assert!(tree(&t, progress, n), "picked {n:?}"),
        other => panic!("picked {other:?}"),
    }
    // a plain cell is the cell part
    let r = datagrid::cell_rect(&mut t.ui, g, 5, 3).unwrap();
    assert_eq!(t.ui.pick_at(r.x + r.width / 2.0, r.y + r.height / 2.0), Some(Picked::Region(g, "row:5/cell:3".to_string())));
}
