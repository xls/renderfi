//! The native widgets of the viewer: the gap graph, frame bars, the flame
//! chart, the zone table, the counter graphs, the memory pane and the list
//! of the slowest frames. Each paints from the shared
//! [`Model`] and changes it on input; the [`Profiler`](crate::Profiler)
//! repaints the others when the model's version moved.
//!
//! Their work runs on the profiler's own trace lane (see [`Shared`]), so
//! it does not count as the app's.

use crate::flame::{self, FlameBox, FlameColors, FlameSource, Marks, fit_text};
use crate::history::{self, FrameRec, Part};
use crate::memory::MemoryView;
use crate::model::{Column, Hit, Model, ZoneStat, duration_text, value_text};
use renderfi::mem::{bytes_text, change_text};
use renderfi::native::{Event, Handled, NativeWidget, Painter, Rect, WidgetCx};
use renderfi::style::{FontFamily, TextStyle};
use renderfi::{Error, PointerButton, Ui, Value};
use rf_trace::{Capture, Lane, LaneKind, Track, ZoneRec};
use std::sync::{Arc, Mutex, MutexGuard};

/// What the profiler and its widgets share. The widgets live in the `Ui`,
/// so this is behind an `Arc`; all use is on the UI thread.
pub struct Shared {
    pub model: Mutex<Model>,
    /// The trace lane of the viewer's own work.
    pub lane: Mutex<Lane>,
}

