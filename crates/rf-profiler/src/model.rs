//! What the viewer shows: the capture, the frames of the bar graph, the
//! selection, the time axis of the flame chart and the rows of the table.
//! No UI code: the widgets read and change this, the tests check it.

use crate::history::History;
use rf_timeline::TimeAxis;
use rf_trace::{Capture, Collector, Frame, LaneKind, ZoneRec};
use std::collections::HashMap;

/// Most frames in the bar graph. The frame history (history.rs) keeps
/// the numbers of many more frames.
pub const MAX_BARS: usize = 400;
/// The deepest zoom of the flame chart, in nanoseconds.
const MIN_SPAN: f64 = 200.0;

/// One bar of the frame graph. Times are nanoseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameStat {
    /// `rf_trace::Frame::index`.
    pub index: u64,
    pub start: u64,
    pub end: u64,
    /// Time the frame's thread spent in zones, without the viewer's own work.
    pub cpu: u64,
    /// Time the GPU worked on the frame: the GPU work the frame submitted
    /// (whenever it ran), without the viewer's own GPU work.
    pub gpu: u64,
}

/// A column of the zone table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    Count,
    Total,
    Average,
    Max,
    SelfTime,
}

/// One row of the zone table: all zones of one name in the shown range.
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneStat {
    /// The name id in the capture.
    pub name: u32,
    pub label: String,
    pub count: u64,
    pub total: u64,
    pub max: u64,
    /// Time not spent in child zones.
    pub self_time: u64,
}

impl ZoneStat {
    pub fn average(&self) -> u64 {
        self.total / self.count.max(1)
    }
}

/// A zone under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Index into `Capture::threads`.
    pub thread: u32,
    pub depth: u16,
    pub zone: ZoneRec,
}

pub struct Model {
    pub collector: Collector,
    /// A capture that does not change: the viewer is paused, or shows a
    /// loaded file.
    pub frozen: Option<Capture>,
    /// The frames of the bar graph, oldest first.
    pub bars: Vec<FrameStat>,
    /// The selected frames: first and last `FrameStat::index`. `None`
    /// follows the newest frame.
    pub selection: Option<(u64, u64)>,
    /// The time axis of the flame chart, in nanoseconds of the capture.
    pub axis: TimeAxis,
    /// The time the ruler calls 0.
    pub origin: f64,
    /// The ruler's steps (nanoseconds between labels, minor ticks per
    /// label), for the grid lines of the flame chart.
    pub grid: (f64, u32),
    pub hover: Option<Hit>,
    /// The counter value under the pointer: name, time, value.
    pub counter_hover: Option<(u32, u64, f64)>,
    /// The zone name chosen in the table or the flame chart: its zones
    /// stand out.
    pub highlight: Option<u32>,
    /// The table's sort column, and whether the largest comes first.
    pub sort: (Column, bool),
    pub filter: String,
    pub rows: Vec<ZoneStat>,
    /// Counts changes the widgets and the toolbar have to show.
    pub version: u64,
    /// The memory pane (memory.rs).
    pub memory: crate::memory::MemoryModel,
    /// The gap of every frame of the last seconds, split into parts
    /// (history.rs).
    pub history: History,
    /// Something to tell the user, shown as the toolbar's status text.
    pub note: Option<String>,
}

impl Model {
    pub fn new(keep_seconds: f64) -> Model {
        Model {
            collector: Collector::new(keep_seconds),
            frozen: None,
            bars: Vec::new(),
            selection: None,
            axis: TimeAxis::new(0.0, 1.0, MIN_SPAN),
            origin: 0.0,
            grid: (1.0, 1),
            hover: None,
            counter_hover: None,
            highlight: None,
            sort: (Column::Total, true),
            filter: String::new(),
            rows: Vec::new(),
            version: 0,
            memory: Default::default(),
            history: History::new(crate::history::KEEP_SECONDS),
            note: None,
        }
    }

    /// The capture on show: the frozen one, else the live one.
    pub fn capture(&self) -> &Capture {
        self.frozen.as_ref().unwrap_or(self.collector.capture())
    }

    pub fn touch(&mut self) {
        self.version += 1;
    }

    /// Show `capture` and nothing live (a pause, a loaded file).
    pub fn freeze(&mut self, capture: Capture) {
        self.frozen = Some(capture);
        self.selection = None;
        self.hover = None;
        self.highlight = None;
        self.refresh(true);
    }

    /// Back to the live capture.
    pub fn unfreeze(&mut self) {
        self.frozen = None;
        self.selection = None;
        self.hover = None;
        self.refresh(true);
    }

