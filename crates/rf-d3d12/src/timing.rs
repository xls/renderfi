//! GPU timing for the profiler (rf-trace): how long the GPU works on the
//! parts of a frame.
//!
//! The zones and the mapping of GPU ticks to the CPU clock are shared code
//! (`rf_render::gpu::GpuZones`, see there for the rules). Here is the
//! Direct3D part:
//!
//! - Timestamps are written into a query heap (`EndQuery` with a timestamp
//!   query). Each frame in flight has its own queries.
//! - At the end of a frame its timestamps are copied into a read-back
//!   buffer (`ResolveQueryData`). They are read when the frame's fence
//!   value is reached, without waiting ([`Timing::collect`]).
//! - The clocks: `ID3D12CommandQueue::GetClockCalibration` gives the GPU
//!   clock and the CPU's performance counter at the same moment. The
//!   performance counter is then compared with the trace's clock. Where
//!   the call fails, each frame's first timestamp is put at the moment the
//!   frame was submitted.
//!
//! While tracing is off nothing here runs: no queries are written or read.

use crate::device::{Gpu, HostBuffer, created};
use crate::sys::*;
use rf_render::gpu::{GPU_QUERIES as QUERIES, GpuZones};
use rf_trace::Site;
use std::ptr::null_mut;

struct GpuTiming {
    heap: Com<ID3D12QueryHeap>,
    /// The timestamps of all slots: 8 bytes per query.
    results: HostBuffer,
    zones: GpuZones,
    /// `GetClockCalibration` works.
    calibrated: bool,
    /// Per slot: the fence value that says its results are in `results`.
    done: Vec<u64>,
}

/// The renderer's GPU timing. Does nothing when the GPU has no timestamps.
pub(crate) struct Timing(Option<GpuTiming>);

