//! Bug hunt: tree-view, data-grid and small widgets. Each `#[ignore]`d
//! test fails because of a real bug; the comment says which.
//! Run them with `-- --ignored`.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton};
use rf_widgets::datagrid::{self, CellValue, Column, GridEvent, GridSource, SortOrder, VecSource};
use rf_widgets::tree_view::{ItemId, TreeModel};

const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };

fn key(k: Key) -> Input {
    Input::Key { key: k, pressed: true, mods: NONE }
}

// ---- tree-view ----------------------------------------------------------------

const TREE: &str = r#"
<box id="root" style="padding: 10; flex-direction: column; gap: 10">
  <tree-view id="tree" style="width: 300; height: 200" row-height="20" indent="16" on-change="sel"/>
  <input id="other" style="width: 100; height: 20"/>
</box>"#;

fn tree_with(labels: &[&str]) -> (Test, NodeId, Vec<ItemId>) {
    let mut t = Test::open(TREE);
    let tree = t.by_id("tree");
    let mut m = TreeModel::new();
    let ids: Vec<ItemId> = labels.iter().map(|l| m.add(None, *l)).collect();
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    (t, tree, ids)
}

fn click_row(t: &mut Test, tree: NodeId, item: ItemId) {
    let row = t.app.tree_row(tree, item).expect("row on screen");
    let r = t.rect_of(row);
    let (x, y) = (r.x + 60.0, r.y + r.height / 2.0);
    t.input(Input::PointerMove { x, y });
    t.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: NONE });
    t.input(Input::PointerUp { x, y, button: PointerButton::Primary });
}

/// BUG: the tree-view keeps its flat list of visible rows until the next
/// `Widgets::frame`. A key that arrives after the app removed an item
/// (through `tree_model_mut`) but before the next frame walks the old rows
/// and asks the model for the removed item: `TreeModel::item` panics
/// ("tree item ItemId(1) was removed"). Two events in one batch are enough:
/// the app handles Delete, then the arrow key of the same batch comes in.
#[test]
fn tree_key_after_remove_before_frame() {
    let (mut t, tree, ids) = tree_with(&["a", "b", "c"]);
    click_row(&mut t, tree, ids[0]);
    assert_eq!(t.app.tree_model(tree).unwrap().active(), Some(ids[0]));
    // the app removes "b" (the handler of some action), no frame yet
    t.app.tree_model_mut(tree).unwrap().remove(ids[1]);
    // the next event of the same batch
    let _ = t.app.input(&mut t.ui, key(Key::Down));
    t.update();
    let m = t.app.tree_model(tree).unwrap();
    assert!(m.selected().iter().all(|&i| m.contains(i)));
}

/// The same hole with the pointer: a press on a row whose item the app
/// removed since the last frame.
#[test]
fn tree_press_after_remove_before_frame() {
    let (mut t, tree, ids) = tree_with(&["a", "b", "c"]);
    let row = t.app.tree_row(tree, ids[1]).unwrap();
    let r = t.rect_of(row);
    let (x, y) = (r.x + 60.0, r.y + r.height / 2.0);
    t.input(Input::PointerMove { x, y });
    t.app.tree_model_mut(tree).unwrap().remove(ids[1]);
    let _ = t.app.input(&mut t.ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: NONE });
    let _ = t.app.input(&mut t.ui, Input::PointerUp { x, y, button: PointerButton::Primary });
    t.update();
}

/// BUG: while rows are dragged the tree-view keeps the drop target as a
/// row index. When the app removes items during the drag (a file watcher,
/// a message from a server) the rows are rebuilt at the next frame, but
/// the target is not looked up again: drawing the drop line indexes the
/// rows with the old index: out of bounds.
#[test]
fn tree_rows_removed_during_a_drag() {
    let (mut t, tree, ids) = tree_with(&["a", "b", "c", "d", "e"]);
    let row = |t: &Test, id: ItemId| {
        let r = t.rect_of(t.app.tree_row(tree, id).unwrap());
        (r.x + 60.0, r.y, r.height)
    };
    let (x, y0, h) = row(&t, ids[0]);
    let (_, y4, _) = row(&t, ids[4]);
    t.input(Input::PointerMove { x, y: y0 + h / 2.0 });
    t.input(Input::PointerDown { x, y: y0 + h / 2.0, button: PointerButton::Primary, mods: NONE });
    // to the lower edge of the last row: "after e"
    for k in 1..=4 {
        let f = k as f32 / 4.0;
        t.input(Input::PointerMove { x: x + 4.0, y: y0 + h / 2.0 + (y4 + h * 0.9 - y0 - h / 2.0) * f });
    }
    // the app removes the last two items while the button is down
    let m = t.app.tree_model_mut(tree).unwrap();
    m.remove(ids[3]);
    m.remove(ids[4]);
    t.update();
    t.input(Input::PointerUp { x: x + 4.0, y: y4 + h * 0.9, button: PointerButton::Primary });
    t.update();
    assert_eq!(t.app.tree_visible(tree), [ids[0], ids[1], ids[2]]);
}