impl Shared {
    pub fn model(&self) -> MutexGuard<'_, Model> {
        self.model.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Send the zones of the rest of the scope to the profiler's lane, inside
/// a zone called `$name` (`rf_tool::tool_scope`).
macro_rules! tool_scope {
    ($shared:expr, $name:literal) => {
        rf_tool::tool_scope!($shared.lane, $name);
    };
}
pub(crate) use tool_scope;

pub const BARS: &str = "profiler-bars";
pub const FLAME: &str = "profiler-flame";
pub const TABLE: &str = "profiler-table";
pub const COUNTERS: &str = "profiler-counters";
pub const MEMORY: &str = "profiler-memory";
pub const HISTORY: &str = "profiler-history";
pub const SLOWEST: &str = "profiler-slowest";

/// Register the widget types of a profiler.
pub fn register(ui: &mut Ui, shared: &Arc<Shared>) -> Result<(), Error> {
    // not Tab stops; each view has a name for screen readers
    let view = |label: &str| [("focusable", Value::Bool(false)), ("role", Value::from("region")), ("label", Value::from(label))];
    let s = shared.clone();
    ui.register_native(BARS, "box", vec![], &view("Frame times"), move |_| Box::new(Bars { shared: s.clone(), hover: None, anchor: None }))?;
    let s = shared.clone();
    ui.register_native(FLAME, "box", vec![], &view("Flame graph"), move |_| {
        Box::new(Flame { shared: s.clone(), content: 0.0, scroll: 0.0, drag: None, pointer: (0.0, 0.0) })
    })?;
    let s = shared.clone();
    ui.register_native(TABLE, "box", vec![], &view("Zones"), move |_| Box::new(Table { shared: s.clone(), scroll: 0.0, hover: None }))?;
    let s = shared.clone();
    ui.register_native(COUNTERS, "box", vec![], &view("Counters"), move |_| Box::new(Counters { shared: s.clone(), scroll: 0.0, content: 0.0, pointer: None }))?;
    let s = shared.clone();
    ui.register_native(MEMORY, "box", vec![], &view("Memory"), move |_| Box::new(Memory { shared: s.clone(), scroll: 0.0 }))?;
    let s = shared.clone();
    ui.register_native(HISTORY, "box", vec![], &view("Frame history"), move |_| Box::new(Gaps { shared: s.clone(), hover: None }))?;
    let s = shared.clone();
    ui.register_native(SLOWEST, "box", vec![], &view("Slowest frames"), move |_| Box::new(Slowest { shared: s.clone(), hover: None }))?;
    Ok(())
}

/// Colors from the theme's CSS variables, with fallbacks for a dark page.
struct Colors {
    bg: u32,
    header: u32,
    line: u32,
    fg: u32,
    muted: u32,
    accent: u32,
    ok: u32,
    warn: u32,
    bad: u32,
    gpu: u32,
    tip: u32,
}

impl Colors {
    fn of(cx: &WidgetCx) -> Colors {
        Colors {
            bg: cx.color_var("--rf-field", 0xFF1B_1D21),
            header: cx.color_var("--rf-header", 0xFF2F_3238),
            line: cx.color_var("--rf-line", 0xFF3A_3D44),
            fg: cx.color_var("--rf-fg", 0xFFD8_DBE0),
            muted: cx.color_var("--rf-muted", 0xFF9A_A0AA),
            accent: cx.color_var("--rf-accent", 0xFF4A_8CFF),
            ok: cx.color_var("--rf-ok", 0xFF3F_B950),
            warn: cx.color_var("--rf-warn", 0xFFE0_B45C),
            bad: cx.color_var("--rf-danger", 0xFFE5_534B),
            gpu: cx.color_var("--rf-profiler-gpu", 0xFFA7_8BFA),
            tip: cx.color_var("--rf-panel", 0xFF26_282D),
        }
    }
}

fn alpha(color: u32, a: u32) -> u32 {
    (color & 0x00FF_FFFF) | (a << 24)
}

const FONT: f32 = 11.0;

/// The widget's text style as small mono text in `color`.
fn mono(cx: &WidgetCx, color: u32) -> TextStyle {
    let mut s = cx.text_style();
    (s.font_size, s.family, s.color, s.weight) = (FONT, FontFamily::MONO, color, 400);
    s
}

/// Text with its right edge at `right`.
fn text_right(p: &mut Painter, text: &str, style: &TextStyle, right: f32, y: f32) {
    let layout = p.text_layout(text, style, None);
    p.draw_text(&layout, right - layout.width(), y, style.color);
}

/// `text` cut to fit `width` pixels, at (x, y).
fn text_fit(p: &mut Painter, text: &str, style: &TextStyle, width: f32, x: f32, y: f32) {
    if let Some(layout) = fit_text(p, text, style, width) {
        p.draw_text(&layout, x, y, style.color);
    }
}

// ---- frame gaps -----------------------------------------------------------------

/// The width of a column of the gap graph.
pub const GAP_COLUMN: f32 = 2.0;
/// The height of the text line at the top of the gap graph.
const GAP_TEXT: f32 = 16.0;
/// The parts of a column from the bottom up. The wait is on top: it is
/// what a gap too long for the graph loses.
const STACK: [Part; 8] = [Part::Input, Part::Update, Part::Build, Part::Present, Part::Other, Part::Tools, Part::Untraced, Part::Wait];

/// The color of a part of a frame's gap. The stylesheet has the same
/// colors for the legend.
fn part_color(c: &Colors, part: Part) -> u32 {
    match part {
        Part::Wait => alpha(c.muted, 0x70),
        Part::Input => c.accent,
        Part::Update => c.ok,
        Part::Build => c.warn,
        Part::Present => c.gpu,
        Part::Other => alpha(c.fg, 0xB0),
        Part::Tools => alpha(c.accent, 0x60),
        Part::Untraced => c.bad,
    }
}

/// The frame history as a graph: one column of [`GAP_COLUMN`] pixels per
/// frame, or per run of frames when there are more frames than columns
/// (then the frame with the longest gap of the run, so that no slow frame
/// is lost). A column is the gap split into its parts. The scale is
/// `history::scale`: a gap longer than the top is cut there and gets a
/// mark. The text line tells the numbers of the column under the pointer,
/// else of the newest frame. A click selects the frame while its zones are
/// still in the capture.
pub struct Gaps {
    shared: Arc<Shared>,
    /// The column under the pointer.
    hover: Option<usize>,
}

impl Gaps {
    fn columns(m: &Model, width: f32) -> Vec<Option<FrameRec>> {
        m.history.columns((width / GAP_COLUMN) as usize)
    }
}

impl NativeWidget for Gaps {
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        tool_scope!(self.shared, "profiler.paint.history");
        let m = self.shared.model();
        let (c, size) = (Colors::of(cx), cx.size());
        p.rect(Rect::new(0.0, 0.0, size.width, size.height), c.bg);
        let columns = Gaps::columns(&m, size.width);
        let top = history::scale(&columns) as f32;
        let (chart_top, chart_bottom) = (GAP_TEXT + 3.0, size.height - 1.0);
        let height = (chart_bottom - chart_top).max(1.0);
        let selected = |index: u64| m.selection.is_some_and(|(a, b)| index >= a && index <= b);
        for (i, r) in columns.iter().enumerate() {
            let Some(r) = r else { continue };
            let x = i as f32 * GAP_COLUMN;
            if selected(r.index) {
                p.rect(Rect::new(x, chart_top - 3.0, GAP_COLUMN, height + 3.0), alpha(c.accent, 0x50));
            } else if self.hover == Some(i) {
                p.rect(Rect::new(x, chart_top - 3.0, GAP_COLUMN, height + 3.0), alpha(c.fg, 0x30));
            }
            let mut y = chart_bottom;
            for part in STACK {
                let to = (y - r.part(part) as f32 / top * height).max(chart_top);
                // (a part under a third of a pixel is not worth a rectangle)
                if y - to >= 0.3 {
                    p.rect(Rect::new(x, to, GAP_COLUMN, y - to), part_color(&c, part));
                }
                y = to;
            }
            if r.interval as f32 > top {
                // cut at the top: the gap is longer than the graph shows
                p.rect(Rect::new(x, chart_top - 3.0, GAP_COLUMN, 2.0), c.fg);
            }
        }
        let (fg, muted) = (mono(cx, c.fg), mono(cx, c.muted));
        let frame = self.hover.and_then(|i| columns.get(i).copied().flatten()).or(m.history.last().copied());
        match frame {
            Some(r) => {
                let x = 6.0 + p.text(&format!("frame {}", r.index), &fg, 6.0, 2.0) + 14.0;
                text_fit(p, &r.text(), &fg, size.width - x - 110.0, x, 2.0);
                text_right(p, &format!("top {}", duration_text(top as u64)), &muted, size.width - 6.0, 2.0);
            }
            None => drop(p.text("no frames yet", &muted, 6.0, 2.0)),
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        tool_scope!(self.shared, "profiler.event.history");
        match *event {
            Event::PointerDown { x, button: PointerButton::Primary, .. } => {
                let mut m = self.shared.model();
                let column = Gaps::columns(&m, cx.size().width).get((x.max(0.0) / GAP_COLUMN) as usize).copied().flatten();
                let Some(r) = column else { return Handled::No };
                m.select_frame(r.index);
                cx.request_repaint();
                Handled::Yes
            }
            Event::PointerMove { x, .. } => {
                let at = Some((x.max(0.0) / GAP_COLUMN) as usize);
                if at != self.hover {
                    self.hover = at;
                    cx.request_repaint();
                }
                Handled::No
            }
            Event::PointerLeave => {
                self.hover = None;
                cx.request_repaint();
                Handled::No
            }
            _ => Handled::No,
        }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        Some("pointer")
    }
}

// ---- the slowest frames ---------------------------------------------------------

/// The frames with the longest gaps since the last Clear, the longest
/// first, each with its parts. A click selects the frame while its zones
/// are still in the capture.
pub struct Slowest {
    shared: Arc<Shared>,
    /// The line under the pointer.
    hover: Option<usize>,
}

impl Slowest {
    fn line_at(m: &Model, y: f32) -> Option<usize> {
        let i = (y / TABLE_ROW).floor();
        (i >= 0.0 && (i as usize) < m.history.slowest().len()).then_some(i as usize)
    }
}

impl NativeWidget for Slowest {
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        tool_scope!(self.shared, "profiler.paint.slowest");
        let m = self.shared.model();
        let (c, size) = (Colors::of(cx), cx.size());
        p.rect(Rect::new(0.0, 0.0, size.width, size.height), c.bg);
        let (fg, muted) = (mono(cx, c.fg), mono(cx, c.muted));
        if m.history.slowest().is_empty() {
            p.text("no frames since the last Clear", &muted, 8.0, 6.0);
        }
        for (i, r) in m.history.slowest().iter().enumerate() {
            let y = i as f32 * TABLE_ROW;
            if m.selection == Some((r.index, r.index)) {
                p.rect(Rect::new(0.0, y, size.width, TABLE_ROW), alpha(c.accent, 0x40));
            } else if self.hover == Some(i) {
                p.rect(Rect::new(0.0, y, size.width, TABLE_ROW), alpha(c.fg, 0x14));
            }
            // a frame whose zones are gone from the capture is muted: a click cannot show it
            let style = if m.bar(r.index).is_some() { &fg } else { &muted };
            text_fit(p, &format!("{:>2}  frame {}   {}", i + 1, r.index, r.text()), style, size.width - 16.0, 8.0, y + 3.0);
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        tool_scope!(self.shared, "profiler.event.slowest");
        let mut m = self.shared.model();
        match *event {
            Event::PointerDown { y, button: PointerButton::Primary, .. } => {
                let Some(r) = Slowest::line_at(&m, y).map(|i| m.history.slowest()[i]) else { return Handled::No };
                m.select_frame(r.index);
                cx.request_repaint();
                Handled::Yes
            }
            Event::PointerMove { y, .. } => {
                let at = Slowest::line_at(&m, y);
                if at != self.hover {
                    self.hover = at;
                    cx.request_repaint();
                }
                Handled::No
            }
            Event::PointerLeave => {
                self.hover = None;
                cx.request_repaint();
                Handled::No
            }
            _ => Handled::No,
        }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        Some("pointer")
    }
}

// ---- frame bars -----------------------------------------------------------------

const BUDGET_120: f64 = 1e9 / 120.0;
const BUDGET_60: f64 = 1e9 / 60.0;

/// The height of a budget line's label above its line.
const BUDGET_LABEL: f32 = 14.0;

/// The budget lines of the frame bars under a scale of `top` ns:
/// (budget, name, y, show the label). A slow frame makes the scale tall
/// and puts the two lines close together; then the 120 fps label is left
/// out, so the labels never overlap. Its line stays.
fn budget_lines(top: f64, y_of: impl Fn(f64) -> f32) -> Vec<(f64, &'static str, f32, bool)> {
    let y60 = (BUDGET_60 < top).then(|| y_of(BUDGET_60).round());
    let mut out = Vec::new();
    if BUDGET_120 < top {
        let y = y_of(BUDGET_120).round();
        out.push((BUDGET_120, "120 fps", y, y60.is_none_or(|a| y - a >= BUDGET_LABEL)));
    }
    if let Some(y) = y60 {
        out.push((BUDGET_60, "60 fps", y, true));
    }
    out
}

/// The last frames as bars of CPU and GPU time. A click selects a frame, a
/// drag a range; a click on the only selected frame follows the newest again.
pub struct Bars {
    shared: Arc<Shared>,
    /// The bar under the pointer (an index into `Model::bars`).
    hover: Option<usize>,
    /// Where a drag began (a frame index).
    anchor: Option<u64>,
}

impl Bars {
    /// The bars are left aligned and as wide as fits, from 3 to 14 pixels;
    /// when there are too many, the oldest are left out. Returns the index
    /// of the first bar on show and the width of a bar, for `count` bars
    /// in a widget `width` wide.
    pub fn fit(count: usize, width: f32) -> (usize, f32) {
        let bar = (width / count.max(1) as f32).clamp(3.0, 14.0).floor();
        let room = (width / bar) as usize;
        (count.saturating_sub(room), bar)
    }

