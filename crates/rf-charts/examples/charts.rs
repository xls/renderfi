//! Every chart kind in a dark and a light theme, and a million points per
//! series zoomed out and in, with timings. No window: PNGs only.
//!
//!   cargo run --release -p rf-charts --example charts   # -> out/charts-*.png

use renderfi::{Input, Ui};
use rf_charts::{ChartData, Series};
use renderfi::time::Instant;

const DARK: &str = r#"
:root { --rf-bg: #1d1f23; --rf-panel: #26282d; --rf-line: #3a3d44; --rf-fg: #d8dbe0; --rf-muted: #9aa0aa; --rf-accent: #4a8cff }
"#;
const LIGHT: &str = r#"
:root { --rf-bg: #f2f3f5; --rf-panel: #ffffff; --rf-line: #d5d8de; --rf-fg: #22252a; --rf-muted: #636a75; --rf-accent: #2f6fe0 }
"#;
const BASE: &str = r#"
.app { flex-direction: column; background-color: var(--rf-bg); color: var(--rf-fg); padding: 16; gap: 12 }
.grid { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); grid-template-rows: repeat(2, minmax(0, 1fr)); gap: 12; flex-grow: 1 }
.card { flex-direction: column; background-color: var(--rf-panel); border-radius: 8; padding: 12; gap: 6; border-width: 1; border-color: var(--rf-line) }
.title { font-size: 14; font-weight: bold }
.muted { color: var(--rf-muted) }
chart { flex-grow: 1; --rf-chart-bg: var(--rf-panel) }
.spark { flex-direction: row; align-items: center; gap: 8; height: 28 }
.spark > text { width: 60 }
.spark > chart { flex-grow: 1; height: 24 }
"#;

// region: page
const PAGE: &str = r##"
<box class="app">
  <text class="title" style="font-size: 18">rf-charts</text>
  <box class="grid">
    <box class="card"><text class="title">Line</text><chart id="line" kind="line"/></box>
    <box class="card"><text class="title">Area</text><chart id="area" kind="area"/></box>
    <box class="card"><text class="title">Bar</text>
      <chart kind="bar" data="2024: 12 19 14 22 17 25; 2025: 15 21 18 24 23 29; 2026: 18 24 21 30 26 33" categories="Jan, Feb, Mar, Apr, May, Jun"/></box>
    <box class="card"><text class="title">Stacked bar</text>
      <chart kind="stacked-bar" data="Web: 30 42 38 51; Mobile: 22 25 31 40; Desktop: 12 10 9 8" categories="Q1, Q2, Q3, Q4"/></box>
    <box class="card"><text class="title">Scatter</text><chart id="scatter" kind="scatter"/></box>
    <box class="card"><text class="title">Pie</text>
      <chart kind="pie" data="Share: 42 26 14 10 8" categories="Chrome, Safari, Edge, Firefox, Other"/></box>
    <box class="card"><text class="title">Donut</text>
      <chart id="donut" kind="donut" data="Time: 5.2 3.1 1.4 0.8" categories="Layout, Paint, Text, Input"/></box>
    <box class="card"><text class="title">Sparklines</text>
      <box class="spark"><text class="muted">CPU</text><chart id="spark-cpu" kind="sparkline"/></box>
      <box class="spark"><text class="muted">Memory</text><chart id="spark-mem" kind="sparkline"/></box>
      <box class="spark"><text class="muted">Network</text><chart id="spark-net" kind="sparkline"/></box>
      <box class="spark"><text class="muted">Disk</text><chart id="spark-disk" kind="sparkline"/></box>
    </box>
  </box>
</box>"##;
// endregion

const BIG: &str = r##"
<box class="app">
  <text class="title" style="font-size: 18">1,000,000 points per series</text>
  <box class="card" style="flex-grow: 1"><text id="all-title" class="title">All points</text><chart id="all" kind="line"/></box>
  <box class="card" style="flex-grow: 1"><text id="zoom-title" class="title">Zoomed in</text><chart id="zoomed" kind="area"/></box>
</box>"##;

/// A cheap repeatable random number in 0..1.
fn noise(i: u64) -> f64 {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 32;
    (x % 10_000) as f64 / 10_000.0
}

fn wave(n: usize, f: f64, phase: f64, seed: u64) -> Series {
    Series::new("", (0..n).map(|i| {
        let t = i as f64;
        (t, 50.0 + 30.0 * (t * f + phase).sin() + 8.0 * (t * f * 3.7).cos() + 10.0 * (noise(seed + i as u64) - 0.5))
    }))
}

fn named(mut s: Series, name: &str) -> Series {
    s.name = name.into();
    s
}

fn ui_with(theme: &str, page: &str) -> Ui {
    let mut ui = Ui::with_threads(0);
    rf_charts::register(&mut ui).unwrap();
    ui.set_stylesheet("theme", theme).unwrap();
    ui.set_stylesheet("palette", if theme == DARK { rf_charts::PALETTE_DARK } else { rf_charts::PALETTE_LIGHT }).unwrap();
    ui.set_stylesheet("base", BASE).unwrap();
    let root = ui.load_markup(page).unwrap();
    ui.set_root(root).unwrap();
    ui
}

fn main() {
    std::fs::create_dir_all("out").unwrap();
    for (name, theme) in [("dark", DARK), ("light", LIGHT)] {
        kinds(name, theme);
        million(name, theme);
    }
}

// region: api
/// Data from code: a series, then live points. `append` repaints only:
/// no layout, and a view that shows the newest points keeps following.
pub fn show_samples(ui: &mut Ui, id: &str, samples: &[f64]) {
    let chart = ui.find(id).expect("a chart with this id");
    let throughput = Series::values("Throughput", samples[..samples.len() - 10].iter().copied());
    rf_charts::set_data(ui, chart, ChartData::new(vec![throughput]));
    let last: Vec<(f64, f64)> = (samples.len() - 10..samples.len()).map(|i| (i as f64, samples[i])).collect();
    rf_charts::append(ui, chart, 0, &last);
    if let Some(hit) = rf_charts::hovered(ui, chart) {
        println!("the pointer is over point {} of series {}", hit.index, hit.series);
    }
}
// endregion

fn kinds(name: &str, theme: &str) {
    let (w, h) = (1400.0, 720.0);
    let mut ui = ui_with(theme, PAGE);
    let id = |ui: &Ui, s: &str| ui.find(s).unwrap();
    let line = ChartData::new(vec![named(wave(120, 0.08, 0.0, 1), "Requests"), named(wave(120, 0.05, 2.0, 2), "Errors x10"), named(wave(120, 0.11, 4.0, 3), "Latency")]);
    let node = id(&ui, "line");
    rf_charts::set_data(&mut ui, node, line);
    let samples: Vec<f64> = wave(300, 0.03, 1.0, 4).y().to_vec();
    show_samples(&mut ui, "area", &samples);
    let cluster = |cx: f64, cy: f64, seed: u64| (0..150).map(move |i| (cx + 18.0 * (noise(seed + i) - 0.5) + 8.0 * (noise(seed + 500 + i) - 0.5), cy + 20.0 * (noise(seed + 900 + i) - 0.5)));
    let node = id(&ui, "scatter");
    rf_charts::set_data(&mut ui, node, ChartData::new(vec![Series::new("Group A", cluster(30.0, 40.0, 10)), Series::new("Group B", cluster(60.0, 65.0, 20)), Series::new("Group C", cluster(45.0, 20.0, 30))]));
    for (k, s) in ["spark-cpu", "spark-mem", "spark-net", "spark-disk"].iter().enumerate() {
        let node = id(&ui, s);
        rf_charts::set_data(&mut ui, node, ChartData::new(vec![named(wave(60, 0.2 + k as f64 * 0.07, k as f64, 40 + k as u64 * 100), s)]));
    }
    ui.update(w, h);
    ui.display_list(); // charts lay out their plots when they paint
    // hover a point of the line chart and a slice of the donut
    let r = ui.layout(id(&ui, "line")).unwrap().content;
    ui.input(Input::PointerMove { x: r.x + r.width * 0.6, y: r.y + r.height * 0.5 });
    let path = format!("out/charts-{name}.png");
    ui.render_to_image(&path, &renderfi::ImageOptions::new(w as u32, h as u32)).unwrap();
    let r = ui.layout(id(&ui, "donut")).unwrap().content;
    ui.input(Input::PointerMove { x: r.x + r.width * 0.5 + r.height * 0.36, y: r.y + r.height * 0.55 });
    let path2 = format!("out/charts-{name}-donut-hover.png");
    ui.render_to_image(&path2, &renderfi::ImageOptions::new(w as u32, h as u32)).unwrap();
    for warning in ui.take_warnings() {
        eprintln!("warning: {warning}");
    }
    println!("{path}\n{path2}");
}

fn million(name: &str, theme: &str) {
    const N: usize = 1_000_000;
    let (w, h) = (1400.0, 820.0);
    let mut ui = ui_with(theme, BIG);
    let t = Instant::now();
    let series = |seed: u64, f: f64, name: &str| {
        Series::new(name, (0..N).map(|i| {
            let t = i as f64;
            // slow waves, fast noise, and a few spikes the downsampling must keep
            let spike = if (i as u64 * 7 + seed).is_multiple_of(99_991) { 60.0 } else { 0.0 };
            (t, 40.0 * (t * f).sin() + 15.0 * (t * f * 13.0).sin() + 12.0 * (noise(seed + i as u64) - 0.5) + spike)
        }))
    };
    let data = ChartData::new(vec![series(1, 2e-5, "Sensor A"), series(7, 3e-5, "Sensor B")]);
    let build = t.elapsed();
    let mut idx = Vec::new();
    let t = Instant::now();
    for k in 0..50 {
        rf_charts::downsample(&data.series[0], k as f64, N as f64 - k as f64, 1300, &mut idx);
    }
    let ds = t.elapsed().as_secs_f64() * 1e3 / 50.0;
    let (all, zoomed) = (ui.find("all").unwrap(), ui.find("zoomed").unwrap());
    rf_charts::set_data(&mut ui, all, data.clone());
    rf_charts::set_data(&mut ui, zoomed, ChartData::new(vec![data.series[0].clone()]));
    rf_charts::set_view(&mut ui, zoomed, 400_000.0, 400_300.0);
    ui.update(w, h);
    ui.display_list();

    // paint time: repaint the zoomed-out chart (both series, 2M points) many times
    let paint = |ui: &mut Ui, node| {
        let runs = 50;
        let t = Instant::now();
        for _ in 0..runs {
            rf_charts::with(ui, node, |_, cx| cx.request_repaint());
            ui.update(w, h);
            ui.display_list();
        }
        t.elapsed().as_secs_f64() * 1e3 / runs as f64
    };
    let cached = paint(&mut ui, all);
    // a new view every time: downsampling runs again
    let t = Instant::now();
    let runs = 50;
    for k in 0..runs {
        rf_charts::set_view(&mut ui, all, k as f64 * 1000.0, N as f64 - 1.0 - k as f64 * 1000.0);
        ui.update(w, h);
        ui.display_list();
    }
    let fresh = t.elapsed().as_secs_f64() * 1e3 / runs as f64;
    rf_charts::reset_view(&mut ui, all);
    // live: append 100 points at a time to a 1M point series
    let t = Instant::now();
    for k in 0..runs {
        let x0 = (N + k * 100) as f64;
        let pts: Vec<(f64, f64)> = (0..100).map(|i| (x0 + i as f64, 20.0 * ((x0 + i as f64) * 1e-3).sin())).collect();
        rf_charts::append(&mut ui, all, 0, &pts);
        ui.update(w, h);
        ui.display_list();
    }
    let live = t.elapsed().as_secs_f64() * 1e3 / runs as f64;
    let relayout = ui.update(w, h).relayout;

    let set = |ui: &mut Ui, id: &str, text: String| {
        let n = ui.find(id).unwrap();
        ui.set(n, "text", text).unwrap();
    };
    set(&mut ui, "all-title", format!("All points: 2 x 1,000,000, downsampled per pixel column (repaint {cached:.2} ms, new view {fresh:.2} ms)"));
    set(&mut ui, "zoom-title", "Zoomed to x 400,000 .. 400,300 (wheel to zoom, drag to pan)".to_string());
    ui.update(w, h);
    let path = format!("out/charts-million-{name}.png");
    let stats = ui.render_to_image(&path, &renderfi::ImageOptions::new(w as u32, h as u32)).unwrap();
    println!("{path}");
    if name == "dark" {
        println!("2 x {N} points: built in {:.0} ms", build.as_secs_f64() * 1e3);
        println!("downsample 1M points to 1300 columns: {ds:.3} ms ({} points kept)", idx.len());
        println!("frame with the cached paths (update + display list): {cached:.3} ms");
        println!("frame with a new view (downsample 2M points + paths): {fresh:.3} ms");
        println!("append 100 points + frame: {live:.3} ms (layout after appends: {relayout})");
        println!("CPU render of the whole window: {:.1} ms", stats.render_micros as f64 / 1e3);
    }
}
