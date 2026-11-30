//! What memory accounting costs: nothing measurable while nobody looks,
//! a little per frame once someone looks, and a report when asked.
//!
//!   cargo run --release -p renderfi --example memory_cost
//!
//! - The off path: what every frame runs while no one has asked for memory
//!   numbers (`rf_util::mem::watched` is false): one relaxed load in each
//!   renderer, one branch in `Ui::update`.
//! - Frames of a UI with 2000 text rows, a small change in each, with the
//!   CPU renderer: before anyone looks at memory, and after (the renderers
//!   then set their gauges once per frame).
//! - `Ui::memory_usage` and `Ui::memory_snapshot` for 2000 and 20000 rows.

use renderfi::Ui;
use renderfi::mem::{Counter, Gauge, Usage, watched};
use std::hint::black_box;
use rf_util::time::Instant;

/// The best of a few runs of `n` calls, in ns per call.
fn per_call(n: u64, mut f: impl FnMut(u64)) -> f64 {
    (0..7)
        .map(|_| {
            let t = Instant::now();
            for i in 0..n {
                f(i);
            }
            t.elapsed().as_nanos() as f64 / n as f64
        })
        .fold(f64::MAX, f64::min)
}

fn ui_with(rows: usize) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", ".row { height: 16; flex-direction: row; gap: 4 } .on { color: #ff8800 }").unwrap();
    let root = ui.add(None, "box", "flex-direction: column; width: 800; height: 600; overflow: hidden").unwrap();
    ui.set_root(root).unwrap();
    for i in 0..rows {
        let row = ui.add(Some(root), "box", "").unwrap();
        ui.add_class(row, "row").unwrap();
        let text = ui.add(Some(row), "text", "").unwrap();
        ui.set(text, "text", format!("row {i}: some words to shape")).unwrap();
    }
    ui
}

/// Frames with one class change each, rendered by the CPU renderer: the
/// median frame in microseconds.
fn frames(ui: &mut Ui, surface: &mut renderfi::Surface, n: usize) -> f64 {
    let root = ui.context().root().unwrap();
    let first = ui.context().node(root).unwrap().children[0];
    let mut times: Vec<f64> = (0..n)
        .map(|i| {
            let t = Instant::now();
            ui.set_class(first, "on", i % 2 == 0).unwrap();
            ui.render_into(surface, 1.0);
            t.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[n / 2]
}

fn main() {
    println!("the off path (per call):");
    let empty = per_call(100_000_000, |i| {
        black_box(i);
    });
    let check = per_call(100_000_000, |i| {
        black_box(watched() as u64 + i);
    });
    println!("  empty loop:                   {empty:6.2} ns");
    println!("  watched() check:              {check:6.2} ns  (+{:.2} ns)", check - empty);
    static C: Counter = Counter::new("bench/counter");
    let change = per_call(100_000_000, |i| C.change(black_box(if i & 1 == 0 { 64 } else { -64 }), 0));
    println!("  Counter::change:              {change:6.2} ns  (a GPU buffer or texture made or freed)");
    let mut gauge = Gauge::new(&C);
    let same = per_call(100_000_000, |_| gauge.set(black_box(100), 1));
    println!("  Gauge::set, no change:        {same:6.2} ns");
    drop(gauge);

    assert!(!watched(), "nothing looked at memory yet");
    let mut ui = ui_with(2000);
    let mut surface = renderfi::Surface::new(800, 600);
    ui.render_into(&mut surface, 1.0);
    frames(&mut ui, &mut surface, 50);
    let off = frames(&mut ui, &mut surface, 300);
    let _ = Usage::globals(); // someone looks: the renderers report from now on
    frames(&mut ui, &mut surface, 50);
    let on = frames(&mut ui, &mut surface, 300);
    println!("frames, 2000 rows, CPU renderer (median):");
    println!("  nobody looks at memory:       {off:8.1} us");
    println!("  someone looks (gauges set):   {on:8.1} us  ({:+.1} us)", on - off);

    println!("reports (best of 7):");
    for rows in [2000, 20000] {
        let mut ui = ui_with(rows);
        ui.update(800.0, 600.0);
        let mut usage = Usage::default();
        let t_usage = per_call(1, |_| usage = ui.memory_usage()) / 1000.0;
        let t_snapshot = per_call(1, |_| {
            black_box(ui.memory_snapshot());
        }) / 1000.0;
        println!("  {rows:>5} rows: memory_usage {t_usage:8.1} us, memory_snapshot {t_snapshot:8.1} us, total {}", renderfi::mem::bytes_text(usage.total()));
    }
    let mut ui = ui_with(2000);
    ui.update(800.0, 600.0);
    println!("\n{}", ui.memory_usage().summary());
}
