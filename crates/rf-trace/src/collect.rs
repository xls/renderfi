//! The collector: reads the ring buffers and keeps the last N seconds as a
//! [`Capture`].

use crate::buffer::{self, Buf, KIND_ALLOC, KIND_COUNTER, KIND_EVENT, KIND_FRAME, KIND_WORK, KIND_ZONE, LaneKind};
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

/// A zone of depth 0 on another lane (the GPU) that is the work of a
/// frame, whenever it ran: with vsync the GPU draws a frame while the CPU
/// already builds the next one. Made by `Lane::frame_zone`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameWork {
    /// [`Frame::index`].
    pub frame: u64,
    /// Index into [`Capture::threads`].
    pub thread: u32,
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

/// The allocations made inside one zone (rf-trace's feature `alloc`, with
/// its counting allocator installed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZoneAlloc {
    /// Index into [`Capture::threads`].
    pub thread: u32,
    pub name: u32,
    /// When the zone ended.
    pub time: u64,
    pub count: u64,
    pub bytes: u64,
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
    /// Work of frames on other lanes, in the order it was read.
    pub work: VecDeque<FrameWork>,
    /// Records that were overwritten before the collector read them.
    pub lost: u64,
    /// Allocations per zone, in the order they were read. Empty without
    /// the feature `alloc`. Not saved in capture files.
    pub allocs: VecDeque<ZoneAlloc>,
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

    /// Tie the zone of `thread` that runs from `start` to `end` (at depth 0)
    /// to the frame with index `frame`.
    pub fn push_work(&mut self, thread: u32, frame: u64, start: u64, end: u64) {
        self.work.push_back(FrameWork { frame, thread, start, end: end.max(start) });
    }

    /// The work of frame `index` on lanes of `kind`.
    pub fn work_of(&self, index: u64, kind: LaneKind) -> impl Iterator<Item = &FrameWork> {
        self.work.iter().filter(move |w| w.frame == index && self.threads.get(w.thread as usize).is_some_and(|t| t.kind == kind))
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
        self.work.retain(|w| w.end >= cutoff);
        self.allocs.retain(|a| a.time >= cutoff);
    }

    /// Allocations and bytes per zone name of the zones that ended in
    /// `from..to`, the most allocations first.
    pub fn allocs_by_zone(&self, from: u64, to: u64) -> Vec<(u32, u64, u64)> {
        let mut out: Vec<(u32, u64, u64)> = Vec::new();
        for a in self.allocs.iter().filter(|a| a.time >= from && a.time < to) {
            match out.iter_mut().find(|o| o.0 == a.name) {
                Some(o) => (o.1, o.2) = (o.1 + a.count, o.2 + a.bytes),
                None => out.push((a.name, a.count, a.bytes)),
            }
        }
        rf_util::sort::sort_by(&mut out, |a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        out
    }
}


/// One record with its times in nanoseconds since the trace epoch: what a
/// ring of this process gives once the clock is applied, and what a
/// stream from another process carries ([`crate::stream`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Rec {
    Zone { name: u32, depth: u16, start: u64, end: u64 },
    Counter { name: u32, time: u64, value: f64 },
    Event { name: u32, time: u64, value: f64 },
    /// A frame mark, and how many marks were made before it.
    Frame { time: u64, number: u64 },
    /// The allocations inside the zone before it on the lane.
    Alloc { name: u32, count: u64, bytes: u64 },
    /// The zone of depth 0 before it on the lane is the work of the frame
    /// with this number.
    Work { number: u64 },
}

/// A reader of one ring of this process.
pub(crate) struct RingCursor {
    pub buf: Arc<Buf>,
    pub tail: u64,
    /// The start (ticks) of the last zone of depth 0 read: a work record
    /// that follows it names the same start.
    top_ticks: u64,
}

impl RingCursor {
    pub fn new(buf: Arc<Buf>) -> RingCursor {
        RingCursor { buf, tail: 0, top_ticks: u64::MAX }
    }

    /// Nothing is left to read and the owner ended.
    pub fn ended(&self) -> bool {
        self.buf.is_retired() && self.tail == self.buf.head()
    }

