//! The chart widget in a `Ui`: ticks, downsampling, hover, legends, zoom,
//! live updates and accessibility.

use renderfi::{Input, Modifiers, PointerButton, Ui, Value};
use rf_charts::ticks::{label, nice_range, ticks};
use rf_charts::{ChartData, Hit, Series, downsample};

const W: f32 = 640.0;
const H: f32 = 400.0;

fn ui_with(markup: &str) -> Ui {
    let mut ui = Ui::with_threads(0);
    rf_charts::register(&mut ui).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    frame(&mut ui);
    ui
}

/// Update and paint: charts place their plot when they paint.
fn frame(ui: &mut Ui) {
    ui.update(W, H);
    ui.display_list();
}

fn chart(ui: &Ui) -> renderfi::NodeId {
    ui.find("c").unwrap()
}

fn move_to(ui: &mut Ui, (x, y): (f32, f32)) {
    ui.input(Input::PointerMove { x, y });
    frame(ui);
}

#[test]
fn ticks_are_round_and_ranges_end_on_ticks() {
    let t = ticks(0.0, 97.0, 400.0, 40.0);
    assert_eq!(t.step, 10.0);
    assert_eq!(t.values, (0..10).map(|i| i as f64 * 10.0).collect::<Vec<_>>());
    let t = ticks(-0.3, 0.71, 300.0, 36.0);
    assert_eq!(t.step, 0.2);
    assert_eq!(t.values, vec![-0.2, 0.0, 0.2, 0.4, 0.6]);
    assert_eq!(nice_range(3.0, 97.0, 400.0, 40.0, true), (0.0, 100.0));
    assert_eq!(nice_range(3.0, 97.0, 400.0, 40.0, false), (0.0, 100.0));
    assert_eq!(nice_range(-12.0, 47.0, 200.0, 40.0, false), (-20.0, 60.0));
    assert_eq!(nice_range(5.0, 5.0, 200.0, 40.0, true), (0.0, 5.0), "bars grow from 0");
    let (lo, hi) = nice_range(5.0, 5.0, 200.0, 40.0, false);
    assert!(lo < 5.0 && hi > 5.0, "one value: a range around it");
    assert_eq!(label(0.6, 0.2), "0.6");
    assert_eq!(label(250_000.0, 50_000.0), "250k");
    assert_eq!(label(3_500_000.0, 500_000.0), "3.5M");
    assert_eq!(label(0.0, 50_000.0), "0");
    assert_eq!(label(1200.0, 200.0), "1200");
}

/// A series with noise and a few spikes in both directions.
fn spiky(n: usize) -> Series {
    Series::values("s", (0..n).map(|i| {
        let base = ((i * 7919) % 1009) as f64 / 1009.0;
        match i % 9973 {
            17 => 50.0,
            4001 => -50.0,
            _ => base,
        }
    }))
}

#[test]
fn downsampling_keeps_the_extremes_of_every_column() {
    let s = spiky(200_000);
    let width = 300;
    let mut out = Vec::new();
    downsample(&s, 0.0, s.len() as f64, width, &mut out);
    assert!(out.len() <= width * 4 + 2, "{} points", out.len());
    assert!(out.windows(2).all(|w| w[0] < w[1]), "in order, no repeats");
    // every column: its smallest and largest value are among the kept points
    let step = s.len() as f64 / width as f64;
    for c in 0..width {
        let r = s.index_range(c as f64 * step, (c + 1) as f64 * step);
        let col = &s.y()[r.clone()];
        let (lo, hi) = col.iter().fold((f64::MAX, f64::MIN), |a, &v| (a.0.min(v), a.1.max(v)));
        let kept: Vec<f64> = out.iter().filter(|&&i| r.contains(&(i as usize))).map(|&i| s.y()[i as usize]).collect();
        assert!(kept.contains(&lo) && kept.contains(&hi), "column {c}");
        assert!(kept.len() <= 4);
    }
    // the spikes survive, also in a part of the range
    let ys: Vec<f64> = out.iter().map(|&i| s.y()[i as usize]).collect();
    assert_eq!(ys.iter().filter(|&&v| v == 50.0).count(), s.len().div_ceil(9973));
    downsample(&s, 1000.5, 60_000.0, 50, &mut out);
    assert!(out.iter().any(|&i| s.y()[i as usize] == -50.0));
    assert_eq!(out[0] as usize, s.index_range(1000.5, 60_000.0).start - 1, "the point before the view, so the line reaches the edge");
    // few points: all of them
    let small = Series::values("s", [1.0, 5.0, 2.0]);
    downsample(&small, 0.0, 3.0, 300, &mut out);
    assert_eq!(out, vec![0, 1, 2]);
}