    /// The bar at `x` of a widget `width` wide (an index into `Model::bars`).
    fn bar_at(m: &Model, width: f32, x: f32) -> Option<usize> {
        let (first, bar) = Bars::fit(m.bars.len(), width);
        let i = first + (x.max(0.0) / bar) as usize;
        (!m.bars.is_empty()).then(|| i.min(m.bars.len() - 1))
    }
}

impl NativeWidget for Bars {
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        tool_scope!(self.shared, "profiler.paint.bars");
        let m = self.shared.model();
        let (c, size) = (Colors::of(cx), cx.size());
        p.rect(Rect::new(0.0, 0.0, size.width, size.height), c.bg);
        let (first, bar) = Bars::fit(m.bars.len(), size.width);
        let shown = &m.bars[first..];
        let (muted, fg) = (mono(cx, c.muted), mono(cx, c.fg));

        // the time scale: the highest bar, and always the 120 fps line
        let peak = shown.iter().map(|f| f.cpu.max(f.gpu)).max().unwrap_or(0) as f64;
        let top = (peak * 1.2).max(BUDGET_120 * 1.25);
        let (chart_top, chart_bottom) = (18.0, size.height - 2.0);
        let y_of = |ns: f64| chart_bottom - (ns / top) as f32 * (chart_bottom - chart_top);
        for (budget, name, y, label) in budget_lines(top, y_of) {
            p.rect(Rect::new(0.0, y, size.width, 1.0), alpha(c.muted, 0x60));
            if label {
                text_right(p, &format!("{name}  {}", duration_text(budget as u64)), &muted, size.width - 6.0, y - 14.0);
            }
        }

        let selected = |index: u64| m.selection.is_some_and(|(a, b)| index >= a && index <= b);
        for (i, f) in shown.iter().enumerate() {
            let x = i as f32 * bar;
            if selected(f.index) {
                p.rect(Rect::new(x, chart_top - 2.0, bar, chart_bottom - chart_top + 4.0), alpha(c.accent, 0x38));
                p.rect(Rect::new(x, chart_top - 2.0, bar, 2.0), c.accent);
            } else if self.hover == Some(first + i) {
                p.rect(Rect::new(x, chart_top - 2.0, bar, chart_bottom - chart_top + 4.0), alpha(c.fg, 0x18));
            }
            let color = if f.cpu as f64 <= BUDGET_120 { c.ok } else if f.cpu as f64 <= BUDGET_60 { c.warn } else { c.bad };
            let y = y_of(f.cpu as f64).min(chart_bottom - 2.0);
            p.rect(Rect::new(x, y, bar - 1.0, chart_bottom - y), color);
            if f.gpu > 0 {
                // the GPU's time: a thinner bar in front
                let y = y_of(f.gpu as f64).min(chart_bottom - 2.0);
                let w = ((bar - 1.0) * 0.5).max(1.0).floor();
                p.rect(Rect::new(x + (bar - 1.0 - w).max(0.0), y, w, chart_bottom - y), c.gpu);
            }
        }

        // the numbers of one frame: under the pointer, else the selected, else the newest
        let frame = self.hover.and_then(|i| m.bars.get(i)).or_else(|| m.selection.and_then(|(a, _)| m.bar(a))).or(m.bars.last());
        if let Some(f) = frame {
            let mut x = 6.0;
            x += p.text(&format!("frame {}", f.index), &fg, x, 2.0) + 14.0;
            p.rect(Rect::new(x, 6.0, 7.0, 7.0), c.ok);
            x += 11.0;
            x += p.text(&format!("CPU {}", duration_text(f.cpu)), &fg, x, 2.0) + 14.0;
            p.rect(Rect::new(x, 6.0, 7.0, 7.0), c.gpu);
            x += 11.0;
            x += p.text(&format!("GPU {}", duration_text(f.gpu)), &fg, x, 2.0) + 14.0;
            // the whole time to the next frame, and how much of it no zone explains
            if let Some(r) = m.history.get(f.index) {
                p.rect(Rect::new(x, 6.0, 7.0, 7.0), c.bad);
                x += 11.0;
                x += p.text(&format!("gap {}   untraced {}", duration_text(r.interval as u64), duration_text(r.untraced() as u64)), &fg, x, 2.0) + 14.0;
            }
            x += 4.0;
            if !shown.is_empty() {
                let mean = shown.iter().map(|f| f.cpu).sum::<u64>() / shown.len() as u64;
                p.text(&format!("{} frames   mean CPU {}   worst {}", shown.len(), duration_text(mean), duration_text(peak as u64)), &muted, x, 2.0);
            }
        } else {
            p.text("no frames yet: the app marks a frame with rf_trace::frame_mark() after each present", &muted, 6.0, 2.0);
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        tool_scope!(self.shared, "profiler.event.bars");
        let mut m = self.shared.model();
        match *event {
            Event::PointerDown { x, button: PointerButton::Primary, .. } => {
                let Some(f) = Bars::bar_at(&m, cx.size().width, x).map(|i| m.bars[i]) else { return Handled::No };
                if m.selection == Some((f.index, f.index)) {
                    m.clear_selection();
                    self.anchor = None;
                } else {
                    m.select(f.index, f.index);
                    self.anchor = Some(f.index);
                }
                cx.request_repaint();
                Handled::Yes
            }
            Event::PointerMove { x, buttons, .. } => {
                let at = Bars::bar_at(&m, cx.size().width, x);
                if let (Some(anchor), Some(i), true) = (self.anchor, at, buttons & 1 != 0) {
                    let index = m.bars[i].index;
                    m.select(anchor, index);
                }
                if at != self.hover || buttons != 0 {
                    self.hover = at;
                    cx.request_repaint();
                }
                Handled::No
            }
            Event::PointerUp { .. } => {
                self.anchor = None;
                Handled::Yes
            }
            Event::PointerLeave => {
                self.hover = None;
                cx.request_repaint();
                Handled::No
            }
            _ => Handled::No,
        }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        Some("pointer")
    }
}

// ---- flame chart ----------------------------------------------------------------

/// The lanes of a capture as a flame chart source: the frame thread first,
/// then the other threads, the GPU, and tools last.
pub struct TraceSource<'a> {
    capture: &'a Capture,
    /// Lane to index into `Capture::threads`.
    order: Vec<u32>,
}

