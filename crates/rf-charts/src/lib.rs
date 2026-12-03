//! Charts for renderfi: one native widget, `<chart>`, that draws line,
//! area, bar (grouped and stacked), scatter, pie, donut and sparkline
//! charts.
//!
//! - Axes have ticks at round numbers, with grid lines. Series get a
//!   legend; a click on an entry hides or shows the series.
//! - Hovering shows a tooltip with the nearest point (line and area: all
//!   series at that x, with a crosshair).
//! - Line and area charts zoom with the wheel and pan with a drag or
//!   Shift+wheel (the x axis is a [`TimeAxis`]). Keys when
//!   focused: Left/Right pan, +/- zoom, Home shows all.
//! - A million points per series stay fast: each pixel column draws only
//!   the first, smallest, largest and last point of its range, found with
//!   a min/max pyramid in O(log n) (see [`data::downsample`]).
//! - [`append`] adds live points: a repaint only, no layout.
//! - Colors are theme variables: `--rf-chart-1` ... `--rf-chart-8` (the
//!   palette), `--rf-chart-grid`, `--rf-chart-axis`, `--rf-chart-text`,
//!   `--rf-chart-muted`, `--rf-chart-tooltip`, `--rf-chart-bg`. [`PALETTE_LIGHT`] and
//!   [`PALETTE_DARK`] are ready-made palettes.
//! - Screen readers get a summary (the node's `label`) and a list of the
//!   series, each a list of its points in view.
//!
//! ```no_run
//! use renderfi::Ui;
//! use rf_charts::{ChartData, Series};
//! let mut ui = Ui::new();
//! rf_charts::register(&mut ui).unwrap();
//! let root = ui.load_markup(r#"<box>
//!     <chart id="sales" kind="bar" data="2025: 3 5 2 8; 2026: 4 6 3 9" categories="Q1, Q2, Q3, Q4" style="height: 200"/>
//!     <chart id="cpu" kind="line" style="height: 200"/>
//!   </box>"#).unwrap();
//! ui.set_root(root).unwrap();
//! let cpu = ui.find("cpu").unwrap();
//! rf_charts::set_data(&mut ui, cpu, ChartData::new(vec![Series::values("CPU", [0.2, 0.5, 0.4])]));
//! rf_charts::append(&mut ui, cpu, 0, &[(3.0, 0.7)]); // live data: a repaint only
//! ```

pub mod axis;
pub mod data;
pub mod ticks;
mod widget;

pub use axis::{TimeAxis, nice_step};
pub use data::{ChartData, Series, downsample};
pub use widget::{Chart, ChartKind, Hit, PALETTE};

use renderfi::native::{Rect, prop};
use renderfi::{Error, Kind, NodeId, TypeId, Ui, Value};

/// The node type name.
pub const TYPE: &str = "chart";

/// The palette for light themes (the default). Add it to your theme sheet.
pub const PALETTE_LIGHT: &str =
    ":root { --rf-chart-1: #257de0; --rf-chart-2: #f47230; --rf-chart-3: #00b894; --rf-chart-4: #f2a600; --rf-chart-5: #ee7fac; --rf-chart-6: #008a17; --rf-chart-7: #6a4ce2; --rf-chart-8: #ec4647 }";

/// The palette for dark themes: the same hues, stepped for a dark background.
pub const PALETTE_DARK: &str =
    ":root { --rf-chart-1: #338ced; --rf-chart-2: #e76624; --rf-chart-3: #00a888; --rf-chart-4: #d28e05; --rf-chart-5: #e24d8b; --rf-chart-6: #0aac23; --rf-chart-7: #9887ef; --rf-chart-8: #eb6263 }";

/// Register the `chart` type. Call it once, before loading markup that uses it.
pub fn register(ui: &mut Ui) -> Result<TypeId, Error> {
    let props = vec![
        prop("kind", Kind::String, "line"),
        prop("data", Kind::String, ""),
        prop("categories", Kind::String, ""),
        prop("legend", Kind::Bool, true),
        prop("zoom", Kind::Bool, true),
        prop("view-start", Kind::Float, 0.0),
        prop("view-end", Kind::Float, 0.0),
    ];
    let defaults = [("focusable", Value::Bool(true)), ("role", Value::from("group")), ("font-size", Value::Float(11.0))];
    ui.register_native(TYPE, "box", props, &defaults, |cx| Box::new(Chart::new(cx)))
}

/// Run `f` on the chart widget of `node`. None: not a chart.
pub fn with<R>(ui: &mut Ui, node: NodeId, f: impl FnOnce(&mut Chart, &mut renderfi::WidgetCx) -> R) -> Option<R> {
    ui.with_native::<Chart, _>(node, f)
}

/// Show `data` in the chart `node`. False: not a chart.
pub fn set_data(ui: &mut Ui, node: NodeId, data: ChartData) -> bool {
    with(ui, node, |c, cx| c.set_data(data, cx)).is_some()
}

/// Add points to series `series` of the chart (live data). It repaints
/// only, and a view that showed the newest points keeps following them.
pub fn append(ui: &mut Ui, node: NodeId, series: usize, points: &[(f64, f64)]) -> bool {
    with(ui, node, |c, cx| c.append(series, points, cx)).unwrap_or(false)
}

/// Change the data in place (drop old points, rename a series ...).
pub fn edit(ui: &mut Ui, node: NodeId, f: impl FnOnce(&mut ChartData)) -> bool {
    with(ui, node, |c, cx| c.edit(cx, f)).is_some()
}

/// The x range in view.
pub fn view(ui: &mut Ui, node: NodeId) -> Option<(f64, f64)> {
    with(ui, node, |c, _| c.view())
}

/// Show `start..end` of the x axis.
pub fn set_view(ui: &mut Ui, node: NodeId, start: f64, end: f64) -> bool {
    with(ui, node, |c, cx| c.set_view(start, end, cx)).is_some()
}

/// Show all points.
pub fn reset_view(ui: &mut Ui, node: NodeId) -> bool {
    with(ui, node, |c, cx| c.reset_view(cx)).is_some()
}

/// The point, bar or slice under the pointer.
pub fn hovered(ui: &mut Ui, node: NodeId) -> Option<Hit> {
    with(ui, node, |c, _| c.hovered()).flatten()
}

/// The legend entries from the last paint: their box (in the chart's
/// content box) and the series or slice index.
pub fn legend(ui: &mut Ui, node: NodeId) -> Vec<(Rect, usize)> {
    with(ui, node, |c, _| c.legend().to_vec()).unwrap_or_default()
}

/// Where a point, bar or slice is drawn, in window coordinates (after a paint).
pub fn position(ui: &mut Ui, node: NodeId, series: usize, index: usize) -> Option<(f32, f32)> {
    let (x, y) = with(ui, node, |c, _| c.position(series, index)).flatten()?;
    let content = ui.layout(node)?.content;
    Some((content.x + x, content.y + y))
}
