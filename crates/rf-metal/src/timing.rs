//! GPU timing for the profiler (rf-trace): how long the GPU works on a frame.
//!
//! A finished command buffer tells when the GPU started and ended its work
//! (`GPUStartTime`, `GPUEndTime`: public API, in seconds on the host
//! clock). Frames that were submitted while tracing was on get one zone
//! each, "gpu.frame", on a lane called "GPU" (`rf_trace::LaneKind::Gpu`).
//! The host clock is compared with the trace's clock when the zone is made,
//! so the zone sits at the right place between the CPU's zones.
//!
//! This is the simple first step. The parts of a frame (each render target
//! fill, the UI pass) are not timed yet; that needs `MTLCounterSampleBuffer`
//! with samples at the pass boundaries (also public API).
//!
//! While tracing is off nothing here runs.

use rf_objc::{Id, msg};
use rf_trace::{Lane, LaneKind};

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    /// The host clock in seconds: the clock of `GPUStartTime`.
    fn CACurrentMediaTime() -> f64;
}

#[derive(Default)]
pub(crate) struct Timing {
    /// Made with the first zone.
    lane: Option<Lane>,
    /// Where the last zone ended: zones of one lane must not overlap.
    last_end: u64,
    /// All work is a tool's (the profiler's window): lane "GPU tools".
    tool: bool,
}

impl Timing {
    /// All GPU work is a tool's. Set it before the first frame is timed.
    pub fn set_tool(&mut self, on: bool) {
        self.tool = on;
    }

    /// Add the zone of a finished command buffer.
    ///
    /// # Safety
    /// `command_buffer` is an `MTLCommandBuffer` that completed.
    pub unsafe fn emit(&mut self, command_buffer: Id) {
        let (start, end) = unsafe { (msg![f64: command_buffer, "GPUStartTime"], msg![f64: command_buffer, "GPUEndTime"]) };
        if !(start > 0.0 && end >= start) {
            return; // the system did not time this one
        }
        // the same moment on both clocks
        let (host, trace) = (unsafe { CACurrentMediaTime() }, rf_trace::now_ns());
        let on_trace = |seconds: f64| (trace as f64 + (seconds - host) * 1e9).max(0.0) as u64;
        let start = on_trace(start).max(self.last_end);
        let end = on_trace(end).max(start);
        let (name, kind) = if self.tool { ("GPU tools", LaneKind::GpuTool) } else { ("GPU", LaneKind::Gpu) };
        self.lane.get_or_insert_with(|| Lane::new(name, kind)).zone(rf_trace::site!("gpu.frame"), start, end, 0);
        self.last_end = end;
    }
}
