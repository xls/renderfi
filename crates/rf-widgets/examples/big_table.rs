//! A data grid with 1,000,000 rows and 200 columns: how long scrolling,
//! selecting and editing take. Headless; the cells are computed, nothing is
//! stored.
//!
//!   cargo run --release -p rf-widgets --example big_table   # -> out/big-table.png

#[path = "../../renderfi/tests/common/guide.rs"]
mod guide;

use guide::{BASE_CSS, THEME_DARK};
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, Ui};
use rf_widgets::Widgets;
use rf_widgets::datagrid::{self, Aggregate, CellValue, Column, GridSource};
use std::collections::HashMap;
use std::time::Instant;

const W: f32 = 1600.0;
const H: f32 = 1000.0;
const ROWS: usize = 1_000_000;
const COLS: usize = 200;

/// Cells made from the row and column numbers. Only edited cells are kept.
struct Big {
    edits: HashMap<(usize, usize), CellValue>,
}

const CITIES: [&str; 8] = ["Oslo", "Lima", "Kyoto", "Accra", "Quito", "Turin", "Perth", "Hanoi"];

impl GridSource for Big {
    fn row_count(&self) -> usize {
        ROWS
    }
    fn column_count(&self) -> usize {
        COLS
    }
    fn column(&self, col: usize) -> Column {
        match col {
            0 => Column::text("Id").width(110.0).read_only(),
            1 => Column::text("City").width(100.0),
            2 => Column::bool("Ok").width(50.0),
            c if c % 3 == 0 => Column::number(&format!("Total {c}"), 2).width(130.0).thousands().aggregate(Aggregate::Sum),
            c => Column::number(&format!("Value {c}"), 0).width(90.0),
        }
    }
    fn cell(&self, row: usize, col: usize) -> CellValue {
        if let Some(v) = self.edits.get(&(row, col)) {
            return v.clone();
        }
        // a cheap hash of the place
        let h = (row as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add((col as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)) >> 20;
        match col {
            0 => CellValue::Text(format!("R-{:07}", row + 1)),
            1 => CITIES[(h % 8) as usize].into(),
            2 => (!h.is_multiple_of(3)).into(),
            c if c % 3 == 0 => CellValue::Number((h % 10_000_000) as f64 / 100.0),
            _ => CellValue::Number((h % 100_000) as f64),
        }
    }
    fn set_cell(&mut self, row: usize, col: usize, value: CellValue) -> bool {
        self.edits.insert((row, col), value);
        true
    }
    fn aggregate(&self, _col: usize, _kind: Aggregate) -> Option<f64> {
        Some(49_999_995_000.0) // a remote table would know its totals
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// One frame of an app: update, the widgets, the display list.
fn frame(ui: &mut Ui, w: &mut Widgets) {
    ui.update(W, H);
    if w.frame(ui) {
        ui.update(W, H);
    }
    ui.display_list();
}

/// The median time in microseconds of `step` plus the frame after it.
fn time(ui: &mut Ui, w: &mut Widgets, n: usize, mut step: impl FnMut(&mut Ui, &mut Widgets, usize)) -> f64 {
    let mut v = Vec::with_capacity(n);
    for i in 0..n {
        let t0 = Instant::now();
        step(ui, w, i);
        frame(ui, w);
        v.push(t0.elapsed().as_secs_f64() * 1e6);
    }
    median(v)
}

fn key(ui: &mut Ui, w: &mut Widgets, key: Key) {
    w.input(ui, Input::Key { key: key.clone(), pressed: true, mods: Modifiers::default() });
    w.input(ui, Input::Key { key, pressed: false, mods: Modifiers::default() });
}

fn nodes(ui: &Ui) -> usize {
    ui.context().tree().iter().count()
}

fn main() {
    std::fs::create_dir_all("out").unwrap();
    let mut ui = Ui::with_threads(0);
    rf_widgets::register(&mut ui).unwrap();
    ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
    ui.set_stylesheet("theme", THEME_DARK).unwrap();
    ui.set_stylesheet("base", BASE_CSS).unwrap();
    ui.set_time(0.0);
    let root = ui
        .load_markup(
            r#"<box class="app" style="width: 1600; height: 1000">
                 <text class="title">1,000,000 rows x 200 columns</text>
                 <data-grid id="grid" frozen-columns="2" footer style="flex-grow: 1"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let mut w = Widgets::new(&mut ui).unwrap();
    let grid: NodeId = ui.find("grid").unwrap();

    let t0 = Instant::now();
    datagrid::set_source(&mut ui, grid, Box::new(Big { edits: HashMap::new() }));
    frame(&mut ui, &mut w);
    println!("set the source and the first frame        {:>8.0} us", t0.elapsed().as_secs_f64() * 1e6);
    let before = nodes(&ui);
    println!("nodes in the whole UI                     {before:>8}");

    // scrolling: a new part of the table every frame
    let down = time(&mut ui, &mut w, 200, |ui, _, i| datagrid::set_scroll(ui, grid, 0.0, i as f64 * 4321.0));
    println!("scroll down, frame (update + paint)       {down:>8.0} us   {} commands", ui.native_stats(grid).unwrap().commands);
    let side = time(&mut ui, &mut w, 200, |ui, _, i| datagrid::set_scroll(ui, grid, i as f64 * 77.0, 12_000_000.0));
    println!("scroll sideways, frame                    {side:>8.0} us   {} commands", ui.native_stats(grid).unwrap().commands);
    let r = ui.layout(grid).unwrap().rect;
    let (cx, cy) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    w.input(&mut ui, Input::PointerMove { x: cx, y: cy });
    let wheel = time(&mut ui, &mut w, 200, |ui, w, _| {
        w.input(ui, Input::Wheel { dx: 0.0, dy: 120.0 });
    });
    println!("one wheel step (input + frame)            {wheel:>8.0} us");
    let idle = time(&mut ui, &mut w, 200, |_, _, _| {});
    println!("nothing changed, frame                    {idle:>8.2} us");

    // selecting: a click, then arrow keys, then a block with shift
    let mods = Modifiers::default();
    w.input(&mut ui, Input::PointerDown { x: cx, y: cy, button: PointerButton::Primary, mods });
    w.input(&mut ui, Input::PointerUp { x: cx, y: cy, button: PointerButton::Primary });
    let select = time(&mut ui, &mut w, 200, |ui, w, i| key(ui, w, if i % 2 == 0 { Key::Down } else { Key::Right }));
    println!("move the active cell (key + frame)        {select:>8.0} us");
    let shift = Modifiers { shift: true, ..Default::default() };
    let extend = time(&mut ui, &mut w, 100, |ui, w, _| {
        w.input(ui, Input::Key { key: Key::Down, pressed: true, mods: shift });
    });
    println!("extend the selection (key + frame)        {extend:>8.0} us");
    let jump = time(&mut ui, &mut w, 50, |ui, w, i| {
        let ctrl = Modifiers { ctrl: true, ..Default::default() };
        w.input(ui, Input::Key { key: if i % 2 == 0 { Key::End } else { Key::Home }, pressed: true, mods: ctrl });
    });
    println!("Ctrl+End / Ctrl+Home (key + frame)        {jump:>8.0} us");

    // editing: type a digit (the editor opens), Enter (it closes, the cell changes)
    datagrid::select(&mut ui, grid, (500_000, 5), (500_000, 5));
    frame(&mut ui, &mut w);
    let mut open = Vec::new();
    let mut close = Vec::new();
    let mut most = before;
    for _ in 0..100 {
        let t0 = Instant::now();
        w.input(&mut ui, Input::Text("7".into()));
        frame(&mut ui, &mut w);
        open.push(t0.elapsed().as_secs_f64() * 1e6);
        most = most.max(nodes(&ui));
        let t0 = Instant::now();
        key(&mut ui, &mut w, Key::Enter);
        frame(&mut ui, &mut w);
        close.push(t0.elapsed().as_secs_f64() * 1e6);
    }
    println!("start an edit (type + frame)              {:>8.0} us", median(open));
    println!("commit an edit (Enter + frame)            {:>8.0} us", median(close));
    println!("nodes while editing                       {most:>8}   (+{} for the editor)", most - before);
    let paste = "1\t2\t3\n4\t5\t6\n".repeat(50);
    let t0 = Instant::now();
    let changed = datagrid::paste(&mut ui, grid, &paste);
    frame(&mut ui, &mut w);
    println!("paste 100 x 3 cells as TSV                {:>8.0} us   {changed} cells", t0.elapsed().as_secs_f64() * 1e6);
    let t0 = Instant::now();
    let text = datagrid::copy(&mut ui, grid).unwrap();
    println!("copy them as TSV                          {:>8.0} us   {} bytes", t0.elapsed().as_secs_f64() * 1e6, text.len());

    // the picture: somewhere in the middle, a block selected
    datagrid::set_scroll(&mut ui, grid, 400.0, 499_970.0 * 24.0);
    datagrid::select(&mut ui, grid, (499_990, 8), (499_996, 11));
    ui.focus(Some(grid));
    frame(&mut ui, &mut w);
    ui.render_to_image("out/big-table.png", &renderfi::ImageOptions::new(W as u32, H as u32)).unwrap();
    for warning in ui.take_warnings() {
        eprintln!("{warning}");
    }
    println!("out/big-table.png");
}