impl<'a> TraceSource<'a> {
    pub fn new(capture: &'a Capture) -> TraceSource<'a> {
        let mut order: Vec<u32> = (0..capture.threads.len() as u32).collect();
        let rank = |t: u32| match capture.threads[t as usize].kind {
            LaneKind::Thread if capture.frame_thread == Some(t) => 0,
            LaneKind::Thread => 1,
            LaneKind::Gpu => 2,
            LaneKind::Tool => 3,
            LaneKind::GpuTool => 4,
        };
        order.sort_by_key(|&t| rank(t));
        TraceSource { capture, order }
    }
}

impl FlameSource for TraceSource<'_> {
    fn lane_count(&self) -> usize {
        self.order.len()
    }
    fn lane_name(&self, lane: usize) -> String {
        let t = &self.capture.threads[self.order[lane] as usize];
        match t.kind {
            LaneKind::Thread if self.capture.frame_thread == Some(self.order[lane]) => format!("{}  (frames)", t.name),
            LaneKind::Thread => t.name.clone(),
            LaneKind::Gpu => format!("{}  (GPU time on the CPU clock)", t.name),
            LaneKind::Tool => format!("{}  (the viewer's own work, not the app's)", t.name),
            LaneKind::GpuTool => format!("{}  (the viewer's own GPU work, not the app's)", t.name),
        }
    }
    fn rows_in(&self, lane: usize, from: f64, to: f64) -> usize {
        let t = &self.capture.threads[self.order[lane] as usize];
        let (from, to) = (from.max(0.0) as u64, to.max(0.0).ceil() as u64);
        (0..t.rows.len()).rev().find(|&d| t.zones_in(d, from, to).next().is_some()).map_or(0, |d| d + 1)
    }
    fn boxes(&self, lane: usize, row: usize, from: f64, to: f64, f: &mut dyn FnMut(FlameBox)) {
        let t = &self.capture.threads[self.order[lane] as usize];
        for z in t.zones_in(row, from.max(0.0) as u64, to.max(0.0).ceil() as u64) {
            f(FlameBox { start: z.start as f64, end: z.end as f64, id: z.name });
        }
    }
    fn label(&self, id: u32) -> &str {
        self.capture.name(id)
    }
    fn detail(&self, b: &FlameBox) -> String {
        duration_text((b.end - b.start) as u64)
    }
}

/// The flame chart of the selected frames. Ctrl+wheel zooms at the
/// pointer, a drag pans, the wheel scrolls the lanes, Shift+wheel pans. A
/// click on a zone makes all zones of its name stand out.
pub struct Flame {
    shared: Arc<Shared>,
    /// Height of all lanes, from the last paint.
    content: f32,
    scroll: f32,
    /// A drag: where it began, where the pointer was last, and whether it
    /// moved far enough to be a pan and not a click.
    drag: Option<(f32, f32, bool)>,
    pointer: (f32, f32),
}

impl Flame {
    fn hit(&self, m: &Model, width: f32, x: f32, y: f32) -> Option<Hit> {
        let source = TraceSource::new(m.capture());
        let (from, to) = m.axis.view();
        let (lanes, _) = flame::layout(&source, from, to);
        let (lane, row, b) = flame::hit(&source, &lanes, &m.axis, width, self.scroll, x, y)?;
        Some(Hit { thread: source.order[lane], depth: row as u16, zone: ZoneRec { start: b.start as u64, end: b.end as u64, name: b.id } })
    }

    fn tooltip(&self, cx: &WidgetCx, p: &mut Painter, c: &Colors, m: &Model, hit: &Hit) {
        let capture = m.capture();
        let Some(thread) = capture.threads.get(hit.thread as usize) else { return };
        let lines = [
            capture.name(hit.zone.name).to_string(),
            format!("{}   self {}", duration_text(hit.zone.duration()), duration_text(thread.self_time(hit.depth as usize, &hit.zone))),
            format!("{}   depth {}   at {}", thread.name, hit.depth, duration_text((hit.zone.start as f64 - m.origin).max(0.0) as u64)),
        ];
        let size = cx.size();
        let (fg, muted) = (mono(cx, c.fg), mono(cx, c.muted));
        let layouts: Vec<_> = lines.iter().enumerate().map(|(i, l)| p.text_layout(l, if i == 0 { &fg } else { &muted }, None)).collect();
        let w = layouts.iter().enumerate().map(|(i, l)| l.width() + if i == 0 { 13.0 } else { 0.0 }).fold(0.0, f32::max) + 16.0;
        let h = lines.len() as f32 * 15.0 + 10.0;
        // next to the pointer, inside the widget
        let x = (self.pointer.0 + 14.0).min(size.width - w - 4.0).max(4.0);
        let y = if self.pointer.1 + 20.0 + h > size.height { self.pointer.1 - h - 8.0 } else { self.pointer.1 + 20.0 }.max(2.0);
        p.shadow(Rect::new(x, y + 2.0, w, h), 5.0, 10.0, 0x8000_0000);
        p.rounded_rect(Rect::new(x, y, w, h), 5.0, c.tip);
        p.border(Rect::new(x, y, w, h), 5.0, 1.0, c.line);
        p.rect(Rect::new(x + 8.0, y + 9.0, 8.0, 8.0), flame::color_of(capture.name(hit.zone.name)));
        p.draw_text(&layouts[0], x + 21.0, y + 5.0, c.fg);
        for (i, line) in layouts.iter().enumerate().skip(1) {
            p.draw_text(line, x + 8.0, y + 5.0 + i as f32 * 15.0, c.muted);
        }
    }
}

impl NativeWidget for Flame {
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        tool_scope!(self.shared, "profiler.paint.flame");
        let m = self.shared.model();
        let (c, size) = (Colors::of(cx), cx.size());
        p.rect(Rect::new(0.0, 0.0, size.width, size.height), c.bg);
        let source = TraceSource::new(m.capture());
        let (from, to) = m.axis.view();
        let (lanes, content) = flame::layout(&source, from, to);
        self.content = content;
        self.scroll = self.scroll.clamp(0.0, (content - size.height).max(0.0));

        // grid lines where the ruler has its labels
        let step = m.grid.0.max(1.0);
        let mut t = ((from - m.origin) / step).ceil() * step + m.origin;
        while t <= to {
            p.rect(Rect::new(m.axis.pixel_of(t, size.width as f64).round() as f32, 0.0, 1.0, size.height), alpha(c.line, 0x90));
            t += step;
        }
        // where frames end, when more than one is on show
        for f in m.bars.iter().filter(|f| (f.end as f64) > from && (f.end as f64) < to) {
            p.rect(Rect::new(m.axis.pixel_of(f.end as f64, size.width as f64).round() as f32, 0.0, 1.0, size.height), alpha(c.accent, 0x70));
        }

