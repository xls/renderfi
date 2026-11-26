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
//!   second. Without the extension, each frame's first timestamp is put at
//!   the moment the frame was submitted.
//! - The zones go to a lane called "GPU" (`rf_trace::LaneKind::Gpu`).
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
    submit_ns: u64,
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
    frames: Vec<FrameQueries>,
    /// `VK_EXT_calibrated_timestamps` can read the device clock.
    calibrated: bool,
    /// It can read the system's monotonic clock at the same moment too.
    monotonic: bool,
    results: Vec<u64>,
}

/// The renderer's GPU timing. Does nothing when the GPU has no timestamps.
pub(crate) struct Timing(Option<GpuTiming>);

impl Timing {
    pub const NONE: Timing = Timing(None);

    /// Make the query pool: `frames` slots of timestamps.
    pub fn new(gpu: &Gpu, frames: usize) -> Timing {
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
        let calibrated = has(VK_TIME_DOMAIN_DEVICE_EXT);
        let monotonic = calibrated && has(VK_TIME_DOMAIN_CLOCK_MONOTONIC_EXT) && monotonic_ns().is_some();
        Timing(Some(GpuTiming {
            pool,
            period: props.limits.timestampPeriod as f64,
            mask: if bits >= 64 { u64::MAX } else { (1u64 << bits) - 1 },
            lane: Lane::new("GPU", LaneKind::Gpu),
            frames: (0..frames).map(|_| FrameQueries::default()).collect(),
            calibrated,
            monotonic,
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
        unsafe { (gpu.fns.vkCmdResetQueryPool)(cmd, t.pool, slot as u32 * QUERIES, QUERIES) };
        if t.calibrated {
            t.frames[slot].sync = t.read_clocks(gpu);
        }
        self.begin(gpu, slot, cmd, site);
    }

    /// Open a zone: the GPU work recorded from here to the matching [`Timing::end`].
    pub fn begin(&mut self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer, site: &'static Site) {
        let Some(t) = &mut self.0 else { return };
        let frame = &mut t.frames[slot];
        // room for this zone's two timestamps and the ends of the open ones
        if !frame.active || frame.used + 2 + frame.open.len() as u32 > QUERIES {
            return;
        }
        frame.open.push(frame.zones.len());
        frame.zones.push(GpuZone { site, begin: frame.used, end: None, depth: frame.open.len() as u16 - 1 });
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

    /// The frame in `slot` was given to the GPU.
    pub fn submitted(&mut self, slot: usize) {
        if let Some(t) = &mut self.0 {
            let frame = &mut t.frames[slot];
            frame.pending = frame.active && frame.used > 0;
            frame.active = false;
            frame.submit_ns = rf_trace::now_ns();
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
        let ticks = |query: u32| self.results[query as usize] & self.mask;
        let first = ticks(0);
        // GPU ticks to CPU ns: from the clock comparison, or with the first
        // timestamp at the submit
        let (gpu0, cpu0) = frame.sync.unwrap_or((first, frame.submit_ns));
        let to_cpu = |t: u64| {
            let delta = (t.wrapping_sub(gpu0) & self.mask) as i64;
            // a timestamp before the comparison wraps to a huge value
            let delta = if delta as u64 > self.mask / 2 { -(((gpu0.wrapping_sub(t)) & self.mask) as i64) } else { delta };
            (cpu0 as f64 + delta as f64 * self.period).max(0.0) as u64
        };
        for zone in &frame.zones {
            if let Some(end) = zone.end {
                let (start, end) = (to_cpu(ticks(zone.begin)), to_cpu(ticks(end)));
                self.lane.zone(zone.site, start, end.max(start), zone.depth);
            }
        }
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
