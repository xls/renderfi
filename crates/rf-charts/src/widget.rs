//! The `chart` native widget: geometry, painting, hover, zoom and pan,
//! and the accessibility subtree.

use crate::data::{ChartData, Series, downsample};
use crate::ticks::{Ticks, label, nice_range, ticks, value_text};
use renderfi::native::{AccessBuilder, Event, Handled, InspectBuilder, NativeWidget, Painter, RegionPath, Rect, Size, TextLayout, WidgetCx};
use renderfi::style::TextStyle;
use renderfi::{Atom, Key, Paint, Path, PathVerb, PointerButton, Value};
use crate::axis::TimeAxis;
use std::ops::Range;
use std::sync::Arc;

/// The kinds of chart (the `kind` property).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartKind {
    Line,
    Area,
    /// Bars side by side per category.
    Bar,
    /// Bars on top of each other per category.
    StackedBar,
    Scatter,
    Pie,
    Donut,
    /// A small line with no axes and no legend, for tables and text.
    Sparkline,
}

impl ChartKind {
    pub const ALL: [ChartKind; 8] =
        [ChartKind::Line, ChartKind::Area, ChartKind::Bar, ChartKind::StackedBar, ChartKind::Scatter, ChartKind::Pie, ChartKind::Donut, ChartKind::Sparkline];

    /// The name in markup: `line`, `area`, `bar`, `stacked-bar`, `scatter`, `pie`, `donut`, `sparkline`.
    pub fn name(self) -> &'static str {
        match self {
            ChartKind::Line => "line",
            ChartKind::Area => "area",
            ChartKind::Bar => "bar",
            ChartKind::StackedBar => "stacked-bar",
            ChartKind::Scatter => "scatter",
            ChartKind::Pie => "pie",
            ChartKind::Donut => "donut",
            ChartKind::Sparkline => "sparkline",
        }
    }

    pub fn parse(name: &str) -> Option<ChartKind> {
        ChartKind::ALL.into_iter().find(|k| k.name() == name.trim())
    }

    /// Line, area and sparkline: lines along x, downsampled per pixel column.
    fn is_line(self) -> bool {
        matches!(self, ChartKind::Line | ChartKind::Area | ChartKind::Sparkline)
    }

    fn is_bar(self) -> bool {
        matches!(self, ChartKind::Bar | ChartKind::StackedBar)
    }

    fn is_pie(self) -> bool {
        matches!(self, ChartKind::Pie | ChartKind::Donut)
    }

    /// Kinds with a numeric x axis that zooms and pans.
    fn zooms(self) -> bool {
        matches!(self, ChartKind::Line | ChartKind::Area)
    }
}

/// What the pointer is over: a point of a series, a category of bars
/// (`index`, with the series of the bar), or a slice of a pie (`series` 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub series: usize,
    pub index: usize,
}

/// Colors from theme variables, with fallbacks.
struct Colors {
    text: u32,
    muted: u32,
    grid: u32,
    axis: u32,
    tip: u32,
    tip_line: u32,
    bg: u32,
    palette: [u32; 8],
}

/// The default palette (light steps; a dark theme sets `--rf-chart-1` ... `--rf-chart-8`).
pub const PALETTE: [u32; 8] = [0xFF25_7DE0, 0xFFF4_7230, 0xFF00_B894, 0xFFF2_A600, 0xFFEE_7FAC, 0xFF00_8A17, 0xFF6A_4CE2, 0xFFEC_4647];

const SLOTS: [&str; 8] = ["--rf-chart-1", "--rf-chart-2", "--rf-chart-3", "--rf-chart-4", "--rf-chart-5", "--rf-chart-6", "--rf-chart-7", "--rf-chart-8"];

impl Colors {
    fn of(cx: &WidgetCx) -> Colors {
        let text = cx.text_style().color;
        let line = cx.color_var("--rf-line", 0xFF3A_3D44);
        Colors {
            text: cx.color_var("--rf-chart-text", cx.color_var("--rf-fg", text)),
            muted: cx.color_var("--rf-chart-muted", cx.color_var("--rf-muted", text)),
            grid: cx.color_var("--rf-chart-grid", alpha(line, 0x80)),
            axis: cx.color_var("--rf-chart-axis", line),
            tip: cx.color_var("--rf-chart-tooltip", cx.color_var("--rf-panel", 0xFF26_282D)),
            tip_line: line,
            bg: cx.color_var("--rf-chart-bg", cx.color_var("--rf-bg", 0xFF1D_1F23)),
            palette: std::array::from_fn(|i| cx.color_var(SLOTS[i], PALETTE[i])),
        }
    }

    fn series(&self, s: &Series, i: usize) -> u32 {
        s.color.unwrap_or(self.palette[i % 8])
    }
}

fn alpha(color: u32, a: u32) -> u32 {
    (color & 0x00FF_FFFF) | (a << 24)
}

/// Where things are, from the last paint. Events use it.
#[derive(Clone, Debug, Default)]
struct Geo {
    plot: Rect,
    /// Legend entries: their box and the series (or slice) they stand for.
    legend: Vec<(Rect, usize)>,
    x: (f64, f64),
    y: (f64, f64),
    xt: Option<Ticks>,
    yt: Option<Ticks>,
    /// Bars: the width of one category.
    band: f32,
    /// Pies: center, outer and inner radius.
    pie: (f32, f32, f32, f32),
}

impl Geo {
    fn px(&self, x: f64) -> f32 {
        self.plot.x + ((x - self.x.0) / (self.x.1 - self.x.0)) as f32 * self.plot.width
    }
    fn py(&self, y: f64) -> f32 {
        self.plot.y + self.plot.height - ((y - self.y.0) / (self.y.1 - self.y.0)) as f32 * self.plot.height
    }
    fn data_x(&self, px: f32) -> f64 {
        self.x.0 + ((px - self.plot.x) / self.plot.width.max(1.0)) as f64 * (self.x.1 - self.x.0)
    }
    fn in_plot(&self, x: f32, y: f32) -> bool {
        x >= self.plot.x && x <= self.plot.x + self.plot.width && y >= self.plot.y && y <= self.plot.y + self.plot.height
    }
    /// Where the label of the x tick at pixel `x` starts: centered on the
    /// tick, kept inside the widget. `w`: the label's width.
    fn x_label_x(&self, x: f32, w: f32) -> f32 {
        // (min then max, not clamp: a label wider than the widget starts at 0)
        (x - w * 0.5).min(self.plot.x + self.plot.width + PAD * 1.5 - w).max(0.0)
    }
    /// Where the label of the y tick at value `v` starts (left of the plot).
    fn y_label_at(&self, v: f64, w: f32, h: f32) -> (f32, f32) {
        (self.plot.x - 8.0 - w, self.py(v).round() - h * 0.5)
    }
    /// Bars: name every n-th category, so names `widest` wide do not touch.
    fn category_every(&self, widest: f32) -> usize {
        ((widest + 8.0) / self.band.max(1.0)).ceil().max(1.0) as usize
    }
}

/// The box around two boxes.
fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(x, y, (a.x + a.width).max(b.x + b.width) - x, (a.y + a.height).max(b.y + b.height) - y)
}

/// The tooltip, laid out: its title, the names and values of its rows,
/// the line height and the box.
struct Tip {
    head: TextLayout,
    names: Vec<TextLayout>,
    values: Vec<TextLayout>,
    lh: f32,
    rect: Rect,
}

/// What the tooltip says: a title and rows of (color, name, value).
type TipRows = (String, Vec<(u32, String, String)>);

/// The most point parts one series gives tools.
const INSPECT_POINTS: usize = 256;

/// A series' line and area as paths, kept while nothing they depend on changed.
#[derive(Default)]
struct LineCache {
    key: Option<(u64, u64, [u32; 8])>,
    line: Option<Arc<Path>>,
    area: Option<Arc<Path>>,
    last_version: u64,
}

