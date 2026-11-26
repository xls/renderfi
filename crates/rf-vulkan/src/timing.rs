//! GPU timing for the profiler (rf-trace): how long the GPU works on the
//! parts of a frame.
//!
//! - While tracing is on, a frame's command buffer writes a timestamp
//!   before and after each part (uploads, each render target fill, the UI
//!   pass) into a query pool. Each frame in flight has its own queries.
//! - The results are read when they are ready, without waiting: before a
//!   later frame starts ([`Timing::collect`]). A slot's results are always
//!   ready before the slot is used again, because its fence was waited for.
//! - GPU ticks are mapped to the CPU clock of the trace. With
//!   `VK_EXT_calibrated_timestamps` the driver reads its clock and the
//!   system's monotonic clock at the same moment (Linux), or we note the
//!   CPU clock around the driver's call (elsewhere). This is done for
//!   every traced frame (it takes a few microseconds): the GPU's tick rate
//!   is only known to about 0.01 %, which would be 50 us after half a
//!   second. Without the extension (or with
//!   `VulkanOptions::calibrated_timestamps` set to `Some(false)`) the
//!   submit times place the frames: see [`SubmitClock`].
//! - The zones go to a lane called "GPU" (`rf_trace::LaneKind::Gpu`). The
//!   zone of a whole frame is tied to the CPU frame that recorded it
//!   (`rf_trace::frame_number`), so with vsync a frame's GPU work shows
//!   under that frame even when it runs during the next one.
//! - A tool's picture drawn on top of the frame (the profiler's overlay)
//!   has its own zone on the lane "GPU tools" (`LaneKind::GpuTool`), so the
//!   profiler can leave it out of the app's GPU time.
//!
//! While tracing is off nothing here runs: no queries are written or read.

use crate::gpu::{Gpu, check, enumerate};
use crate::vk::*;
use rf_trace::{Lane, LaneKind, Site};
use std::ptr::null;

/// Timestamps per frame: 63 zones and one spare.
const QUERIES: u32 = 128;

/// A zone of one frame: its name, its two queries, how deep it is nested.
struct GpuZone {
    site: &'static Site,
    begin: u32,
    end: Option<u32>,
    depth: u16,
    /// A tool's work: it goes to the tool lane.
    tool: bool,
}

#[derive(Default)]
struct FrameQueries {
    zones: Vec<GpuZone>,
    /// Indices into `zones` of the open ones.
    open: Vec<usize>,
    used: u32,
    /// Timestamps are written into this frame.
    active: bool,
    /// The frame was submitted and its results were not read yet.
    pending: bool,
    /// The CPU clock just before the frame was submitted.
    submit_ns: u64,
    /// The CPU frame that recorded it (`rf_trace::frame_number`).
    frame: u64,
    /// When the CPU saw the frame done, if it waited for it (CPU ns).
    seen_done: Option<u64>,
    /// The same moment on both clocks, read when the frame was recorded:
    /// (GPU ticks, CPU ns).
    sync: Option<(u64, u64)>,
}

struct GpuTiming {
    pool: VkQueryPool,
    /// Nanoseconds per GPU tick.
    period: f64,
    /// The bits of a timestamp that count.
    mask: u64,
    lane: Lane,
    /// Tools' work (see [`Timing::begin_tool`]).
    tool_lane: Lane,
    frames: Vec<FrameQueries>,
    /// `VK_EXT_calibrated_timestamps` can read the device clock.
    calibrated: bool,
    /// It can read the system's monotonic clock at the same moment too.
    monotonic: bool,
    /// Places frames without the extension.
    submit_clock: SubmitClock,
    results: Vec<u64>,
}

/// The renderer's GPU timing. Does nothing when the GPU has no timestamps.
pub(crate) struct Timing(Option<GpuTiming>);

impl Timing {
    pub const NONE: Timing = Timing(None);