impl Timing {
    /// Make the query heap: `frames` slots of timestamps.
    pub fn new(gpu: &Gpu, frames: usize) -> Timing {
        let mut frequency = 0u64;
        if !succeeded(unsafe { gpu.queue.GetTimestampFrequency(&mut frequency) }) || frequency == 0 {
            return Timing(None);
        }
        let desc = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: QUERIES * frames as u32, NodeMask: 0 };
        let mut ptr = null_mut();
        let hr = unsafe { gpu.device.CreateQueryHeap(&desc, &ID3D12QueryHeap::IID, &mut ptr) };
        let Ok(heap) = (unsafe { created::<ID3D12QueryHeap>("ID3D12Device::CreateQueryHeap", hr, ptr) }) else { return Timing(None) };
        let Ok(results) = gpu.create_host_buffer(QUERIES as usize * frames * 8, true) else { return Timing(None) };
        let (mut gpu_ticks, mut cpu_ticks) = (0u64, 0u64);
        let calibrated = succeeded(unsafe { gpu.queue.GetClockCalibration(&mut gpu_ticks, &mut cpu_ticks) }) && performance_frequency() > 0;
        Timing(Some(GpuTiming { heap, results, zones: GpuZones::new(frames, 1.0e9 / frequency as f64, 64), calibrated, done: vec![0; frames] }))
    }

    /// All GPU work is a tool's (`GpuZones::set_tool`).
    pub fn set_tool(&mut self, on: bool) {
        if let Some(t) = &mut self.0 {
            t.zones.set_tool(on);
        }
    }

    /// `None`: the GPU has no timestamps. Else whether GPU times are mapped
    /// to the CPU clock with `GetClockCalibration`.
    pub fn calibrated(&self) -> Option<bool> {
        self.0.as_ref().map(|t| t.calibrated)
    }

    /// Start timing the frame in `slot`. Call it right after the command
    /// list was opened; it opens the zone of the whole frame.
    pub fn begin_frame(&mut self, gpu: &Gpu, slot: usize, cmd: &ID3D12GraphicsCommandList, site: &'static Site) {
        let Some(t) = &mut self.0 else { return };
        if !t.zones.begin_frame(slot) {
            return;
        }
        if t.calibrated {
            t.zones.set_sync(slot, read_clocks(gpu));
        }
        self.begin(slot, cmd, site);
    }

    /// Open a zone: the GPU work recorded from here to the matching [`Timing::end`].
    pub fn begin(&mut self, slot: usize, cmd: &ID3D12GraphicsCommandList, site: &'static Site) {
        let Some(t) = &mut self.0 else { return };
        if let Some(query) = t.zones.begin(slot, site) {
            t.stamp(slot, cmd, query);
        }
    }

    /// Open a zone of a tool's work (the profiler's overlay): it goes to
    /// the lane "GPU tools". Closed by [`Timing::end`].
    pub fn begin_tool(&mut self, slot: usize, cmd: &ID3D12GraphicsCommandList, site: &'static Site) {
        let Some(t) = &mut self.0 else { return };
        if let Some(query) = t.zones.begin_tool(slot, site) {
            t.stamp(slot, cmd, query);
        }
    }

    /// Close the zone opened last.
    pub fn end(&mut self, slot: usize, cmd: &ID3D12GraphicsCommandList) {
        let Some(t) = &mut self.0 else { return };
        if let Some(query) = t.zones.end(slot) {
            t.stamp(slot, cmd, query);
        }
    }

    /// Before the command list is closed: close every open zone (the
    /// frame's) and copy the frame's timestamps to the read-back buffer.
    pub fn end_frame(&mut self, slot: usize, cmd: &ID3D12GraphicsCommandList) {
        let Some(t) = &mut self.0 else { return };
        while let Some(query) = t.zones.end(slot) {
            t.stamp(slot, cmd, query);
        }
        let used = t.zones.used(slot);
        if used > 0 {
            let first = slot as u32 * QUERIES;
            unsafe { cmd.ResolveQueryData(t.heap.as_ptr(), D3D12_QUERY_TYPE_TIMESTAMP, first, used, t.results.raw(), first as u64 * 8) };
        }
    }

    /// The frame in `slot` was given to the GPU. It is finished when the
    /// fence reaches `done`.
    pub fn submitted(&mut self, slot: usize, done: u64) {
        if let Some(t) = &mut self.0 {
            t.zones.submitted(slot);
            t.done[slot] = done;
        }
    }

    /// Read the timestamps of finished frames and add their zones to the
    /// GPU lane. Never waits: a frame that is not ready is tried again later.
    pub fn collect(&mut self, gpu: &Gpu) {
        let Some(t) = &mut self.0 else { return };
        // oldest first; a frame that is not done stops the read (the
        // frames after it wait their turn)
        let mut after = 0;
        while let Some((slot, submit)) = t.zones.oldest_pending(after) {
            after = submit;
            let Some(used) = t.zones.pending(slot) else { continue };
            if !gpu.reached(t.done[slot]) {
                break;
            }
            let start = slot * QUERIES as usize * 8;
            let bytes = &t.results.bytes()[start..start + used as usize * 8];
            // SAFETY: the buffer is page aligned and `start` is a multiple of 8.
            let ticks = unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const u64, used as usize) };
            t.zones.emit(slot, ticks);
        }
    }
}

impl GpuTiming {
    /// Write the time at which all work recorded so far is done.
    fn stamp(&self, slot: usize, cmd: &ID3D12GraphicsCommandList, query: u32) {
        unsafe { cmd.EndQuery(self.heap.as_ptr(), D3D12_QUERY_TYPE_TIMESTAMP, slot as u32 * QUERIES + query) };
    }
}

/// Ticks per second of the CPU's performance counter.
fn performance_frequency() -> i64 {
    let mut frequency = 0i64;
    unsafe { QueryPerformanceFrequency(&mut frequency) };
    frequency
}

/// The GPU clock and the CPU clock of the trace at the same moment.
fn read_clocks(gpu: &Gpu) -> Option<(u64, u64)> {
    let (mut gpu_ticks, mut cpu_ticks) = (0u64, 0u64);
    if !succeeded(unsafe { gpu.queue.GetClockCalibration(&mut gpu_ticks, &mut cpu_ticks) }) {
        return None;
    }
    // `cpu_ticks` is the performance counter at that moment. Compare the
    // counter with the trace's clock now (both are cheap to read).
    let mut now = 0i64;
    unsafe { QueryPerformanceCounter(&mut now) };
    let trace = rf_trace::now_ns();
    let since = (now as u64).saturating_sub(cpu_ticks) as f64 * 1.0e9 / performance_frequency() as f64;
    Some((gpu_ticks, trace.saturating_sub(since as u64)))
}
