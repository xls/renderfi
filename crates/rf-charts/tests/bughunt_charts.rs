//! Bug hunt: charts with data at the edges (empty, one point, equal
//! values, NaN, infinite, huge), every kind, with hover, zoom and pan.
//! Each `#[ignore]`d test fails because of a real bug.

use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, Ui};
use rf_charts::{ChartData, ChartKind, Series, downsample};

const W: f32 = 640.0;
const H: f32 = 400.0;
const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };

fn ui_with(kind: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(0);
    rf_charts::register(&mut ui).unwrap();
    let root = ui.load_markup(&format!(r#"<box><chart id="c" kind="{kind}" style="width: 600; height: 360"/></box>"#)).unwrap();
    ui.set_root(root).unwrap();
    frame(&mut ui);
    let c = ui.find("c").unwrap();
    (ui, c)
}

fn frame(ui: &mut Ui) {
    ui.update(W, H);
    ui.display_list();
}

/// What a user does with a chart: hover over it, zoom, pan, Home, hide a series.
fn poke(ui: &mut Ui, c: NodeId) {
    frame(ui);
    for (x, y) in [(60.0, 60.0), (150.0, 180.0), (300.0, 200.0), (450.0, 100.0), (580.0, 340.0), (300.0, 10.0)] {
        ui.input(Input::PointerMove { x, y });
        frame(ui);
    }
    ui.input(Input::PointerMove { x: 300.0, y: 200.0 });
    for dy in [-120.0, -1200.0, -12000.0, 240.0, 24000.0, 24000.0] {
        ui.input(Input::Wheel { dx: 0.0, dy });
        frame(ui);
    }
    ui.input(Input::Wheel { dx: 500.0, dy: 0.0 });
    ui.input(Input::Wheel { dx: -5000.0, dy: 0.0 });
    frame(ui);
    ui.input(Input::PointerDown { x: 300.0, y: 200.0, button: PointerButton::Primary, mods: NONE });
    ui.input(Input::PointerMove { x: 100.0, y: 200.0 });
    ui.input(Input::PointerMove { x: 590.0, y: 200.0 });
    ui.input(Input::PointerUp { x: 590.0, y: 200.0, button: PointerButton::Primary });
    frame(ui);
    ui.focus(Some(c));
    for k in [Key::Up, Key::Up, Key::Left, Key::Right, Key::Down, Key::Down, Key::Down, Key::Home, Key::Char('-')] {
        ui.input(Input::Key { key: k, pressed: true, mods: NONE });
        frame(ui);
    }
    rf_charts::reset_view(ui, c);
    frame(ui);
    for (r, _) in rf_charts::legend(ui, c) {
        let at = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        ui.input(Input::PointerMove { x: at.0, y: at.1 });
        ui.input(Input::PointerDown { x: at.0, y: at.1, button: PointerButton::Primary, mods: NONE });
        ui.input(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Primary });
        frame(ui);
    }
    let _ = ui.dump_accessibility();
}

/// A NaN with the sign bit set, as `0.0 / 0.0` gives at run time on x86.
fn neg_nan() -> f64 {
    f64::from_bits(f64::NAN.to_bits() | (1 << 63))
}

fn data_sets() -> Vec<(&'static str, ChartData)> {
    let v = |name: &'static str, values: &[f64]| (name, ChartData::new(vec![Series::values("a", values.iter().copied())]));
    let p = |name: &'static str, points: Vec<(f64, f64)>| (name, ChartData::new(vec![Series::new("a", points)]));
    vec![
        ("no series", ChartData::new(vec![])),
        ("an empty series", ChartData::new(vec![Series::values("a", [])])),
        ("two empty series", ChartData::new(vec![Series::values("a", []), Series::values("b", [])])),
        v("one point", &[5.0]),
        v("equal values", &[5.0, 5.0, 5.0, 5.0]),
        v("zeros", &[0.0, 0.0, 0.0]),
        v("negative", &[-1.0, -5.0, -2.0]),
        v("a NaN", &[1.0, f64::NAN, 3.0]),
        v("all NaN", &[f64::NAN, f64::NAN]),
        v("infinite", &[1.0, f64::INFINITY, 3.0]),
        v("both infinite", &[f64::NEG_INFINITY, f64::INFINITY]),
        v("huge", &[1e308, -1e308, 1e308]),
        v("huge equal", &[1e300, 1e300]),
        v("tiny", &[5e-324, 1e-320, 0.0]),
        v("near equal", &[1e15, 1e15 + 1.0, 1e15 + 2.0]),
        p("fractional x", vec![(0.1, 1.0), (0.3, 2.0), (0.7, 3.0)]),
        p("the same x", vec![(1.0, 1.0), (1.0, 2.0), (1.0, 3.0)]),
        p("a NaN x", vec![(0.0, 1.0), (f64::NAN, 2.0), (2.0, 3.0)]),
        p("a negative NaN x", vec![(0.0, 1.0), (neg_nan(), 2.0), (2.0, 3.0)]),
        p("an infinite x", vec![(0.0, 1.0), (f64::INFINITY, 2.0), (2.0, 3.0)]),
        p("both infinite x", vec![(f64::NEG_INFINITY, 1.0), (0.0, 2.0), (f64::INFINITY, 3.0)]),
        p("huge x", vec![(-1e308, 1.0), (1e308, 2.0)]),
        p("far x", vec![(1e17, 1.0), (1e17 + 16.0, 2.0), (1e17 + 32.0, 3.0)]),
        p("many, a negative NaN x", (0..20_000).map(|i| (if i == 7 { neg_nan() } else { i as f64 }, (i % 17) as f64)).collect()),
        p("many, a NaN x", (0..20_000).map(|i| (if i == 7 { f64::NAN } else { i as f64 }, (i % 17) as f64)).collect()),
        p("many, the same x", (0..20_000).map(|i| (1.0, (i % 17) as f64)).collect()),
        p("many, a NaN y", (0..20_000).map(|i| (i as f64, if i % 100 == 7 { f64::NAN } else { (i % 17) as f64 })).collect()),
        (
            "two series, one with a negative NaN x",
            ChartData::new(vec![
                Series::new("good", (0..20_000).map(|i| (i as f64, (i % 13) as f64))),
                Series::new("bad", (0..20_000).map(|i| (if i == 7 { neg_nan() } else { i as f64 }, (i % 17) as f64))),
            ]),
        ),
        (
            "two series, one with a NaN x",
            ChartData::new(vec![
                Series::new("good", (0..20_000).map(|i| (i as f64, (i % 13) as f64))),
                Series::new("bad", (0..20_000).map(|i| (if i == 7 { f64::NAN } else { i as f64 }, (i % 17) as f64))),
            ]),
        ),
        ("two series, one infinite", ChartData::new(vec![Series::values("good", [1.0, 2.0, 3.0]), Series::values("bad", [1.0, f64::INFINITY, f64::NEG_INFINITY])])),
    ]
}

/// Run `f` and give the panic message if it panics.
fn caught(f: impl FnOnce() + std::panic::UnwindSafe) -> Option<String> {
    std::panic::catch_unwind(f).err().map(|e| e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default())
}

/// The sweep: every kind with every data set. It lists what panics.
/// BUGS it finds are also in the single tests below.
#[test]
#[ignore = "bug: charts panic for some data (see the single tests)"]
fn every_kind_with_every_data_set() {
    let mut failed = Vec::new();
    for kind in ChartKind::ALL {
        for (name, data) in data_sets() {
            let r = caught(move || {
                let (mut ui, c) = ui_with(kind.name());
                rf_charts::set_data(&mut ui, c, data);
                poke(&mut ui, c);
            });
            if let Some(msg) = r {
                failed.push(format!("{} / {name}: {msg}", kind.name()));
            }
        }
    }
    assert!(failed.is_empty(), "{} combinations panic:\n{}", failed.len(), failed.join("\n"));
}

/// BUG: the Home key (and `reset_view`) of a line chart shows the whole x
/// range through `TimeAxis::set_view`, which panics when
/// `last - (last - first) < first` in floats (x from 0.1 to 0.7).
#[test]
#[ignore = "bug: chart reset_view panics for x from 0.1 to 0.7 (TimeAxis clamp min > max)"]
fn reset_view_fractional_x() {
    let (mut ui, c) = ui_with("line");
    rf_charts::set_data(&mut ui, c, ChartData::new(vec![Series::new("a", [(0.1, 1.0), (0.3, 2.0), (0.7, 3.0)])]));
    frame(&mut ui);
    rf_charts::reset_view(&mut ui, c);
    frame(&mut ui);
}

/// BUG: `downsample` (public, and the line painter) panics for a series
/// with a NaN x that has the sign bit set (what `0.0 / 0.0` gives at run
/// time on x86): it sorts first, `seek` then makes the slice
/// `x[lo + 1..hi]` with `lo + 1 > hi`.
#[test]
#[ignore = "bug: downsample panics on a series with a negative NaN x (slice index starts at 1 but ends at 0)"]
fn downsample_odd_x() {
    let mut out = Vec::new();
    for bad in [f64::NAN, neg_nan(), f64::INFINITY, f64::NEG_INFINITY] {
        for at in [0usize, 7, 4999] {
            let s = Series::new("a", (0..5000).map(|i| (if i == at { bad } else { i as f64 }, (i % 17) as f64)));
            for (from, to) in [(-10.0, 6000.0), (0.0, 5000.0), (100.0, 200.0), (f64::NEG_INFINITY, f64::INFINITY), (4000.0, 1e300)] {
                for width in [1, 7, 300] {
                    downsample(&s, from, to, width, &mut out);
                    assert!(out.iter().all(|&i| (i as usize) < s.len()));
                }
            }
            let _ = s.nearest_x(bad);
            let _ = s.y_bounds(0..s.len());
        }
    }
}

/// Probe: ticks and labels for ranges at the edges end, and stay small.
#[test]
fn ticks_at_the_edges() {
    use rf_charts::ticks::{label, nice_range, ticks, value_text};
    let odd = [0.0, -0.0, 1.0, -1.0, 5e-324, 1e-300, 1e300, f64::MAX, f64::MIN, f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 1e15, 1e15 + 1.0];
    for &a in &odd {
        for &b in &odd {
            for pixels in [0.0, 1.0, 300.0, 1e9, f64::NAN] {
                let t = ticks(a, b, pixels, 36.0);
                assert!(t.values.len() <= 1000);
                let (lo, hi) = nice_range(a, b, pixels, 36.0, true);
                let _ = nice_range(a, b, pixels, 36.0, false);
                let _ = ticks(lo, hi, pixels, 36.0);
                let _ = label(a, b);
                let _ = value_text(a);
            }
        }
    }
}

/// BUG: an area or bar chart with an infinite value (or values so large
/// that their range overflows: 1e308 and -1e308) panics. `nice_range`
/// gives (NaN, NaN) for the y axis, and the painter does
/// `0.0f64.clamp(g.y.0, g.y.1)`.
#[test]
#[ignore = "bug: area and bar charts panic for an infinite value (f64::clamp with NaN bounds)"]
fn infinite_value_in_a_bar_or_area_chart() {
    for kind in ["bar", "area"] {
        let (mut ui, c) = ui_with(kind);
        rf_charts::set_data(&mut ui, c, ChartData::new(vec![Series::values("a", [1.0, f64::INFINITY, 3.0])]));
        frame(&mut ui);
    }
}

/// BUG: an x value that is infinite makes the x range NaN, and the time
/// axis of every chart kind panics in `set_view` (clamp with a NaN bound).
#[test]
#[ignore = "bug: a chart with an infinite x panics (TimeAxis clamp with a NaN bound)"]
fn infinite_x() {
    let (mut ui, c) = ui_with("line");
    rf_charts::set_data(&mut ui, c, ChartData::new(vec![Series::new("a", [(0.0, 1.0), (f64::INFINITY, 2.0), (2.0, 3.0)])]));
    poke(&mut ui, c);
}

/// BUG (the `downsample` bug in the widget): two line series, one of them
/// with a negative NaN x among many points.
#[test]
#[ignore = "bug: a line chart with a negative NaN x in one of two series panics in downsample"]
fn negative_nan_x_in_a_line_chart() {
    let (mut ui, c) = ui_with("line");
    rf_charts::set_data(
        &mut ui,
        c,
        ChartData::new(vec![
            Series::new("good", (0..20_000).map(|i| (i as f64, (i % 13) as f64))),
            Series::new("bad", (0..20_000).map(|i| (if i == 7 { neg_nan() } else { i as f64 }, (i % 17) as f64))),
        ]),
    );
    frame(&mut ui);
}
