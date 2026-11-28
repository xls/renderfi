//! Bug hunt: a fixed-seed fuzzer for the data-grid. Random row inserts and
//! removes, sorts, groups, keys, clicks, drags, edits, pastes, column
//! moves and resizes, scrolling and window sizes, with a frame and a paint
//! after each. It checks: no panic; the selection names only cells that
//! exist; the scroll position is a number in range; the pooled template
//! cells show the values the source has now (and the same as a freshly
//! built grid); a typed edit lands in the row it started on.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, Value, atoms};
use rf_util::Rng;
use rf_widgets::datagrid::{self, CellTemplate, CellValue, Column, GridSource, Group, SortOrder};
use std::cmp::Ordering;

const MARKUP: &str = r#"<box style="flex-direction: column; width: 800; height: 600">
  <data-grid id="grid" row-height="24" frozen-columns="1" footer on-change="edit" on-select="select" on-sort="sort" on-clipboard="clip" on-column="column" on-toggle="toggle" style="flex-grow: 1"/>
  <input id="other" style="height: 24"/>
</box>"#;

const NAME: usize = 0;
const DONE: usize = 2;
const KIND: usize = 3;
const NOTE: usize = 6;
const COLS: usize = 7;

/// A table the test can change under the grid: rows come and go.
#[derive(Clone)]
struct Table {
    rows: Vec<Vec<CellValue>>,
    grouped: bool,
    next: usize,
}

fn rank(v: &CellValue) -> u8 {
    match v {
        CellValue::Number(_) => 0,
        CellValue::Bool(_) => 1,
        CellValue::Text(_) => 2,
        CellValue::Color(_) => 3,
        CellValue::Empty => 4,
    }
}

fn compare(a: &CellValue, b: &CellValue) -> Ordering {
    match (a, b) {
        (CellValue::Number(x), CellValue::Number(y)) => x.total_cmp(y),
        (CellValue::Text(x), CellValue::Text(y)) => x.cmp(y),
        (CellValue::Bool(x), CellValue::Bool(y)) => x.cmp(y),
        (CellValue::Color(x), CellValue::Color(y)) => x.cmp(y),
        _ => rank(a).cmp(&rank(b)),
    }
}

impl Table {
    fn new(rows: usize) -> Table {
        let mut t = Table { rows: Vec::new(), grouped: false, next: 0 };
        for _ in 0..rows {
            let r = t.make();
            t.rows.push(r);
        }
        t
    }

    fn make(&mut self) -> Vec<CellValue> {
        let i = self.next;
        self.next += 1;
        vec![
            format!("r{i}").into(),
            CellValue::Number(((i * 7) % 10) as f64),
            i.is_multiple_of(3).into(),
            ["bolt", "nut", "gear"][i % 3].into(),
            CellValue::Color(0xFF00_0000 | (i as u32 * 0x10_2030)),
            CellValue::Number(i as f64 * 1.5),
            "".into(),
        ]
    }

    fn arrange(&mut self) {
        if self.grouped {
            self.rows.sort_by(|a, b| compare(&a[KIND], &b[KIND]));
        }
    }
}