    /// Make the query pool: `frames` slots of timestamps.
    pub fn new(gpu: &Gpu, frames: usize, calibrate: bool) -> Timing {
        let f = &gpu.instance_fns;
        let mut props = VkPhysicalDeviceProperties::default();
        unsafe { (f.vkGetPhysicalDeviceProperties)(gpu.physical_device, &mut props) };
        let families = enumerate("vkGetPhysicalDeviceQueueFamilyProperties", |n, p: *mut VkQueueFamilyProperties| {
            unsafe { (f.vkGetPhysicalDeviceQueueFamilyProperties)(gpu.physical_device, n, p) };
            VK_SUCCESS
        });
        let bits = families.ok().and_then(|q| q.get(gpu.queue_family as usize).map(|q| q.timestampValidBits)).unwrap_or(0);
        if bits == 0 || props.limits.timestampPeriod <= 0.0 {
            return Timing::NONE;
        }
        let info = VkQueryPoolCreateInfo { queryType: VK_QUERY_TYPE_TIMESTAMP, queryCount: QUERIES * frames as u32, ..Default::default() };
        let mut pool = VK_NULL_HANDLE;
        if check("vkCreateQueryPool", unsafe { (gpu.fns.vkCreateQueryPool)(gpu.device, &info, null(), &mut pool) }).is_err() {
            return Timing::NONE;
        }
        // the device clock must be one the driver can read for us
        let domains = gpu.calibrated_fns.as_ref().and_then(|c| {
            enumerate("vkGetPhysicalDeviceCalibrateableTimeDomainsEXT", |n, p: *mut VkTimeDomainEXT| unsafe {
                (c.vkGetPhysicalDeviceCalibrateableTimeDomainsEXT)(gpu.physical_device, n, p)
            })
            .ok()
        });
        let has = |domain| domains.as_ref().is_some_and(|d| d.contains(&domain));
        let calibrated = calibrate && has(VK_TIME_DOMAIN_DEVICE_EXT);
        let monotonic = calibrated && has(VK_TIME_DOMAIN_CLOCK_MONOTONIC_EXT) && monotonic_ns().is_some();
        Timing(Some(GpuTiming {
            pool,
            period: props.limits.timestampPeriod as f64,
            mask: if bits >= 64 { u64::MAX } else { (1u64 << bits) - 1 },
            lane: Lane::new("GPU", LaneKind::Gpu),
            tool_lane: Lane::new("GPU tools", LaneKind::GpuTool),
            frames: (0..frames).map(|_| FrameQueries::default()).collect(),
            calibrated,
            monotonic,
            submit_clock: SubmitClock::default(),
            results: Vec::new(),
        }))
    }

    pub fn destroy(&mut self, gpu: &Gpu) {
        if let Some(t) = self.0.take() {
            unsafe { (gpu.fns.vkDestroyQueryPool)(gpu.device, t.pool, null()) };
        }
    }

    /// `None`: the GPU has no timestamps. Else whether GPU times are mapped
    /// to the CPU clock with `VK_EXT_calibrated_timestamps`.
    pub fn calibrated(&self) -> Option<bool> {
        self.0.as_ref().map(|t| t.calibrated)
    }

    /// Start timing the frame in `slot`. Call it right after the command
    /// buffer was begun; it opens the zone of the whole frame.
    pub fn begin_frame(&mut self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer, site: &'static Site) {
        let Some(t) = &mut self.0 else { return };
        let frame = &mut t.frames[slot];
        // results that were not read by now are dropped: the queries are used again
        *frame = FrameQueries { zones: std::mem::take(&mut frame.zones), open: std::mem::take(&mut frame.open), ..FrameQueries::default() };
        frame.zones.clear();
        frame.open.clear();
        if !rf_trace::enabled() {
            return;
        }
        frame.active = true;
        frame.frame = rf_trace::frame_number();
        unsafe { (gpu.fns.vkCmdResetQueryPool)(cmd, t.pool, slot as u32 * QUERIES, QUERIES) };
        if t.calibrated {
            t.frames[slot].sync = t.read_clocks(gpu);
        }
        self.begin(gpu, slot, cmd, site);
    }