    /// Bring the bars and the table up to date with the capture. With
    /// `fit` (or while the newest frame is followed) the flame chart shows
    /// the whole selection again.
    pub fn refresh(&mut self, fit: bool) {
        let c = self.capture();
        let skip = c.frames.len().saturating_sub(MAX_BARS);
        let gpu = GpuTimes::of(c);
        let wait = wait_name(c);
        let bars: Vec<FrameStat> = c.frames.iter().skip(skip).map(|f| frame_stat(c, f, &gpu, wait)).collect();
        self.bars = bars;
        // a selection that scrolled out of the capture is gone
        if let Some((a, b)) = self.selection {
            let first = self.bars.first().map_or(u64::MAX, |f| f.index);
            let last = self.bars.last().map_or(0, |f| f.index);
            self.selection = (b >= first && a <= last).then(|| (a.max(first), b.min(last)));
        }
        if fit {
            self.fit();
        } else if self.selection.is_none() {
            self.follow();
        }
        self.refresh_rows();
        self.touch();
    }

    /// The time range of the selection (or of the newest frame, or of the
    /// whole capture when it has no frames): where something happens.
    pub fn shown_range(&self) -> (u64, u64) {
        let c = self.capture();
        let (start, end) = match (self.selection, self.bars.last()) {
            (Some((a, b)), _) => {
                let frames = self.bars.iter().filter(|f| f.index >= a && f.index <= b);
                frames.fold((u64::MAX, 0), |r, f| (r.0.min(f.start), r.1.max(f.end)))
            }
            (None, Some(last)) => (last.start, last.end),
            (None, None) => return c.time_range().unwrap_or((0, 1)),
        };
        let (lo, hi) = active_range(c, start, end);
        // the GPU work the frames submitted, also when it ran later
        let (first, last) = match (self.selection, self.bars.last()) {
            (Some(s), _) => s,
            (None, Some(f)) => (f.index, f.index),
            (None, None) => (1, 0),
        };
        let work = c.work.iter().filter(|w| w.frame >= first && w.frame <= last).map(|w| w.end).max().unwrap_or(0);
        (lo, hi.max(work))
    }

    /// Make the flame chart show the whole selection.
    pub fn fit(&mut self) {
        let (start, end) = self.shown_range();
        let margin = (end - start).max(1) as f64 * 0.01;
        self.origin = start as f64;
        self.axis = TimeAxis::new(start as f64 - margin, end as f64 + margin, MIN_SPAN);
    }

    /// Show the newest frame. While it fits the scale of the frame shown
    /// before, the scale stays: the ruler and the eye need no new start
    /// with every frame.
    fn follow(&mut self) {
        let (start, end) = self.shown_range();
        let need = (end - start).max(1) as f64 * 1.02;
        let (first, last) = self.axis.range();
        let (before, scale) = (first - self.origin, last - first);
        if self.axis.view() == (first, last) && scale >= need && scale <= need * 2.5 {
            self.origin = start as f64;
            self.axis = TimeAxis::new(start as f64 + before, start as f64 + before + scale, MIN_SPAN);
        } else {
            self.fit();
        }
    }

    /// Select the frames from index `a` to `b` (in any order).
    pub fn select(&mut self, a: u64, b: u64) {
        let selection = Some((a.min(b), a.max(b)));
        if self.selection != selection {
            self.selection = selection;
            self.hover = None;
            self.fit();
            self.refresh_rows();
            self.touch();
        }
    }

    /// Select frame `index` of the history (a click in the gap graph or in
    /// the list of the slowest frames). Only a frame whose zones are still
    /// in the capture can be shown: for an older one the status text says
    /// so and nothing is selected. Returns whether the frame is selected.
    pub fn select_frame(&mut self, index: u64) -> bool {
        if self.bar(index).is_some() {
            self.select(index, index);
            return true;
        }
        self.note = Some(format!("frame {index} is not in the capture any more: only its numbers are kept"));
        self.touch();
        false
    }

    /// Follow the newest frame again.
    pub fn clear_selection(&mut self) {
        if self.selection.take().is_some() {
            self.hover = None;
            self.fit();
            self.refresh_rows();
            self.touch();
        }
    }

    /// Keep the frame on show selected, so it stays while new frames come
    /// (the user started to look at it).
    pub fn pin(&mut self) {
        if self.selection.is_none()
            && let Some(last) = self.bars.last()
        {
            self.selection = Some((last.index, last.index));
            self.touch();
        }
    }