impl GridSource for Table {
    fn row_count(&self) -> usize {
        self.rows.len()
    }
    fn column_count(&self) -> usize {
        COLS
    }
    fn column(&self, col: usize) -> Column {
        match col {
            0 => Column::text("Name").width(90.0).read_only(),
            1 => Column::number("Qty", 0).width(70.0).aggregate(datagrid::Aggregate::Sum),
            2 => Column::bool("Done").width(60.0).template(CellTemplate::new("checkbox").props("checked:value")),
            3 => Column::choice("Kind", &["bolt", "nut", "gear"]).width(90.0),
            4 => Column::color("Color").width(100.0),
            5 => Column::number("Price", 2).width(100.0).prefix("$").thousands().aggregate(datagrid::Aggregate::Average),
            _ => Column::text("Note").width(300.0),
        }
    }
    fn cell(&self, row: usize, col: usize) -> CellValue {
        self.rows[row][col].clone()
    }
    fn set_cell(&mut self, row: usize, col: usize, value: CellValue) -> bool {
        self.rows[row][col] = value;
        true
    }
    fn sort(&mut self, sort: Option<(usize, SortOrder)>) -> bool {
        match sort {
            Some((col, order)) => self.rows.sort_by(|a, b| if order == SortOrder::Ascending { compare(&a[col], &b[col]) } else { compare(&b[col], &a[col]) }),
            None => self.rows.sort_by(|a, b| compare(&a[NAME], &b[NAME])),
        }
        self.arrange();
        true
    }
    fn groups(&self) -> Vec<Group> {
        let mut out = Vec::new();
        if !self.grouped {
            return out;
        }
        let mut start = 0;
        for i in 1..=self.rows.len() {
            if i == self.rows.len() || self.rows[i][KIND] != self.rows[start][KIND] {
                out.push(Group { title: format!("{:?}", self.rows[start][KIND]), rows: start..i });
                start = i;
            }
        }
        out
    }
}

fn mods(shift: bool, ctrl: bool) -> Modifiers {
    Modifiers { shift, ctrl, alt: false, logo: false }
}

struct Fuzz {
    t: Test,
    g: NodeId,
    rng: Rng,
    log: Vec<String>,
    edits: usize,
}

fn open(table: Table) -> (Test, NodeId) {
    let mut t = Test::open(MARKUP);
    let g = t.by_id("grid");
    assert!(datagrid::set_source(&mut t.ui, g, Box::new(table)));
    t.update();
    (t, g)
}

/// What a template cell shows (see the tree fuzzer).
fn signature(t: &Test, node: NodeId, out: &mut String) {
    let ctx = t.ui.context();
    let Some(n) = ctx.node(node) else {
        out.push_str("(dead)");
        return;
    };
    if n.get_set(atoms::DISPLAY) == Some(&Value::Atom(atoms::NONE)) {
        return;
    }
    let ty = ctx.registry().get(n.ty).and_then(|t| ctx.atom_name(t.name)).map(|s| s.to_string()).unwrap_or_default();
    out.push('<');
    out.push_str(&ty);
    for (a, v) in &n.props {
        let name = ctx.atom_name(*a).map(|s| s.to_string()).unwrap_or_default();
        if name == "class" {
            let mut classes: Vec<&str> = v.as_str().unwrap_or("").split_whitespace().collect();
            classes.sort_unstable();
            out.push_str(&format!(" class={classes:?}"));
        } else {
            out.push_str(&format!(" {name}={v:?}"));
        }
    }
    out.push('>');
    for &c in &n.children {
        signature(t, c, out);
    }
    out.push_str("</>");
}

impl Fuzz {
    fn new(seed: u64) -> Fuzz {
        let (t, g) = open(Table::new(40));
        Fuzz { t, g, rng: Rng::new(seed), log: Vec::new(), edits: 0 }
    }

    fn note(&mut self, s: String) {
        self.log.push(s);
        if self.log.len() > 40 {
            self.log.remove(0);
        }
    }

    fn fail(&self, what: String) -> ! {
        panic!("{what}\nthe last steps:\n  {}", self.log.join("\n  "));
    }

    fn table(&mut self) -> Table {
        datagrid::source::<Table, _>(&mut self.t.ui, self.g, |s| s.clone()).unwrap()
    }

    fn rows(&mut self) -> usize {
        datagrid::source::<Table, _>(&mut self.t.ui, self.g, |s| s.rows.len()).unwrap()
    }

    fn change(&mut self, f: impl FnOnce(&mut Table)) {
        datagrid::source_mut::<Table, _>(&mut self.t.ui, self.g, f).unwrap();
        self.t.update();
    }

    fn send(&mut self, e: Input) {
        self.t.send(e);
    }

    fn key(&mut self, key: Key, m: Modifiers) {
        self.send(Input::Key { key, pressed: true, mods: m });
    }