    /// A raw record of the ring as a [`Rec`]. `None`: a kind this version
    /// does not know, or a work record whose zone was not read.
    pub fn convert(&mut self, [a, b, meta]: [u64; 3]) -> Option<Rec> {
        let (name, depth, kind) = (meta as u32, (meta >> 32) as u16, meta >> 56);
        let time = clock::ticks_to_ns(a);
        Some(match kind {
            KIND_ZONE => {
                if depth == 0 {
                    self.top_ticks = a;
                }
                Rec::Zone { name, depth, start: time, end: clock::ticks_to_ns(b) }
            }
            KIND_COUNTER => Rec::Counter { name, time, value: f64::from_bits(b) },
            KIND_EVENT => Rec::Event { name, time, value: f64::from_bits(b) },
            KIND_FRAME => Rec::Frame { time, number: b },
            KIND_ALLOC => Rec::Alloc { name, count: a, bytes: b },
            KIND_WORK if self.top_ticks == a => Rec::Work { number: b },
            _ => return None,
        })
    }
}

/// Where the records of a lane come from.
enum Source {
    /// A ring of this process.
    Local(RingCursor),
    /// A lane of another process ([`Collector::feed`]): its id there, and
    /// whether it ended there.
    Remote { id: u32, ended: bool },
}

struct Lane {
    source: Source,
    /// Index into `Capture::threads`.
    thread: u32,
    /// The last zone of depth 0: (start, end). A work record that follows
    /// it ties it to a frame.
    last_top: (u64, u64),
    /// The end of the last zone: an alloc record that follows belongs to it.
    last_end: u64,
}

impl Lane {
    fn new(source: Source, thread: u32) -> Lane {
        Lane { source, thread, last_top: (0, 0), last_end: 0 }
    }
}

/// Frame numbers (`frame_number`) kept to find the frame of work records.
const NUMBERS: usize = 4096;

/// The most lanes and the deepest zone a stream may name: what comes from
/// another process must not make this one take memory without end.
const MAX_REMOTE_LANES: usize = 256;
const MAX_REMOTE_DEPTH: u16 = 255;

/// The frames seen so far, and the work that waits for its frame.
#[derive(Default)]
struct Frames {
    /// The last frame mark.
    mark: Option<u64>,
    count: u64,
    /// (frame number, `Frame::index`) of the recent frames.
    numbers: VecDeque<(u64, u64)>,
    /// Work whose frame was not seen yet: (frame number, work).
    pending: Vec<(u64, FrameWork)>,
}

/// Put one record of a lane into the capture. Local and remote lanes take
/// this same path.
fn apply(capture: &mut Capture, frames: &mut Frames, lane: &mut Lane, rec: Rec) {
    match rec {
        Rec::Zone { name, depth, start, end } => {
            if depth == 0 {
                lane.last_top = (start, end);
            }
            lane.last_end = end;
            capture.push_zone(lane.thread, name, start, end, depth);
        }
        Rec::Counter { name, time, value } => capture.push_counter(name, time, value),
        Rec::Event { name, time, value } => capture.events.push_back(Event { time, thread: lane.thread, name, value }),
        Rec::Frame { time, number } if capture.frame_thread.is_none_or(|t| t == lane.thread) => {
            capture.frame_thread = Some(lane.thread);
            if let Some(start) = frames.mark.replace(time) {
                capture.frames.push_back(Frame { index: frames.count, start, end: time.max(start) });
                if frames.numbers.len() == NUMBERS {
                    frames.numbers.pop_front();
                }
                frames.numbers.push_back((number, frames.count));
                frames.count += 1;
            }
        }
        Rec::Frame { .. } => {}
        Rec::Alloc { name, count, bytes } => capture.allocs.push_back(ZoneAlloc { thread: lane.thread, name, time: lane.last_end, count, bytes }),
        Rec::Work { number } => {
            let (start, end) = lane.last_top;
            frames.pending.push((number, FrameWork { frame: 0, thread: lane.thread, start, end }));
        }
    }
}

/// Gathers the records of all threads into a [`Capture`] of the last
/// `keep` seconds.
///
/// - [`Collector::new`]: the threads of this process. Call
///   [`Collector::collect`] regularly (once per frame): a thread's ring
///   holds [`RING_RECORDS`](crate::RING_RECORDS) records, and what is not
///   collected in time is overwritten.
/// - [`Collector::remote`]: the threads of another process (an app on a
///   phone). It reads no ring of this process; give it the packets of a
///   [`stream::Sender`](crate::stream::Sender) with [`Collector::feed`].
///
/// Both put their records into the capture with the same code, so a
/// viewer shows the same for both.
pub struct Collector {
    capture: Capture,
    lanes: Vec<Lane>,
    /// The records come from [`Collector::feed`], not from this process.
    remote: bool,
    keep_ns: u64,
    frames: Frames,
    /// The newest buffer seen. Buffer ids only go up, so an older one that
    /// has no cursor was dropped by `forget_ended`.
    newest_buf: u32,
    scratch: Vec<[u64; 3]>,
    /// Records fed since the last [`Collector::collect`] (remote).
    fed: usize,
}