    /// Open a zone: the GPU work recorded from here to the matching [`Timing::end`].
    pub fn begin(&mut self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer, site: &'static Site) {
        self.open(gpu, slot, cmd, site, false);
    }

    /// Open a zone of a tool's work (the profiler's overlay): it goes to
    /// the lane "GPU tools" and does not count as the app's GPU time.
    /// Closed by [`Timing::end`] like any zone.
    pub fn begin_tool(&mut self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer, site: &'static Site) {
        self.open(gpu, slot, cmd, site, true);
    }

    fn open(&mut self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer, site: &'static Site, tool: bool) {
        let Some(t) = &mut self.0 else { return };
        let frame = &mut t.frames[slot];
        // room for this zone's two timestamps and the ends of the open ones
        if !frame.active || frame.used + 2 + frame.open.len() as u32 > QUERIES {
            return;
        }
        // a tool's zones nest among themselves on their own lane
        let depth = frame.open.iter().filter(|&&z| frame.zones[z].tool == tool).count() as u16;
        frame.open.push(frame.zones.len());
        frame.zones.push(GpuZone { site, begin: frame.used, end: None, depth, tool });
        t.stamp(gpu, slot, cmd);
    }

    /// Close the zone opened last.
    pub fn end(&mut self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer) {
        let Some(t) = &mut self.0 else { return };
        let frame = &mut t.frames[slot];
        if let Some(zone) = frame.open.pop() {
            frame.zones[zone].end = Some(frame.used);
            t.stamp(gpu, slot, cmd);
        }
    }

    /// Close every open zone (the frame's) before the command buffer ends.
    pub fn end_frame(&mut self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer) {
        while self.0.as_ref().is_some_and(|t| !t.frames[slot].open.is_empty()) {
            self.end(gpu, slot, cmd);
        }
    }

    /// The frame in `slot` was given to the GPU. `submit_ns`: the CPU clock
    /// just before the submit call (the GPU cannot start before it).
    pub fn submitted(&mut self, slot: usize, submit_ns: u64) {
        if let Some(t) = &mut self.0 {
            let frame = &mut t.frames[slot];
            frame.pending = frame.active && frame.used > 0;
            frame.active = false;
            frame.submit_ns = submit_ns;
        }
    }

    /// True when the frame in `slot` was timed and its results were not
    /// read yet: then a wait for its fence tells when it ended.
    pub fn pending(&self, slot: usize) -> bool {
        self.0.as_ref().is_some_and(|t| t.frames[slot].pending)
    }

    /// The CPU waited for the frame in `slot` and saw it done at `ns`
    /// (the wait blocked, so the frame ended just before).
    pub fn seen_done(&mut self, slot: usize, ns: u64) {
        if let Some(t) = &mut self.0 {
            t.frames[slot].seen_done = Some(ns);
        }
    }

    /// The CPU clock for [`Timing::submitted`], read only while frames are timed.
    pub fn submit_time(&self, slot: usize) -> u64 {
        match &self.0 {
            Some(t) if t.frames[slot].active => rf_trace::now_ns(),
            _ => 0,
        }
    }

    /// Read the timestamps of finished frames and add their zones to the
    /// GPU lane. Never waits: a frame that is not ready is tried again later.
    pub fn collect(&mut self, gpu: &Gpu) {
        let Some(t) = &mut self.0 else { return };
        for slot in 0..t.frames.len() {
            if !t.frames[slot].pending {
                continue;
            }
            let used = t.frames[slot].used;
            t.results.resize(used as usize, 0);
            let size = used as usize * 8;
            // without the WAIT flag this returns VK_NOT_READY instead of blocking
            let result = unsafe {
                (gpu.fns.vkGetQueryPoolResults)(gpu.device, t.pool, slot as u32 * QUERIES, used, size, t.results.as_mut_ptr().cast(), 8, VK_QUERY_RESULT_64_BIT)
            };
            if result == VK_NOT_READY {
                continue;
            }
            t.frames[slot].pending = false;
            if result == VK_SUCCESS {
                t.emit(slot);
            }
        }
    }
}