    /// The editor, a popup or a drag may be open: end them.
    fn calm(&mut self) {
        self.key(Key::Escape, mods(false, false));
        self.key(Key::Escape, mods(false, false));
        self.t.ui.focus(Some(self.g));
        self.t.update();
    }

    /// The middle of a random cell that is on screen (source row and column).
    fn cell_point(&mut self) -> Option<(usize, usize, f32, f32)> {
        let rows = self.rows();
        if rows == 0 {
            return None;
        }
        let view = self.t.rect_of(self.g);
        for _ in 0..12 {
            let (r, c) = (self.rng.below(rows), self.rng.below(COLS));
            if let Some(rect) = datagrid::cell_rect(&mut self.t.ui, self.g, r, c) {
                let (x, y) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
                if x > view.x + 40.0 && x < view.x + view.width - 14.0 && y > view.y + 30.0 && y < view.y + view.height - 44.0 {
                    return Some((r, c, x, y));
                }
            }
        }
        None
    }

    fn click_at(&mut self, x: f32, y: f32, m: Modifiers) {
        self.t.hold(m);
        self.send(Input::PointerMove { x, y });
        self.send(Input::PointerDown { x, y, button: PointerButton::Primary, mods: m });
        self.send(Input::PointerUp { x, y, button: PointerButton::Primary });
        self.t.hold(Modifiers::default());
    }

