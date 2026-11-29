//! The frame history: one small record per frame for the last seconds,
//! with the time from frame to frame (the gap) split into parts. No UI
//! code.
//!
//! The capture keeps every zone, but only for a short time, and its frame
//! bars show the time spent in zones. A frame that came late because the
//! loop waited, or because of work that has no zone, looks fast there. The
//! history keeps the whole gap of every frame and says where it went:
//!
//! ```text
//! gap = wait + input + update + build + present + other + profiler + untraced
//! ```
//!
//! - **wait**: the loop slept until an event came (`loop.wait`).
//! - **input**: event handlers (`loop.dispatch`, `loop.event`, `ui.input`,
//!   `widgets.input`).
//! - **update**: style, layout and the like (`ui.*`, `widgets.frame`,
//!   `app.after_update`).
//! - **build**: making the picture (`render.*`, `gpu.*`, `vk.*`).
//! - **present**: showing it (`vk.present`, `vk.acquire`,
//!   `vk.wait_before_present`, `cpu.present`, `gpu.wait_gpu`).
//! - **other**: zones with other names (the app's own).
//! - **profiler**: the work of the viewer and other tools (tool lanes).
//! - **untraced**: time inside no zone at all.
//!
//! A zone with another name counts for the part of the zone around it.

use crate::model::duration_text;
use rf_trace::{Capture, Frame, LaneKind, Thread};
use std::collections::VecDeque;

/// Seconds of frames a history keeps unless told otherwise
/// (`Options::history_seconds`): 15,000 records at 500 frames a second,
/// under 1 MB.
pub const KEEP_SECONDS: f64 = 30.0;
/// Never more records than this, whatever the frame rate (about 3 MB).
pub const MAX_RECORDS: usize = 64_000;
/// How many of the slowest frames are kept.
pub const SLOWEST: usize = 10;

/// A part of the time from one frame to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Wait,
    Input,
    Update,
    Build,
    Present,
    Other,
    /// The viewer's own work (and that of other tools).
    Tools,
    /// Time in no zone: the gap less all other parts.
    Untraced,
}

impl Part {
    /// All parts, in the order of the text.
    pub const ALL: [Part; 8] = [Part::Wait, Part::Input, Part::Update, Part::Build, Part::Present, Part::Other, Part::Tools, Part::Untraced];

    pub fn label(self) -> &'static str {
        match self {
            Part::Wait => "wait",
            Part::Input => "input",
            Part::Update => "update",
            Part::Build => "build",
            Part::Present => "present",
            Part::Other => "other",
            Part::Tools => "profiler",
            Part::Untraced => "untraced",
        }
    }

    /// The part a zone name stands for. `None`: the part of the zone
    /// around it.
    pub fn of_name(name: &str) -> Option<Part> {
        Some(match name {
            "loop.wait" => Part::Wait,
            "loop.dispatch" | "loop.event" | "ui.input" | "widgets.input" => Part::Input,
            "widgets.frame" | "app.after_update" => Part::Update,
            "vk.present" | "vk.acquire" | "vk.wait_before_present" | "cpu.present" | "gpu.wait_gpu" => Part::Present,
            _ if name.starts_with("ui.") => Part::Update,
            _ if name.starts_with("gpu.") || name.starts_with("render.") || name.starts_with("vk.") => Part::Build,
            _ => return None,
        })
    }
}

/// One frame of the history. Times are nanoseconds; the parts stop at
/// about 4.29 seconds (`u32::MAX`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameRec {
    /// `rf_trace::Frame::index`.
    pub index: u64,
    /// When the frame began (the frame mark before it).
    pub start: u64,
    /// The gap: the time to the next frame mark.
    pub interval: u32,
    pub wait: u32,
    pub input: u32,
    pub update: u32,
    pub build: u32,
    pub present: u32,
    pub other: u32,
    pub tools: u32,
}

impl FrameRec {
    /// The time of one part.
    pub fn part(&self, part: Part) -> u32 {
        match part {
            Part::Wait => self.wait,
            Part::Input => self.input,
            Part::Update => self.update,
            Part::Build => self.build,
            Part::Present => self.present,
            Part::Other => self.other,
            Part::Tools => self.tools,
            Part::Untraced => self.untraced(),
        }
    }