impl GpuTiming {
    /// Write the time at which all work recorded so far is done.
    fn stamp(&mut self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer) {
        let frame = &mut self.frames[slot];
        unsafe { (gpu.fns.vkCmdWriteTimestamp)(cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, self.pool, slot as u32 * QUERIES + frame.used) };
        frame.used += 1;
    }

    /// The GPU clock and the CPU clock of the trace at the same moment.
    fn read_clocks(&self, gpu: &Gpu) -> Option<(u64, u64)> {
        let fns = gpu.calibrated_fns.as_ref()?;
        let info = VkCalibratedTimestampInfoEXT { timeDomain: VK_TIME_DOMAIN_DEVICE_EXT, ..Default::default() };
        if self.monotonic {
            // the driver reads both clocks together; then the monotonic
            // clock is compared with the trace's clock (both are cheap to read)
            let infos = [info, VkCalibratedTimestampInfoEXT { timeDomain: VK_TIME_DOMAIN_CLOCK_MONOTONIC_EXT, ..Default::default() }];
            let (mut stamps, mut deviation) = ([0u64; 2], 0u64);
            let result = unsafe { (fns.vkGetCalibratedTimestampsEXT)(gpu.device, 2, infos.as_ptr(), stamps.as_mut_ptr(), &mut deviation) };
            let (before, trace, after) = (monotonic_ns()?, rf_trace::now_ns(), monotonic_ns()?);
            if result == VK_SUCCESS {
                let since = (before + (after - before) / 2).saturating_sub(stamps[1]);
                return Some((stamps[0] & self.mask, trace.saturating_sub(since)));
            }
        }
        // the device clock alone, with the trace's clock read around the
        // call: the tightest of a few tries
        let mut best: Option<(u64, u64, u64)> = None;
        for _ in 0..3 {
            let (mut ticks, mut deviation) = (0u64, 0u64);
            let before = rf_trace::now_ns();
            let result = unsafe { (fns.vkGetCalibratedTimestampsEXT)(gpu.device, 1, &info, &mut ticks, &mut deviation) };
            let after = rf_trace::now_ns();
            if result == VK_SUCCESS && best.is_none_or(|b| after - before < b.0) {
                best = Some((after - before, ticks & self.mask, before + (after - before) / 2));
            }
        }
        best.map(|(_, gpu, cpu)| (gpu, cpu))
    }

    /// Add the zones of the frame in `slot` (its results are in `results`).
    fn emit(&mut self, slot: usize) {
        let frame = &self.frames[slot];
        let (mask, period) = (self.mask, self.period);
        let ticks = |query: u32| self.results[query as usize] & mask;
        // GPU ticks to CPU ns: from the clock comparison, or from the submit times
        let (gpu0, cpu0) = match frame.sync {
            Some(sync) => sync,
            None => {
                // the end of the whole frame's zone is its last timestamp
                if let (Some(seen), Some(last)) = (frame.seen_done, frame.zones.first().and_then(|z| z.end)) {
                    self.submit_clock.finished(ticks(last), seen, period, mask);
                }
                self.submit_clock.place(ticks(0), frame.submit_ns, period, mask)
            }
        };
        let to_cpu = |t: u64| (cpu0 as f64 + ticks_between(gpu0, t, mask) as f64 * period).max(0.0) as u64;
        for zone in &frame.zones {
            let Some(end) = zone.end else { continue };
            let (start, end) = (to_cpu(ticks(zone.begin)), to_cpu(ticks(end)));
            let lane = if zone.tool { &mut self.tool_lane } else { &mut self.lane };
            if zone.depth == 0 {
                lane.frame_zone(zone.site, start, end.max(start), frame.frame);
            } else {
                lane.zone(zone.site, start, end.max(start), zone.depth);
            }
        }
    }
}