    fn step(&mut self) {
        let g = self.g;
        let op = self.rng.below(36);
        match op {
            0 | 1 => {
                let n = 1 + self.rng.below(5);
                let rows = self.rows();
                let at = self.rng.below(rows + 1);
                self.note(format!("insert {n} rows at {at}"));
                self.calm();
                self.change(|t| {
                    for k in 0..n {
                        let r = t.make();
                        t.rows.insert(at + k, r);
                    }
                    t.arrange();
                });
            }
            2 | 3 => {
                let rows = self.rows();
                if rows > 0 {
                    let from = self.rng.below(rows);
                    let n = 1 + self.rng.below(8.min(rows - from));
                    self.note(format!("remove rows {from}..{}", from + n));
                    self.calm();
                    self.change(|t| {
                        t.rows.drain(from..from + n);
                    });
                }
            }
            4 => {
                let keep = *self.rng.pick(&[0usize, 0, 1, 3]);
                self.note(format!("keep only {keep} rows"));
                self.calm();
                self.change(|t| t.rows.truncate(keep));
            }
            5 => {
                let sort = if self.rng.one_in(4) { None } else { Some((self.rng.below(COLS), if self.rng.one_in(2) { SortOrder::Ascending } else { SortOrder::Descending })) };
                self.note(format!("sort {sort:?}"));
                self.calm();
                datagrid::set_sort(&mut self.t.ui, g, sort);
                self.t.update();
            }
            6 => {
                self.note("groups on or off".into());
                self.calm();
                self.change(|t| {
                    t.grouped = !t.grouped;
                    t.arrange();
                });
            }
            7 => {
                let (group, on) = (self.rng.below(4), self.rng.one_in(2));
                self.note(format!("group {group} collapsed = {on}"));
                self.calm();
                datagrid::set_group_collapsed(&mut self.t.ui, g, group, on);
                self.t.update();
            }
            8..=14 => {
                let key = self
                    .rng
                    .pick(&[Key::Up, Key::Down, Key::Left, Key::Right, Key::Home, Key::End, Key::PageUp, Key::PageDown, Key::Tab, Key::Enter, Key::Char(' '), Key::Delete, Key::Backspace, Key::Escape])
                    .clone();
                let m = mods(self.rng.one_in(3), self.rng.one_in(5));
                self.note(format!("key {key:?} {m:?}"));
                self.t.ui.focus(Some(g));
                self.key(key, m);
            }
            15..=17 => {
                if let Some((r, c, x, y)) = self.cell_point() {
                    let m = mods(self.rng.one_in(4), self.rng.one_in(4));
                    self.note(format!("click cell {r},{c} {m:?}"));
                    self.click_at(x, y, m);
                }
            }
            18 => {
                // a header, a row header, the corner, a group row, the footer
                let view = self.t.rect_of(g);
                let (x, y) = *self.rng.pick(&[(10.0, 10.0), (100.0, 10.0), (300.0, 10.0), (700.0, 10.0), (10.0, 60.0), (10.0, 300.0), (400.0, 40.0), (400.0, 560.0), (780.0, 300.0), (400.0, 548.0)]);
                let m = mods(self.rng.one_in(4), self.rng.one_in(4));
                self.note(format!("click at {x},{y} {m:?}"));
                self.calm();
                self.click_at(view.x + x, view.y + y, m);
            }
            19 => {
                // drag over cells; sometimes rows go away meanwhile
                if let (Some((_, _, x0, y0)), Some((_, _, x1, y1))) = (self.cell_point(), self.cell_point()) {
                    self.note(format!("drag cells {x0},{y0} to {x1},{y1}"));
                    self.calm();
                    self.send(Input::PointerMove { x: x0, y: y0 });
                    self.send(Input::PointerDown { x: x0, y: y0, button: PointerButton::Primary, mods: mods(false, false) });
                    self.send(Input::PointerMove { x: (x0 + x1) / 2.0, y: (y0 + y1) / 2.0 });
                    if self.rng.one_in(3) {
                        let keep = self.rng.below(3);
                        self.note(format!("  (only {keep} rows are left during the drag)"));
                        self.change(|t| t.rows.truncate(keep));
                    }
                    let far = *self.rng.pick(&[0.0, 0.0, 900.0, -900.0]);
                    self.send(Input::PointerMove { x: x1 + far, y: y1 + far });
                    self.send(Input::PointerUp { x: x1 + far, y: y1 + far, button: PointerButton::Primary });
                }
            }
            20 => {
                // drag a header (move) or its edge (resize)
                let col = self.rng.below(COLS);
                if let Some(h) = datagrid::header_rect(&mut self.t.ui, g, col) {
                    let edge = self.rng.one_in(2);
                    let x0 = if edge { h.x + h.width - 1.0 } else { h.x + h.width / 2.0 };
                    let y0 = h.y + h.height / 2.0;
                    let dx = *self.rng.pick(&[-2000.0, -150.0, -30.0, 30.0, 150.0, 2000.0]);
                    self.note(format!("drag header {col} edge={edge} by {dx}"));
                    self.calm();
                    self.send(Input::PointerMove { x: x0, y: y0 });
                    self.send(Input::PointerDown { x: x0, y: y0, button: PointerButton::Primary, mods: mods(false, false) });
                    self.send(Input::PointerMove { x: x0 + dx / 2.0, y: y0 });
                    self.send(Input::PointerMove { x: x0 + dx, y: y0 });
                    self.send(Input::PointerUp { x: x0 + dx, y: y0, button: PointerButton::Primary });
                }
            }
            21 | 22 => {
                let (dx, dy) = *self.rng.pick(&[(0.0, -400.0), (0.0, -48.0), (0.0, 48.0), (0.0, 400.0), (-200.0, 0.0), (200.0, 0.0), (0.0, -1e7), (0.0, 1e7)]);
                self.note(format!("wheel {dx},{dy}"));
                let at = self.t.center_of(g);
                self.send(Input::PointerMove { x: at.0, y: at.1 });
                self.send(Input::Wheel { dx, dy });
            }
            23 => {
                let (h, w) = (1 + self.rng.below(80), 1 + self.rng.below(12));
                self.note(format!("paste {h} x {w}"));
                self.calm();
                let text: String = (0..h).map(|i| (0..w).map(|j| if j % 3 == 0 { format!("p{i}") } else { format!("{}", i + j) }).collect::<Vec<_>>().join("\t") + "\n").collect();
                datagrid::paste(&mut self.t.ui, g, &text);
                self.t.update();
            }
            24 => {
                self.note("copy".into());
                let _ = datagrid::copy(&mut self.t.ui, g);
            }
            25 => {
                let (from, to) = (self.rng.below(COLS + 2), self.rng.below(COLS + 2));
                self.note(format!("move_column {from} {to}"));
                self.calm();
                datagrid::move_column(&mut self.t.ui, g, from, to);
                self.t.update();
            }
            26 => {
                let (col, w) = (self.rng.below(COLS + 1), *self.rng.pick(&[-10.0, 0.0, 1.0, 40.0, 120.0, 900.0, 5000.0]));
                self.note(format!("set_column_width {col} {w}"));
                datagrid::set_column_width(&mut self.t.ui, g, col, w);
                self.t.update();
            }
            27 => {
                let rows = self.rows();
                let (x, y) = (*self.rng.pick(&[0.0, 50.0, 1e9, -5.0]), *self.rng.pick(&[0.0, 100.0, 1e9, -5.0]));
                self.note(format!("set_scroll {x},{y}; scroll_to"));
                datagrid::set_scroll(&mut self.t.ui, g, x, y);
                self.t.update();
                if self.rng.one_in(2) {
                    datagrid::scroll_to(&mut self.t.ui, g, self.rng.below(rows + 3), self.rng.below(COLS + 2));
                    self.t.update();
                }
            }
            28 | 29 => self.edit(),
            30 => {
                let n = self.rng.below(9) as i64;
                self.note(format!("frozen-columns = {n}"));
                self.t.ui.set(g, "frozen-columns", n).unwrap();
                self.t.update();
            }
            31 => {
                let (w, h) = *self.rng.pick(&[(800.0, 600.0), (300.0, 200.0), (60.0, 60.0), (1200.0, 30.0), (20.0, 500.0), (800.0, 600.0)]);
                self.note(format!("window {w} x {h}"));
                self.t.set_size(w, h);
            }
            32 => {
                let rows = self.rows();
                let a = (self.rng.below(rows + 2), self.rng.below(COLS + 1));
                let b = (self.rng.below(rows + 2), self.rng.below(COLS + 1));
                self.note(format!("select {a:?} {b:?}"));
                self.calm();
                datagrid::select(&mut self.t.ui, g, a, b);
                self.t.update();
            }
            33 => {
                // a double click opens the editor of the cell (a list, a picker, a field)
                if let Some((r, c, x, y)) = self.cell_point() {
                    self.note(format!("double click cell {r},{c}"));
                    self.calm();
                    self.click_at(x, y, mods(false, false));
                    self.click_at(x, y, mods(false, false));
                    self.t.update();
                    let then = self.rng.below(4);
                    match then {
                        0 => self.key(Key::Down, mods(false, false)),
                        1 => self.key(Key::Enter, mods(false, false)),
                        2 => {
                            let at = self.t.at("other");
                            self.click_at(at.0, at.1, mods(false, false));
                        }
                        _ => {}
                    }
                    self.calm();
                }
            }
            34 => {
                self.note("ctrl+a".into());
                self.t.ui.focus(Some(g));
                self.key(Key::Char('a'), mods(false, true));
            }
            _ => {
                self.note("time passes".into());
                self.t.advance(0.3);
            }
        }
    }