    /// Time inside no zone: the gap less all parts.
    pub fn untraced(&self) -> u32 {
        let parts = [self.wait, self.input, self.update, self.build, self.present, self.other, self.tools];
        self.interval.saturating_sub(parts.iter().fold(0u32, |sum, p| sum.saturating_add(*p)))
    }

    /// The gap without the wait: what the frame cost.
    pub fn work(&self) -> u32 {
        self.interval.saturating_sub(self.wait)
    }

    /// `gap 12.3 ms = wait 8.00 + input 0.20 + ... + untraced 0.20`
    /// (milliseconds). The profiler's own part is left out while it is 0.
    pub fn text(&self) -> String {
        let mut text = format!("gap {} ms =", ms(self.interval));
        let mut first = true;
        for part in Part::ALL {
            let value = self.part(part);
            if part == Part::Tools && value == 0 {
                continue;
            }
            text += &format!("{} {} {}", if first { "" } else { " +" }, part.label(), ms(value));
            first = false;
        }
        text
    }
}

/// Nanoseconds as milliseconds: `0.25`, `12.3`.
fn ms(ns: u32) -> String {
    let v = ns as f64 / 1e6;
    if v >= 10.0 { format!("{v:.1}") } else { format!("{v:.2}") }
}

// the parts a zone can count for, as indexes into the sums
const WAIT: usize = 0;
const INPUT: usize = 1;
const UPDATE: usize = 2;
const BUILD: usize = 3;
const PRESENT: usize = 4;
const OTHER: usize = 5;
const TOOLS: usize = 6;
/// In the name table: the name stands for no part.
const INHERIT: u8 = 7;
/// In the name table: not looked at yet.
const UNKNOWN: u8 = u8::MAX;

/// Splits frames into parts. It remembers the part of every name id, so
/// it is for one capture (one name table) at a time.
#[derive(Default)]
struct Classifier {
    /// Name id to part index (`INHERIT`, `UNKNOWN`).
    names: Vec<u8>,
    /// The zones of the row above and of this row: start, end, part.
    above: Vec<(u64, u64, u8)>,
    row: Vec<(u64, u64, u8)>,
}

/// The part index of a name id, from the table (filled when needed).
fn part_index(names: &mut Vec<u8>, c: &Capture, id: u32) -> u8 {
    let i = id as usize;
    if names.len() <= i {
        names.resize(i + 1, UNKNOWN);
    }
    if names[i] == UNKNOWN {
        names[i] = match Part::of_name(c.name(id)) {
            Some(Part::Wait) => WAIT as u8,
            Some(Part::Input) => INPUT as u8,
            Some(Part::Update) => UPDATE as u8,
            Some(Part::Build) => BUILD as u8,
            Some(Part::Present) => PRESENT as u8,
            _ => INHERIT,
        };
    }
    names[i]
}

impl Classifier {
    /// The record of frame `f`. Walks the rows of the frame's thread from
    /// the top: every zone gives its time to its part and takes it away
    /// from the zone around it, so each part ends up with self times only.
    fn classify(&mut self, c: &Capture, f: &Frame) -> FrameRec {
        let Classifier { names, above, row } = self;
        let mut sums = [0i64; 7];
        let main = c.frame_thread.and_then(|t| c.threads.get(t as usize));
        above.clear();
        for depth in 0..main.map_or(0, |m| m.rows.len()) {
            row.clear();
            let mut p = 0;
            for z in main.into_iter().flat_map(|m| m.zones_in(depth, f.start, f.end)) {
                // only the part of the zone that is inside the frame
                let (start, end) = (z.start.max(f.start), z.end.min(f.end));
                while p < above.len() && above[p].1 <= start {
                    p += 1;
                }
                let parent = above.get(p).filter(|a| a.0 <= start).map(|a| a.2);
                let own = part_index(names, c, z.name);
                let part = if own != INHERIT { own } else { parent.unwrap_or(OTHER as u8) };
                let time = end.saturating_sub(start) as i64;
                sums[part as usize] += time;
                if let Some(parent) = parent {
                    sums[parent as usize] -= time;
                }
                row.push((start, end, part));
            }
            if row.is_empty() {
                break;
            }
            std::mem::swap(above, row);
        }
        // the viewer's own work (tool lanes run on the same thread): it is
        // a part of its own, and not the time of the app's zone around it
        for tool in c.threads.iter().filter(|t| t.kind == LaneKind::Tool) {
            for z in tool.zones_in(0, f.start, f.end) {
                let (start, end) = (z.start.max(f.start), z.end.min(f.end));
                let time = end.saturating_sub(start) as i64;
                sums[TOOLS] += time;
                if let Some(part) = main.and_then(|m| part_at(names, c, m, start)) {
                    sums[part as usize] -= time;
                }
            }
        }
        let interval = f.end.saturating_sub(f.start);
        let mut parts = sums.map(|v| (v.max(0) as u64).min(interval));
        // a gap too long for the record: the wait gives way, so the work stays right
        let max = u32::MAX as u64;
        parts[WAIT] = parts[WAIT].saturating_sub(interval.saturating_sub(max));
        let [wait, input, update, build, present, other, tools] = parts.map(|v| v.min(max) as u32);
        FrameRec { index: f.index, start: f.start, interval: interval.min(max) as u32, wait, input, update, build, present, other, tools }
    }
}