impl Collector {
    /// A collector that keeps the last `keep_seconds`. It sees records made
    /// from now on.
    pub fn new(keep_seconds: f64) -> Collector {
        let mut c = Collector::empty(keep_seconds, false);
        c.skip();
        c
    }

    /// A collector for the records of another process: it keeps the last
    /// `keep_seconds` of what [`Collector::feed`] gets.
    pub fn remote(keep_seconds: f64) -> Collector {
        Collector::empty(keep_seconds, true)
    }

    fn empty(keep_seconds: f64, remote: bool) -> Collector {
        let mut c = Collector { capture: Capture::new(), lanes: Vec::new(), remote, keep_ns: 0, frames: Frames::default(), newest_buf: 0, scratch: Vec::new(), fed: 0 };
        c.set_keep(keep_seconds);
        c
    }

    /// True for a collector made with [`Collector::remote`].
    pub fn is_remote(&self) -> bool {
        self.remote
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

    /// The time now on the clock of the records: this process's trace
    /// clock, or (remote) the newest time that was fed.
    pub fn now_ns(&self) -> u64 {
        if self.remote { self.capture.time_range().map_or(0, |r| r.1) } else { clock::now_ns() }
    }

    /// Forget what was collected.
    pub fn clear(&mut self) {
        self.forget();
        self.capture.lost = 0;
        self.frames.numbers.clear();
        self.skip();
    }

    /// Empty the capture's data. The lanes and the names stay.
    fn forget(&mut self) {
        let c = &mut self.capture;
        c.threads.iter_mut().for_each(|t| t.rows.clear());
        (c.frames, c.counters, c.events, c.work, c.allocs) = Default::default();
        self.frames.mark = None;
        self.frames.pending.clear();
        self.fed = 0;
    }

    /// Move every cursor to the end: what was recorded until now is not
    /// collected. (Remote: what was fed until now is forgotten.)
    pub fn skip(&mut self) {
        if self.remote {
            self.forget();
            return;
        }
        self.attach();
        let mut scratch = std::mem::take(&mut self.scratch);
        for lane in &mut self.lanes {
            if let Source::Local(cursor) = &mut lane.source {
                cursor.buf.read(&mut cursor.tail, &mut scratch);
                scratch.clear();
            }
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
                self.lanes.push(Lane::new(Source::Local(RingCursor::new(buf.clone())), capture.threads.len() as u32 - 1));
            }
        }
    }

    /// Read the new records of every thread and drop what is older than
    /// the time to keep. Returns the number of new records. (Remote: the
    /// number of records fed since the last call.)
    pub fn collect(&mut self) -> usize {
        if self.remote {
            return std::mem::take(&mut self.fed);
        }
        self.attach();
        let capture = &mut self.capture;
        let mut scratch = std::mem::take(&mut self.scratch);
        let mut total = 0;
        for lane in &mut self.lanes {
            let Source::Local(cursor) = &mut lane.source else { continue };
            scratch.clear();
            capture.lost += cursor.buf.read(&mut cursor.tail, &mut scratch);
            if scratch.is_empty() {
                continue;
            }
            total += scratch.len();
            let thread = &mut capture.threads[lane.thread as usize];
            let name = cursor.buf.name.lock().unwrap_or_else(|e| e.into_inner());
            if thread.name != *name {
                thread.name.clone_from(&name);
            }
            drop(name);
            for &raw in &scratch {
                let Source::Local(cursor) = &mut lane.source else { break };
                if let Some(rec) = cursor.convert(raw) {
                    apply(capture, &mut self.frames, lane, rec);
                }
            }
        }
        self.scratch = scratch;
        self.finish();
        total
    }