    /// F2 (or typing) on the Note column, text, Enter: the text must be in
    /// the row the edit started on.
    fn edit(&mut self) {
        let rows = self.rows();
        if rows == 0 {
            return;
        }
        self.calm();
        let row = self.rng.below(rows);
        if !datagrid::select(&mut self.t.ui, self.g, (row, NOTE), (row, NOTE)) {
            return;
        }
        self.t.update();
        let name = self.table().rows[row][NAME].clone();
        self.edits += 1;
        let text = format!("e{}", self.edits);
        self.note(format!("edit the note of row {row} ({name:?}) to {text}"));
        self.t.ui.focus(Some(self.g));
        self.key(Key::F(2), mods(false, false));
        if self.t.app.grid_editor(&self.t.ui).is_none() {
            self.fail("F2 on a text cell opened no editor".into());
        }
        // all text is selected: typing replaces it
        for ch in text.chars() {
            self.send(Input::Text(ch.to_string()));
        }
        let end = self.rng.pick(&[Key::Enter, Key::Tab]).clone();
        self.key(end, mods(false, false));
        self.t.update();
        let table = self.table();
        let with: Vec<&CellValue> = table.rows.iter().filter(|r| r[NOTE] == CellValue::Text(text.clone())).map(|r| &r[NAME]).collect();
        if with != [&name] {
            self.fail(format!("the edit {text} of {name:?} is in the rows {with:?}"));
        }
    }