        let colors = FlameColors { text: c.fg, muted: c.muted, line: c.line, header: alpha(c.header, 0xA0), accent: c.accent };
        let hover = m.hover.and_then(|h| Some((source.order.iter().position(|&t| t == h.thread)?, h.depth as usize, h.zone.start as f64)));
        flame::paint(p, &source, &lanes, &m.axis, size.width, size.height, self.scroll, &cx.text_style(), &colors, Marks { highlight: m.highlight, hover });
        if lanes.is_empty() {
            p.text("nothing recorded in this range", &mono(cx, c.muted), 8.0, 6.0);
        }
        if let Some(hit) = &m.hover {
            self.tooltip(cx, p, &c, &m, hit);
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        tool_scope!(self.shared, "profiler.event.flame");
        let mut m = self.shared.model();
        let size = cx.size();
        match *event {
            Event::Wheel { x, dy, mods, .. } => {
                if mods.ctrl {
                    m.pin();
                    if flame::wheel_zoom(&mut m.axis, x, size.width, dy) {
                        m.hover = None;
                        m.touch();
                    }
                } else if mods.shift {
                    m.pin();
                    if flame::drag_pan(&mut m.axis, -dy, size.width) {
                        m.touch();
                    }
                } else {
                    let max = (self.content - size.height).max(0.0);
                    let scroll = (self.scroll + dy).clamp(0.0, max);
                    if scroll == self.scroll {
                        return Handled::No; // at the end: the page may scroll
                    }
                    self.scroll = scroll;
                }
                cx.request_repaint();
                Handled::Yes
            }
            Event::PointerDown { x, y, button: PointerButton::Primary, .. } => {
                self.drag = Some((x, x, false));
                self.pointer = (x, y);
                Handled::Yes
            }
            Event::PointerMove { x, y, buttons, .. } => {
                self.pointer = (x, y);
                if let (Some((start, last, moved)), true) = (self.drag, buttons & 1 != 0) {
                    let moved = moved || (x - start).abs() > 3.0;
                    if moved {
                        m.pin();
                        m.hover = None;
                        if flame::drag_pan(&mut m.axis, x - last, size.width) {
                            m.touch();
                        }
                        cx.request_repaint();
                    }
                    self.drag = Some((start, x, moved));
                    return Handled::Yes;
                }
                let hit = self.hit(&m, size.width, x, y);
                if hit.is_some() {
                    m.pin(); // the user looks at this frame: it stays while new ones come
                }
                if hit != m.hover || hit.is_some() {
                    m.hover = hit;
                    cx.request_repaint();
                }
                Handled::No
            }
            Event::PointerUp { x, y, button: PointerButton::Primary, .. } => {
                if let Some((_, _, false)) = self.drag.take() {
                    // a click: the zones of this name stand out (again: no more)
                    match self.hit(&m, size.width, x, y) {
                        Some(hit) => m.toggle_highlight(hit.zone.name),
                        None if m.highlight.is_some() => {
                            m.highlight = None;
                            m.touch();
                        }
                        None => {}
                    }
                    cx.request_repaint();
                }
                Handled::Yes
            }
            Event::PointerLeave => {
                if m.hover.take().is_some() {
                    cx.request_repaint();
                }
                Handled::No
            }
            _ => Handled::No,
        }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        Some(if self.drag.is_some_and(|d| d.2) { "grabbing" } else { "default" })
    }
}

// ---- zone table -----------------------------------------------------------------

const TABLE_HEADER: f32 = 22.0;
const TABLE_ROW: f32 = 20.0;
/// The number columns, from the right edge: column, title, width.
const NUMBERS: [(Column, &str, f32); 5] =
    [(Column::Count, "Count", 62.0), (Column::Total, "Total", 84.0), (Column::Average, "Average", 84.0), (Column::Max, "Max", 84.0), (Column::SelfTime, "Self", 84.0)];

/// Zones by name: count, total, average, max and self time. A click on a
/// column title sorts; a click on a row makes its zones stand out in the
/// flame chart.
pub struct Table {
    shared: Arc<Shared>,
    scroll: f32,
    /// The row under the pointer.
    hover: Option<usize>,
}

impl Table {
    /// The left edge of each number column for a widget `width` wide.
    fn columns(width: f32) -> [f32; 5] {
        let mut x = width - NUMBERS.iter().map(|c| c.2).sum::<f32>() - 8.0;
        NUMBERS.map(|(_, _, w)| {
            x += w;
            x - w
        })
    }

    fn column_at(width: f32, x: f32) -> Column {
        let edges = Table::columns(width);
        match edges.iter().rposition(|&e| x >= e) {
            Some(i) => NUMBERS[i].0,
            None => Column::Name,
        }
    }

    fn row_at(&self, m: &Model, y: f32) -> Option<usize> {
        let i = ((y - TABLE_HEADER + self.scroll) / TABLE_ROW).floor();
        (y >= TABLE_HEADER && i >= 0.0 && (i as usize) < m.rows.len()).then_some(i as usize)
    }

    fn value(row: &ZoneStat, column: Column) -> String {
        match column {
            Column::Name => row.label.clone(),
            Column::Count => row.count.to_string(),
            Column::Total => duration_text(row.total),
            Column::Average => duration_text(row.average()),
            Column::Max => duration_text(row.max),
            Column::SelfTime => duration_text(row.self_time),
        }
    }
}

impl NativeWidget for Table {
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        tool_scope!(self.shared, "profiler.paint.table");
        let m = self.shared.model();
        let (c, size) = (Colors::of(cx), cx.size());
        p.rect(Rect::new(0.0, 0.0, size.width, size.height), c.bg);
        let edges = Table::columns(size.width);
        let (fg, muted) = (mono(cx, c.fg), mono(cx, c.muted));
        self.scroll = self.scroll.clamp(0.0, (m.rows.len() as f32 * TABLE_ROW - (size.height - TABLE_HEADER)).max(0.0));

        // rows in view
        let largest = m.rows.iter().map(|r| r.total).max().unwrap_or(1).max(1);
        p.push_clip(Rect::new(0.0, TABLE_HEADER, size.width, size.height - TABLE_HEADER), 0.0);
        let first = (self.scroll / TABLE_ROW) as usize;
        for (i, row) in m.rows.iter().enumerate().skip(first) {
            let y = TABLE_HEADER + i as f32 * TABLE_ROW - self.scroll;
            if y > size.height {
                break;
            }
            let chosen = m.highlight == Some(row.name);
            if chosen {
                p.rect(Rect::new(0.0, y, size.width, TABLE_ROW), alpha(c.accent, 0x40));
            } else if self.hover == Some(i) {
                p.rect(Rect::new(0.0, y, size.width, TABLE_ROW), alpha(c.fg, 0x14));
            }
            // how much of the largest total this row is
            let share = (row.total as f32 / largest as f32) * (NUMBERS[1].2 - 8.0);
            p.rect(Rect::new(edges[1] + 4.0, y + TABLE_ROW - 3.0, share.max(1.0), 2.0), alpha(c.accent, 0xB0));
            p.rounded_rect(Rect::new(8.0, y + 6.0, 8.0, 8.0), 2.0, flame::color_of(&row.label));
            text_fit(p, &row.label, &fg, edges[0] - 30.0, 22.0, y + 3.0);
            for (k, (column, _, w)) in NUMBERS.iter().enumerate() {
                text_right(p, &Table::value(row, *column), if *column == m.sort.0 { &fg } else { &muted }, edges[k] + w - 6.0, y + 3.0);
            }
        }
        p.pop_clip();
        if m.rows.is_empty() {
            p.text(if m.filter.is_empty() { "no zones in this range" } else { "no zone name has this text" }, &muted, 8.0, TABLE_HEADER + 6.0);
        }