/// BUG: with a filter on, the tree-view keeps a table of marks per item,
/// sized for the items of the last frame. `tree_reveal` (and `tree_expand`,
/// which calls it) reads the mark of the parents of the item. For an item
/// the app added since the last frame the table is too short: index out
/// of bounds. "Add an item and reveal it" in one handler is the normal way
/// to use `tree_reveal`.
#[test]
fn tree_reveal_new_item_with_filter() {
    let (mut t, tree, _ids) = tree_with(&["apple", "banana", "avocado"]);
    t.ui.set(tree, "filter", "a").unwrap();
    t.update();
    let m = t.app.tree_model_mut(tree).unwrap();
    let folder = m.add(None, "a new folder");
    let file = m.add(Some(folder), "a new file");
    t.app.tree_reveal(&mut t.ui, tree, file).unwrap();
    t.update();
    assert!(t.app.tree_visible(tree).contains(&file));
}

/// BUG: `tree_rename` does nothing for an item the app added since the
/// last frame: it looks for the item in the rows of the last frame, does
/// not find it, and returns Ok. "New folder" (add an item, start renaming
/// it) in one handler never shows the rename field.
#[test]
fn tree_rename_new_item() {
    let (mut t, tree, _ids) = tree_with(&["a", "b", "c"]);
    let folder = t.app.tree_model_mut(tree).unwrap().add(None, "New folder");
    t.app.tree_rename(&mut t.ui, tree, folder).unwrap();
    t.update();
    assert!(t.ui.editing().is_some(), "the rename field is open");
    t.input(Input::Text("Docs".into()));
    t.input(key(Key::Enter));
    assert_eq!(t.app.tree_model(tree).unwrap().item(folder).label, "Docs");
}

// ---- data-grid ------------------------------------------------------------------

const GRID: &str = r#"<box style="flex-direction: column; width: 800; height: 600">
  <data-grid id="grid" on-change="edit" on-select="select" on-sort="sort" on-column="column" style="flex-grow: 1"/>
  <input id="other" style="height: 24"/>
</box>"#;

fn numbers(values: &[f64]) -> VecSource {
    let mut s = VecSource::new(vec![Column::text("Name").width(120.0), Column::number("N", 1).width(80.0), Column::text("Note").width(100.0)]);
    s.extend(values.iter().enumerate().map(|(i, &v)| vec![format!("row {i}").into(), CellValue::Number(v), "".into()]));
    s
}

fn grid_with(src: VecSource) -> (Test, NodeId) {
    let mut t = Test::open(GRID);
    let g = t.by_id("grid");
    assert!(datagrid::set_source(&mut t.ui, g, Box::new(src)));
    t.update();
    (t, g)
}

fn cell_at(t: &mut Test, g: NodeId, row: usize, col: usize) -> (f32, f32) {
    let r = datagrid::cell_rect(&mut t.ui, g, row, col).expect("cell");
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn click(t: &mut Test, at: (f32, f32)) {
    t.input(Input::PointerMove { x: at.0, y: at.1 });
    t.input(Input::PointerDown { x: at.0, y: at.1, button: PointerButton::Primary, mods: NONE });
    t.input(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Primary });
}

/// BUG: `VecSource` compares numbers with `partial_cmp().unwrap_or(Equal)`.
/// With NaN cells that is not a total order (NaN == 1, NaN == 2, 1 < 2).
/// A click on the header of a number column with NaN cells leaves the
/// numbers out of order (seen here: 37 of 39 tables). Since Rust 1.81
/// `sort_by` may also panic for such a comparator ("user-provided
/// comparison function does not correctly implement a total order").
#[test]
#[ignore = "bug: VecSource sort with NaN cells: the comparator is not a total order"]
fn grid_sort_with_nan() {
    // many rows, NaN mixed in at fixed places
    let mut panics = 0;
    for seed in 1..40u64 {
        let mut rng = rf_util::Rng::new(seed);
        let values: Vec<f64> = (0..300).map(|_| if rng.one_in(3) { f64::NAN } else { rng.below(1000) as f64 }).collect();
        let r = std::panic::catch_unwind(|| {
            let mut s = numbers(&values);
            s.sort(Some((1, SortOrder::Ascending)));
            // also what a correct sort promises: the numbers come in order
            let shown: Vec<f64> = (0..s.row_count())
                .filter_map(|r| match s.cell(r, 1) {
                    CellValue::Number(v) if !v.is_nan() => Some(v),
                    _ => None,
                })
                .collect();
            assert!(shown.windows(2).all(|w| w[0] <= w[1]), "seed {seed}: the numbers are not in order after the sort");
        });
        panics += usize::from(r.is_err());
    }
    assert_eq!(panics, 0, "{panics} of 39 sorts panicked or left the numbers out of order");
}