/// The widget of a `chart` node.
pub struct Chart {
    kind: ChartKind,
    data: ChartData,
    /// Counts `set_data` calls: series versions start again with new data.
    generation: u64,
    axis: TimeAxis,
    /// The view was set by the user or the app; else it shows all.
    user_view: bool,
    hidden_slices: Vec<bool>,
    show_legend: bool,
    zoomable: bool,
    geo: Geo,
    hover: Option<Hit>,
    pointer: (f32, f32),
    /// A pan drag: the last pointer x.
    drag: Option<f32>,
    cache: Vec<LineCache>,
    scratch: Vec<u32>,
    /// The `label` was not set by the app: the widget writes a summary there.
    auto_label: bool,
    atoms: Atoms,
}

struct Atoms {
    kind: Atom,
    data: Atom,
    categories: Atom,
    legend: Atom,
    zoom: Atom,
    view_start: Atom,
    view_end: Atom,
}

const PAD: f32 = 8.0;

impl Chart {
    pub(crate) fn new(cx: &mut WidgetCx) -> Chart {
        let atoms = Atoms {
            kind: cx.atom("kind"),
            data: cx.atom("data"),
            categories: cx.atom("categories"),
            legend: cx.atom("legend"),
            zoom: cx.atom("zoom"),
            view_start: cx.atom("view-start"),
            view_end: cx.atom("view-end"),
        };
        let mut c = Chart {
            kind: ChartKind::Line,
            data: ChartData::default(),
            generation: 0,
            axis: TimeAxis::new(0.0, 1.0, 1e-9),
            user_view: false,
            hidden_slices: Vec::new(),
            show_legend: true,
            zoomable: true,
            geo: Geo::default(),
            hover: None,
            pointer: (0.0, 0.0),
            drag: None,
            cache: Vec::new(),
            scratch: Vec::new(),
            auto_label: cx.prop_string("label").is_empty(),
            atoms,
        };
        c.read_props(cx, true);
        c
    }

    fn read_props(&mut self, cx: &mut WidgetCx, data: bool) {
        self.kind = ChartKind::parse(&cx.prop_string("kind")).unwrap_or(ChartKind::Line);
        self.show_legend = cx.prop_bool("legend");
        self.zoomable = cx.prop_bool("zoom");
        if data {
            let text = cx.prop_string("data");
            if !text.is_empty() {
                let d = ChartData::parse(&text, &cx.prop_string("categories"));
                self.set_data(d, cx);
            }
        }
        let f = |v: Value| number(&v).unwrap_or(0.0);
        let (s, e) = (f(cx.prop("view-start")), f(cx.prop("view-end")));
        if e > s && (s, e) != self.axis.view() {
            self.user_view = true;
            self.axis.set_view(s, e);
        }
        self.write_label(cx);
    }

    /// Show new data. The view stays where the user put it, if it still fits.
    pub fn set_data(&mut self, data: ChartData, cx: &mut WidgetCx) {
        self.data = data;
        self.generation += 1;
        self.cache.clear();
        self.hover = None;
        self.hidden_slices.clear();
        self.fit_range();
        self.write_label(cx);
        cx.request_repaint();
    }

    /// The data, to read.
    pub fn data(&self) -> &ChartData {
        &self.data
    }

    /// Change the data in place (`f` gets it); the chart repaints.
    pub fn edit(&mut self, cx: &mut WidgetCx, f: impl FnOnce(&mut ChartData)) {
        let follow = self.following();
        f(&mut self.data);
        self.cache.truncate(self.data.series.len());
        self.after_change(follow);
        cx.request_repaint();
    }

    /// Add points to series `series` (live data): a repaint, no layout.
    /// A view that shows the newest points keeps showing them.
    pub fn append(&mut self, series: usize, points: &[(f64, f64)], cx: &mut WidgetCx) -> bool {
        let follow = self.following();
        let Some(s) = self.data.series.get_mut(series) else { return false };
        s.append(points);
        self.after_change(follow);
        cx.request_repaint();
        true
    }

    fn following(&self) -> bool {
        let (_, last) = self.axis.range();
        self.axis.view().1 >= last - self.axis.span() * 1e-9
    }

    fn after_change(&mut self, follow: bool) {
        let span = self.axis.span();
        self.fit_range();
        if self.user_view && follow {
            let (_, last) = self.axis.range();
            self.axis.set_view(last - span, last);
        }
    }

    /// The x range of all points; the view follows when it shows all.
    fn fit_range(&mut self) {
        let (mut lo, mut hi, mut n) = (f64::MAX, f64::MIN, 0usize);
        for s in self.data.series.iter().filter(|s| !s.is_empty()) {
            lo = lo.min(s.x()[0]);
            hi = hi.max(s.x()[s.len() - 1]);
            n = n.max(s.len());
        }
        if lo > hi {
            (lo, hi) = (0.0, 1.0);
        }
        if hi <= lo {
            hi = lo + 1.0;
        }
        let view = self.axis.view();
        // the deepest zoom shows about four points
        let least = ((hi - lo) / n.max(1) as f64 * 4.0).max((hi - lo) * 1e-12);
        self.axis = TimeAxis::new(lo, hi, least);
        if self.user_view {
            self.axis.set_view(view.0, view.1);
        }
    }

    /// The x range in view.
    pub fn view(&self) -> (f64, f64) {
        self.axis.view()
    }

    /// Show `start..end` of the x axis (line and area charts).
    pub fn set_view(&mut self, start: f64, end: f64, cx: &mut WidgetCx) {
        self.user_view = true;
        self.axis.set_view(start, end);
        self.view_changed(cx);
    }

    /// Show all points again.
    pub fn reset_view(&mut self, cx: &mut WidgetCx) {
        self.user_view = false;
        let (a, b) = self.axis.range();
        self.axis.set_view(a, b);
        self.view_changed(cx);
    }

    fn view_changed(&mut self, cx: &mut WidgetCx) {
        let (s, e) = self.axis.view();
        cx.set("view-start", s);
        cx.set("view-end", e);
        cx.emit("chart.view", format!("{s} {e}"));
        self.hover = None;
        cx.request_repaint();
    }

    /// What the pointer is over.
    pub fn hovered(&self) -> Option<Hit> {
        self.hover
    }

    /// The legend entries from the last paint: box (local) and the series
    /// (or pie slice) each stands for.
    pub fn legend(&self) -> &[(Rect, usize)] {
        &self.geo.legend
    }

    /// Hide or show series `i` (a slice of a pie).
    pub fn toggle(&mut self, i: usize, cx: &mut WidgetCx) {
        if self.kind.is_pie() {
            if self.hidden_slices.len() <= i {
                self.hidden_slices.resize(i + 1, false);
            }
            self.hidden_slices[i] = !self.hidden_slices[i];
        } else if let Some(s) = self.data.series.get_mut(i) {
            s.hidden = !s.hidden;
        }
        self.hover = None;
        self.write_label(cx);
        cx.request_repaint();
    }

    pub fn kind(&self) -> ChartKind {
        self.kind
    }

    /// A short description for screen readers: the `label`, unless the app set one.
    pub fn summary(&self) -> String {
        let names: Vec<&str> = self.data.series.iter().map(|s| s.name.as_str()).collect();
        let kind = self.kind.name().replace('-', " ");
        let mut text = format!("{kind} chart");
        if self.kind.is_pie() {
            text += &format!(" of {}, {} slices", names.first().copied().unwrap_or(""), self.slice_count());
        } else {
            text += &format!(", {} series: {}", names.len(), names.join(", "));
            if let Some((lo, hi)) = self.y_bounds_in_view() {
                text += &format!("; values from {} to {}", value_text(lo), value_text(hi));
            }
        }
        text
    }

    fn write_label(&self, cx: &mut WidgetCx) {
        if self.auto_label {
            let text = self.summary();
            if *cx.prop_string("label") != *text {
                cx.set("label", text);
            }
        }
    }

    fn slice_count(&self) -> usize {
        self.data.series.first().map_or(0, |s| s.len())
    }

    fn slice_hidden(&self, i: usize) -> bool {
        self.hidden_slices.get(i).copied().unwrap_or(false)
    }

    /// Legend entry `i`: its name, color and whether it is hidden. None:
    /// no such series (the legend is from an older paint).
    fn entry(&self, i: usize, c: &Colors) -> Option<(String, u32, bool)> {
        let hidden = self.entry_hidden(i)?;
        if self.kind.is_pie() {
            return Some((self.category_name(i), c.palette[i % 8], hidden));
        }
        let s = &self.data.series[i];
        Some((s.name.clone(), c.series(s, i), hidden))
    }