#[test]
fn hovering_finds_the_nearest_point_bar_and_slice() {
    let mut ui = ui_with(r#"<box><chart id="c" kind="line" style="width: 600; height: 360"/></box>"#);
    let c = chart(&ui);
    rf_charts::set_data(&mut ui, c, ChartData::new(vec![Series::values("up", (0..50).map(|i| i as f64)), Series::values("down", (0..50).map(|i| 49.0 - i as f64))]));
    frame(&mut ui);
    let p = rf_charts::position(&mut ui, c, 1, 10).unwrap();
    move_to(&mut ui, (p.0 + 1.0, p.1 + 2.0));
    assert_eq!(rf_charts::hovered(&mut ui, c), Some(Hit { series: 1, index: 10 }));
    let p = rf_charts::position(&mut ui, c, 0, 40).unwrap();
    move_to(&mut ui, (p.0, p.1 - 3.0));
    assert_eq!(rf_charts::hovered(&mut ui, c), Some(Hit { series: 0, index: 40 }));
    ui.input(Input::PointerLeave);
    assert_eq!(rf_charts::hovered(&mut ui, c), None);

    // bars: the bar under the pointer
    ui.set(c, "kind", "bar").unwrap();
    frame(&mut ui);
    let p = rf_charts::position(&mut ui, c, 1, 3).unwrap();
    move_to(&mut ui, (p.0, p.1 + 4.0));
    assert_eq!(rf_charts::hovered(&mut ui, c), Some(Hit { series: 1, index: 3 }));

    // a pie: the slice under the pointer
    ui.set(c, "kind", "pie").unwrap();
    rf_charts::set_data(&mut ui, c, ChartData::new(vec![Series::values("share", [5.0, 3.0, 2.0])]).with_categories(["a", "b", "c"]));
    frame(&mut ui);
    let p = rf_charts::position(&mut ui, c, 0, 2).unwrap();
    move_to(&mut ui, p);
    assert_eq!(rf_charts::hovered(&mut ui, c), Some(Hit { series: 0, index: 2 }));
}

#[test]
fn legends_list_series_and_a_click_hides_one() {
    let mut ui = ui_with(r#"<box><chart id="c" kind="bar" data="A: 1 2 3; B: 3 2 1" categories="x, y, z" style="width: 600; height: 300"/></box>"#);
    let c = chart(&ui);
    let legend = rf_charts::legend(&mut ui, c);
    assert_eq!(legend.iter().map(|e| e.1).collect::<Vec<_>>(), vec![0, 1]);
    assert!(legend[0].0.x < legend[1].0.x, "in a row");

    // a click on "B" hides it and tells the app
    let r = ui.layout(c).unwrap().content;
    let e = legend[1].0;
    let (x, y) = (r.x + e.x + 4.0, r.y + e.y + e.height * 0.5);
    ui.input(Input::PointerMove { x, y });
    let mut actions = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    actions.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    let sent: Vec<String> = actions.iter().filter(|a| a.event == "emit").map(|a| format!("{} {}", a.name, a.payload.as_str().unwrap_or(""))).collect();
    assert_eq!(sent, vec!["chart.toggle B"]);
    assert!(rf_charts::with(&mut ui, c, |ch, _| ch.data().series[1].hidden).unwrap());
    frame(&mut ui);
    assert_eq!(rf_charts::position(&mut ui, c, 1, 0), None, "a hidden series has no bars");

    // one series: no legend; a pie lists its slices; legend="false": none
    rf_charts::set_data(&mut ui, c, ChartData::new(vec![Series::values("only", [1.0, 2.0])]));
    frame(&mut ui);
    assert!(rf_charts::legend(&mut ui, c).is_empty());
    ui.set(c, "kind", "donut").unwrap();
    frame(&mut ui);
    assert_eq!(rf_charts::legend(&mut ui, c).len(), 2);
    ui.set(c, "legend", false).unwrap();
    frame(&mut ui);
    assert!(rf_charts::legend(&mut ui, c).is_empty());
}

#[test]
fn wheel_zooms_and_drag_pans_the_x_axis() {
    let mut ui = ui_with(r#"<box><chart id="c" kind="line" style="width: 600; height: 300"/></box>"#);
    let c = chart(&ui);
    rf_charts::set_data(&mut ui, c, ChartData::new(vec![Series::values("s", (0..1001).map(|i| (i as f64 * 0.1).sin()))]));
    frame(&mut ui);
    assert_eq!(rf_charts::view(&mut ui, c), Some((0.0, 1000.0)));
    let p = rf_charts::position(&mut ui, c, 0, 500).unwrap();
    ui.input(Input::PointerMove { x: p.0, y: p.1 });
    ui.input(Input::Wheel { dx: 0.0, dy: -120.0 });
    frame(&mut ui);
    let (a, b) = rf_charts::view(&mut ui, c).unwrap();
    assert!(b - a < 800.0 && a < 500.0 && b > 500.0, "zoomed in around the pointer: {a} {b}");
    assert_eq!(ui.get(c, "view-start"), Ok(Value::Float(a)), "the property follows");

    // a drag to the left moves the view to the right
    let (x, y) = p;
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    ui.input(Input::PointerMove { x: x - 100.0, y });
    ui.input(Input::PointerUp { x: x - 100.0, y, button: PointerButton::Primary });
    let (a2, b2) = rf_charts::view(&mut ui, c).unwrap();
    assert!(a2 > a && ((b2 - a2) - (b - a)).abs() < 1e-6, "panned, same span: {a2} {b2}");

    // the app sets the view, then shows all again
    assert!(rf_charts::set_view(&mut ui, c, 100.0, 200.0));
    assert_eq!(rf_charts::view(&mut ui, c), Some((100.0, 200.0)));
    rf_charts::reset_view(&mut ui, c);
    assert_eq!(rf_charts::view(&mut ui, c), Some((0.0, 1000.0)));
}

#[test]
fn appending_points_repaints_only_and_a_following_view_follows() {
    let mut ui = ui_with(r#"<box><chart id="c" kind="area" style="width: 600; height: 300"/></box>"#);
    let c = chart(&ui);
    rf_charts::set_data(&mut ui, c, ChartData::new(vec![Series::values("live", (0..100).map(|i| i as f64))]));
    frame(&mut ui);
    rf_charts::set_view(&mut ui, c, 50.0, 99.0);
    frame(&mut ui);
    let before = ui.native_stats(c).unwrap();
    for k in 0..10 {
        rf_charts::append(&mut ui, c, 0, &[(100.0 + k as f64, 1.0)]);
        let stats = ui.update(W, H);
        assert!(!stats.relayout, "no layout for new points");
        ui.display_list();
    }
    let after = ui.native_stats(c).unwrap();
    assert_eq!(after.measures, before.measures);
    assert_eq!(after.paints, before.paints + 10);
    assert_eq!(rf_charts::view(&mut ui, c), Some((60.0, 109.0)), "the view kept showing the newest points");
}

#[test]
fn markup_data_binds_and_screen_readers_get_a_summary_and_points() {
    let mut ui = ui_with(r#"<box><chart id="c" kind="line" data={stats.load} style="width: 400; height: 200"/></box>"#);
    ui.set_data("stats.load", "CPU: 1 4 2 8; GPU: 2 2 3 3");
    frame(&mut ui);
    let c = chart(&ui);
    assert_eq!(rf_charts::with(&mut ui, c, |ch, _| ch.data().series.len()), Some(2));
    ui.update(W, H);
    let tree = ui.dump_accessibility();
    assert!(tree.contains("line chart, 2 series: CPU, GPU; values from 1 to 8"), "{tree}");
    assert!(tree.contains("CPU: 4 points, from 1 to 8"), "{tree}");
    assert!(tree.contains("x 3, y 8"), "{tree}");
    // a new value through the binding: a new summary
    ui.set_data("stats.load", "CPU: 1 9");
    frame(&mut ui);
    assert!(ui.dump_accessibility().contains("line chart, 1 series: CPU; values from 1 to 9"));
    assert!(ui.take_warnings().is_empty());
}