/// BUG: the grid remembers the cell under the editor as (shown row, column
/// position). When the rows change order while the editor is open (the app
/// sorts, or adds rows to a sorted source), the typed text goes into the
/// row that is now at that place: another record.
#[test]
fn grid_edit_commits_to_the_row_it_started_on() {
    let (mut t, g) = grid_with(numbers(&[5.0, 4.0, 3.0, 2.0, 1.0]));
    let at = cell_at(&mut t, g, 0, 2);
    click(&mut t, at);
    t.input(key(Key::F(2)));
    assert!(t.app.grid_editor(&t.ui).is_some(), "the editor is open on row 0 (\"row 0\")");
    // the app sorts by N while the user types (a live table, a toolbar button)
    datagrid::set_sort(&mut t.ui, g, Some((1, SortOrder::Ascending)));
    t.update();
    for ch in "hello".chars() {
        t.input(Input::Text(ch.to_string()));
    }
    t.input(key(Key::Enter));
    t.update();
    let rows = datagrid::source::<VecSource, _>(&mut t.ui, g, |s| s.rows().to_vec()).unwrap();
    let edited: Vec<String> = rows
        .iter()
        .filter(|r| r[2] == CellValue::Text("hello".into()))
        .map(|r| match &r[0] {
            CellValue::Text(s) => s.clone(),
            _ => String::new(),
        })
        .collect();
    assert_eq!(edited, ["row 0"], "the edit started on \"row 0\"");
}

/// A source that gives its rows no keys (the default of `GridSource`).
struct NoKeys(VecSource);

impl GridSource for NoKeys {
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
    fn set_cell(&mut self, row: usize, col: usize, value: CellValue) -> bool {
        self.0.set_cell(row, col, value)
    }
    fn sort(&mut self, sort: Option<(usize, SortOrder)>) -> bool {
        self.0.sort(sort)
    }
}

/// Without row keys the grid cannot follow the record of the edited cell.
/// A sort then closes the editor, and what the user types after it goes
/// into no row.
#[test]
fn grid_edit_ends_at_a_sort_when_the_rows_have_no_keys() {
    let mut t = Test::open(GRID);
    let g = t.by_id("grid");
    assert!(datagrid::set_source(&mut t.ui, g, Box::new(NoKeys(numbers(&[5.0, 4.0, 3.0, 2.0, 1.0])))));
    t.update();
    let at = cell_at(&mut t, g, 0, 2);
    click(&mut t, at);
    t.input(key(Key::F(2)));
    assert!(t.app.grid_editor(&t.ui).is_some(), "the editor is open on row 0");
    datagrid::set_sort(&mut t.ui, g, Some((1, SortOrder::Ascending)));
    t.update();
    assert!(t.app.grid_editor(&t.ui).is_none(), "the sort closed the editor");
    for ch in "hello".chars() {
        t.input(Input::Text(ch.to_string()));
    }
    t.input(key(Key::Enter));
    t.update();
    let edited = datagrid::source::<NoKeys, _>(&mut t.ui, g, |s| s.0.rows().iter().filter(|r| matches!(&r[2], CellValue::Text(s) if !s.is_empty())).count()).unwrap();
    assert_eq!(edited, 0, "no row got the text");
}

