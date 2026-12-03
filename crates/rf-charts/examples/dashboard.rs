//! A live dashboard: four tiles with sparklines, a line chart that gets
//! new samples in every frame, an area, a donut and a bar chart. No
//! window: it runs 120 frames and writes a PNG. The picture in README.md
//! was made from this file on the GPU.
//!
//!   cargo run --release -p rf-charts --example dashboard   # -> out/dashboard.png
#![allow(dead_code)]

use renderfi::{Input, Ui};
use rf_charts::{ChartData, Series};

pub const SIZE: (f32, f32) = (1280.0, 800.0);

const PAGE: &str = r##"
<box class="app">
  <style>
    :root { --rf-bg: #15171b; --rf-panel: #1f2227; --rf-line: #30343b; --rf-fg: #dfe2e7; --rf-muted: #8b929d; --up: #2fbf71; --down: #ef5b5b }
    .app { flex-direction: column; background-color: var(--rf-bg); color: var(--rf-fg); padding: 20; gap: 14; font-size: 13 }
    .head { flex-direction: row; align-items: center; gap: 10 }
    .head .title { font-size: 20; font-weight: bold; flex-grow: 1 }
    .pill { padding: 4 10; border-radius: 999; background-color: var(--rf-panel); color: var(--rf-muted); border-width: 1; border-color: var(--rf-line) }
    .pill.live { color: var(--up) }
    .tiles { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 14 }
    .card { flex-direction: column; background-color: var(--rf-panel); border-radius: 10; padding: 14; gap: 6; border-width: 1; border-color: var(--rf-line) }
    .tile .value { font-size: 26; font-weight: bold }
    .tile .row { flex-direction: row; align-items: center; gap: 8 }
    .up { color: var(--up) }
    .down { color: var(--down) }
    .muted { color: var(--rf-muted) }
    .tile chart { height: 34; flex-grow: 1; --rf-chart-bg: var(--rf-panel) }
    .grid { display: grid; grid-template-columns: 2fr 1fr; grid-template-rows: minmax(0, 1fr) minmax(0, 1fr); gap: 14; flex-grow: 1 }
    .card .name { font-weight: bold; font-size: 14 }
    .card > chart { flex-grow: 1; --rf-chart-bg: var(--rf-panel) }
  </style>
  <box class="head">
    <text class="title">Service health</text>
    <text class="pill live">● live, 1 sample per frame</text>
    <text class="pill">Last 5 minutes</text>
  </box>
  <box class="tiles">
    <box class="card tile"><text class="muted">Requests / s</text><box class="row"><text class="value" text={req}/><text class="up">+4.2%</text></box><chart id="s0" kind="sparkline"/></box>
    <box class="card tile"><text class="muted">p95 latency</text><box class="row"><text class="value" text={lat}/><text class="down">+12 ms</text></box><chart id="s1" kind="sparkline"/></box>
    <box class="card tile"><text class="muted">Error rate</text><box class="row"><text class="value" text={err}/><text class="up">-0.03%</text></box><chart id="s2" kind="sparkline"/></box>
    <box class="card tile"><text class="muted">CPU</text><box class="row"><text class="value" text={cpu}/><text class="muted">32 cores</text></box><chart id="s3" kind="sparkline"/></box>
  </box>
  <box class="grid">
    <box class="card"><text class="name">Throughput by region</text><chart id="live" kind="line"/></box>
    <box class="card"><text class="name">Time per frame</text>
      <chart kind="donut" data="ms: 0.21 0.09 0.05 0.03" categories="Layout, Paint, Text, Input"/></box>
    <box class="card"><text class="name">Memory</text><chart id="mem" kind="area"/></box>
    <box class="card"><text class="name">Deploys per week</text>
      <chart kind="bar" data="2025: 12 19 14 22 17 25; 2026: 15 21 18 24 23 29" categories="W1, W2, W3, W4, W5, W6"/></box>
  </box>
</box>"##;

/// A made-up sample `t` of series `s`.
fn wave(t: f64, s: f64) -> f64 {
    50.0 + 22.0 * (t * 0.045 * (1.0 + s * 0.3) + s * 1.7).sin() + 7.0 * (t * 0.23 + s).sin() + 3.0 * (t * 0.71 + 2.0 * s).cos()
}

fn region(i: usize, s: usize) -> f64 {
    wave(i as f64, s as f64) * (1.0 + s as f64 * 0.4)
}

fn memory(i: usize) -> f64 {
    40.0 + 0.05 * i as f64 + 4.0 * (i as f64 * 0.1).sin()
}

/// The dashboard after `frames` frames of live data, with the pointer over
/// the line chart (it shows its tooltip).
pub fn dashboard(frames: usize) -> Ui {
    let mut ui = Ui::with_threads(1);
    rf_charts::register(&mut ui).unwrap();
    ui.set_stylesheet("palette", rf_charts::PALETTE_DARK).unwrap();
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    let start = 200;
    let live = ui.find("live").unwrap();
    let names = ["Europe", "Americas", "Asia"];
    let series = names.iter().enumerate().map(|(s, n)| Series::new(*n, (0..start).map(|i| (i as f64, region(i, s))))).collect();
    rf_charts::set_data(&mut ui, live, ChartData::new(series));
    let mem = ui.find("mem").unwrap();
    rf_charts::set_data(&mut ui, mem, ChartData::new(vec![Series::new("Resident MB", (0..start).map(|i| (i as f64, memory(i))))]));
    for k in 0..4 {
        let node = ui.find(&format!("s{k}")).unwrap();
        rf_charts::set_data(&mut ui, node, ChartData::new(vec![Series::new("", (0..60).map(|i| (i as f64, wave(i as f64 * 3.0, k as f64 + 5.0))))]));
    }
    let (w, h) = SIZE;
    for f in 0..frames {
        // one new sample per frame: `append` repaints the chart, no layout
        let i = start + f;
        for s in 0..names.len() {
            rf_charts::append(&mut ui, live, s, &[(i as f64, region(i, s))]);
        }
        rf_charts::append(&mut ui, mem, 0, &[(i as f64, memory(i))]);
        ui.set_data("req", format!("{:.0}", 1200.0 + 9.0 * wave(i as f64, 0.0)));
        ui.set_data("lat", format!("{:.0} ms", 60.0 + wave(i as f64, 1.0) * 0.4));
        ui.set_data("err", "0.12%");
        ui.set_data("cpu", format!("{:.0}%", wave(i as f64, 2.0) * 0.6));
        ui.set_time(f as f64 / 60.0);
        ui.update(w, h);
        ui.display_list(); // charts lay out their plots when they paint
    }
    let r = ui.layout(live).unwrap().content;
    ui.input(Input::PointerMove { x: r.x + r.width * 0.72, y: r.y + r.height * 0.5 });
    ui
}

fn main() {
    std::fs::create_dir_all("out").unwrap();
    let mut ui = dashboard(120);
    let (w, h) = SIZE;
    let options = renderfi::ImageOptions { scale: 2.0, ..renderfi::ImageOptions::new(w as u32, h as u32) };
    ui.render_to_image("out/dashboard.png", &options).unwrap();
    println!("wrote out/dashboard.png");
}