        // the titles; the sort column has an arrow
        p.rect(Rect::new(0.0, 0.0, size.width, TABLE_HEADER), c.header);
        p.rect(Rect::new(0.0, TABLE_HEADER - 1.0, size.width, 1.0), c.line);
        let title = |p: &mut Painter, column: Column, name: &str, right: Option<f32>| {
            let sorted = m.sort.0 == column;
            let style = if sorted { &fg } else { &muted };
            let arrow = if !sorted { "" } else if m.sort.1 { " ↓" } else { " ↑" };
            let text = format!("{name}{arrow}");
            match right {
                Some(right) => text_right(p, &text, style, right, 4.0),
                None => drop(p.text(&text, style, 8.0, 4.0)),
            }
        };
        title(p, Column::Name, &format!("Zone ({})", m.rows.len()), None);
        for (k, (column, name, w)) in NUMBERS.iter().enumerate() {
            title(p, *column, name, Some(edges[k] + w - 6.0));
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        tool_scope!(self.shared, "profiler.event.table");
        let mut m = self.shared.model();
        let size = cx.size();
        match *event {
            Event::Wheel { dy, .. } => {
                let max = (m.rows.len() as f32 * TABLE_ROW - (size.height - TABLE_HEADER)).max(0.0);
                let scroll = (self.scroll + dy).clamp(0.0, max);
                if scroll == self.scroll {
                    return Handled::No;
                }
                self.scroll = scroll;
                cx.request_repaint();
                Handled::Yes
            }
            Event::PointerDown { x, y, button: PointerButton::Primary, .. } => {
                if y < TABLE_HEADER {
                    m.sort_by(Table::column_at(size.width, x));
                    self.scroll = 0.0;
                } else if let Some(i) = self.row_at(&m, y) {
                    let name = m.rows[i].name;
                    m.toggle_highlight(name);
                }
                cx.request_repaint();
                Handled::Yes
            }
            Event::PointerMove { y, .. } => {
                let at = self.row_at(&m, y);
                if at != self.hover {
                    self.hover = at;
                    cx.request_repaint();
                }
                Handled::No
            }
            Event::PointerLeave => {
                self.hover = None;
                cx.request_repaint();
                Handled::No
            }
            _ => Handled::No,
        }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        Some("pointer")
    }
}

// ---- counters -------------------------------------------------------------------

const CELL_WIDTH: f32 = 176.0;
const CELL_HEIGHT: f32 = 48.0;

/// Every counter as a small graph over the time of the frame bars, with
/// its newest value and its range. Hover shows the value at a time.
pub struct Counters {
    shared: Arc<Shared>,
    scroll: f32,
    content: f32,
    /// The pointer, while it is over the widget.
    pointer: Option<(f32, f32)>,
}

/// Where the graphs are, for a widget `width` wide.
struct Grid {
    per_row: usize,
    cell: f32,
    /// The time the graphs cover: the time of the bars.
    from: u64,
    to: u64,
}

impl Grid {
    fn of(m: &Model, width: f32) -> Grid {
        let (from, to) = match (m.bars.first(), m.bars.last()) {
            (Some(a), Some(b)) => (a.start, b.end),
            _ => m.capture().time_range().unwrap_or((0, 1)),
        };
        let per_row = ((width / CELL_WIDTH) as usize).max(1);
        Grid { per_row, cell: width / per_row as f32, from, to: to.max(from + 1) }
    }

    /// The graph area of counter `i`: x, y, width, height.
    fn graph(&self, i: usize, scroll: f32) -> (f32, f32, f32, f32) {
        let (x, y) = ((i % self.per_row) as f32 * self.cell, (i / self.per_row) as f32 * CELL_HEIGHT - scroll);
        (x + 8.0, y + 21.0, self.cell - 18.0, CELL_HEIGHT - 28.0)
    }

    /// The time at column `col` of a graph `width` wide (the end of the column).
    fn time_at(&self, col: f32, width: f32) -> u64 {
        self.from + ((col + 1.0).max(0.0) as f64 / width as f64 * (self.to - self.from) as f64) as u64
    }
}

/// The counters sorted by name, as the graphs show them.
fn sorted_tracks(capture: &Capture) -> Vec<&Track> {
    let mut tracks: Vec<_> = capture.counters.iter().collect();
    tracks.sort_by_key(|t| capture.name(t.name));
    tracks
}

/// The value of a counter at time `t`: its last sample before.
fn value_at(track: &Track, t: u64) -> Option<f64> {
    let next = track.samples.partition_point(|s| s.0 <= t);
    next.checked_sub(1).map(|i| track.samples[i].1)
}

impl Counters {
    /// The counter value under the pointer: name, time, value.
    fn hover(&self, m: &Model, width: f32) -> Option<(u32, u64, f64)> {
        let (x, y) = self.pointer?;
        let grid = Grid::of(m, width);
        let tracks = sorted_tracks(m.capture());
        let i = (((y + self.scroll) / CELL_HEIGHT) as usize) * grid.per_row + ((x / grid.cell) as usize).min(grid.per_row - 1);
        let track = tracks.get(i)?;
        let (gx, gy, gw, gh) = grid.graph(i, self.scroll);
        if x < gx || x >= gx + gw || y < gy - 4.0 || y > gy + gh + 4.0 {
            return None;
        }
        let t = grid.time_at((x - gx).floor(), gw);
        Some((track.name, t, value_at(track, t)?))
    }
}