    /// Whether legend entry `i` (a series, or a slice of a pie) is hidden.
    fn entry_hidden(&self, i: usize) -> Option<bool> {
        if self.kind.is_pie() {
            return (i < self.slice_count()).then(|| self.slice_hidden(i));
        }
        self.data.series.get(i).map(|s| s.hidden)
    }

    /// What a person reads for point `k` of `s`.
    fn point_name(&self, s: &Series, k: usize) -> String {
        let (x, y) = s.point(k);
        if self.kind.is_bar() { format!("{}: {}", self.category_name(k), value_text(y)) } else { format!("x {}, y {}", value_text(x), value_text(y)) }
    }

    /// What a person reads for slice `i` of value `v` of a pie of `total`.
    fn slice_name(&self, i: usize, v: f64, total: f64) -> String {
        format!("{}: {} ({:.1}%)", self.category_name(i), value_text(v), v / total * 100.0)
    }

    /// Hide or show entry `i` as a click on the legend does: tell the app.
    fn toggle_by_user(&mut self, i: usize, cx: &mut WidgetCx) {
        self.toggle(i, cx);
        let name = if self.kind.is_pie() { self.category_name(i) } else { self.data.series[i].name.clone() };
        cx.emit("chart.toggle", name);
    }

    /// The indices of the points of series `s` in view (bars: all).
    fn in_view(&self, s: &Series) -> Range<usize> {
        if self.kind.is_bar() {
            return 0..s.len();
        }
        let (from, to) = self.axis.view();
        s.index_range(from, to + (to - from) * 1e-9)
    }

    /// At most `most` points of series `s` in view, to describe: all of
    /// them when few; else the extremes of `most / 4` parts of the view,
    /// so the shape of the line stays (bars: the first `most`).
    fn points_in_view(&self, s: &Series, most: usize, out: &mut Vec<u32>) {
        out.clear();
        if self.kind.is_bar() {
            out.extend((0..s.len().min(most)).map(|k| k as u32));
            return;
        }
        let range = self.in_view(s);
        if range.len() <= most {
            out.extend(range.map(|k| k as u32));
            return;
        }
        let (from, to) = self.axis.view();
        downsample(s, from, to + (to - from) * 1e-9, (most / 4).max(1), out);
        out.retain(|&k| range.contains(&(k as usize)));
        out.truncate(most);
    }

    /// The box of point `k` of series `series` (local, from the last
    /// paint): a dot, a bar or (pies) a slice.
    fn point_rect(&self, series: usize, k: usize) -> Option<Rect> {
        if self.kind.is_bar() {
            let (r, _) = self.bar_rect(series, k)?;
            return Some(Rect::new(r.x, r.y, r.width, r.height.max(1.0)));
        }
        if self.kind.is_pie() {
            let (_, a0, a1, _) = self.slices().into_iter().find(|s| s.0 == k)?;
            return Some(self.slice_rect(a0, a1));
        }
        let (x, y) = self.position(series, k)?;
        let r = if self.kind == ChartKind::Scatter { 3.5 } else { 3.0 };
        Some(Rect::new(x - r, y - r, 2.0 * r, 2.0 * r))
    }

    /// The box around the slice from angle `a0` to `a1`.
    fn slice_rect(&self, a0: f64, a1: f64) -> Rect {
        let (cx0, cy0, r, inner) = self.geo.pie;
        let at = |a: f64, r: f32| Rect::new(cx0 + r * a.cos() as f32, cy0 + r * a.sin() as f32, 0.0, 0.0);
        let mut out = at(a0, inner);
        for k in 0..=32 {
            let a = a0 + (a1 - a0) * k as f64 / 32.0;
            out = union(union(out, at(a, r)), at(a, inner));
        }
        out
    }

    /// The number of categories of a bar chart.
    fn categories(&self) -> usize {
        self.data.series.iter().map(Series::len).max().unwrap_or(0).max(self.data.categories.len())
    }

    fn category_name(&self, i: usize) -> String {
        self.data.categories.get(i).cloned().unwrap_or_else(|| format!("{}", i + 1))
    }

    fn visible(&self) -> impl Iterator<Item = (usize, &Series)> {
        self.data.series.iter().enumerate().filter(|(_, s)| !s.hidden)
    }

    /// The smallest and largest y of the visible series in view.
    fn y_bounds_in_view(&self) -> Option<(f64, f64)> {
        let (from, to) = self.axis.view();
        let mut out: Option<(f64, f64)> = None;
        for (_, s) in self.visible() {
            let r = if self.kind.is_line() { s.index_range(from, to + (to - from) * 1e-9) } else { 0..s.len() };
            if let Some((lo, hi)) = s.y_bounds(r) {
                out = Some(out.map_or((lo, hi), |o| (o.0.min(lo), o.1.max(hi))));
            }
        }
        out
    }

    /// The y range of stacked bars: the lowest and highest sums.
    fn stack_bounds(&self) -> (f64, f64) {
        let mut out = (0.0f64, 0.0f64);
        for c in 0..self.categories() {
            let (mut neg, mut pos) = (0.0, 0.0);
            for (_, s) in self.visible() {
                let v = s.y().get(c).copied().unwrap_or(0.0);
                if v < 0.0 { neg += v } else { pos += v }
            }
            out = (out.0.min(neg), out.1.max(pos));
        }
        out
    }

    // ---- geometry ----------------------------------------------------------------

    /// Lay out the legend, axes and plot for the current size.
    fn layout(&mut self, cx: &WidgetCx) {
        let size = cx.size();
        let style = cx.text_style();
        let lh = cx.text_layout("0", &style, None).height();
        let mut g = Geo::default();
        if self.kind == ChartKind::Sparkline {
            g.plot = Rect::new(2.0, 2.0, (size.width - 4.0).max(1.0), (size.height - 4.0).max(1.0));
            g.x = self.axis.view();
            g.y = self.y_bounds_in_view().unwrap_or((0.0, 1.0));
            if g.y.1 <= g.y.0 {
                g.y = (g.y.0 - 1.0, g.y.1 + 1.0);
            }
            self.geo = g;
            return;
        }

        // the legend: entries in rows from the top left
        let names: Vec<String> = if self.kind.is_pie() {
            (0..self.slice_count()).map(|i| self.category_name(i)).collect()
        } else if self.data.series.len() >= 2 {
            self.data.series.iter().map(|s| s.name.clone()).collect()
        } else {
            Vec::new()
        };
        let mut top = PAD;
        if self.show_legend && !names.is_empty() {
            let (mut x, mut y) = (PAD, PAD);
            for (i, name) in names.iter().enumerate() {
                let w = 14.0 + cx.text_layout(name, &style, None).width();
                if x > PAD && x + w > size.width - PAD {
                    (x, y) = (PAD, y + lh + 4.0);
                }
                g.legend.push((Rect::new(x, y, w, lh), i));
                x += w + 16.0;
            }
            top = y + lh + 10.0;
        }

        if self.kind.is_pie() {
            let (w, h) = (size.width - 2.0 * PAD, size.height - top - PAD);
            let r = (w.min(h) / 2.0).max(4.0);
            let inner = if self.kind == ChartKind::Donut { r * 0.6 } else { 0.0 };
            g.pie = (PAD + w / 2.0, top + h / 2.0, r, inner);
            g.plot = Rect::new(PAD, top, w.max(1.0), h.max(1.0));
            self.geo = g;
            return;
        }

        // y axis: ticks first (they decide the width of the labels)
        let bottom = lh + 8.0;
        let plot_h = (size.height - top - bottom - PAD * 0.5).max(10.0);
        let (lo, hi) = if self.kind == ChartKind::StackedBar { self.stack_bounds() } else { self.y_bounds_in_view().unwrap_or((0.0, 1.0)) };
        let zero = self.kind.is_bar() || self.kind == ChartKind::Area;
        g.y = nice_range(lo, hi, plot_h as f64, 36.0, zero);
        let yt = ticks(g.y.0, g.y.1, plot_h as f64, 36.0);
        let label_w = yt.values.iter().map(|&v| cx.text_layout(&label(v, yt.step), &style, None).width()).fold(0.0, f32::max);
        let left = PAD + label_w + 8.0;
        g.plot = Rect::new(left, top, (size.width - left - PAD * 1.5).max(10.0), plot_h);
        g.yt = Some(yt);

        if self.kind.is_bar() {
            let n = self.categories().max(1);
            g.x = (0.0, n as f64);
            g.band = g.plot.width / n as f32;
        } else {
            g.x = self.axis.view();
            let sample = label(g.x.1, (g.x.1 - g.x.0) / 10.0);
            let room = (cx.text_layout(&sample, &style, None).width() + 28.0).max(60.0);
            g.xt = Some(ticks(g.x.0, g.x.1, g.plot.width as f64, room as f64));
        }
        self.geo = g;
    }

