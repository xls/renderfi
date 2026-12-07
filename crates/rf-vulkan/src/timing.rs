//! GPU timing for the profiler (rf-trace): how long the GPU works on the
//! parts of a frame.
//!
//! The zones and the mapping of GPU ticks to the CPU clock are shared code
//! (`rf_render::gpu::timing`, see there for the rules). Here is the Vulkan
//! part:
//!
//! - Timestamps are written into a query pool. Each frame in flight has
//!   its own queries.
//! - The results are read when they are ready, without waiting: before a
//!   later frame starts ([`Timing::collect`]). A slot's results are always
//!   ready before the slot is used again, because its fence was waited for.
//! - The clocks: with `VK_EXT_calibrated_timestamps` the driver reads its
//!   clock and the system's monotonic clock at the same moment (Linux), or
//!   we note the CPU clock around the driver's call (elsewhere). Without
//!   the extension (or with `VulkanOptions::calibrated_timestamps` set to
//!   `Some(false)`) the submit times place the frames, narrowed down by
//!   the waits for frames that block (see `GpuZones`).
//!
//! While tracing is off nothing here runs: no queries are written or read.

use crate::gpu::{Gpu, check, enumerate};
use crate::vk::*;
use rf_render::gpu::{GPU_QUERIES as QUERIES, GpuZones};
use rf_trace::Site;
use std::ptr::null;

struct GpuTiming {
    pool: VkQueryPool,
    zones: GpuZones,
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
            zones: GpuZones::new(frames, props.limits.timestampPeriod as f64, bits),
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

    /// All GPU work is a tool's (`GpuZones::set_tool`).
    pub fn set_tool(&mut self, on: bool) {
        if let Some(t) = &mut self.0 {
            t.zones.set_tool(on);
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
        if !t.zones.begin_frame(slot) {
            return;
        }
        unsafe { (gpu.fns.vkCmdResetQueryPool)(cmd, t.pool, slot as u32 * QUERIES, QUERIES) };
        if t.calibrated {
            let sync = t.read_clocks(gpu);
            t.zones.set_sync(slot, sync);
        }
        self.begin(gpu, slot, cmd, site);
    }

    /// Open a zone: the GPU work recorded from here to the matching [`Timing::end`].
    pub fn begin(&mut self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer, site: &'static Site) {
        let Some(t) = &mut self.0 else { return };
        if let Some(query) = t.zones.begin(slot, site) {
            t.stamp(gpu, slot, cmd, query);
        }
    }

    /// Open a zone of a tool's work (the profiler's overlay): it goes to
    /// the lane "GPU tools". Closed by [`Timing::end`].
    pub fn begin_tool(&mut self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer, site: &'static Site) {
        let Some(t) = &mut self.0 else { return };
        if let Some(query) = t.zones.begin_tool(slot, site) {
            t.stamp(gpu, slot, cmd, query);
        }
    }

    /// Close the zone opened last.
    pub fn end(&mut self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer) {
        let Some(t) = &mut self.0 else { return };
        if let Some(query) = t.zones.end(slot) {
            t.stamp(gpu, slot, cmd, query);
        }
    }

    /// Close every open zone (the frame's) before the command buffer ends.
    pub fn end_frame(&mut self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer) {
        let Some(t) = &mut self.0 else { return };
        while let Some(query) = t.zones.end(slot) {
            t.stamp(gpu, slot, cmd, query);
        }
    }

    /// The frame in `slot` was given to the GPU. `submit_ns`: the CPU clock
    /// just before the submit call ([`Timing::submit_time`]).
    pub fn submitted(&mut self, slot: usize, submit_ns: u64) {
        if let Some(t) = &mut self.0 {
            t.zones.submitted_at(slot, submit_ns);
        }
    }

    /// The CPU clock for [`Timing::submitted`], read only while tracing is on.
    pub fn submit_time(&self) -> u64 {
        if self.0.is_some() && rf_trace::enabled() { rf_trace::now_ns() } else { 0 }
    }

    /// True when the frame in `slot` was timed and its results were not
    /// read yet: then a wait for its fence tells when it ended.
    pub fn pending(&self, slot: usize) -> bool {
        self.0.as_ref().is_some_and(|t| t.zones.pending(slot).is_some())
    }

    /// The CPU waited for the frame in `slot` and saw it done at `ns`
    /// (`blocked`: the frame was still running when the wait began).
    pub fn seen_done(&mut self, slot: usize, ns: u64, blocked: bool) {
        if let Some(t) = &mut self.0 {
            t.zones.seen_done(slot, ns, blocked);
        }
    }

    /// Read the timestamps of finished frames and add their zones to the
    /// GPU lane. Never waits: a frame that is not ready is tried again later.
    pub fn collect(&mut self, gpu: &Gpu) {
        let Some(t) = &mut self.0 else { return };
        // oldest first; a frame that is not ready stops the read (the
        // frames after it wait their turn)
        let mut after = 0;
        while let Some((slot, submit)) = t.zones.oldest_pending(after) {
            after = submit;
            let Some(used) = t.zones.pending(slot) else { continue };
            t.results.resize(used as usize, 0);
            let size = used as usize * 8;
            // without the WAIT flag this returns VK_NOT_READY instead of blocking
            let result = unsafe {
                (gpu.fns.vkGetQueryPoolResults)(gpu.device, t.pool, slot as u32 * QUERIES, used, size, t.results.as_mut_ptr().cast(), 8, VK_QUERY_RESULT_64_BIT)
            };
            match result {
                VK_NOT_READY => break,
                VK_SUCCESS => t.zones.emit(slot, &t.results),
                _ => t.zones.discard(slot),
            }
        }
    }
}

impl GpuTiming {
    /// Write the time at which all work recorded so far is done.
    fn stamp(&self, gpu: &Gpu, slot: usize, cmd: VkCommandBuffer, query: u32) {
        unsafe { (gpu.fns.vkCmdWriteTimestamp)(cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, self.pool, slot as u32 * QUERIES + query) };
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
                return Some((stamps[0], trace.saturating_sub(since)));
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
                best = Some((after - before, ticks, before + (after - before) / 2));
            }
        }
        best.map(|(_, gpu, cpu)| (gpu, cpu))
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