    /// The frame of a bar's index, if it is on show.
    pub fn bar(&self, index: u64) -> Option<&FrameStat> {
        let first = self.bars.first()?.index;
        self.bars.get(index.checked_sub(first)? as usize)
    }

    /// Sort the table by `column`. The same column again turns the order.
    pub fn sort_by(&mut self, column: Column) {
        // names start at A, numbers at the largest
        self.sort = if self.sort.0 == column { (column, !self.sort.1) } else { (column, column != Column::Name) };
        self.sort_rows();
        self.touch();
    }

    pub fn set_filter(&mut self, text: &str) {
        if self.filter != text {
            self.filter = text.to_string();
            self.refresh_rows();
            self.touch();
        }
    }

    /// Choose a zone name to stand out (the same again: none).
    pub fn toggle_highlight(&mut self, name: u32) {
        self.highlight = if self.highlight == Some(name) { None } else { Some(name) };
        self.touch();
    }

    /// The table rows for the frames on show (the selection, else all bars).
    pub fn refresh_rows(&mut self) {
        let c = self.capture();
        let (from, to) = match (self.selection, self.bars.first(), self.bars.last()) {
            (Some(_), ..) => self.shown_range(),
            (None, Some(first), Some(last)) => (first.start, last.end),
            _ => c.time_range().unwrap_or((0, 1)),
        };
        let mut stats: HashMap<u32, ZoneStat> = HashMap::new();
        for thread in &c.threads {
            for depth in 0..thread.rows.len() {
                for zone in thread.zones_in(depth, from, to) {
                    let s = stats.entry(zone.name).or_insert_with(|| ZoneStat { name: zone.name, label: c.name(zone.name).to_string(), count: 0, total: 0, max: 0, self_time: 0 });
                    s.count += 1;
                    s.total += zone.duration();
                    s.max = s.max.max(zone.duration());
                    s.self_time += thread.self_time(depth, zone);
                }
            }
        }
        let filter = self.filter.to_lowercase();
        self.rows = stats.into_values().filter(|s| filter.is_empty() || s.label.to_lowercase().contains(&filter)).collect();
        self.sort_rows();
    }

    fn sort_rows(&mut self) {
        let (column, descending) = self.sort;
        self.rows.sort_by(|a, b| {
            let order = match column {
                Column::Name => a.label.cmp(&b.label),
                Column::Count => a.count.cmp(&b.count),
                Column::Total => a.total.cmp(&b.total),
                Column::Average => a.average().cmp(&b.average()),
                Column::Max => a.max.cmp(&b.max),
                Column::SelfTime => a.self_time.cmp(&b.self_time),
            };
            // the same value: by name, so the order is stable
            let order = if descending { order.reverse() } else { order };
            order.then_with(|| a.label.cmp(&b.label))
        });
    }
}

/// GPU time per frame from the work tied to frames (`Capture::work`):
/// frame index to (the app's GPU time, the tools' GPU time).
struct GpuTimes {
    by_frame: HashMap<u64, (u64, u64)>,
    /// The capture ties GPU work to frames (else frames take the GPU work
    /// that began in them).
    tied: bool,
}

impl GpuTimes {
    fn of(c: &Capture) -> GpuTimes {
        let mut by_frame: HashMap<u64, (u64, u64)> = HashMap::new();
        let mut tied = false;
        for w in &c.work {
            let kind = c.threads.get(w.thread as usize).map(|t| t.kind);
            let e = by_frame.entry(w.frame).or_default();
            match kind {
                Some(LaneKind::Gpu) => {
                    e.0 += w.end - w.start;
                    tied = true;
                }
                Some(LaneKind::GpuTool) => e.1 += w.end - w.start,
                _ => {}
            }
        }
        GpuTimes { by_frame, tied }
    }
}

/// The name id of the zone in which the loop waits for events
/// (`loop.wait`, made by rf-platform), if the capture has it. Waiting is
/// not CPU time and has nothing to show in the flame chart; the event
/// handlers that run inside the wait are zones of their own and do count.
fn wait_name(c: &Capture) -> Option<u32> {
    c.names.iter().position(|n| n == "loop.wait").map(|i| i as u32)
}

