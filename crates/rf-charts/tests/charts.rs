//! The chart widget in a `Ui`: ticks, downsampling, hover, legends, zoom,
//! live updates, accessibility and parts for tools.

use renderfi::native::Rect;
use renderfi::regions::{Region, regions_text};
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

// ---- parts for tools ---------------------------------------------------------------

/// Every part is inside `outer` and not empty; each child is inside its
/// parent (half a pixel of slack for rounding).
fn check_rects(parts: &[Region], outer: Rect, text: &str) {
    let inside = |r: &Rect, o: &Rect| r.x >= o.x - 0.5 && r.y >= o.y - 0.5 && r.x + r.width <= o.x + o.width + 0.5 && r.y + r.height <= o.y + o.height + 0.5;
    for p in parts {
        assert!(p.rect.width > 0.0 && p.rect.height > 0.0, "{} is empty:\n{text}", p.key());
        assert!(inside(&p.rect, &outer), "{} is outside {outer:?}:\n{text}", p.key());
        check_rects(&p.children, p.rect, text);
    }
}

/// The middle of the part at `path`.
fn middle(parts: &[Region], path: &str) -> (f32, f32) {
    let r = Region::find(parts, path).unwrap_or_else(|| panic!("no {path}:\n{}", regions_text(parts))).rect;
    (r.x + r.width * 0.5, r.y + r.height * 0.5)
}

/// The emits since the last call, as "name payload".
fn emits(ui: &mut Ui) -> Vec<String> {
    ui.take_actions().iter().filter(|a| a.event == "emit").map(|a| format!("{} {}", a.name, a.payload.as_str().unwrap_or(""))).collect()
}