    fn check(&mut self) {
        let g = self.g;
        self.t.ui.display_list();
        let rows = self.rows();
        let sel = datagrid::selection(&mut self.t.ui, g);
        if let Some((r, c)) = sel.active
            && (r >= rows || c >= COLS)
        {
            self.fail(format!("the active cell {r},{c} does not exist ({rows} rows)"));
        }
        for b in &sel.ranges {
            if b.row0 >= rows || b.row1 >= rows || b.col0 >= COLS || b.col1 >= COLS {
                self.fail(format!("the selection {b:?} names cells that do not exist ({rows} rows)"));
            }
        }
        let (sx, sy) = datagrid::scroll(&mut self.t.ui, g);
        if !(sx.is_finite() && sy.is_finite() && sx >= 0.0 && sy >= 0.0) {
            self.fail(format!("scroll {sx},{sy}"));
        }
        let shown = datagrid::shown_rows(&mut self.t.ui, g);
        if sy > (shown as f64 * 24.0).max(0.0) {
            self.fail(format!("scrolled to {sy}, past the {shown} shown rows"));
        }
        // the pooled template cells show what the source has now
        let table = self.table();
        for r in 0..rows {
            if let Some(node) = datagrid::cell_node(&mut self.t.ui, g, r, DONE) {
                let shows = self.t.ui.get(node, "checked").unwrap();
                let want = match table.rows[r][DONE] {
                    CellValue::Bool(b) => Value::Bool(b),
                    _ => Value::Bool(false),
                };
                if shows != want {
                    self.fail(format!("the template cell of row {r} ({:?}) shows checked={shows:?}, the source has {:?}", table.rows[r][NAME], table.rows[r][DONE]));
                }
            }
        }
        let _ = datagrid::take_events(&mut self.t.ui, g);
    }

    /// Pooled against fresh: a new grid with the same table and scroll position.
    fn differential(&mut self) {
        self.calm();
        self.t.set_size(800.0, 600.0);
        self.check();
        let g = self.g;
        let table = self.table();
        let rows = table.rows.len();
        let (sx, sy) = datagrid::scroll(&mut self.t.ui, g);
        let (mut f, fg) = open(table);
        datagrid::set_scroll(&mut f.ui, fg, sx, sy);
        f.update();
        f.update();
        for r in 0..rows {
            let (Some(a), Some(b)) = (datagrid::cell_node(&mut self.t.ui, g, r, DONE), datagrid::cell_node(&mut f.ui, fg, r, DONE)) else { continue };
            let (mut sa, mut sb) = (String::new(), String::new());
            signature(&self.t, a, &mut sa);
            signature(&f, b, &mut sb);
            if sa != sb {
                self.fail(format!("the template cell of row {r} differs:\n  pooled {sa}\n  fresh  {sb}"));
            }
        }
    }
}

fn run(seed: u64, steps: usize) {
    let mut f = Fuzz::new(seed);
    f.check();
    for n in 0..steps {
        f.step();
        f.check();
        if n % 30 == 29 {
            f.differential();
        }
    }
    f.differential();
}

/// Run seeds one by one and list the ones that fail.
fn sweep(seeds: std::ops::Range<u64>, steps: usize) {
    let mut failed = Vec::new();
    for seed in seeds {
        let r = std::panic::catch_unwind(|| run(seed, steps));
        if let Err(e) = r {
            let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            failed.push(format!("seed {seed}: {}", msg.lines().take(8).collect::<Vec<_>>().join("\n    ")));
        }
    }
    assert!(failed.is_empty(), "{} seeds fail:\n{}", failed.len(), failed.join("\n"));
}

#[test]
fn fuzz_grid() {
    sweep(1..25, 400);
}
