//! GPU timing for the profiler (rf-trace), the part every backend shares:
//! which zones a frame has, which timestamp query belongs to which zone,
//! and how GPU ticks become times on the CPU clock of the trace.
//!
//! A backend owns the timestamp queries. It asks [`GpuZones`] where to write
//! a timestamp, writes it with its API, reads the results back when the
//! frame is done and gives them to [`GpuZones::emit`].
//!
//! - While tracing is on, a frame writes a timestamp before and after each
//!   part (uploads, each render target fill, the UI pass). Each frame in
//!   flight has its own [`QUERIES`] queries: frame `slot` uses the queries
//!   from `slot * QUERIES`.
//! - GPU ticks are mapped to the CPU clock with a pair of readings of both
//!   clocks at the same moment ([`GpuZones::set_sync`]). The backend reads
//!   one for every traced frame: a GPU's tick rate is only known to about
//!   0.01 %, which would be 50 us after half a second. Without a pair, each
//!   frame's first timestamp is put at the moment the frame was submitted.
//! - The zones go to a lane called "GPU" (`rf_trace::LaneKind::Gpu`).
//!
//! While tracing is off nothing here runs: no queries are written or read.

use rf_trace::{Lane, LaneKind, Site};

/// Timestamps per frame: 63 zones and one spare.
pub const QUERIES: u32 = 128;

/// A zone of one frame: its name, its two queries, how deep it is nested.
struct GpuZone {
    site: &'static Site,
    begin: u32,
    end: Option<u32>,
    depth: u16,
}

#[derive(Default)]
struct FrameZones {
    zones: Vec<GpuZone>,
    /// Indices into `zones` of the open ones.
    open: Vec<usize>,
    used: u32,
    /// Timestamps are written into this frame.
    active: bool,
    /// The frame was submitted and its results were not read yet.
    pending: bool,
    submit_ns: u64,
    /// The same moment on both clocks, read when the frame was recorded:
    /// (GPU ticks, CPU ns).
    sync: Option<(u64, u64)>,
}

/// The GPU zones of the frames in flight.
pub struct GpuZones {
    /// Nanoseconds per GPU tick.
    period: f64,
    /// The bits of a timestamp that count.
    mask: u64,
    lane: Lane,
    frames: Vec<FrameZones>,
}

impl GpuZones {
    /// `frames` slots. `period` is nanoseconds per GPU tick and `valid_bits`
    /// how many bits of a timestamp count (64 for all).
    pub fn new(frames: usize, period: f64, valid_bits: u32) -> GpuZones {
        GpuZones {
            period,
            mask: if valid_bits >= 64 { u64::MAX } else { (1u64 << valid_bits) - 1 },
            lane: Lane::new("GPU", LaneKind::Gpu),
            frames: (0..frames).map(|_| FrameZones::default()).collect(),
        }
    }

    /// The bits of a timestamp that count.
    pub fn mask(&self) -> u64 {
        self.mask
    }

    /// Start the frame in `slot`. True when tracing is on: the backend then
    /// resets the slot's queries, reads the clocks ([`set_sync`](Self::set_sync))
    /// and opens the frame's zone with [`begin`](Self::begin).
    pub fn begin_frame(&mut self, slot: usize) -> bool {
        let frame = &mut self.frames[slot];
        // results that were not read by now are dropped: the queries are used again
        *frame = FrameZones { zones: std::mem::take(&mut frame.zones), open: std::mem::take(&mut frame.open), ..FrameZones::default() };
        frame.zones.clear();
        frame.open.clear();
        frame.active = rf_trace::enabled();
        frame.active
    }

    /// The same moment on both clocks: (GPU ticks, CPU ns of the trace).
    pub fn set_sync(&mut self, slot: usize, sync: Option<(u64, u64)>) {
        self.frames[slot].sync = sync.map(|(gpu, cpu)| (gpu & self.mask, cpu));
    }

    /// Open a zone: the GPU work recorded from here to the matching
    /// [`end`](Self::end). Returns the query (counted from the slot's first
    /// one) to write a timestamp into now, or `None` (tracing is off, or
    /// the frame has no query left).
    pub fn begin(&mut self, slot: usize, site: &'static Site) -> Option<u32> {
        let frame = &mut self.frames[slot];
        // room for this zone's two timestamps and the ends of the open ones
        if !frame.active || frame.used + 2 + frame.open.len() as u32 > QUERIES {
            return None;
        }
        frame.open.push(frame.zones.len());
        frame.zones.push(GpuZone { site, begin: frame.used, end: None, depth: frame.open.len() as u16 - 1 });
        frame.used += 1;
        Some(frame.used - 1)
    }

    /// Close the zone opened last. Returns the query to write a timestamp
    /// into now, or `None` when no zone is open.
    pub fn end(&mut self, slot: usize) -> Option<u32> {
        let frame = &mut self.frames[slot];
        let zone = frame.open.pop()?;
        frame.zones[zone].end = Some(frame.used);
        frame.used += 1;
        Some(frame.used - 1)
    }

    /// Queries the frame in `slot` wrote so far.
    pub fn used(&self, slot: usize) -> u32 {
        self.frames[slot].used
    }

    /// The frame in `slot` was given to the GPU.
    pub fn submitted(&mut self, slot: usize) {
        let frame = &mut self.frames[slot];
        frame.pending = frame.active && frame.used > 0;
        frame.active = false;
        frame.submit_ns = rf_trace::now_ns();
    }

    /// How many results of the frame in `slot` wait to be read (`None`:
    /// nothing to read).
    pub fn pending(&self, slot: usize) -> Option<u32> {
        let frame = &self.frames[slot];
        frame.pending.then_some(frame.used)
    }

    /// Slots, to loop over in a `collect`.
    pub fn slots(&self) -> usize {
        self.frames.len()
    }

    /// The results of the frame in `slot` are lost: do not wait for them.
    pub fn discard(&mut self, slot: usize) {
        self.frames[slot].pending = false;
    }

    /// Add the zones of the frame in `slot` to the GPU lane. `results` are
    /// the timestamps of its queries, in GPU ticks.
    pub fn emit(&mut self, slot: usize, results: &[u64]) {
        let frame = &mut self.frames[slot];
        frame.pending = false;
        let (mask, period) = (self.mask, self.period);
        let ticks = |query: u32| results.get(query as usize).copied().unwrap_or(0) & mask;
        // GPU ticks to CPU ns: from the clock comparison, or with the first
        // timestamp at the submit
        let (gpu0, cpu0) = frame.sync.unwrap_or((ticks(0), frame.submit_ns));
        let to_cpu = |t: u64| {
            let delta = (t.wrapping_sub(gpu0) & mask) as i64;
            // a timestamp before the comparison wraps to a huge value
            let delta = if delta as u64 > mask / 2 { -(((gpu0.wrapping_sub(t)) & mask) as i64) } else { delta };
            (cpu0 as f64 + delta as f64 * period).max(0.0) as u64
        };
        for zone in &frame.zones {
            if let Some(end) = zone.end {
                let (start, end) = (to_cpu(ticks(zone.begin)), to_cpu(ticks(end)));
                self.lane.zone(zone.site, start, end.max(start), zone.depth);
            }
        }
    }
}