/// BUG: a header drag (resize or move) keeps a column position. When the
/// source is replaced by one with fewer columns while the button is down
/// (a reload that arrives meanwhile), the next pointer event indexes the
/// column order with the old position: index out of bounds.
#[test]
#[ignore = "bug: grid header drag across set_source with fewer columns panics"]
fn grid_header_drag_survives_a_new_source() {
    let (mut t, g) = grid_with(numbers(&[1.0, 2.0, 3.0]));
    let h = datagrid::header_rect(&mut t.ui, g, 2).unwrap();
    let (x, y) = (h.x + h.width / 2.0, h.y + h.height / 2.0);
    t.input(Input::PointerMove { x, y });
    t.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: NONE });
    // new data with one column
    let mut one = VecSource::new(vec![Column::text("Only").width(120.0)]);
    one.push(vec!["x".into()]);
    datagrid::set_source(&mut t.ui, g, Box::new(one));
    t.update();
    t.input(Input::PointerMove { x: x + 30.0, y });
    t.input(Input::PointerUp { x: x + 30.0, y, button: PointerButton::Primary });
    t.update();
    assert_eq!(datagrid::column_order(&mut t.ui, g), [0]);
}

/// The same with the edge of a header (a column resize).
#[test]
#[ignore = "bug: grid column resize across set_source with fewer columns panics"]
fn grid_resize_drag_survives_a_new_source() {
    let (mut t, g) = grid_with(numbers(&[1.0, 2.0, 3.0]));
    let h = datagrid::header_rect(&mut t.ui, g, 2).unwrap();
    let (x, y) = (h.x + h.width - 1.0, h.y + h.height / 2.0);
    t.input(Input::PointerMove { x, y });
    t.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: NONE });
    let mut one = VecSource::new(vec![Column::text("Only").width(120.0)]);
    one.push(vec!["x".into()]);
    datagrid::set_source(&mut t.ui, g, Box::new(one));
    t.update();
    t.input(Input::PointerMove { x: x + 30.0, y });
    t.input(Input::PointerUp { x: x + 30.0, y, button: PointerButton::Primary });
    t.update();
}

/// BUG: `move_column` says it keeps the active cell on its column, but it
/// only follows the column that moved. When another column moves past the
/// active one, the active cell stays at its position and so lands on
/// another column.
#[test]
fn grid_move_column_keeps_the_active_column() {
    let (mut t, g) = grid_with(numbers(&[1.0, 2.0, 3.0]));
    assert!(datagrid::select(&mut t.ui, g, (1, 1), (1, 1)));
    assert_eq!(datagrid::selection(&mut t.ui, g).active, Some((1, 1)));
    // column 0 goes to the end: 1, 2, 0
    assert!(datagrid::move_column(&mut t.ui, g, 0, 3));
    assert_eq!(datagrid::column_order(&mut t.ui, g), [1, 2, 0]);
    assert_eq!(datagrid::selection(&mut t.ui, g).active, Some((1, 1)), "the active cell is still in source column 1");
}

/// BUG: the template cells of a grid are pooled nodes. When a cell node
/// gets another row (the grid scrolled, sorted, or rows came and went),
/// a widget in it keeps the keyboard focus: the user put the focus on the
/// checkbox of one row, scrolls, and Space now flips the checkbox of
/// another row. (The tree-view gives the focus back to the tree in this
/// case; the grid does not.)
#[test]
fn grid_template_cell_focus_follows_the_node_not_the_row() {
    use rf_widgets::datagrid::CellTemplate;
    let mut s = VecSource::new(vec![Column::text("Name").width(120.0), Column::bool("Done").width(80.0).template(CellTemplate::new("checkbox").props("checked:value"))]);
    s.extend((0..500).map(|i| vec![format!("row {i}").into(), false.into()]));
    let (mut t, g) = grid_with(s);
    // F2 on the Done cell of row 2: the keyboard goes into its checkbox
    assert!(datagrid::select(&mut t.ui, g, (2, 1), (2, 1)));
    t.ui.focus(Some(g));
    t.input(key(Key::F(2)));
    let focused = t.ui.focused().expect("a focused node");
    assert_eq!(datagrid::cell_of(&mut t.ui, focused).map(|c| (c.1, c.2)), Some((2, 1)), "the focus is in the cell of row 2");
    // the user scrolls with the wheel (or the app scrolls the grid)
    datagrid::set_scroll(&mut t.ui, g, 0.0, 24.0 * 200.0);
    t.update();
    t.update();
    if let Some(f) = t.ui.focused()
        && let Some((_, row, _)) = datagrid::cell_of(&mut t.ui, f)
    {
        assert_eq!(row, 2, "the focus is now in the cell of row {row}: Space would flip that row");
    }
    t.input(key(Key::Char(' ')));
    t.update();
    let flipped: Vec<usize> = datagrid::source::<VecSource, _>(&mut t.ui, g, |s| s.rows().iter().enumerate().filter(|(_, r)| r[1] == CellValue::Bool(true)).map(|(i, _)| i).collect()).unwrap();
    assert!(flipped.is_empty() || flipped == [2], "Space flipped the rows {flipped:?}; the user focused row 2");
}