/// The part of the deepest zone of `thread` that runs at `time`.
fn part_at(names: &mut Vec<u8>, c: &Capture, thread: &Thread, time: u64) -> Option<u8> {
    let mut part = None;
    for row in &thread.rows {
        let i = row.partition_point(|z| z.end <= time);
        let Some(z) = row.get(i).filter(|z| z.start <= time) else { break };
        let own = part_index(names, c, z.name);
        part = Some(if own != INHERIT { own } else { part.unwrap_or(OTHER as u8) });
    }
    part
}

/// Numbers over all frames since the last [`History::clear`]. They stay
/// when the records of the frames are gone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HistoryStats {
    pub frames: u64,
    /// The shortest and the longest gap (0 without frames).
    pub min_gap: u32,
    pub max_gap: u32,
    /// All gaps added up.
    pub sum_gap: u64,
    /// The longest gap without its wait.
    pub max_work: u32,
    pub max_untraced: u32,
}

impl HistoryStats {
    pub fn mean_gap(&self) -> u64 {
        self.sum_gap / self.frames.max(1)
    }

    /// `1200 frames   gap min 4.10 ms  mean 4.17 ms  max 212 ms   max work 12.0 ms   max untraced 3.00 ms`
    pub fn text(&self) -> String {
        if self.frames == 0 {
            return "no frames yet".into();
        }
        let d = |ns: u32| duration_text(ns as u64);
        format!(
            "{} frames   gap min {}  mean {}  max {}   max work {}   max untraced {}",
            self.frames,
            d(self.min_gap),
            duration_text(self.mean_gap()),
            d(self.max_gap),
            d(self.max_work),
            d(self.max_untraced)
        )
    }

    fn add(&mut self, r: &FrameRec) {
        self.min_gap = if self.frames == 0 { r.interval } else { self.min_gap.min(r.interval) };
        self.frames += 1;
        self.max_gap = self.max_gap.max(r.interval);
        self.sum_gap += r.interval as u64;
        self.max_work = self.max_work.max(r.work());
        self.max_untraced = self.max_untraced.max(r.untraced());
    }
}

/// The frames of the last seconds, the numbers since the last clear and
/// the slowest frames.
pub struct History {
    /// Oldest first; the indexes go up.
    records: VecDeque<FrameRec>,
    keep_ns: u64,
    /// [`History::push`] says true for a frame with a longer gap
    /// (nanoseconds). `None`: never.
    pub pause_over: Option<u64>,
    stats: HistoryStats,
    /// The frames with the longest gaps, the longest first.
    slowest: Vec<FrameRec>,
    classifier: Classifier,
    /// The last frame index taken from the live capture.
    seen: Option<u64>,
    /// Live frames that began before this time are left out (the frame
    /// that spans a pause is not a frame of the app).
    not_before: u64,
    /// The records are those of a loaded capture, not of the live one.
    loaded: bool,
}

impl History {
    /// A history of the last `keep_seconds`.
    pub fn new(keep_seconds: f64) -> History {
        let mut h = History {
            records: VecDeque::new(),
            keep_ns: 0,
            pause_over: None,
            stats: HistoryStats::default(),
            slowest: Vec::with_capacity(SLOWEST + 1),
            classifier: Classifier::default(),
            seen: None,
            not_before: 0,
            loaded: false,
        };
        h.set_keep(keep_seconds);
        h
    }

