//! The collector: reads the ring buffers and keeps the last N seconds as a
//! [`Capture`].

use crate::buffer::{self, Buf, KIND_COUNTER, KIND_EVENT, KIND_FRAME, KIND_ZONE, LaneKind};
use crate::clock;
use std::collections::VecDeque;
use std::sync::Arc;

/// One zone. Times are nanoseconds since the trace epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZoneRec {
    pub start: u64,
    pub end: u64,
    /// See [`Capture::name`].
    pub name: u32,
}

impl ZoneRec {
    pub fn duration(&self) -> u64 {
        self.end - self.start
    }
}

/// One lane: a thread, the GPU, or a tool.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Thread {
    pub name: String,
    pub kind: LaneKind,
    /// Zones by depth. In a row the zones are in time order and do not
    /// overlap; the zones of row `d + 1` are inside zones of row `d`.
    pub rows: Vec<VecDeque<ZoneRec>>,
}

impl Thread {
    /// The zones of row `depth` that touch `from..to`.
    pub fn zones_in(&self, depth: usize, from: u64, to: u64) -> impl Iterator<Item = &ZoneRec> {
        let row = self.rows.get(depth);
        let first = row.map_or(0, |r| r.partition_point(|z| z.end <= from));
        row.into_iter().flat_map(move |r| r.range(first..)).take_while(move |z| z.start < to)
    }

    /// Time inside the zone that is not inside a child zone.
    pub fn self_time(&self, depth: usize, zone: &ZoneRec) -> u64 {
        let children: u64 = self.zones_in(depth + 1, zone.start, zone.end).filter(|c| c.start >= zone.start).map(|c| c.duration()).sum();
        zone.duration().saturating_sub(children)
    }

    pub fn is_empty(&self) -> bool {
        self.rows.iter().all(|r| r.is_empty())
    }
}

/// The time from one frame mark to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Counts up from the first frame the collector saw.
    pub index: u64,
    pub start: u64,
    pub end: u64,
}

/// The values of one counter over time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub name: u32,
    /// (time, value), in time order.
    pub samples: VecDeque<(u64, f64)>,
}

/// An instant event: a message and a number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub time: u64,
    /// Index into [`Capture::threads`].
    pub thread: u32,
    pub name: u32,
    pub value: f64,
}

/// A piece of trace as plain data: what the viewer shows, what is saved and
/// exported. Build one by hand with [`Capture::add_thread`],
/// [`Capture::name_id`] and [`Capture::push_zone`] (tests, importers).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Capture {
    /// Names by id. Id 0 is the empty name.
    pub names: Vec<String>,
    pub threads: Vec<Thread>,
    pub frames: VecDeque<Frame>,
    /// The thread that made the frame marks.
    pub frame_thread: Option<u32>,
    pub counters: Vec<Track>,
    pub events: VecDeque<Event>,
    /// Records that were overwritten before the collector read them.
    pub lost: u64,
}

impl Capture {
    pub fn new() -> Capture {
        Capture { names: vec![String::new()], ..Capture::default() }
    }

    /// The text of a name id ("" for an unknown id).
    pub fn name(&self, id: u32) -> &str {
        self.names.get(id as usize).map_or("", |s| s.as_str())
    }

    /// The id of `name`, added if new.
    pub fn name_id(&mut self, name: &str) -> u32 {
        if self.names.is_empty() {
            self.names.push(String::new());
        }
        match self.names.iter().position(|n| n == name) {
            Some(i) => i as u32,
            None => {
                self.names.push(name.to_string());
                self.names.len() as u32 - 1
            }
        }
    }

    /// Add a lane. Returns its index.
    pub fn add_thread(&mut self, name: &str, kind: LaneKind) -> u32 {
        self.threads.push(Thread { name: name.to_string(), kind, rows: Vec::new() });
        self.threads.len() as u32 - 1
    }

    /// Add a zone to row `depth` of a thread. Keeps the row in time order.
    pub fn push_zone(&mut self, thread: u32, name: u32, start: u64, end: u64, depth: u16) {
        let rows = &mut self.threads[thread as usize].rows;
        if rows.len() <= depth as usize {
            rows.resize_with(depth as usize + 1, VecDeque::new);
        }
        let row = &mut rows[depth as usize];
        let zone = ZoneRec { start, end: end.max(start), name };
        if row.back().is_none_or(|last| last.start <= start) {
            row.push_back(zone);
        } else {
            let at = row.partition_point(|z| z.start <= start);
            row.insert(at, zone);
        }
    }