impl NativeWidget for Counters {
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        tool_scope!(self.shared, "profiler.paint.counters");
        let m = self.shared.model();
        let (c, size) = (Colors::of(cx), cx.size());
        p.rect(Rect::new(0.0, 0.0, size.width, size.height), c.bg);
        let capture = m.capture();
        let (fg, muted) = (mono(cx, c.fg), mono(cx, c.muted));
        if capture.counters.is_empty() {
            p.text("no counters yet", &muted, 8.0, 6.0);
            return;
        }
        let grid = Grid::of(&m, size.width);
        self.content = capture.counters.len().div_ceil(grid.per_row) as f32 * CELL_HEIGHT;
        self.scroll = self.scroll.clamp(0.0, (self.content - size.height).max(0.0));
        for (i, track) in sorted_tracks(capture).iter().enumerate() {
            let (gx, gy, gw, gh) = grid.graph(i, self.scroll);
            let (x, y) = (gx - 8.0, gy - 21.0);
            if y + CELL_HEIGHT < 0.0 || y > size.height {
                continue;
            }
            let samples = &track.samples;
            let last = samples.back().map_or(0.0, |s| s.1);
            let (lo, hi) = samples.iter().fold((f64::MAX, f64::MIN), |r, s| (r.0.min(s.1), r.1.max(s.1)));
            let lo = lo.min(0.0);
            let range = (hi - lo).max(1e-9);
            text_fit(p, capture.name(track.name), &muted, grid.cell - 70.0, x + 8.0, y + 4.0);
            text_right(p, &value_text(last), &fg, x + grid.cell - 10.0, y + 4.0);
            // one column per pixel: the last value at that time
            p.rect(Rect::new(gx, gy + gh, gw, 1.0), alpha(c.line, 0xC0));
            let color = flame::color_of(capture.name(track.name));
            let mut next = samples.partition_point(|s| s.0 < grid.from);
            let mut value = next.checked_sub(1).map(|i| samples[i].1);
            for col in 0..gw as usize {
                let t = grid.time_at(col as f32, gw);
                while next < samples.len() && samples[next].0 <= t {
                    value = Some(samples[next].1);
                    next += 1;
                }
                if let Some(v) = value {
                    let h = ((v - lo) / range) as f32 * (gh - 2.0);
                    p.rect(Rect::new(gx + col as f32, gy + gh - h - 2.0, 1.0, h + 2.0), alpha(color, 0x50));
                    p.rect(Rect::new(gx + col as f32, gy + gh - h - 2.0, 1.0, 1.5), color);
                }
            }
            // the value under the pointer, and when it was
            if let Some((name, t, v)) = m.counter_hover.filter(|h| h.0 == track.name) {
                let col = ((t - grid.from) as f64 / (grid.to - grid.from) as f64 * gw as f64) as f32 - 1.0;
                // (max before min: f32::clamp panics when the graph is under a pixel wide)
                p.rect(Rect::new(gx + col.min(gw - 1.0).max(0.0), gy - 2.0, 1.0, gh + 3.0), c.fg);
                let frame = m.bars.iter().find(|f| f.start <= t && t < f.end).map(|f| format!(" · frame {}", f.index)).unwrap_or_default();
                let text = format!("{} at {}{frame}", value_text(v), duration_text(t - grid.from));
                let layout = p.text_layout(&text, &fg, None);
                let w = layout.width() + 10.0;
                // a tip wider than the cell starts at its left edge (f32::clamp
                // panics when the right limit is left of the left one)
                let tx = (gx + col - w / 2.0).min(x + grid.cell - w - 2.0).max(x + 2.0);
                p.rounded_rect(Rect::new(tx, y + 2.0, w, 16.0), 3.0, c.tip);
                p.border(Rect::new(tx, y + 2.0, w, 16.0), 3.0, 1.0, c.line);
                p.draw_text(&layout, tx + 5.0, y + 3.0, c.fg);
                debug_assert_eq!(name, track.name);
            }
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        tool_scope!(self.shared, "profiler.event.counters");
        let mut m = self.shared.model();
        let width = cx.size().width;
        match *event {
            Event::Wheel { dy, .. } => {
                let scroll = (self.scroll + dy).clamp(0.0, (self.content - cx.size().height).max(0.0));
                if scroll == self.scroll {
                    return Handled::No;
                }
                self.scroll = scroll;
            }
            Event::PointerMove { x, y, .. } => self.pointer = Some((x, y)),
            Event::PointerLeave => self.pointer = None,
            _ => return Handled::No,
        }
        let hover = self.hover(&m, width);
        if hover != m.counter_hover || matches!(event, Event::Wheel { .. }) {
            m.counter_hover = hover;
            cx.request_repaint();
        }
        if matches!(event, Event::Wheel { .. }) { Handled::Yes } else { Handled::No }
    }
}

// ---- memory ---------------------------------------------------------------------

/// The height of the graph of totals at the top of the memory pane.
pub const MEMORY_GRAPH: f32 = 46.0;

/// The memory pane: a graph of the total over time, then the categories
/// (or the last diff, or the allocations per zone). The wheel scrolls the
/// rows.
pub struct Memory {
    shared: Arc<Shared>,
    scroll: f32,
}

/// A row of the memory pane: its text and number columns, and how it looks.
struct MemoryLine {
    label: String,
    numbers: [String; 4],
    /// A detail under a category: indented, muted.
    detail: bool,
    /// A leak hint, or growth in a diff: in the warning color.
    warn: bool,
}