    // ---- painting ----------------------------------------------------------------

    fn paint_axes(&self, p: &mut Painter, c: &Colors, style: &TextStyle) {
        let g = &self.geo;
        let muted = TextStyle { color: c.muted, ..*style };
        if let Some(yt) = &g.yt {
            for &v in &yt.values {
                let y = g.py(v).round();
                let color = if v == 0.0 { c.axis } else { c.grid };
                p.rect(Rect::new(g.plot.x, y, g.plot.width, 1.0), color);
                let text = label(v, yt.step);
                let l = p.text_layout(&text, &muted, None);
                let (lx, ly) = g.y_label_at(v, l.width(), l.height());
                p.draw_text(&l, lx, ly, muted.color);
            }
        }
        let below = g.plot.y + g.plot.height + 4.0;
        if let Some(xt) = &g.xt {
            for &v in &xt.values {
                let x = g.px(v).round();
                p.rect(Rect::new(x, g.plot.y, 1.0, g.plot.height), c.grid);
                let text = label(v, xt.step);
                let l = p.text_layout(&text, &muted, None);
                p.draw_text(&l, g.x_label_x(x, l.width()), below, muted.color);
            }
        }
        if self.kind.is_bar() {
            // category names under the bands; every k-th one when they do not fit
            let n = self.categories();
            let widest = (0..n).map(|i| p.text_layout(&self.category_name(i), &muted, None).width()).fold(0.0, f32::max);
            for i in (0..n).step_by(g.category_every(widest)) {
                let l = p.text_layout(&self.category_name(i), &muted, None);
                p.draw_text(&l, g.plot.x + (i as f32 + 0.5) * g.band - l.width() * 0.5, below, muted.color);
            }
        }
        // the base line
        p.rect(Rect::new(g.plot.x, (g.plot.y + g.plot.height).round(), g.plot.width, 1.0), c.axis);
    }

    fn paint_legend(&self, p: &mut Painter, c: &Colors, style: &TextStyle) {
        for &(r, i) in &self.geo.legend {
            let Some((name, color, hidden)) = self.entry(i, c) else { continue };
            let sw = Rect::new(r.x, r.y + (r.height - 10.0) * 0.5, 10.0, 10.0);
            if hidden {
                p.border(sw, 2.0, 1.5, color);
            } else {
                p.rounded_rect(sw, 2.0, color);
            }
            let color = if hidden { c.muted } else { c.text };
            p.text(&name, &TextStyle { color, ..*style }, r.x + 14.0, r.y);
        }
    }

    /// The line (and area) paths of series `i`, made again only when the
    /// data, the view or the plot changed.
    fn line_paths(&mut self, i: usize, area: bool) -> (Option<Arc<Path>>, Option<Arc<Path>>) {
        let g = &self.geo;
        let s = &self.data.series[i];
        let bits = |v: f32| v.to_bits();
        let key = (
            self.generation,
            s.version(),
            [bits(g.plot.x), bits(g.plot.y), bits(g.plot.width), bits(g.plot.height), (g.x.0 as f32).to_bits(), (g.x.1 as f32).to_bits(), (g.y.0 as f32).to_bits(), (g.y.1 as f32).to_bits()],
        );
        if self.cache.len() <= i {
            self.cache.resize_with(i + 1, LineCache::default);
        }
        let cache = &mut self.cache[i];
        if cache.key == Some(key) && cache.line.is_some() {
            return (cache.line.clone(), cache.area.clone());
        }
        // a series that changed since the last path is live data: tell the
        // backends not to keep these paths
        let volatile = cache.key.is_some_and(|k| k.1 != s.version()) || cache.last_version != s.version() && cache.last_version != 0;
        cache.last_version = s.version();
        let x = |i: u32| g.px(s.x()[i as usize]);
        let y = |i: u32| g.py(s.y()[i as usize]);
        downsample(s, g.x.0, g.x.1, g.plot.width.ceil().max(1.0) as usize, &mut self.scratch);
        let idx = &self.scratch;
        let make = |verbs: Vec<PathVerb>| {
            let mut p = Path::new(verbs);
            p.set_volatile(volatile);
            Arc::new(p)
        };
        let (line, fill) = if idx.is_empty() {
            (None, None)
        } else {
            let mut verbs = Vec::with_capacity(idx.len() + 4);
            verbs.push(PathVerb::MoveTo(x(idx[0]), y(idx[0])));
            verbs.extend(idx[1..].iter().map(|&i| PathVerb::LineTo(x(i), y(i))));
            let fill = area.then(|| {
                let base = g.py(0.0f64.max(g.y.0).min(g.y.1));
                let mut v = verbs.clone();
                v.push(PathVerb::LineTo(x(*idx.last().unwrap()), base));
                v.push(PathVerb::LineTo(x(idx[0]), base));
                v.push(PathVerb::Close);
                make(v)
            });
            (Some(make(verbs)), fill)
        };
        let cache = &mut self.cache[i];
        cache.key = Some(key);
        (cache.line, cache.area) = (line.clone(), fill.clone());
        (line, fill)
    }

    fn paint_lines(&mut self, p: &mut Painter, c: &Colors) {
        let plot = self.geo.plot;
        p.push_clip(Rect::new(plot.x - 2.0, plot.y - 2.0, plot.width + 4.0, plot.height + 4.0), 0.0);
        let shown: Vec<usize> = self.visible().map(|(i, _)| i).collect();
        let area = self.kind == ChartKind::Area;
        let width = if self.kind == ChartKind::Sparkline { 1.5 } else { 2.0 };
        for &i in &shown {
            let color = c.series(&self.data.series[i], i);
            let (line, fill) = self.line_paths(i, area);
            if let Some(fill) = fill {
                p.path(&fill, Some(Paint::Solid(alpha(color, if shown.len() > 1 { 0x30 } else { 0x48 }))), None);
            }
            if let Some(line) = line {
                p.path(&line, None, Some((Paint::Solid(color), width)));
            }
        }
        if self.kind == ChartKind::Sparkline
            && let Some(&i) = shown.first()
            && let Some(last) = self.data.series[i].len().checked_sub(1)
        {
            let (x, y) = self.data.series[i].point(last);
            let (px, py) = (self.geo.px(x), self.geo.py(y));
            p.rounded_rect(Rect::new(px - 2.0, py - 2.0, 4.0, 4.0), 2.0, c.series(&self.data.series[i], i));
        }
        p.pop_clip();
    }

    fn paint_scatter(&self, p: &mut Painter, c: &Colors) {
        let g = &self.geo;
        let plot = g.plot;
        p.push_clip(plot, 0.0);
        let (cols, rows) = ((plot.width / 2.0).ceil() as usize + 1, (plot.height / 2.0).ceil() as usize + 1);
        for (i, s) in self.visible() {
            let color = c.series(s, i);
            let range = s.index_range(g.x.0, g.x.1 + (g.x.1 - g.x.0) * 1e-9);
            if range.len() <= 4000 {
                for k in range {
                    let (x, y) = s.point(k);
                    let (px, py) = (g.px(x), g.py(y));
                    p.rounded_rect(Rect::new(px - 3.5, py - 3.5, 7.0, 7.0), 3.5, alpha(color, 0xC0));
                }
            } else {
                // many dots: one per 2 x 2 pixel cell that has any
                let mut seen = vec![false; cols * rows];
                for k in range {
                    let (x, y) = s.point(k);
                    let (cx, cy) = (((g.px(x) - plot.x) / 2.0) as usize, ((g.py(y) - plot.y) / 2.0) as usize);
                    if cx < cols && cy < rows && !std::mem::replace(&mut seen[cy * cols + cx], true) {
                        p.rect(Rect::new(plot.x + cx as f32 * 2.0, plot.y + cy as f32 * 2.0, 2.0, 2.0), alpha(color, 0xA0));
                    }
                }
            }
        }
        p.pop_clip();
    }

