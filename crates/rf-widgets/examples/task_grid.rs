//! A task list of 1,000,000 rows in a data grid, with a checkbox and a
//! progress-bar component in every row (template columns). It measures a
//! fling (a fast flick that slows down) and counts the cell nodes, then
//! writes a picture. Headless; the rows are computed, only edits are kept.
//!
//!   cargo run --release -p rf-widgets --example task_grid   # -> out/task-grid.png

#[path = "../../renderfi/tests/common/guide.rs"]
mod guide;

use guide::{BASE_CSS, THEME_DARK};
use renderfi::{Input, NodeId, PointerButton, Ui};
use rf_widgets::Widgets;
use rf_widgets::datagrid::{self, CellTemplate, CellValue, Column, GridSource};
use std::collections::HashMap;
use std::time::Instant;

const W: f32 = 1200.0;
const H: f32 = 800.0;
const ROWS: usize = 1_000_000;

/// The markup: a component for the progress cells, the grid, a status line.
const MARKUP: &str = r#"<box class="app" style="width: 1200; height: 800">
  <component name="task-progress" props="value:float done:bool" style="flex-direction: row; align-items: center; gap: 8">
    <style scoped>
      /* the page's rules do not reach inside a component: the bar gets its look here */
      progress { height: 6; border-radius: 3; background-color: var(--line, #3a3d44) }
      .pct { width: 36; font-size: 12; color: var(--muted, #9aa0aa) }
    </style>
    <progress value="{value}" max="100" style="flex-grow: 1"/>
    <text class="pct">{value}%</text>
  </component>
  <text class="title">1,000,000 tasks</text>
  <data-grid id="tasks" frozen-columns="1" on-change="tasks.edit" style="flex-grow: 1"/>
</box>"#;

const OWNERS: [&str; 6] = ["Ada", "Grace", "Alan", "Edsger", "Barbara", "Ken"];

/// The tasks, made from the row number. Only edited cells are kept.
pub struct Tasks {
    edits: HashMap<(usize, usize), CellValue>,
}

impl GridSource for Tasks {
    fn row_count(&self) -> usize {
        ROWS
    }
    fn column_count(&self) -> usize {
        5
    }
    fn column(&self, col: usize) -> Column {
        match col {
            0 => Column::text("Task").width(200.0),
            // a widget as the cell: its `checked` is the value of the cell
            1 => Column::bool("Done").width(60.0).template(CellTemplate::new("checkbox").props("checked:value")),
            // a component as the cell: two props, from two columns of the row
            2 => Column::number("Progress", 0).width(260.0).template(CellTemplate::new("task-progress").props("value:value done:col(1)")),
            3 => Column::text("Owner").width(120.0),
            _ => Column::number("Hours", 1).width(90.0),
        }
    }
    fn cell(&self, row: usize, col: usize) -> CellValue {
        if let Some(v) = self.edits.get(&(row, col)) {
            return v.clone();
        }
        let h = (row as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
        match col {
            0 => CellValue::Text(format!("Task {:07}", row + 1)),
            1 => h.is_multiple_of(4).into(),
            2 => CellValue::Number((h % 101) as f64),
            3 => OWNERS[(h % 6) as usize].into(),
            _ => CellValue::Number((h % 400) as f64 / 10.0),
        }
    }
    fn set_cell(&mut self, row: usize, col: usize, value: CellValue) -> bool {
        self.edits.insert((row, col), value);
        true
    }
}

/// One frame of an app: update, the widgets, the display list.
fn frame(ui: &mut Ui, w: &mut Widgets) {
    ui.update(W, H);
    if w.frame(ui) {
        ui.update(W, H);
    }
    ui.display_list();
}

fn percentile(mut v: Vec<f64>, p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f64 * p) as usize]
}

/// A fling: wheel steps every 1/60 s that slow down like the scroll
/// physics do (`renderfi::scroll::FLING_TAU`), from `speed` pixels per
/// second until 60. Returns the time of each frame (input and frame) in
/// microseconds.
fn fling(ui: &mut Ui, w: &mut Widgets, speed: f64) -> Vec<f64> {
    let dt = 1.0 / 60.0;
    let mut v = speed;
    let mut times = Vec::new();
    while v.abs() > 60.0 {
        let t0 = Instant::now();
        w.input(ui, Input::Wheel { dx: 0.0, dy: (v * dt) as f32 });
        frame(ui, w);
        times.push(t0.elapsed().as_secs_f64() * 1e6);
        v *= (-dt / renderfi::scroll::FLING_TAU).exp();
    }
    times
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
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    let mut w = Widgets::new(&mut ui).unwrap();
    let grid: NodeId = ui.find("tasks").unwrap();

    let t0 = Instant::now();
    datagrid::set_source(&mut ui, grid, Box::new(Tasks { edits: HashMap::new() }));
    frame(&mut ui, &mut w);
    println!("set the source and the first frame        {:>8.0} us", t0.elapsed().as_secs_f64() * 1e6);
    let made = datagrid::template_cells_made(&mut ui, grid);
    let before = nodes(&ui);
    println!("template cell nodes                       {made:>8}   ({before} nodes in the whole UI)");

    // flings down and back up, with the pointer over the grid
    let r = ui.layout(grid).unwrap().rect;
    let (cx, cy) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    w.input(&mut ui, Input::PointerMove { x: cx, y: cy });
    let mut times = Vec::new();
    for i in 0..20 {
        let speed = if i % 2 == 0 { 30_000.0 } else { -12_000.0 };
        times.extend(fling(&mut ui, &mut w, speed));
    }
    let frames = times.len();
    println!(
        "fling, frame (wheel + update + paint)     {:>8.0} us median, {:.0} us 95%, {:.0} us worst, {frames} frames",
        percentile(times.clone(), 0.5),
        percentile(times.clone(), 0.95),
        percentile(times, 1.0)
    );
    let row = datagrid::scroll(&mut ui, grid).1 / 24.0;
    println!("scrolled to row                           {row:>8.0}");
    println!("template cell nodes after the flings      {:>8}   ({} nodes in the whole UI)", datagrid::template_cells_made(&mut ui, grid), nodes(&ui));

    // far jumps: each frame shows other rows in every cell
    let mut jumps = Vec::new();
    for i in 0..200 {
        let t0 = Instant::now();
        datagrid::set_scroll(&mut ui, grid, 0.0, (i * 7919 % 997) as f64 * 24_000.0);
        frame(&mut ui, &mut w);
        jumps.push(t0.elapsed().as_secs_f64() * 1e6);
    }
    println!("jump to another part, frame               {:>8.0} us median", percentile(jumps, 0.5));
    let mut idle = Vec::new();
    for _ in 0..200 {
        let t0 = Instant::now();
        frame(&mut ui, &mut w);
        idle.push(t0.elapsed().as_secs_f64() * 1e6);
    }
    println!("nothing changed, frame                    {:>8.2} us", percentile(idle, 0.5));
    println!("template cell nodes at the end            {:>8}", datagrid::template_cells_made(&mut ui, grid));

    // a click on a checkbox writes the source
    datagrid::scroll_to(&mut ui, grid, 500_003, 0);
    frame(&mut ui, &mut w);
    let check = datagrid::cell_node(&mut ui, grid, 500_003, 1).unwrap();
    let was = datagrid::source::<Tasks, _>(&mut ui, grid, |s| s.cell(500_003, 1)).unwrap();
    let r = ui.layout(check).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let t0 = Instant::now();
    w.input(&mut ui, Input::PointerMove { x, y });
    w.input(&mut ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Default::default() });
    w.input(&mut ui, Input::PointerUp { x, y, button: PointerButton::Primary });
    frame(&mut ui, &mut w);
    println!("click a checkbox in a cell (input + frame){:>8.0} us", t0.elapsed().as_secs_f64() * 1e6);
    let done = datagrid::source::<Tasks, _>(&mut ui, grid, |s| s.cell(500_003, 1)).unwrap();
    println!("row 500,004 done: was {was:?}, is {done:?}");

    ui.render_to_image("out/task-grid.png", &renderfi::ImageOptions::new(W as u32, H as u32)).unwrap();

    // the same flings with the grid's own paint in every column, to compare
    datagrid::set_column_template(&mut ui, grid, 1, None);
    datagrid::set_column_template(&mut ui, grid, 2, None);
    frame(&mut ui, &mut w);
    let mut plain = Vec::new();
    for i in 0..20 {
        plain.extend(fling(&mut ui, &mut w, if i % 2 == 0 { 30_000.0 } else { -12_000.0 }));
    }
    println!("the same flings without template columns  {:>8.0} us median, {:.0} us 95%", percentile(plain.clone(), 0.5), percentile(plain, 0.95));
    for warning in ui.take_warnings() {
        eprintln!("{warning}");
    }
    println!("out/task-grid.png");
}