impl Memory {
    /// The column titles and the rows of the view on show, and a note
    /// for when there are no rows.
    fn lines(m: &Model) -> ([&'static str; 5], Vec<MemoryLine>, String) {
        let mem = &m.memory;
        match mem.view {
            MemoryView::Table => {
                let rows = mem.rows().into_iter().map(|r| MemoryLine {
                    warn: mem.hinted(&r.category),
                    label: if mem.hinted(&r.category) { format!("{}  leak?", r.category) } else { r.category },
                    numbers: [bytes_text(r.bytes), bytes_text(r.peak), change_text(r.change), r.count.to_string()],
                    detail: false,
                });
                (["Category", "Bytes", "Peak", "Change", "Count"], rows.collect(), "no memory sample yet".into())
            }
            MemoryView::Diff => {
                let rows = mem.diff.iter().flat_map(|d| &d.2).map(|c| MemoryLine {
                    label: if c.key.is_empty() { c.category.clone() } else { c.key.clone() },
                    numbers: [change_text(c.bytes()), format!("{:+}", c.count()), bytes_text(c.bytes_after), c.count_after.to_string()],
                    detail: !c.key.is_empty(),
                    warn: c.bytes() > 0 && c.key.is_empty(),
                });
                let note = if mem.diff.is_some() { "nothing changed since the snapshot" } else { "take a snapshot, then Diff shows what grew since" };
                (["Since the snapshot", "Change", "Items", "Now", "Count"], rows.collect(), note.into())
            }
            MemoryView::Allocs => {
                let (from, to) = m.shown_range();
                let c = m.capture();
                let frames = m.bars.iter().filter(|f| f.end > from && f.start < to).count().max(1) as u64;
                let rows = c.allocs_by_zone(from, to).into_iter().map(|(name, count, bytes)| MemoryLine {
                    label: c.name(name).to_string(),
                    numbers: [count.to_string(), bytes_text(bytes), (count / frames).to_string(), bytes_text(bytes / frames)],
                    detail: false,
                    warn: false,
                });
                let note = if rf_trace::heap().is_some() { "no allocations in zones in the frames on show" } else { "allocations per zone need rf-trace's feature alloc and its counting allocator" };
                (["Zone", "Allocs", "Bytes", "Per frame", "Bytes/frame"], rows.collect(), note.into())
            }
        }
    }

    /// The left edge of each number column for a widget `width` wide.
    fn columns(width: f32) -> [f32; 4] {
        const W: [f32; 4] = [76.0, 76.0, 76.0, 64.0];
        let mut x = width - W.iter().sum::<f32>() - 8.0;
        W.map(|w| {
            x += w;
            x - w
        })
    }

    fn content(m: &Model) -> f32 {
        Memory::lines(m).1.len() as f32 * TABLE_ROW
    }

    /// The graph of the total (and of the heap, when counted) over time.
    fn graph(&self, m: &Model, cx: &WidgetCx, p: &mut Painter, c: &Colors, width: f32) {
        let mem = &m.memory;
        let (fg, muted) = (mono(cx, c.fg), mono(cx, c.muted));
        p.rect(Rect::new(0.0, 0.0, width, MEMORY_GRAPH), c.header);
        let history = mem.monitor.history();
        let total = mem.usage.total();
        let mut left = format!("total {}", bytes_text(total));
        if let Some(h) = mem.usage.heap {
            left += &format!(" · heap {} in {} blocks", bytes_text(h.live), h.blocks);
        }
        p.text(&left, &fg, 8.0, 3.0);
        let peak = history.iter().map(|h| h.1.max(h.2)).max().unwrap_or(0);
        text_right(p, &format!("peak {}", bytes_text(peak)), &muted, width - 8.0, 3.0);
        let (gx, gy, gw, gh) = (8.0, 20.0, width - 16.0, MEMORY_GRAPH - 24.0);
        p.rect(Rect::new(gx, gy + gh, gw, 1.0), alpha(c.line, 0xC0));
        let (Some(first), Some(last)) = (history.front(), history.back()) else { return };
        let span = (last.0 - first.0).max(1e-9);
        let top = peak.max(1) as f64;
        // one column per pixel: the last sample at that time
        let mut next = 0;
        let mut value = None;
        for col in 0..gw as usize {
            let t = first.0 + (col as f64 + 1.0) / gw as f64 * span;
            while next < history.len() && history[next].0 <= t + 1e-9 {
                value = Some(history[next]);
                next += 1;
            }
            let Some((_, total, heap)) = value else { continue };
            let h = (total as f64 / top) as f32 * gh;
            p.rect(Rect::new(gx + col as f32, gy + gh - h, 1.0, h), alpha(c.accent, 0x50));
            p.rect(Rect::new(gx + col as f32, gy + gh - h, 1.0, 1.5), c.accent);
            if heap > 0 {
                let h = (heap as f64 / top) as f32 * gh;
                p.rect(Rect::new(gx + col as f32, gy + gh - h, 1.0, 1.5), c.gpu);
            }
        }
    }
}

impl NativeWidget for Memory {
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        tool_scope!(self.shared, "profiler.paint.memory");
        let m = self.shared.model();
        let (c, size) = (Colors::of(cx), cx.size());
        p.rect(Rect::new(0.0, 0.0, size.width, size.height), c.bg);
        self.graph(&m, cx, p, &c, size.width);
        let (titles, lines, note) = Memory::lines(&m);
        let top = MEMORY_GRAPH + TABLE_HEADER;
        let edges = Memory::columns(size.width);
        let (fg, muted, warn) = (mono(cx, c.fg), mono(cx, c.muted), mono(cx, c.warn));
        self.scroll = self.scroll.clamp(0.0, (lines.len() as f32 * TABLE_ROW - (size.height - top)).max(0.0));
        p.push_clip(Rect::new(0.0, top, size.width, (size.height - top).max(0.0)), 0.0);
        let first = (self.scroll / TABLE_ROW) as usize;
        for (i, line) in lines.iter().enumerate().skip(first) {
            let y = top + i as f32 * TABLE_ROW - self.scroll;
            if y > size.height {
                break;
            }
            let style = if line.warn { &warn } else if line.detail { &muted } else { &fg };
            let indent = if line.detail { 20.0 } else { 8.0 };
            text_fit(p, &line.label, style, edges[0] - indent - 6.0, indent, y + 3.0);
            for (k, n) in line.numbers.iter().enumerate() {
                let w = edges.get(k + 1).copied().unwrap_or(size.width - 8.0) - edges[k];
                text_right(p, n, if k == 0 { style } else { &muted }, edges[k] + w - 6.0, y + 3.0);
            }
        }
        p.pop_clip();
        if lines.is_empty() {
            p.text(&note, &muted, 8.0, top + 6.0);
        }
        p.rect(Rect::new(0.0, MEMORY_GRAPH, size.width, TABLE_HEADER), c.header);
        p.rect(Rect::new(0.0, MEMORY_GRAPH + TABLE_HEADER - 1.0, size.width, 1.0), c.line);
        let title = match (m.memory.view, &m.memory.diff) {
            (MemoryView::Diff, Some((from, to, _))) => format!("{} ({} s)", titles[0], fmt_secs(to - from)),
            _ => titles[0].to_string(),
        };
        text_fit(p, &title, &fg, edges[0] - 14.0, 8.0, MEMORY_GRAPH + 4.0);
        for k in 0..4 {
            let w = edges.get(k + 1).copied().unwrap_or(size.width - 8.0) - edges[k];
            text_right(p, titles[k + 1], &muted, edges[k] + w - 6.0, MEMORY_GRAPH + 4.0);
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        tool_scope!(self.shared, "profiler.event.memory");
        if let Event::Wheel { dy, .. } = *event {
            let m = self.shared.model();
            let max = (Memory::content(&m) - (cx.size().height - MEMORY_GRAPH - TABLE_HEADER)).max(0.0);
            let scroll = (self.scroll + dy).clamp(0.0, max);
            if scroll != self.scroll {
                self.scroll = scroll;
                cx.request_repaint();
                return Handled::Yes;
            }
        }
        Handled::No
    }
}

/// Seconds with one decimal.
fn fmt_secs(s: f64) -> String {
    format!("{:.1}", s.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frame bars' scale as `Bars::paint` makes it: `top` ns over a
    /// chart from y 18 to y 158.
    fn lines(top: f64) -> Vec<(f64, &'static str, f32, bool)> {
        let (chart_top, chart_bottom) = (18.0, 158.0);
        budget_lines(top, |ns| chart_bottom - (ns / top) as f32 * (chart_bottom - chart_top))
    }

    fn labels(top: f64) -> Vec<(&'static str, bool)> {
        lines(top).iter().map(|l| (l.1, l.3)).collect()
    }

    #[test]
    fn the_budget_labels_never_overlap() {
        // a short scale: the lines are far apart, both have a label
        assert_eq!(labels(BUDGET_60 * 1.5), [("120 fps", true), ("60 fps", true)]);
        // only the 120 fps line is under the scale
        assert_eq!(labels(BUDGET_120 * 1.25), [("120 fps", true)]);
        // a 500 ms frame: the lines are close; only the 60 fps label shows
        assert_eq!(labels(500e6), [("120 fps", false), ("60 fps", true)]);
        let tall = lines(500e6);
        assert!(tall[0].2 - tall[1].2 < BUDGET_LABEL, "the lines are closer than a label: {tall:?}");
        // when both labels show, they are a label's height apart
        for ms in [10.0, 20.0, 40.0, 80.0, 160.0, 320.0, 1000.0] {
            let l = lines(ms * 1e6);
            if l.len() == 2 && l[0].3 && l[1].3 {
                assert!(l[0].2 - l[1].2 >= BUDGET_LABEL, "{ms} ms: {l:?}");
            }
        }
    }
}