    /// The box of bar `(series, category)`, and its value.
    fn bar_rect(&self, series: usize, cat: usize) -> Option<(Rect, f64)> {
        let g = &self.geo;
        let s = self.data.series.get(series).filter(|s| !s.hidden)?;
        let v = *s.y().get(cat)?;
        let band_x = g.plot.x + cat as f32 * g.band;
        if self.kind == ChartKind::StackedBar {
            let (mut neg, mut pos) = (0.0, 0.0);
            for (i, o) in self.visible() {
                if i == series {
                    break;
                }
                let w = o.y().get(cat).copied().unwrap_or(0.0);
                if w < 0.0 { neg += w } else { pos += w }
            }
            let base = if v < 0.0 { neg } else { pos };
            let (y0, y1) = (g.py(base), g.py(base + v));
            let w = (g.band * 0.6).max(1.0);
            Some((Rect::new(band_x + (g.band - w) * 0.5, y0.min(y1), w, (y0 - y1).abs()), v))
        } else {
            let shown: Vec<usize> = self.visible().map(|(i, _)| i).collect();
            let k = shown.iter().position(|&i| i == series)?;
            let inner = g.band * 0.8;
            let w = (inner / shown.len() as f32).max(1.0);
            let (y0, y1) = (g.py(0.0f64.max(g.y.0).min(g.y.1)), g.py(v));
            Some((Rect::new(band_x + (g.band - inner) * 0.5 + k as f32 * w, y0.min(y1), (w - 2.0).max(1.0), (y0 - y1).abs()), v))
        }
    }

    fn paint_bars(&self, p: &mut Painter, c: &Colors) {
        if let Some(h) = self.hover {
            let g = &self.geo;
            p.rect(Rect::new(g.plot.x + h.index as f32 * g.band, g.plot.y, g.band, g.plot.height), alpha(c.text, 0x12));
        }
        let stacked = self.kind == ChartKind::StackedBar;
        for (i, s) in self.visible() {
            let color = c.series(s, i);
            for cat in 0..s.len() {
                let Some((r, v)) = self.bar_rect(i, cat) else { continue };
                // a 1 px gap between stacked parts; rounded at the far end only
                let r = if stacked && r.height > 2.0 { Rect::new(r.x, r.y + 1.0, r.width, r.height - 1.0) } else { r };
                let radius = 3.0f32.min(r.width * 0.5).min(r.height);
                p.rounded_rect(r, radius, color);
                let base = if v < 0.0 { Rect::new(r.x, r.y, r.width, radius) } else { Rect::new(r.x, r.y + r.height - radius, r.width, radius) };
                if !stacked || i != self.visible().last().map_or(i, |l| l.0) {
                    p.rect(base, color);
                }
                if stacked {
                    // the far end of inner parts is square too
                    let far = if v < 0.0 { Rect::new(r.x, r.y + r.height - radius, r.width, radius) } else { Rect::new(r.x, r.y, r.width, radius) };
                    if self.visible().last().is_some_and(|l| l.0 != i) {
                        p.rect(far, color);
                    }
                }
            }
        }
    }

    /// The slices of the pie: (index, start angle, end angle, value).
    fn slices(&self) -> Vec<(usize, f64, f64, f64)> {
        let Some(s) = self.data.series.first() else { return Vec::new() };
        let value = |i: usize| if self.slice_hidden(i) { 0.0 } else { s.y()[i].max(0.0) };
        let total: f64 = (0..s.len()).map(value).sum();
        if total <= 0.0 {
            return Vec::new();
        }
        let mut a = -std::f64::consts::FRAC_PI_2;
        let mut out = Vec::new();
        for i in 0..s.len() {
            let sweep = value(i) / total * std::f64::consts::TAU;
            if sweep > 0.0 {
                out.push((i, a, a + sweep, value(i)));
            }
            a += sweep;
        }
        out
    }

    fn paint_pie(&self, p: &mut Painter, c: &Colors, style: &TextStyle) {
        let (cx0, cy0, r, inner) = self.geo.pie;
        let point = |a: f64, r: f32| PathVerb::LineTo(cx0 + r * a.cos() as f32, cy0 + r * a.sin() as f32);
        let arc = |verbs: &mut Vec<PathVerb>, a0: f64, a1: f64, r: f32| {
            let n = ((a1 - a0).abs() / std::f64::consts::TAU * 180.0).ceil().max(2.0) as usize;
            verbs.extend((0..=n).map(|k| point(a0 + (a1 - a0) * k as f64 / n as f64, r)));
        };
        let slices = self.slices();
        for &(i, a0, a1, _) in &slices {
            let grow = if self.hover.is_some_and(|h| h.index == i) { 4.0 } else { 0.0 };
            let mut verbs = Vec::new();
            if inner > 0.0 {
                arc(&mut verbs, a0, a1, r + grow);
                arc(&mut verbs, a1, a0, inner);
            } else {
                verbs.push(PathVerb::MoveTo(cx0, cy0));
                arc(&mut verbs, a0, a1, r + grow);
            }
            if let Some(PathVerb::LineTo(x, y)) = verbs.first().copied() {
                verbs[0] = PathVerb::MoveTo(x, y);
            }
            verbs.push(PathVerb::Close);
            // the surface color around each slice keeps them apart
            p.path(&Arc::new(volatile_path(verbs)), Some(Paint::Solid(c.palette[i % 8])), Some((Paint::Solid(c.bg), 2.0)));
        }
        if inner > 0.0 && !slices.is_empty() {
            let total: f64 = slices.iter().map(|s| s.3).sum();
            let big = TextStyle { font_size: style.font_size * 1.8, weight: 700, color: c.text, ..*style };
            let l = p.text_layout(&value_text(total), &big, None);
            p.draw_text(&l, cx0 - l.width() * 0.5, cy0 - l.height() * 0.6, c.text);
            let m = TextStyle { color: c.muted, ..*style };
            let l2 = p.text_layout("total", &m, None);
            p.draw_text(&l2, cx0 - l2.width() * 0.5, cy0 + l.height() * 0.4, c.muted);
        }
    }

    /// The points the hover marks with a dot: on a scatter chart the
    /// hovered one; on lines, each visible series at the hovered x.
    fn hover_points(&self, h: Hit) -> Vec<(usize, usize)> {
        if self.kind == ChartKind::Scatter {
            return vec![(h.series, h.index)];
        }
        let x = self.data.series[h.series].point(h.index).0;
        self.visible().filter_map(|(i, s)| Some((i, s.nearest_x(x)?))).collect()
    }

    /// The vertical line at the hovered x (line, area and sparkline charts).
    fn crosshair(&self) -> Option<Rect> {
        let h = self.hover.filter(|_| self.kind.is_line())?;
        let x = self.data.series.get(h.series)?.x().get(h.index)?;
        Some(Rect::new(self.geo.px(*x).round(), self.geo.plot.y, 1.0, self.geo.plot.height))
    }

    /// What the tooltip of hover `h` says. None: no tooltip.
    fn tip_rows(&self, h: Hit, c: &Colors) -> Option<TipRows> {
        if self.kind == ChartKind::Sparkline {
            return None; // too small for a box: the dot is enough
        }
        let mut rows: Vec<(u32, String, String)> = Vec::new();
        let title = if self.kind.is_line() || self.kind == ChartKind::Scatter {
            for (i, k) in self.hover_points(h) {
                let s = &self.data.series[i];
                let name = if self.kind == ChartKind::Scatter { format!("{}  y", s.name) } else { s.name.clone() };
                rows.push((c.series(s, i), name, value_text(s.point(k).1)));
            }
            format!("x = {}", value_text(self.data.series[h.series].point(h.index).0))
        } else if self.kind.is_bar() {
            for (i, s) in self.visible() {
                if let Some(&v) = s.y().get(h.index) {
                    rows.push((c.series(s, i), s.name.clone(), value_text(v)));
                }
            }
            self.category_name(h.index)
        } else {
            let slices = self.slices();
            let total: f64 = slices.iter().map(|s| s.3).sum();
            let &(i, _, _, v) = slices.iter().find(|s| s.0 == h.index)?;
            rows.push((c.palette[i % 8], value_text(v), format!("{:.1}%", v / total * 100.0)));
            self.category_name(i)
        };
        rows.truncate(10);
        Some((title, rows))
    }