/// Probe: an empty grid (no rows, no columns) takes every key and click.
#[test]
fn grid_empty_takes_input() {
    for (cols, rows) in [(0usize, 0usize), (3, 0), (0, 3)] {
        let mut s = VecSource::new((0..cols).map(|i| Column::text(&format!("c{i}"))).collect());
        s.extend((0..rows).map(|_| Vec::new()));
        let (mut t, g) = grid_with(s);
        let r = t.rect_of(g);
        for at in [(r.x + 5.0, r.y + 5.0), (r.x + 60.0, r.y + 5.0), (r.x + 5.0, r.y + 40.0), (r.x + 60.0, r.y + 40.0), (r.x + 400.0, r.y + 300.0)] {
            click(&mut t, at);
            t.input(Input::Wheel { dx: 30.0, dy: -300.0 });
        }
        for k in [Key::Up, Key::Down, Key::Left, Key::Right, Key::Home, Key::End, Key::PageUp, Key::PageDown, Key::Tab, Key::Enter, Key::F(2), Key::Delete, Key::Escape, Key::Char(' '), Key::Char('a')] {
            t.input(key(k));
        }
        assert_eq!(datagrid::paste(&mut t.ui, g, "a\tb\nc\td"), 0);
        assert_eq!(datagrid::copy(&mut t.ui, g), None);
        datagrid::set_scroll(&mut t.ui, g, 1e9, 1e9);
        datagrid::scroll_to(&mut t.ui, g, 99, 99);
        datagrid::set_column_width(&mut t.ui, g, 0, -5.0);
        t.update();
        t.ui.display_list();
        let _ = datagrid::take_events(&mut t.ui, g);
    }
}

/// Probe: odd numbers for sizes and scroll positions.
#[test]
fn grid_odd_numbers() {
    let (mut t, g) = grid_with(numbers(&[1.0, 2.0, 3.0]));
    for w in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::MAX, 1e-30] {
        datagrid::set_column_width(&mut t.ui, g, 1, w);
        t.update();
        t.ui.display_list();
        datagrid::set_scroll(&mut t.ui, g, 1e12, 1e12);
        t.update();
        t.ui.display_list();
        let at = t.center_of(g);
        click(&mut t, at);
        t.input(key(Key::End));
    }
    datagrid::set_column_width(&mut t.ui, g, 1, 80.0);
    for (x, y) in [(f64::NAN, 0.0), (0.0, f64::NAN), (f64::INFINITY, f64::INFINITY), (-1e30, -1e30)] {
        datagrid::set_scroll(&mut t.ui, g, x, y);
        t.update();
        t.ui.display_list();
    }
    // a NaN scroll position must not stick
    datagrid::set_scroll(&mut t.ui, g, 0.0, 0.0);
    let s = datagrid::scroll(&mut t.ui, g);
    assert!(s.0 == 0.0 && s.1 == 0.0, "scroll {s:?}");
    let _ = GridEvent::Select;
}

// ---- slider, number-field ---------------------------------------------------------

/// Probe: a slider and a number-field with a range that is upside down, a
/// zero step and values that are not numbers.
#[test]
fn slider_and_number_odd_ranges() {
    let markup = r#"<box style="flex-direction: column; gap: 4; width: 400">
      <slider id="s1" min="10" max="0" step="0" value="5" style="width: 200; height: 20"/>
      <slider id="s2" min="0" max="0" step="0" value="0" style="width: 200; height: 20"/>
      <slider id="s3" min="0" max="1" step="-1" value="0.5" style="width: 200; height: 20"/>
      <number-field id="n1" min="10" max="0" step="0" value="5" style="width: 200; height: 24"/>
      <number-field id="n2" min="0" max="0" step="0" precision="400" value="5" style="width: 200; height: 24"/>
    </box>"#;
    let mut t = Test::open(markup);
    for id in ["s1", "s2", "s3", "n1", "n2"] {
        let node = t.by_id(id);
        let r = t.rect_of(node);
        for fx in [0.02, 0.5, 0.98] {
            let at = (r.x + r.width * fx, r.y + r.height / 2.0);
            click(&mut t, at);
        }
        t.ui.focus(Some(node));
        for k in [Key::Left, Key::Right, Key::Up, Key::Down, Key::Home, Key::End, Key::PageUp, Key::PageDown] {
            t.input(key(k));
        }
        t.input(Input::Wheel { dx: 0.0, dy: 120.0 });
    }
}