/// The numbers of one frame. `wait`: [`wait_name`].
fn frame_stat(c: &Capture, f: &Frame, gpu: &GpuTimes, wait: Option<u32>) -> FrameStat {
    let main = c.frame_thread.and_then(|t| c.threads.get(t as usize));
    let mut cpu = 0u64;
    if let Some(main) = main {
        let inside = |z: &ZoneRec| (z.start.max(f.start), z.end.min(f.end));
        let top = main.zones_in(0, f.start, f.end).map(|z| {
            let (start, end) = inside(z);
            if Some(z.name) == wait {
                // of the wait only the zones inside it are work
                main.zones_in(1, start, end).map(|k| k.end.min(end).saturating_sub(k.start.max(start))).sum()
            } else {
                end - start
            }
        });
        cpu = top.sum();
        // the viewer's own work inside the app's zones (painting its
        // widgets) is not the app's
        for tool in c.threads.iter().filter(|t| t.kind == LaneKind::Tool) {
            let inside = tool.zones_in(0, f.start, f.end).filter(|z| main.zones_in(0, z.start, z.start + 1).next().is_some());
            cpu = cpu.saturating_sub(inside.map(|z| z.duration()).sum());
        }
    }
    let (app, tools) = gpu.by_frame.get(&f.index).copied().unwrap_or_default();
    let gpu = if gpu.tied {
        app
    } else {
        // an older capture: the GPU work that began in the frame
        let began = |kind| c.threads.iter().filter(move |t| t.kind == kind).flat_map(|t| t.zones_in(0, f.start, f.end)).filter(|z| z.start >= f.start).map(|z| z.duration()).sum::<u64>();
        began(LaneKind::Gpu)
    };
    // the viewer's own GPU work (its overlay) is inside the app's frame on the GPU
    FrameStat { index: f.index, start: f.start, end: f.end, cpu, gpu: gpu.saturating_sub(tools) }
}

/// The part of `start..end` in which zones run, for the flame chart: a
/// frame begins with the wait for events, which has nothing to show there
/// (the gap graph and the numbers of the frame bars do show the wait). GPU work that began in the
/// range may end after it.
fn active_range(c: &Capture, start: u64, end: u64) -> (u64, u64) {
    let (mut lo, mut hi) = (u64::MAX, 0);
    // what the frame's own thread and the GPU did; other threads have work
    // all the time and would keep the wait in the picture
    let frame_lane = |i: usize, t: &rf_trace::Thread| c.frame_thread.is_none() || c.frame_thread == Some(i as u32) || t.kind == LaneKind::Gpu;
    let wait = wait_name(c);
    for (_, t) in c.threads.iter().enumerate().filter(|(i, t)| frame_lane(*i, t)) {
        let Some(row) = t.rows.first() else { continue };
        let first = row.partition_point(|z| z.end <= start);
        let after = row.partition_point(|z| z.start < end);
        // the zones inside a wait (the event handlers) are something, the wait is not
        let handlers = |z: &ZoneRec| t.zones_in(1, z.start.max(start), z.end.min(end));
        // from the front: where the first thing happens
        for z in row.range(first..after) {
            let begin = if Some(z.name) == wait { handlers(z).next().map(|k| k.start) } else { Some(z.start) };
            if let Some(begin) = begin {
                lo = lo.min(begin.max(start));
                break;
            }
        }
        // from the back: where the last thing ends
        for z in row.range(first..after).rev() {
            let finish = if Some(z.name) == wait { handlers(z).last().map(|k| k.end) } else { Some(z.end) };
            if let Some(finish) = finish {
                hi = hi.max(finish);
                break;
            }
        }
    }
    if lo >= hi { (start, end.max(start + 1)) } else { (lo, hi) }
}

/// A time span as text: `1.24 ms`, `350 µs`, `2.5 s`.
pub fn duration_text(ns: u64) -> String {
    let v = ns as f64;
    match ns {
        0..1_000 => format!("{ns} ns"),
        1_000..10_000 => format!("{:.2} µs", v / 1e3),
        10_000..1_000_000 => format!("{:.1} µs", v / 1e3),
        1_000_000..10_000_000 => format!("{:.2} ms", v / 1e6),
        10_000_000..1_000_000_000 => format!("{:.1} ms", v / 1e6),
        _ => format!("{:.2} s", v / 1e9),
    }
}

/// A counter value as short text: `120`, `1.5k`, `2.4M`, `0.25`.
pub fn value_text(v: f64) -> String {
    let a = v.abs();
    if a >= 1e9 {
        format!("{:.1}G", v / 1e9)
    } else if a >= 1e6 {
        format!("{:.1}M", v / 1e6)
    } else if a >= 1e4 {
        format!("{:.1}k", v / 1e3)
    } else if v == v.round() {
        format!("{v:.0}")
    } else {
        format!("{v:.2}")
    }
}