    /// Lay out the tooltip next to the pointer. `layout` shapes text (the
    /// painter's or the context's).
    fn tip(&self, (title, rows): &TipRows, c: &Colors, style: &TextStyle, layout: impl Fn(&str, &TextStyle) -> TextLayout) -> Tip {
        let g = &self.geo;
        let (fg, muted) = (TextStyle { color: c.text, ..*style }, TextStyle { color: c.muted, ..*style });
        let head = layout(title, &TextStyle { weight: 700, ..fg });
        let lh = head.height() + 3.0;
        let names: Vec<_> = rows.iter().map(|r| layout(&r.1, &muted)).collect();
        let values: Vec<_> = rows.iter().map(|r| layout(&r.2, &TextStyle { weight: 700, ..fg })).collect();
        let name_w = names.iter().map(|l| l.width()).fold(0.0, f32::max);
        let value_w = values.iter().map(|l| l.width()).fold(0.0, f32::max);
        let w = (head.width()).max(14.0 + name_w + 16.0 + value_w) + 20.0;
        let hgt = lh * (rows.len() + 1) as f32 + 12.0;
        let size = (g.plot.x + g.plot.width + PAD, g.plot.y + g.plot.height + 40.0);
        let (px, py) = self.pointer;
        let x = if px + 16.0 + w > size.0 { px - 16.0 - w } else { px + 16.0 }.max(2.0);
        let y = (py - hgt * 0.5).clamp(2.0, (size.1 - hgt).max(2.0));
        Tip { head, names, values, lh, rect: Rect::new(x, y, w, hgt) }
    }

    /// The crosshair, the dots on the lines and the tooltip.
    fn paint_hover(&self, p: &mut Painter, c: &Colors, style: &TextStyle) {
        let Some(h) = self.hover else { return };
        let g = &self.geo;
        if let Some(r) = self.crosshair() {
            p.rect(r, alpha(c.text, 0x60));
        }
        if self.kind.is_line() || self.kind == ChartKind::Scatter {
            for (i, k) in self.hover_points(h) {
                let s = &self.data.series[i];
                let (px, py) = (g.px(s.point(k).0), g.py(s.point(k).1));
                let r = if i == h.series { 5.0 } else { 3.5 };
                p.rounded_rect(Rect::new(px - r - 2.0, py - r - 2.0, 2.0 * r + 4.0, 2.0 * r + 4.0), r + 2.0, c.bg);
                p.rounded_rect(Rect::new(px - r, py - r, 2.0 * r, 2.0 * r), r, c.series(s, i));
            }
        }
        let Some(rows) = self.tip_rows(h, c) else { return };
        let Tip { head, names, values, lh, rect } = self.tip(&rows, c, style, |t, s| p.text_layout(t, s, None));
        let (x, y, w) = (rect.x, rect.y, rect.width);
        p.shadow(Rect::new(x, y + 2.0, w, rect.height), 6.0, 10.0, 0x6000_0000);
        p.rounded_rect(rect, 6.0, c.tip);
        p.border(rect, 6.0, 1.0, c.tip_line);
        p.draw_text(&head, x + 10.0, y + 6.0, c.text);
        for (k, row) in rows.1.iter().enumerate() {
            let ry = y + 6.0 + lh * (k + 1) as f32;
            p.rounded_rect(Rect::new(x + 10.0, ry + (lh - 3.0 - 8.0) * 0.5, 8.0, 8.0), 2.0, row.0);
            p.draw_text(&names[k], x + 24.0, ry, c.muted);
            p.draw_text(&values[k], x + w - 10.0 - values[k].width(), ry, c.text);
        }
    }

    // ---- hit testing -------------------------------------------------------------

    /// What is at the local point (x, y).
    pub fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        let g = &self.geo;
        match self.kind {
            ChartKind::Pie | ChartKind::Donut => {
                let (cx0, cy0, r, inner) = g.pie;
                let (dx, dy) = (x - cx0, y - cy0);
                let d = (dx * dx + dy * dy).sqrt();
                if d > r + 4.0 || d < inner {
                    return None;
                }
                let mut a = (dy as f64).atan2(dx as f64);
                if a < -std::f64::consts::FRAC_PI_2 {
                    a += std::f64::consts::TAU;
                }
                self.slices().iter().find(|s| a >= s.1 && a < s.2).map(|s| Hit { series: 0, index: s.0 })
            }
            ChartKind::Bar | ChartKind::StackedBar => {
                if !g.in_plot(x, y) || g.band <= 0.0 {
                    return None;
                }
                let cat = ((x - g.plot.x) / g.band) as usize;
                if cat >= self.categories() {
                    return None;
                }
                // the bar under the pointer, else the nearest one of the category
                let mut best: Option<(f32, usize)> = None;
                for (i, _) in self.visible() {
                    if let Some((r, _)) = self.bar_rect(i, cat) {
                        let d = (r.x - x).max(x - r.x - r.width).max(0.0) + (r.y - y).max(y - r.y - r.height).max(0.0);
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, i));
                        }
                    }
                }
                best.map(|(_, i)| Hit { series: i, index: cat })
            }
            ChartKind::Scatter => {
                if !g.in_plot(x, y) {
                    return None;
                }
                let mut best: Option<(f32, Hit)> = None;
                let reach = 12.0;
                let (from, to) = (g.data_x(x - reach), g.data_x(x + reach));
                for (i, s) in self.visible() {
                    for k in s.index_range(from, to) {
                        let (px, py) = (g.px(s.x()[k]), g.py(s.y()[k]));
                        let d = (px - x).hypot(py - y);
                        if d <= reach && best.is_none_or(|b| d < b.0) {
                            best = Some((d, Hit { series: i, index: k }));
                        }
                    }
                }
                best.map(|b| b.1)
            }
            ChartKind::Line | ChartKind::Area | ChartKind::Sparkline => {
                if !g.in_plot(x, y) {
                    return None;
                }
                // per series: the points within 4 px of the pointer's column
                // (at most 4096 looked at: else the column's M4 points);
                // the nearest of them in pixels wins
                let (from, to) = (g.data_x(x - 4.0), g.data_x(x + 4.0));
                let mut best: Option<(f32, Hit)> = None;
                for (i, s) in self.visible() {
                    let r = s.index_range(from, to);
                    let mut look = |k: usize| {
                        let d = (g.px(s.x()[k]) - x).abs() * 0.25 + (g.py(s.y()[k]) - y).abs();
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, Hit { series: i, index: k }));
                        }
                    };
                    if r.is_empty() {
                        if let Some(k) = s.nearest_x(g.data_x(x)) {
                            look(k);
                        }
                    } else if r.len() <= 4096 {
                        r.for_each(&mut look);
                    } else {
                        let (lo, hi) = s.extremes(r.clone()).expect("not empty");
                        [r.start, lo, hi, r.end - 1].into_iter().for_each(look);
                    }
                }
                best.map(|b| b.1)
            }
        }
    }

    /// Where point `index` of series `series` is drawn (local, from the
    /// last paint): the center of a dot, a bar's top, a slice's middle.
    pub fn position(&self, series: usize, index: usize) -> Option<(f32, f32)> {
        let g = &self.geo;
        if self.kind.is_bar() {
            let (r, v) = self.bar_rect(series, index)?;
            return Some((r.x + r.width * 0.5, if v < 0.0 { r.y + r.height } else { r.y }));
        }
        if self.kind.is_pie() {
            let (_, a0, a1, _) = self.slices().into_iter().find(|s| s.0 == index)?;
            let (a, r) = ((a0 + a1) * 0.5, (g.pie.2 + g.pie.3) * 0.5);
            return Some((g.pie.0 + r * a.cos() as f32, g.pie.1 + r * a.sin() as f32));
        }
        let s = self.data.series.get(series)?;
        (index < s.len()).then(|| (g.px(s.x()[index]), g.py(s.y()[index])))
    }

    /// The plot area from the last paint (local).
    pub fn plot(&self) -> Rect {
        self.geo.plot
    }

    fn legend_at(&self, x: f32, y: f32) -> Option<usize> {
        self.geo.legend.iter().find(|(r, _)| x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height).map(|e| e.1)
    }

    fn zoom(&mut self, cx: &mut WidgetCx, anchor_px: f32, factor: f64) {
        let g = &self.geo;
        let anchor = g.data_x(anchor_px);
        if self.axis.zoom_by(factor, anchor) {
            self.user_view = true;
            self.view_changed(cx);
        }
    }

    fn pan(&mut self, cx: &mut WidgetCx, pixels: f32) {
        if self.axis.pan_pixels(pixels as f64, self.geo.plot.width as f64) {
            self.user_view = true;
            self.view_changed(cx);
        }
    }
}