    /// Take a packet of a [`stream::Sender`](crate::stream::Sender) of
    /// another process: its records go into the capture as if they were
    /// collected here. `names` are the names with the ids `first_name`,
    /// `first_name + 1`, ... as that process has them. Returns the number
    /// of records. A broken packet gives an error, never a panic; what was
    /// read before the broken place stays.
    pub fn feed<S: AsRef<str>>(&mut self, first_name: u32, names: &[S], data: &[u8]) -> std::io::Result<usize> {
        let capture = &mut self.capture;
        if capture.names.is_empty() {
            capture.names.push(String::new());
        }
        // (names keep their ids; a gap, from an event that never came, is
        // filled with empty names)
        for (i, name) in names.iter().enumerate() {
            let id = first_name as usize + i;
            if id == 0 || id > capture.names.len() + (1 << 16) {
                continue;
            }
            if capture.names.len() <= id {
                capture.names.resize(id + 1, String::new());
            }
            if capture.names[id] != name.as_ref() {
                capture.names[id] = name.as_ref().to_string();
            }
        }
        let mut total = 0;
        let mut decoder = crate::stream::Decoder::new(data);
        let result = loop {
            let head = match decoder.block() {
                Ok(Some(head)) => head,
                Ok(None) => break Ok(()),
                Err(e) => break Err(e),
            };
            let at = match self.lanes.iter().position(|l| matches!(l.source, Source::Remote { id, .. } if id == head.id)) {
                Some(at) => at,
                None if self.lanes.len() >= MAX_REMOTE_LANES => break Err(crate::stream::bad("too many lanes")),
                None => {
                    capture.threads.push(Thread { name: head.name.to_string(), kind: head.kind, rows: Vec::new() });
                    self.lanes.push(Lane::new(Source::Remote { id: head.id, ended: false }, capture.threads.len() as u32 - 1));
                    self.lanes.len() - 1
                }
            };
            let lane = &mut self.lanes[at];
            if let Source::Remote { ended, .. } = &mut lane.source {
                *ended |= head.ended;
            }
            let thread = &mut capture.threads[lane.thread as usize];
            if thread.name != head.name {
                thread.name = head.name.to_string();
            }
            capture.lost += head.lost;
            let mut failed = None;
            for _ in 0..head.records {
                match decoder.record() {
                    Ok(Rec::Zone { depth, .. }) if depth > MAX_REMOTE_DEPTH => {}
                    Ok(rec) => {
                        apply(capture, &mut self.frames, lane, rec);
                        total += 1;
                    }
                    Err(e) => {
                        failed = Some(e);
                        break;
                    }
                }
            }
            if let Some(e) = failed {
                break Err(e);
            }
        };
        self.fed += total;
        self.finish();
        result.map(|()| total)
    }

    /// Count records that the other process could not send (a slow
    /// connection): they show as lost, like records a ring overwrote.
    pub fn add_lost(&mut self, records: u64) {
        self.capture.lost += records;
    }

    /// After new records: find the frames of work, drop what is too old,
    /// forget lanes that ended.
    fn finish(&mut self) {
        self.resolve_work();
        let capture = &mut self.capture;
        if let Some((_, end)) = capture.time_range() {
            capture.trim(end.saturating_sub(self.keep_ns));
        }
        self.forget_ended();
    }

    /// Find the frames of the work records read so far. Work of a frame
    /// whose mark was not read yet waits (the lanes are read one by one).
    fn resolve_work(&mut self) {
        let frames = &mut self.frames;
        if frames.pending.is_empty() {
            return;
        }
        let newest = frames.numbers.back().map(|n| n.0);
        let (numbers, capture) = (&frames.numbers, &mut self.capture);
        frames.pending.retain(|(number, work)| {
            match numbers.binary_search_by_key(number, |n| n.0) {
                Ok(i) => capture.work.push_back(FrameWork { frame: numbers[i].1, ..*work }),
                // a frame still to come waits; an older one was not seen
                Err(_) => return newest.is_none_or(|n| *number > n),
            }
            false
        });
        // work of frames that never get a mark (no frame thread) is not kept forever
        if frames.pending.len() > NUMBERS {
            frames.pending.drain(..frames.pending.len() - NUMBERS);
        }
    }

    /// Drop the lanes of ended threads once nothing of them is left.
    fn forget_ended(&mut self) {
        let capture = &mut self.capture;
        let gone = |l: &Lane| {
            let ended = match &l.source {
                Source::Local(cursor) => cursor.ended(),
                Source::Remote { ended, .. } => *ended,
            };
            ended && capture.threads[l.thread as usize].is_empty() && capture.frame_thread != Some(l.thread)
        };
        if !self.lanes.iter().any(gone) {
            return;
        }
        let mut left = Vec::new();
        self.lanes.retain(|l| {
            let keep = !gone(l);
            if !keep {
                left.push(l.thread);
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
        capture.work.retain(|w| !left.contains(&w.thread));
        capture.work.iter_mut().for_each(|w| w.thread = new_index(w.thread));
        capture.allocs.retain(|a| !left.contains(&a.thread));
        capture.allocs.iter_mut().for_each(|a| a.thread = new_index(a.thread));
        self.frames.pending.retain(|(_, w)| !left.contains(&w.thread));
        self.frames.pending.iter_mut().for_each(|(_, w)| w.thread = new_index(w.thread));
        capture.frame_thread = capture.frame_thread.map(new_index);
        self.lanes.iter_mut().for_each(|l| l.thread = new_index(l.thread));
        let mut i = 0;
        capture.threads.retain(|_| {
            i += 1;
            !left.contains(&(i - 1))
        });
    }
}