    /// Keep the frames of the last `seconds` from now on.
    pub fn set_keep(&mut self, seconds: f64) {
        self.keep_ns = (seconds.max(0.001) * 1e9) as u64;
        self.trim();
    }

    pub fn keep_seconds(&self) -> f64 {
        self.keep_ns as f64 / 1e9
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The records, oldest first.
    pub fn records(&self) -> &VecDeque<FrameRec> {
        &self.records
    }

    /// The newest record.
    pub fn last(&self) -> Option<&FrameRec> {
        self.records.back()
    }

    /// The record of frame `index`, while it is kept.
    pub fn get(&self, index: u64) -> Option<&FrameRec> {
        let i = self.records.partition_point(|r| r.index < index);
        self.records.get(i).filter(|r| r.index == index)
    }

    /// The numbers since the last clear.
    pub fn stats(&self) -> HistoryStats {
        self.stats
    }

    /// The frames with the longest gaps since the last clear, the longest first.
    pub fn slowest(&self) -> &[FrameRec] {
        &self.slowest
    }

    /// Forget the records, the numbers and the slowest frames. Frames the
    /// live capture already gave are not taken again.
    pub fn clear(&mut self) {
        self.records.clear();
        self.stats = HistoryStats::default();
        self.slowest.clear();
    }

    /// Add a frame. True when its gap is over [`History::pause_over`]: the
    /// caller pauses.
    pub fn push(&mut self, rec: FrameRec) -> bool {
        self.stats.add(&rec);
        // the slowest stay sorted: one walk over ten records
        if self.slowest.len() < SLOWEST || self.slowest.last().is_some_and(|s| rec.interval > s.interval) {
            let at = self.slowest.partition_point(|s| s.interval >= rec.interval);
            self.slowest.insert(at, rec);
            self.slowest.truncate(SLOWEST);
        }
        self.records.push_back(rec);
        self.trim();
        self.pause_over.is_some_and(|limit| rec.interval as u64 > limit)
    }

    /// Drop the records that are older than the time to keep.
    fn trim(&mut self) {
        let Some(end) = self.records.back().map(|r| r.start + r.interval as u64) else { return };
        while self.records.len() > 1 && (self.records.len() > MAX_RECORDS || self.records[0].start.saturating_add(self.keep_ns) < end) {
            self.records.pop_front();
        }
    }

    /// Add the frames of the live capture `c` that are new. Returns the
    /// first of them whose gap is over [`History::pause_over`].
    pub fn record(&mut self, c: &Capture) -> Option<u64> {
        if std::mem::take(&mut self.loaded) {
            // back from a loaded capture: its frames and names are not the live ones
            self.clear();
            self.classifier.names.clear();
        }
        let from = self.seen.map_or(0, |seen| c.frames.partition_point(|f| f.index <= seen));
        let mut over = None;
        for f in c.frames.range(from..) {
            self.seen = Some(f.index);
            if f.start < self.not_before {
                continue;
            }
            let rec = self.classifier.classify(c, f);
            if self.push(rec) && over.is_none() {
                over = Some(f.index);
            }
        }
        over
    }

    /// Leave out the live frames that began before `time` (nanoseconds of
    /// the trace clock): after a pause, the frame that spans the pause.
    pub fn skip_before(&mut self, time: u64) {
        self.not_before = time;
    }

    /// Show the frames of a loaded capture instead of the live ones. The
    /// next [`History::record`] starts again with the live frames.
    pub fn fill(&mut self, c: &Capture) {
        self.clear();
        let mut classifier = Classifier::default();
        for f in &c.frames {
            let rec = classifier.classify(c, f);
            self.push(rec);
        }
        self.loaded = true;
    }

    /// The history as `n` columns for a graph, oldest first. With more
    /// frames than columns a column stands for several frames in a row and
    /// gives the one with the longest gap: the graph never loses a slow
    /// frame. With fewer frames the first columns have one frame each.
    pub fn columns(&self, n: usize) -> Vec<Option<FrameRec>> {
        let len = self.records.len();
        let mut columns = vec![None; n];
        if len <= n || n == 0 {
            for (column, r) in columns.iter_mut().zip(&self.records) {
                *column = Some(*r);
            }
            return columns;
        }
        for (i, r) in self.records.iter().enumerate() {
            let column = &mut columns[i * n / len];
            if column.is_none_or(|c: FrameRec| r.interval > c.interval) {
                *column = Some(*r);
            }
        }
        columns
    }
}

/// The time at the top of a graph of `columns`: the longest gap, but not
/// more than four times the longest work (gap less wait) or 50 ms, so that
/// one long idle wait does not make all other frames flat. A longer gap is
/// drawn up to the top with a mark.
pub fn scale(columns: &[Option<FrameRec>]) -> u64 {
    let frames = columns.iter().flatten();
    let (gap, work) = frames.fold((0, 0), |(gap, work), r| (r.interval.max(gap), r.work().max(work)));
    (gap as u64).min((work as u64 * 4).max(50_000_000)).max(1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;
    /// Tenths of a millisecond.
    const T: u64 = MS / 10;

    fn rec(index: u64, start: u64, interval: u64) -> FrameRec {
        FrameRec { index, start, interval: interval as u32, wait: (interval / 2) as u32, ..FrameRec::default() }
    }

    /// `seconds` of frames at `hz`.
    fn run(h: &mut History, hz: u64, seconds: u64) {
        let gap = 1_000_000_000 / hz;
        for i in 0..hz * seconds {
            h.push(rec(i, i * gap, gap));
        }
    }

    /// One frame of 200 ms with nested zones of every part.
    fn nested() -> Capture {
        let mut c = Capture::new();
        let main = c.add_thread("main", LaneKind::Thread);
        let tool = c.add_thread("profiler", LaneKind::Tool);
        let zone = |c: &mut Capture, thread: u32, name: &str, start: u64, end: u64, depth: u16| {
            let id = c.name_id(name);
            c.push_zone(thread, id, start, end, depth);
        };
        // the wait, with the event handlers inside it
        zone(&mut c, main, "loop.wait", 0, 150 * MS, 0);
        zone(&mut c, main, "loop.dispatch", 140 * MS, 142 * MS, 1);
        zone(&mut c, main, "handler", 1405 * T, 141 * MS, 2);
        // an event: input, with a bit of drawing inside
        zone(&mut c, main, "loop.event", 150 * MS, 151 * MS, 0);
        zone(&mut c, main, "ui.input", 1502 * T, 1508 * T, 1);
        zone(&mut c, main, "render.cache", 1503 * T, 1505 * T, 2);
        // update: a zone with any name inside counts as update too
        zone(&mut c, main, "ui.update", 152 * MS, 156 * MS, 0);
        zone(&mut c, main, "layout", 153 * MS, 154 * MS, 1);
        // build, with the present inside
        zone(&mut c, main, "render.frame", 156 * MS, 160 * MS, 0);
        zone(&mut c, main, "vk.present", 158 * MS, 159 * MS, 1);
        zone(&mut c, main, "gpu.wait_gpu", 159 * MS, 1595 * T, 1);
        // the app's own zone, with widget work inside
        zone(&mut c, main, "misc", 160 * MS, 162 * MS, 0);
        zone(&mut c, main, "widgets.frame", 1605 * T, 161 * MS, 1);
        // the viewer: inside the app's zone, and outside all zones
        zone(&mut c, tool, "profiler.frame", 161 * MS, 1615 * T, 0);
        zone(&mut c, tool, "tool.window", 170 * MS, 171 * MS, 0);
        c.push_frame(0, 200 * MS);
        c.frame_thread = Some(main);
        c
    }

    #[test]
    fn names_stand_for_parts() {
        for (name, part) in [
            ("loop.wait", Some(Part::Wait)),
            ("loop.dispatch", Some(Part::Input)),
            ("loop.event", Some(Part::Input)),
            ("ui.input", Some(Part::Input)),
            ("widgets.input", Some(Part::Input)),
            ("ui.layout", Some(Part::Update)),
            ("widgets.frame", Some(Part::Update)),
            ("app.after_update", Some(Part::Update)),
            ("vk.present", Some(Part::Present)),
            ("vk.acquire", Some(Part::Present)),
            ("vk.wait_before_present", Some(Part::Present)),
            ("cpu.present", Some(Part::Present)),
            ("gpu.wait_gpu", Some(Part::Present)),
            ("gpu.upload", Some(Part::Build)),
            ("render.frame", Some(Part::Build)),
            ("vk.submit", Some(Part::Build)),
            ("app.work", None),
            ("cpu.render", None),
        ] {
            assert_eq!(Part::of_name(name), part, "{name}");
        }
    }

    #[test]
    fn a_frame_is_split_by_the_self_times_of_nested_zones() {
        let c = nested();
        let mut h = History::new(30.0);
        assert_eq!(h.record(&c), None);
        let r = *h.last().unwrap();
        assert_eq!((r.index, r.start, r.interval as u64), (0, 0, 200 * MS));
        assert_eq!(r.wait as u64, 148 * MS, "the wait without the handlers inside it");
        assert_eq!(r.input as u64, 28 * T, "dispatch with its handler, the event without the drawing");
        assert_eq!(r.update as u64, 45 * T, "ui.update with the zone inside, and widgets.frame");
        assert_eq!(r.build as u64, 27 * T, "render.frame without the present, and the drawing in the event");
        assert_eq!(r.present as u64, 15 * T);
        assert_eq!(r.other as u64, 10 * T, "the app's zone without the widgets and the viewer inside");
        assert_eq!(r.tools as u64, 15 * T);
        assert_eq!(r.untraced() as u64, 38 * MS, "the rest: time in no zone");
        assert_eq!(r.work() as u64, 52 * MS);
        assert_eq!(Part::ALL.iter().map(|p| r.part(*p) as u64).sum::<u64>(), 200 * MS, "the parts add up to the gap");
        assert_eq!(r.text(), "gap 200.0 ms = wait 148.0 + input 2.80 + update 4.50 + build 2.70 + present 1.50 + other 1.00 + profiler 1.50 + untraced 38.0");
        // the same capture again gives nothing new
        assert_eq!(h.record(&c), None);
        assert_eq!(h.len(), 1);
    }

    #[test]
    fn a_zone_over_two_frames_counts_in_each_for_its_part_there() {
        let mut c = Capture::new();
        let main = c.add_thread("main", LaneKind::Thread);
        let (update, inner) = (c.name_id("ui.update"), c.name_id("render.x"));
        c.push_zone(main, update, 8 * MS, 13 * MS, 0);
        c.push_zone(main, inner, 9 * MS, 11 * MS, 1);
        c.push_frame(0, 10 * MS);
        c.push_frame(0, 20 * MS);
        c.frame_thread = Some(main);
        let mut h = History::new(30.0);
        h.record(&c);
        let (a, b) = (h.records()[0], h.records()[1]);
        assert_eq!((a.update as u64, a.build as u64, a.untraced() as u64), (MS, MS, 8 * MS));
        assert_eq!((b.update as u64, b.build as u64, b.untraced() as u64), (2 * MS, MS, 7 * MS));
        // no frame thread: all of the gap is untraced
        c.frame_thread = None;
        let mut h = History::new(30.0);
        h.record(&c);
        assert_eq!(h.records()[0].untraced() as u64, 10 * MS);
    }

    #[test]
    fn a_gap_too_long_for_the_record_keeps_the_work() {
        let mut c = Capture::new();
        let main = c.add_thread("main", LaneKind::Thread);
        let (wait, update) = (c.name_id("loop.wait"), c.name_id("ui.update"));
        c.push_zone(main, wait, 0, 9_990 * MS, 0);
        c.push_zone(main, update, 9_990 * MS, 10_000 * MS, 0);
        c.push_frame(0, 10_000 * MS);
        c.frame_thread = Some(main);
        let mut h = History::new(30.0);
        h.record(&c);
        let r = h.records()[0];
        assert_eq!(r.interval, u32::MAX);
        assert_eq!((r.update as u64, r.work() as u64, r.untraced()), (10 * MS, 10 * MS, 0));
    }

    #[test]
    fn the_ring_keeps_a_length_of_time_at_any_frame_rate() {
        assert!(std::mem::size_of::<FrameRec>() <= 48, "{} bytes", std::mem::size_of::<FrameRec>());
        for hz in [240u64, 500] {
            let mut h = History::new(30.0);
            run(&mut h, hz, 60);
            let want = (30 * hz) as usize;
            assert!(h.len() >= want && h.len() <= want + 2, "{} records at {hz} Hz", h.len());
            let (first, last) = (h.records()[0], *h.last().unwrap());
            let span = last.start + last.interval as u64 - first.start;
            assert!(span <= 30_000 * MS + 2 * first.interval as u64 && span >= 29_990 * MS, "{span} ns at {hz} Hz");
            assert!(h.len() * std::mem::size_of::<FrameRec>() <= 1024 * 1024, "under 1 MB at {hz} Hz");
            // a shorter time to keep drops the older frames at once
            h.set_keep(1.0);
            assert!(h.len() >= hz as usize && h.len() <= hz as usize + 2);
            assert_eq!(h.keep_seconds(), 1.0);
        }
    }

    #[test]
    fn the_ring_never_grows_over_its_cap() {
        let mut h = History::new(30.0);
        run(&mut h, 10_000, 10);
        assert_eq!(h.len(), MAX_RECORDS);
        assert_eq!(h.stats().frames, 100_000);
        assert_eq!(h.last().unwrap().index, 99_999);
        assert_eq!(h.get(99_999 - 500).map(|r| r.index), Some(99_499));
        assert_eq!(h.get(10), None, "scrolled out");
    }

    #[test]
    fn the_numbers_and_the_slowest_frames_stay_when_the_records_scroll_out() {
        let mut h = History::new(2.0);
        let gap = 4 * MS;
        let mut slow = FrameRec { index: 5, start: 5 * gap, interval: (210 * MS) as u32, wait: (150 * MS) as u32, update: (10 * MS) as u32, ..FrameRec::default() };
        let mut t = 0;
        for i in 0..5_000u64 {
            let r = if i == 5 {
                slow.start = t;
                slow
            } else if i == 7 {
                rec(i, t, 3 * MS)
            } else {
                rec(i, t, gap)
            };
            t += r.interval as u64;
            h.push(r);
        }
        assert!(h.len() < 600 && h.get(5).is_none(), "the slow frame's record is gone");
        let s = h.stats();
        assert_eq!((s.frames, s.min_gap as u64, s.max_gap as u64), (5_000, 3 * MS, 210 * MS));
        assert_eq!(s.sum_gap, 4_998 * gap + 213 * MS);
        assert_eq!(s.mean_gap(), s.sum_gap / 5_000);
        assert_eq!((s.max_work as u64, s.max_untraced as u64), (60 * MS, 50 * MS));
        assert_eq!(h.slowest()[0], slow, "kept with all its parts");
        assert_eq!(s.text(), "5000 frames   gap min 3.00 ms  mean 4.04 ms  max 210.0 ms   max work 60.0 ms   max untraced 50.0 ms");

        h.clear();
        assert!(h.is_empty() && h.slowest().is_empty());
        assert_eq!(h.stats(), HistoryStats::default());
        assert_eq!(h.stats().text(), "no frames yet");
        // and it counts again from there
        h.push(rec(5_000, t, 5 * MS));
        assert_eq!((h.stats().frames, h.stats().min_gap as u64, h.stats().max_gap as u64), (1, 5 * MS, 5 * MS));
    }

    #[test]
    fn the_slowest_frames_are_kept_in_order() {
        let mut h = History::new(30.0);
        // gaps in a mixed order: 1..=40 ms, each once
        for i in 0..40u64 {
            let gap = (i * 17 % 40 + 1) * MS;
            h.push(rec(i, i * 50 * MS, gap));
        }
        let gaps: Vec<u64> = h.slowest().iter().map(|r| r.interval as u64 / MS).collect();
        assert_eq!(gaps, [40, 39, 38, 37, 36, 35, 34, 33, 32, 31]);
        assert_eq!(h.slowest().len(), SLOWEST);
        // the same gap again: the older frame stays in front
        h.push(rec(40, 2_000 * MS, 40 * MS));
        assert_eq!(h.slowest()[1].index, 40);
        assert_eq!(h.slowest()[0].interval, h.slowest()[1].interval);
    }

    #[test]
    fn a_gap_over_the_limit_asks_for_a_pause() {
        let mut h = History::new(30.0);
        assert!(!h.push(rec(0, 0, 500 * MS)), "no limit: never");
        h.pause_over = Some(50 * MS);
        assert!(!h.push(rec(1, 500 * MS, 50 * MS)), "at the limit");
        assert!(h.push(rec(2, 550 * MS, 51 * MS)));
        // from a capture: the first frame over the limit
        let mut c = Capture::new();
        for end in [10, 20, 90, 100, 200] {
            c.push_frame(0, end * MS);
        }
        let mut h = History::new(30.0);
        h.pause_over = Some(50 * MS);
        assert_eq!(h.record(&c), Some(2));
        assert_eq!(h.len(), 5, "the frames after it are recorded too");
        c.push_frame(0, 210 * MS);
        assert_eq!(h.record(&c), None);
        c.push_frame(0, 300 * MS);
        assert_eq!(h.record(&c), Some(6));
    }

    #[test]
    fn frames_from_before_a_pause_ended_are_left_out() {
        let mut c = Capture::new();
        c.push_frame(0, 10 * MS);
        let mut h = History::new(30.0);
        h.record(&c);
        // the frame that spans the pause began before it ended
        h.skip_before(5_000 * MS);
        c.push_frame(0, 5_010 * MS);
        c.push_frame(0, 5_020 * MS);
        h.record(&c);
        let gaps: Vec<u64> = h.records().iter().map(|r| r.interval as u64 / MS).collect();
        assert_eq!(gaps, [10, 10]);
        assert_eq!(h.stats().max_gap as u64, 10 * MS);
    }

    #[test]
    fn a_loaded_capture_fills_the_history_until_live_frames_come() {
        let mut live = Capture::new();
        for end in 1..=3 {
            live.push_frame(0, end * MS);
        }
        let mut h = History::new(30.0);
        h.record(&live);
        assert_eq!(h.len(), 3);
        h.fill(&nested());
        assert_eq!((h.len(), h.stats().frames, h.last().unwrap().wait as u64), (1, 1, 148 * MS));
        // live again: only the frames that are new
        live.push_frame(0, 4 * MS);
        h.record(&live);
        assert_eq!(h.records().iter().map(|r| r.index).collect::<Vec<_>>(), [3]);
        assert_eq!(h.stats().frames, 1);
    }

    #[test]
    fn columns_keep_the_slowest_frame_of_each() {
        let mut h = History::new(60.0);
        let gap = 2 * MS;
        for i in 0..15_000u64 {
            h.push(rec(i, i * gap, if i == 7_777 { 180 * MS } else { gap }));
        }
        assert_eq!(h.len(), 15_000);
        for n in [1usize, 7, 300, 600, 1_999] {
            let columns = h.columns(n);
            assert_eq!(columns.len(), n);
            assert!(columns.iter().all(|c| c.is_some()), "every column has a frame");
            let slow: Vec<_> = columns.iter().flatten().filter(|r| r.interval as u64 == 180 * MS).collect();
            assert_eq!(slow.len(), 1, "{n} columns show the slow frame once");
            assert_eq!(slow[0].index, 7_777);
            assert_eq!(columns.iter().position(|c| c.is_some_and(|r| r.index == 7_777)), Some(7_777 * n / 15_000));
            // the columns are in time order
            let order: Vec<u64> = columns.iter().flatten().map(|r| r.index).collect();
            assert!(order.windows(2).all(|w| w[0] < w[1]));
        }
        // fewer frames than columns: one frame per column, from the left
        let mut h = History::new(60.0);
        run(&mut h, 100, 1);
        let columns = h.columns(250);
        assert_eq!(columns.iter().flatten().map(|r| r.index).collect::<Vec<_>>(), (0..100).collect::<Vec<_>>());
        assert!(columns[..100].iter().all(|c| c.is_some()) && columns[100..].iter().all(|c| c.is_none()));
        assert!(h.columns(0).is_empty());
        assert!(History::new(1.0).columns(4).iter().all(|c| c.is_none()));
    }

    #[test]
    fn the_scale_of_a_graph_shows_the_work_next_to_a_long_wait() {
        let frame = |interval: u64, wait: u64| Some(FrameRec { interval: (interval * MS) as u32, wait: (wait * MS) as u32, ..FrameRec::default() });
        // the longest gap, when it is not far over the work
        assert_eq!(scale(&[frame(4, 3), frame(30, 2), None]), 30 * MS);
        // an idle wait of 2 s: 50 ms at least
        assert_eq!(scale(&[frame(4, 3), frame(2_000, 1_998)]), 50 * MS);
        // 200 ms of work: all of it shows
        assert_eq!(scale(&[frame(4, 3), frame(200, 0), frame(2_000, 1_998)]), 800 * MS);
        assert_eq!(scale(&[]), MS);
    }
}