fn volatile_path(verbs: Vec<PathVerb>) -> Path {
    let mut p = Path::new(verbs);
    p.set_volatile(true);
    p
}

impl NativeWidget for Chart {
    fn measure(&mut self, _cx: &mut WidgetCx, available: Size) -> Option<Size> {
        let (w, h) = if self.kind == ChartKind::Sparkline { (100.0f32, 24.0f32) } else { (360.0, 220.0) };
        let w = if available.width.is_finite() && available.width > 0.0 { available.width } else { w };
        Some(Size::new(w, h))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let c = Colors::of(cx);
        let style = cx.text_style();
        self.layout(cx);
        if self.kind.is_pie() {
            self.paint_pie(p, &c, &style);
        } else if self.kind != ChartKind::Sparkline {
            self.paint_axes(p, &c, &style);
        }
        if self.kind.is_line() {
            self.paint_lines(p, &c);
        } else if self.kind == ChartKind::Scatter {
            self.paint_scatter(p, &c);
        } else if self.kind.is_bar() {
            self.paint_bars(p, &c);
        }
        self.paint_legend(p, &c, &style);
        self.paint_hover(p, &c, &style);
        // the keys zoom and pan: show where the keyboard is (the engine
        // draws the ring only while the focus shows)
        let size = cx.size();
        cx.focus_ring(p, Rect::new(0.0, 0.0, size.width, size.height), 2.0);
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match *event {
            Event::PointerMove { x, y, buttons, .. } => {
                self.pointer = (x, y);
                if let (Some(last), true) = (self.drag, buttons & 1 != 0) {
                    self.drag = Some(x);
                    self.pan(cx, last - x);
                    return Handled::Yes;
                }
                let hit = self.hit_test(x, y);
                if hit != self.hover || hit.is_some() && !self.kind.is_line() {
                    // the tooltip follows the pointer over bars, dots and slices
                    self.hover = hit;
                    cx.request_repaint();
                }
                Handled::No
            }
            Event::PointerLeave => {
                if self.hover.take().is_some() {
                    cx.request_repaint();
                }
                Handled::No
            }
            Event::PointerDown { x, y, button: PointerButton::Primary, .. } => {
                if let Some(i) = self.legend_at(x, y) {
                    self.toggle_by_user(i, cx);
                    return Handled::Yes;
                }
                if self.kind.zooms() && self.zoomable && self.geo.in_plot(x, y) {
                    self.drag = Some(x);
                    return Handled::Yes;
                }
                Handled::No
            }
            Event::PointerUp { .. } => {
                let was = self.drag.take().is_some();
                if was { Handled::Yes } else { Handled::No }
            }
            Event::Wheel { x, y, dx, dy, mods } if self.kind.zooms() && self.zoomable && self.geo.in_plot(x, y) => {
                if mods.shift || dx.abs() > dy.abs() {
                    let d = if mods.shift && dx == 0.0 { dy } else { dx };
                    self.pan(cx, -d);
                } else {
                    // a notch (120) zooms by about 1.35
                    self.zoom(cx, x, (dy as f64 * 0.0025).exp());
                }
                Handled::Yes
            }
            Event::Key { ref key, pressed: true, .. } if self.kind.zooms() && self.zoomable => {
                let w = self.geo.plot.width;
                let mid = self.geo.plot.x + w * 0.5;
                match *key {
                    Key::Left => self.pan(cx, -w * 0.1),
                    Key::Right => self.pan(cx, w * 0.1),
                    Key::Char('+') | Key::Char('=') | Key::Up => self.zoom(cx, mid, 0.8),
                    Key::Char('-') | Key::Down => self.zoom(cx, mid, 1.25),
                    Key::Home => self.reset_view(cx),
                    _ => return Handled::No,
                }
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn cursor(&self, x: f32, y: f32) -> Option<&str> {
        if self.legend_at(x, y).is_some() {
            Some("pointer")
        } else if self.drag.is_some() {
            Some("grabbing")
        } else if self.kind.zooms() && self.zoomable && self.geo.in_plot(x, y) {
            Some("crosshair")
        } else {
            None
        }
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        let a = &self.atoms;
        let data = changed.contains(&a.data) || changed.contains(&a.categories);
        if data || [a.kind, a.legend, a.zoom, a.view_start, a.view_end].iter().any(|x| changed.contains(x)) {
            self.read_props(cx, data);
        }
    }

    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let size = cx.size();
        let all = Rect::new(0.0, 0.0, size.width, size.height);
        if self.kind.is_pie() {
            b.begin(1, "list", "Slices", all);
            let slices = self.slices();
            let total: f64 = slices.iter().map(|s| s.3).sum();
            for &(i, _, _, v) in &slices {
                b.begin(slice_access(i), "listitem", &self.slice_name(i, v, total), all);
                b.end();
            }
            b.end();
            return;
        }
        b.begin(1, "list", "Series", all);
        let mut idx = Vec::new();
        for (i, s) in self.data.series.iter().enumerate() {
            let range = self.in_view(s);
            let bounds = s.y_bounds(range.clone()).map_or(String::new(), |(lo, hi)| format!(", from {} to {}", value_text(lo), value_text(hi)));
            let state = if s.hidden { ", hidden" } else { "" };
            b.begin(series_access(i), "list", &format!("{}: {} points{bounds}{state}", s.name, range.len()), all);
            // the points in view; many points: the extremes of 25 parts (at most 100)
            self.points_in_view(s, 100, &mut idx);
            for &k in &idx {
                let k = k as usize;
                b.begin(point_access(i, k), "listitem", &self.point_name(s, k), self.point_rect(i, k).unwrap_or(all));
                b.selected(self.hover == Some(Hit { series: i, index: k }));
                b.end();
            }
            b.end();
        }
        b.end();
    }

    /// Parts for tools: `plot`, `axis:x` and `axis:y` with `tick`s,
    /// `series` with their `point`s in view (pies: `slice`s), the `legend`
    /// with an `item` per entry, and the `crosshair` and `tooltip` while
    /// the pointer is over a point. The geometry is from the last paint.
    fn inspect(&self, cx: &WidgetCx, b: &mut InspectBuilder) {
        let g = &self.geo;
        let size = cx.size();
        let c = Colors::of(cx);
        let style = cx.text_style();
        let muted = TextStyle { color: c.muted, ..style };
        let lh = cx.text_layout("0", &style, None).height();
        let layout = |t: &str, s: &TextStyle| cx.text_layout(t, s, None);

        b.begin("plot", "", g.plot);
        b.prop("kind", self.kind.name());
        b.vars(&["--rf-chart-bg", "--rf-bg", "--rf-chart-grid", "--rf-line"]);
        b.end();

        // the axes and their tick labels
        let axis_vars = ["--rf-chart-axis", "--rf-chart-grid", "--rf-chart-muted", "--rf-line", "--rf-muted"];
        let bottom = g.plot.y + g.plot.height;
        if !self.kind.is_pie() && self.kind != ChartKind::Sparkline {
            b.begin("axis", "x", Rect::new(0.0, bottom, size.width, (size.height - bottom).max(1.0)));
            b.label("x axis");
            b.vars(&axis_vars);
            if self.kind.is_bar() {
                let n = self.categories();
                b.prop("categories", n as i64);
                let widest = (0..n).map(|i| layout(&self.category_name(i), &muted).width()).fold(0.0, f32::max);
                for i in (0..n).step_by(g.category_every(widest)) {
                    let name = self.category_name(i);
                    let l = layout(&name, &muted);
                    b.begin("tick", i, Rect::new(g.plot.x + (i as f32 + 0.5) * g.band - l.width() * 0.5, bottom + 4.0, l.width(), l.height()));
                    b.label(&name);
                    b.end();
                }
            } else {
                let editable = self.kind.zooms() && self.zoomable;
                for (name, v) in [("view-start", g.x.0), ("view-end", g.x.1)] {
                    if editable { b.edit(name, v) } else { b.prop(name, v) }
                }
                if let Some(xt) = &g.xt {
                    b.prop("step", xt.step);
                    for &v in &xt.values {
                        let text = label(v, xt.step);
                        let l = layout(&text, &muted);
                        b.begin("tick", &text, Rect::new(g.x_label_x(g.px(v).round(), l.width()), bottom + 4.0, l.width(), l.height()));
                        b.label(&text);
                        b.prop("value", v);
                        b.end();
                    }
                }
            }
            b.end();
            if let Some(yt) = &g.yt {
                b.begin("axis", "y", Rect::new(0.0, g.plot.y - lh * 0.5, g.plot.x, g.plot.height + lh));
                b.label("y axis");
                b.vars(&axis_vars);
                b.prop("min", g.y.0);
                b.prop("max", g.y.1);
                b.prop("step", yt.step);
                for &v in &yt.values {
                    let text = label(v, yt.step);
                    let l = layout(&text, &muted);
                    let (x, y) = g.y_label_at(v, l.width(), l.height());
                    b.begin("tick", &text, Rect::new(x, y, l.width(), l.height()));
                    b.label(&text);
                    b.prop("value", v);
                    b.end();
                }
                b.end();
            }
        }

        // the series and their points (a pie: its slices)
        let legend_rect = |i: usize| g.legend.iter().find(|e| e.1 == i).map(|e| e.0);
        if self.kind.is_pie() {
            if let Some(s) = self.data.series.first() {
                let (x, y, r, _) = g.pie;
                b.begin("series", 0, Rect::new(x - r, y - r, 2.0 * r, 2.0 * r));
                b.label(&s.name);
                b.prop("kind", self.kind.name());
                b.prop("slices", s.len() as i64);
                b.access(1);
                let slices = self.slices();
                let total: f64 = slices.iter().map(|s| s.3).sum();
                for &(i, a0, a1, v) in &slices {
                    b.begin("slice", i, self.slice_rect(a0, a1));
                    b.label(&self.category_name(i));
                    b.hover(self.hover.is_some_and(|h| h.index == i));
                    b.prop("value", v);
                    b.prop("share", v / total * 100.0);
                    b.prop("color", Value::Color(c.palette[i % 8]));
                    b.var(SLOTS[i % 8]);
                    b.access(slice_access(i));
                    b.end();
                }
                b.end();
            }
        } else {
            let mut idx = Vec::new();
            let mut rects: Vec<(usize, Rect)> = Vec::new();
            for (i, s) in self.data.series.iter().enumerate() {
                idx.clear();
                if !s.hidden {
                    self.points_in_view(s, INSPECT_POINTS, &mut idx);
                }
                rects.clear();
                rects.extend(idx.iter().filter_map(|&k| Some((k as usize, self.point_rect(i, k as usize)?))));
                // a hidden series draws nothing: its legend entry stands for it
                let rect = rects.iter().map(|r| r.1).reduce(union).or_else(|| legend_rect(i)).unwrap_or(Rect::new(g.plot.x, g.plot.y, 0.0, 0.0));
                b.begin("series", i, rect);
                b.label(&s.name);
                b.hover(self.hover.is_some_and(|h| h.series == i));
                b.prop("kind", self.kind.name());
                b.prop("color", Value::Color(c.series(s, i)));
                // the legend hides and shows a series
                if legend_rect(i).is_some() { b.edit("visible", !s.hidden) } else { b.prop("visible", !s.hidden) }
                b.prop("points", s.len() as i64);
                b.prop("in-view", self.in_view(s).len() as i64);
                b.prop("described", rects.len() as i64);
                if s.color.is_none() {
                    b.var(SLOTS[i % 8]);
                }
                b.access(series_access(i));
                for &(k, r) in &rects {
                    let (x, y) = s.point(k);
                    b.begin("point", k, r);
                    b.label(&self.point_name(s, k));
                    b.hover(self.hover == Some(Hit { series: i, index: k }));
                    if self.kind.is_bar() {
                        b.prop("category", self.category_name(k));
                    }
                    b.prop("x", x);
                    b.prop("y", y);
                    b.access(point_access(i, k));
                    b.end();
                }
                b.end();
            }
        }

        // the legend: a click on an item hides or shows it
        if let Some(rect) = g.legend.iter().map(|e| e.0).reduce(union) {
            b.begin("legend", "", rect);
            b.vars(&["--rf-chart-text", "--rf-chart-muted", "--rf-fg", "--rf-muted"]);
            for &(r, i) in &g.legend {
                let Some((name, color, hidden)) = self.entry(i, &c) else { continue };
                b.begin("item", i, r);
                b.label(&name);
                b.edit("visible", !hidden);
                b.prop("color", Value::Color(color));
                b.var(SLOTS[i % 8]);
                b.end();
            }
            b.end();
        }

        // what the pointer is over
        let hover = self.hover.filter(|h| self.data.series.get(h.series).is_some_and(|s| h.index < s.len()));
        if let Some(r) = self.crosshair() {
            b.begin("crosshair", "", r);
            b.prop("x", g.data_x(r.x));
            b.vars(&["--rf-chart-text", "--rf-fg"]);
            b.end();
        }
        if let Some(rows) = hover.and_then(|h| self.tip_rows(h, &c)) {
            let tip = self.tip(&rows, &c, &style, layout);
            b.begin("tooltip", "", tip.rect);
            b.label(&rows.0);
            for (_, name, value) in &rows.1 {
                b.prop(name, value.as_str());
            }
            b.vars(&["--rf-chart-tooltip", "--rf-panel", "--rf-line", "--rf-chart-text", "--rf-chart-muted"]);
            b.end();
        }
    }

    /// `visible` of a `series` or legend `item` (as a click on the legend),
    /// and `view-start` / `view-end` of `axis:x` (as a zoom or a pan).
    fn set_region(&mut self, cx: &mut WidgetCx, part: &RegionPath, name: &str, value: &Value) -> Result<(), String> {
        match (part.kind(), name) {
            (kind @ ("series" | "item"), "visible") => {
                let i = part.index(kind).ok_or("the part has no index")?;
                let Value::Bool(on) = *value else { return Err("visible is true or false".into()) };
                let hidden = self.entry_hidden(i).ok_or_else(|| format!("no {kind} {i}"))?;
                if hidden == on {
                    self.toggle_by_user(i, cx);
                }
                Ok(())
            }
            ("axis", "view-start" | "view-end") if part.id("axis") == Some("x") && self.kind.zooms() && self.zoomable => {
                let v = number(value).ok_or("the view is a number")?;
                let (mut start, mut end) = self.axis.view();
                if name == "view-start" { start = v } else { end = v }
                if end <= start {
                    return Err("the view must end after it starts".into());
                }
                self.set_view(start, end, cx);
                Ok(())
            }
            _ => Err(format!("the chart does not change '{name}' of '{part}'")),
        }
    }
}

/// The access id of series `i`.
fn series_access(i: usize) -> u64 {
    (i as u64 + 1) << 32
}

/// The access id of point `k` of series `i`.
fn point_access(i: usize, k: usize) -> u64 {
    series_access(i) | (k as u64 + 1)
}

/// The access id of pie slice `i`.
fn slice_access(i: usize) -> u64 {
    2 + i as u64
}

/// A number property value.
fn number(v: &Value) -> Option<f64> {
    match *v {
        Value::Float(f) => Some(f),
        Value::Int(i) => Some(i as f64),
        _ => None,
    }
}