#[test]
fn parts_describe_the_plot_axes_series_points_and_legend() {
    let mut ui = ui_with(r#"<box><chart id="c" kind="bar" data="A: 1 2 3; B: 3 2 1" categories="x, y, z" style="width: 600; height: 300"/></box>"#);
    let c = chart(&ui);
    let content = ui.layout(c).unwrap().content;
    let parts = ui.regions(c).unwrap();
    let text = regions_text(&parts);
    check_rects(&parts, content, &text);
    for path in ["plot:0", "axis:x/tick:0", "axis:x/tick:2", "axis:y", "series:0/point:2", "series:1/point:0", "legend:0/item:0", "legend:0/item:1"] {
        assert!(Region::find(&parts, path).is_some(), "no {path}:\n{text}");
    }
    let s = Region::find(&parts, "series:1").unwrap();
    assert_eq!(s.label, "B");
    assert_eq!(s.prop("points").unwrap().value, Value::Int(3));
    assert!(s.prop("visible").unwrap().editable, "the legend hides it");
    assert_eq!(s.prop("color").unwrap().value, Value::Color(rf_charts::PALETTE[1]));
    let p = Region::find(&parts, "series:0/point:1").unwrap();
    assert_eq!(p.label, "y: 2");
    assert_eq!(p.prop("y").unwrap().value, Value::Float(2.0));
    let y = Region::find(&parts, "axis:y").unwrap();
    assert!(y.children.iter().all(|t| t.kind == "tick") && y.children.len() >= 2, "{text}");

    // a line of many points: a few hundred of them at most, and the count
    rf_charts::set_data(&mut ui, c, ChartData::new(vec![Series::values("big", (0..100_000).map(|i| (i as f64 * 0.01).sin()))]));
    ui.set(c, "kind", "line").unwrap();
    frame(&mut ui);
    let parts = ui.regions(c).unwrap();
    let text = regions_text(&parts);
    check_rects(&parts, content, &text);
    let s = Region::find(&parts, "series:0").unwrap();
    assert!(s.children.len() <= 256 && s.children.len() > 50, "{} points", s.children.len());
    assert_eq!(s.prop("in-view").unwrap().value, Value::Int(100_000));
    assert!(Region::find(&parts, "axis:x").unwrap().prop("view-start").unwrap().editable);
    // zoomed in: only the points in view
    rf_charts::set_view(&mut ui, c, 1000.0, 1100.0);
    frame(&mut ui);
    let parts = ui.regions(c).unwrap();
    let s = Region::find(&parts, "series:0").unwrap();
    assert!(s.children.iter().all(|p| (1000..=1100).contains(&p.id.parse::<usize>().unwrap())), "{}", regions_text(&parts));
    assert_eq!(s.children.len(), 101);

    // a donut: slices in the series, an item per slice in the legend
    rf_charts::set_data(&mut ui, c, ChartData::new(vec![Series::values("share", [5.0, 3.0, 2.0])]).with_categories(["a", "b", "c"]));
    ui.set(c, "kind", "donut").unwrap();
    frame(&mut ui);
    let parts = ui.regions(c).unwrap();
    let text = regions_text(&parts);
    check_rects(&parts, content, &text);
    assert_eq!(Region::find(&parts, "series:0/slice:1").unwrap().label, "b", "{text}");
    assert_eq!(Region::find(&parts, "legend:0").unwrap().children.len(), 3);
    assert!(Region::find(&parts, "axis:x").is_none(), "a pie has no axes");
}

#[test]
fn part_at_finds_the_point_slice_and_legend_item() {
    let mut ui = ui_with(r#"<box><chart id="c" kind="bar" data="A: 1 2 3; B: 3 2 1" categories="x, y, z" style="width: 600; height: 300"/></box>"#);
    let c = chart(&ui);
    let parts = ui.regions(c).unwrap();
    for path in ["series:0/point:0", "series:1/point:2", "legend:0/item:1", "axis:y/tick:0"] {
        let (x, y) = middle(&parts, path);
        assert_eq!(ui.region_at(c, x, y).as_deref(), Some(path));
    }
    // the bar is where position() says
    let (x, _) = rf_charts::position(&mut ui, c, 1, 2).unwrap();
    assert!((middle(&parts, "series:1/point:2").0 - x).abs() < 0.5);

    // lines: two series far apart
    rf_charts::set_data(&mut ui, c, ChartData::new(vec![Series::values("low", (0..20).map(|i| i as f64 * 0.1)), Series::values("high", (0..20).map(|i| 10.0 + i as f64 * 0.1))]));
    ui.set(c, "kind", "line").unwrap();
    frame(&mut ui);
    for (series, k) in [(0, 5), (1, 12)] {
        let (x, y) = rf_charts::position(&mut ui, c, series, k).unwrap();
        assert_eq!(ui.region_at(c, x, y), Some(format!("series:{series}/point:{k}")));
    }
    // hovering adds the crosshair and the tooltip; the tooltip is on top
    let (x, y) = rf_charts::position(&mut ui, c, 0, 5).unwrap();
    move_to(&mut ui, (x, y));
    let parts = ui.regions(c).unwrap();
    let text = regions_text(&parts);
    check_rects(&parts, ui.layout(c).unwrap().content, &text);
    assert!(Region::find(&parts, "series:0/point:5").unwrap().state.hover, "{text}");
    assert_eq!(Region::find(&parts, "tooltip:0").expect("a tooltip").label, "x = 5");
    assert!(Region::find(&parts, "crosshair:0").is_some());
    let (x, y) = middle(&parts, "tooltip:0");
    assert_eq!(ui.region_at(c, x, y).as_deref(), Some("tooltip:0"));

    // a pie: the slice
    ui.input(Input::PointerLeave);
    rf_charts::set_data(&mut ui, c, ChartData::new(vec![Series::values("share", [5.0, 3.0, 2.0])]).with_categories(["a", "b", "c"]));
    ui.set(c, "kind", "pie").unwrap();
    frame(&mut ui);
    let p = rf_charts::position(&mut ui, c, 0, 2).unwrap();
    assert_eq!(ui.region_at(c, p.0, p.1).as_deref(), Some("series:0/slice:2"));
}

#[test]
fn tools_hide_series_through_the_legend_and_move_the_view() {
    let mut ui = ui_with(r#"<box><chart id="c" kind="line" data="A: 1 2 3 4 5 6 7 8 9 10; B: 3 2 1 0" style="width: 600; height: 300"/></box>"#);
    let c = chart(&ui);
    ui.take_actions();

    // as a click on the legend: the series hides and the app hears of it
    ui.set_region_property(c, "legend:0/item:1", "visible", Value::Bool(false)).unwrap();
    assert!(rf_charts::with(&mut ui, c, |ch, _| ch.data().series[1].hidden).unwrap());
    assert_eq!(emits(&mut ui), vec!["chart.toggle B"]);
    frame(&mut ui);
    let parts = ui.regions(c).unwrap();
    let s = Region::find(&parts, "series:1").unwrap();
    assert!(s.children.is_empty());
    assert_eq!(s.prop("visible").unwrap().value, Value::Bool(false));
    // the same value again changes nothing; the series part shows it again
    ui.set_region_property(c, "legend:0/item:1", "visible", Value::Bool(false)).unwrap();
    assert!(emits(&mut ui).is_empty());
    ui.set_region_property(c, "series:1", "visible", Value::Bool(true)).unwrap();
    assert!(!rf_charts::with(&mut ui, c, |ch, _| ch.data().series[1].hidden).unwrap());
    assert_eq!(emits(&mut ui), vec!["chart.toggle B"]);

    // the x view, as a zoom does
    frame(&mut ui);
    ui.set_region_property(c, "axis:x", "view-start", Value::Float(2.0)).unwrap();
    assert_eq!(rf_charts::view(&mut ui, c), Some((2.0, 9.0)));
    assert_eq!(ui.get(c, "view-start"), Ok(Value::Float(2.0)));
    assert_eq!(emits(&mut ui), vec!["chart.view 2 9"]);
    assert!(ui.set_region_property(c, "axis:x", "view-end", Value::Float(1.5)).is_err(), "the end before the start");
    assert!(ui.set_region_property(c, "series:0/point:1", "y", Value::Float(9.0)).is_err(), "points are read only");
}

#[test]
fn no_tool_means_no_inspect_calls() {
    let mut ui = ui_with(r#"<box><chart id="c" kind="line" data="A: 1 2 3 4; B: 3 2 1 0" style="width: 600; height: 300"/></box>"#);
    let c = chart(&ui);
    for k in 0..30 {
        rf_charts::append(&mut ui, c, 0, &[(4.0 + k as f64, 1.0)]);
        frame(&mut ui);
        let p = rf_charts::position(&mut ui, c, 0, k).unwrap();
        move_to(&mut ui, p);
        let _ = ui.accessibility_tree();
    }
    assert_eq!(ui.native_stats(c).unwrap().inspects, 0);
    ui.regions(c).unwrap();
    assert_eq!(ui.native_stats(c).unwrap().inspects, 1);
}