/// GPU ticks from `from` to `to` on a clock with `mask` bits, which may
/// wrap: negative when `to` is earlier.
fn ticks_between(from: u64, to: u64, mask: u64) -> i64 {
    let ahead = to.wrapping_sub(from) & mask;
    if ahead > mask / 2 { -((from.wrapping_sub(to) & mask) as i64) } else { ahead as i64 }
}

/// How fast the two clocks may drift apart: the GPU's tick rate is only
/// known to about 0.01 %.
const DRIFT: f64 = 1e-4;
/// An upper bound older than this (CPU ns) is not used: its drift
/// allowance would be larger than what it tells.
const HIGH_AGE: f64 = 1e9;

/// Places GPU times on the CPU clock without `VK_EXT_calibrated_timestamps`.
///
/// - A frame cannot start on the GPU before it was submitted, so each
///   frame gives a lower bound for where the GPU clock is. The largest
///   bound seen is kept. Frames that find the GPU idle (most frames) give
///   a bound that is right to within the time the submit call takes to
///   start the work. A frame that waited behind earlier GPU work starts
///   later than its submit, and is placed there.
/// - When the CPU waits for a frame and the wait blocks, the frame's end
///   was at the latest when the wait returned: an upper bound. While a
///   recent one is known, a frame is put in the middle between the bounds
///   (the submit call can take long, under a validation layer 70 us).
/// - The GPU's tick rate is not exact: an old bound is widened by
///   [`DRIFT`] of the time since it was found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SubmitClock {
    /// GPU ticks and a CPU time (ns) they are at least at.
    low: Option<(u64, f64)>,
    /// GPU ticks and a CPU time (ns) they are at most at.
    high: Option<(u64, f64)>,
}

impl SubmitClock {
    /// The CPU time of the GPU tick `t`, by the bound `(gpu, cpu)`, widened
    /// for drift towards `widen` (-1: earlier, for a lower bound; 1: later).
    fn by(bound: (u64, f64), t: u64, period: f64, mask: u64, widen: f64) -> f64 {
        let since = ticks_between(bound.0, t, mask) as f64 * period;
        bound.1 + since + widen * DRIFT * since.abs()
    }

    /// A frame's last timestamp (`last`, GPU ticks) was written by the
    /// time the CPU saw the frame done (`seen_ns`).
    pub fn finished(&mut self, last: u64, seen_ns: u64, period: f64, mask: u64) {
        if self.high.is_none_or(|h| (seen_ns as f64) < SubmitClock::by(h, last, period, mask, 1.0)) {
            self.high = Some((last, seen_ns as f64));
        }
    }