    /// Add a counter sample.
    pub fn push_counter(&mut self, name: u32, time: u64, value: f64) {
        let track = match self.counters.iter().position(|t| t.name == name) {
            Some(i) => &mut self.counters[i],
            None => {
                self.counters.push(Track { name, samples: VecDeque::new() });
                self.counters.last_mut().expect("just pushed")
            }
        };
        track.samples.push_back((time, value));
    }

    /// End a frame at `time`. The frame starts where the last one ended
    /// (`start` for the first one).
    pub fn push_frame(&mut self, start: u64, time: u64) {
        let (index, start) = self.frames.back().map_or((0, start), |f| (f.index + 1, f.end));
        self.frames.push_back(Frame { index, start, end: time.max(start) });
    }

    /// The first and last time of anything in the capture.
    pub fn time_range(&self) -> Option<(u64, u64)> {
        let zones = self.threads.iter().flat_map(|t| &t.rows).filter_map(|r| Some((r.front()?.start, r.back()?.end)));
        let frames = self.frames.front().zip(self.frames.back()).map(|(a, b)| (a.start, b.end));
        zones.chain(frames).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// Number of zones.
    pub fn zone_count(&self) -> usize {
        self.threads.iter().flat_map(|t| &t.rows).map(|r| r.len()).sum()
    }

    /// Drop everything that ended before `cutoff`.
    pub fn trim(&mut self, cutoff: u64) {
        for row in self.threads.iter_mut().flat_map(|t| &mut t.rows) {
            while row.front().is_some_and(|z| z.end < cutoff) {
                row.pop_front();
            }
        }
        while self.frames.front().is_some_and(|f| f.end < cutoff) {
            self.frames.pop_front();
        }
        for track in &mut self.counters {
            // keep one sample before the cutoff: the value at the cutoff
            while track.samples.len() > 1 && track.samples[1].0 < cutoff {
                track.samples.pop_front();
            }
        }
        while self.events.front().is_some_and(|e| e.time < cutoff) {
            self.events.pop_front();
        }
    }
}

struct Cursor {
    buf: Arc<Buf>,
    tail: u64,
    /// Index into `Capture::threads`.
    thread: u32,
}

/// Gathers the records of all threads into a [`Capture`] of the last
/// `keep` seconds. Call [`Collector::collect`] regularly (once per frame):
/// a thread's ring holds [`RING_RECORDS`](crate::RING_RECORDS) records, and
/// what is not collected in time is overwritten.
pub struct Collector {
    capture: Capture,
    cursors: Vec<Cursor>,
    keep_ns: u64,
    /// The last frame mark.
    mark: Option<u64>,
    frames: u64,
    /// The newest buffer seen. Buffer ids only go up, so an older one that
    /// has no cursor was dropped by `forget_ended`.
    newest_buf: u32,
    scratch: Vec<[u64; 3]>,
}

impl Collector {
    /// A collector that keeps the last `keep_seconds`. It sees records made
    /// from now on.
    pub fn new(keep_seconds: f64) -> Collector {
        let mut c = Collector { capture: Capture::new(), cursors: Vec::new(), keep_ns: 0, mark: None, frames: 0, newest_buf: 0, scratch: Vec::new() };
        c.set_keep(keep_seconds);
        c.skip();
        c
    }

    pub fn set_keep(&mut self, seconds: f64) {
        self.keep_ns = (seconds.max(0.001) * 1e9) as u64;
    }

    pub fn keep_seconds(&self) -> f64 {
        self.keep_ns as f64 / 1e9
    }

    /// What was collected so far.
    pub fn capture(&self) -> &Capture {
        &self.capture
    }

    /// Forget what was collected.
    pub fn clear(&mut self) {
        let c = &mut self.capture;
        c.threads.iter_mut().for_each(|t| t.rows.clear());
        (c.frames, c.counters, c.events, c.lost) = Default::default();
        self.mark = None;
        self.skip();
    }