    /// The CPU time of `first` (the GPU ticks of a frame's first
    /// timestamp) for a frame submitted at `submit_ns`: (`first`, CPU ns).
    pub fn place(&mut self, first: u64, submit_ns: u64, period: f64, mask: u64) -> (u64, u64) {
        let submit = submit_ns as f64;
        let low = match self.low.map(|l| SubmitClock::by(l, first, period, mask, -1.0)) {
            // the frame waited on the GPU: it starts later than its submit
            Some(at) if at >= submit => at,
            // a new, higher bound
            _ => {
                self.low = Some((first, submit));
                submit
            }
        };
        if self.high.is_some_and(|h| submit - h.1 > HIGH_AGE) {
            self.high = None;
        }
        let at = match self.high.map(|h| SubmitClock::by(h, first, period, mask, 1.0)) {
            Some(high) if high >= low => (low + high) / 2.0,
            _ => low,
        };
        (first, at.max(0.0) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GPU frames at a known truth (GPU clock = CPU clock + 5 s), placed
    /// by the clock. Returns the worst error and the frames as placed.
    fn run(frames: u64, mut frame: impl FnMut(u64) -> (u64, u64, u64, Option<u64>)) -> (i64, Vec<(u64, u64)>) {
        let offset = 5_000_000_000u64;
        let mut clock = SubmitClock::default();
        let (mut worst, mut placed) = (0i64, Vec::new());
        for i in 0..frames {
            // (submit, GPU start, GPU end, when the CPU saw it done)
            let (submit, start, end, seen) = frame(i);
            if let Some(seen) = seen {
                clock.finished(end + offset, seen, 1.0, u64::MAX);
            }
            let (gpu, cpu) = clock.place(start + offset, submit, 1.0, u64::MAX);
            let at = cpu as i64 + (start + offset) as i64 - gpu as i64;
            worst = worst.max((at - start as i64).abs());
            placed.push((at as u64, at as u64 + (end - start)));
        }
        (worst, placed)
    }

    /// Some frames wait behind earlier GPU work (a GPU-bound app); the CPU
    /// never waits for a frame (vsync).
    #[test]
    fn frames_that_wait_on_the_gpu_are_placed_where_they_ran() {
        let mut gpu_free = 0u64; // when the GPU finishes its queue
        let (worst, placed) = run(400, |i| {
            let submit = 1_000_000 + i * 4_000_000; // a frame every 4 ms
            // the driver needs 5..25 us to start the work; frames of 6 ms
            // in every fourth group of ten make the GPU fall behind
            let latency = 5_000 + (i * 7919 % 20) * 1_000;
            let busy = if (i / 10) % 4 == 3 { 6_000_000 } else { 1_000_000 };
            let start = (submit + latency).max(gpu_free);
            gpu_free = start + busy;
            (submit, start, gpu_free, None)
        });
        // within the driver's start time of the truth, never overlapping by more
        assert!(worst <= 25_000, "{worst} ns off");
        assert!(placed.windows(2).all(|w| w[0].1 <= w[1].0 + 25_000), "frames overlap");
    }

    /// A slow submit call (a validation layer): the CPU waits for each
    /// frame, so the end of the wait narrows it down.
    #[test]
    fn a_slow_submit_is_narrowed_down_by_the_wait_for_the_frame() {
        let (worst, _) = run(50, |i| {
            let submit = i * 1_000_000;
            let start = submit + 70_000 + i % 3 * 1_000;
            (submit, start, start + 25_000, Some(start + 25_000 + 15_000))
        });
        assert!(worst <= 30_000, "{worst} ns off");
        // without the waits the submit is all there is
        let (worst, _) = run(50, |i| (i * 1_000_000, i * 1_000_000 + 70_000, i * 1_000_000 + 95_000, None));
        assert_eq!(worst, 70_000);
    }

    #[test]
    fn a_wrapping_gpu_clock() {
        let mask = (1u64 << 36) - 1;
        assert_eq!(ticks_between(mask - 5, 4, mask), 10);
        assert_eq!(ticks_between(4, mask - 5, mask), -10);
        let mut clock = SubmitClock::default();
        assert_eq!(clock.place(mask - 100, 1000, 1.0, mask), (mask - 100, 1000));
        // across the wrap: 1000 ticks later, submitted 500 ns later, so it waited
        let (gpu, cpu) = clock.place(899, 1500, 1.0, mask);
        assert_eq!(gpu, 899);
        assert!((1999..=2000).contains(&cpu), "{cpu}");
    }
}

/// The system's monotonic clock in nanoseconds (the clock of
/// `VK_TIME_DOMAIN_CLOCK_MONOTONIC_EXT`), where we know how to read it.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn monotonic_ns() -> Option<u64> {
    #[repr(C)]
    struct Timespec {
        seconds: i64,
        nanoseconds: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
    }
    const CLOCK_MONOTONIC: i32 = 1;
    let mut t = Timespec { seconds: 0, nanoseconds: 0 };
    // SAFETY: the C library's clock_gettime with a valid pointer; the
    // struct has the layout of `timespec` on 64 bit Linux.
    (unsafe { clock_gettime(CLOCK_MONOTONIC, &mut t) } == 0).then(|| t.seconds as u64 * 1_000_000_000 + t.nanoseconds as u64)
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn monotonic_ns() -> Option<u64> {
    None
}