    /// Move every cursor to the end: what was recorded until now is not collected.
    pub fn skip(&mut self) {
        self.attach();
        let mut scratch = std::mem::take(&mut self.scratch);
        for cursor in &mut self.cursors {
            cursor.buf.read(&mut cursor.tail, &mut scratch);
            scratch.clear();
        }
        self.scratch = scratch;
    }

    /// Find new buffers and names.
    fn attach(&mut self) {
        let reg = buffer::registry();
        let capture = &mut self.capture;
        if capture.names.is_empty() {
            capture.names.push(String::new());
        }
        for name in &reg.names[(capture.names.len() - 1).min(reg.names.len())..] {
            capture.names.push(name.to_string());
        }
        for buf in &reg.bufs {
            if buf.id > self.newest_buf {
                self.newest_buf = buf.id;
                capture.threads.push(Thread { name: String::new(), kind: buf.kind, rows: Vec::new() });
                self.cursors.push(Cursor { buf: buf.clone(), tail: 0, thread: capture.threads.len() as u32 - 1 });
            }
        }
    }

    /// Read the new records of every thread and drop what is older than
    /// the time to keep. Returns the number of new records.
    pub fn collect(&mut self) -> usize {
        self.attach();
        let capture = &mut self.capture;
        let mut scratch = std::mem::take(&mut self.scratch);
        let mut total = 0;
        for cursor in &mut self.cursors {
            scratch.clear();
            capture.lost += cursor.buf.read(&mut cursor.tail, &mut scratch);
            if scratch.is_empty() {
                continue;
            }
            total += scratch.len();
            let thread = &mut capture.threads[cursor.thread as usize];
            let name = cursor.buf.name.lock().unwrap_or_else(|e| e.into_inner());
            if thread.name != *name {
                thread.name.clone_from(&name);
            }
            drop(name);
            for &[a, b, meta] in &scratch {
                let (name, depth, kind) = (meta as u32, (meta >> 32) as u16, meta >> 56);
                let time = clock::ticks_to_ns(a);
                match kind {
                    KIND_ZONE => capture.push_zone(cursor.thread, name, time, clock::ticks_to_ns(b), depth),
                    KIND_COUNTER => capture.push_counter(name, time, f64::from_bits(b)),
                    KIND_EVENT => capture.events.push_back(Event { time, thread: cursor.thread, name, value: f64::from_bits(b) }),
                    KIND_FRAME if capture.frame_thread.is_none_or(|t| t == cursor.thread) => {
                        capture.frame_thread = Some(cursor.thread);
                        if let Some(start) = self.mark.replace(time) {
                            capture.frames.push_back(Frame { index: self.frames, start, end: time.max(start) });
                            self.frames += 1;
                        }
                    }
                    _ => {}
                }
            }
        }
        self.scratch = scratch;
        if let Some((_, end)) = capture.time_range() {
            capture.trim(end.saturating_sub(self.keep_ns));
        }
        self.forget_ended();
        total
    }

    /// Drop the lanes of ended threads once nothing of them is left.
    fn forget_ended(&mut self) {
        let capture = &mut self.capture;
        let gone = |c: &Cursor| c.buf.is_retired() && c.tail == c.buf.head() && capture.threads[c.thread as usize].is_empty() && capture.frame_thread != Some(c.thread);
        if !self.cursors.iter().any(gone) {
            return;
        }
        let mut left = Vec::new();
        self.cursors.retain(|c| {
            let keep = !gone(c);
            if !keep {
                left.push(c.thread);
            }
            keep
        });
        if left.is_empty() {
            return;
        }
        // threads move down: fix every index
        let new_index = |t: u32| t - left.iter().filter(|&&l| l < t).count() as u32;
        capture.events.retain(|e| !left.contains(&e.thread));
        capture.events.iter_mut().for_each(|e| e.thread = new_index(e.thread));
        capture.frame_thread = capture.frame_thread.map(new_index);
        self.cursors.iter_mut().for_each(|c| c.thread = new_index(c.thread));
        let mut i = 0;
        capture.threads.retain(|_| {
            i += 1;
            !left.contains(&(i - 1))
        });
    }
}
