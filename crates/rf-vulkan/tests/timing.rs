//! The shared GPU test `timing` (crates/rf-render/tests/gpu/timing.rs) for
//! this backend, and the Vulkan-only parts: GPU times without
//! `VK_EXT_calibrated_timestamps`, and the profiler's overlay.

mod backend;
#[path = "../../rf-render/tests/gpu/timing.rs"]
mod suite;

mod vulkan {
    use rf_render::{DisplayList, Fill, Rect};
    use rf_text::FontCollection;
    use rf_trace::LaneKind;
    use rf_vulkan::{VulkanOptions, VulkanRenderer};

    use crate::suite::{TURN, draw_frames, zones};

    /// The path of GPUs without `VK_EXT_calibrated_timestamps`, forced on this
    /// one: the submit times place the frames. Where the GPU has the extension,
    /// both ways must agree.
    #[test]
    fn without_calibrated_timestamps_the_submit_times_place_the_frames() {
        let options = VulkanOptions { calibrated_timestamps: Some(false), ..Default::default() };
        let Ok(mut fallback) = VulkanRenderer::new(&options) else {
            eprintln!("SKIPPED: no Vulkan device");
            return;
        };
        if fallback.gpu_timing().is_none() {
            eprintln!("SKIPPED: this GPU has no timestamp queries");
            return;
        }
        assert_eq!(fallback.gpu_timing(), Some(false), "the extension is not used");
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let placed = draw_frames(&mut fallback, "fallback-test");
        let mut calibrated = fallback.share_device(&VulkanOptions::default()).unwrap();
        if calibrated.gpu_timing() != Some(true) {
            eprintln!("this GPU has no VK_EXT_calibrated_timestamps: nothing to compare with");
            return;
        }
        let truth = draw_frames(&mut calibrated, "calibrated-test");
        // the GPU starts a frame some microseconds after the submit call began;
        // both ways must see about the same
        let median = |v: &[i64]| {
            let mut v = v[1..].to_vec();
            v.sort();
            v[v.len() / 2]
        };
        let (a, b) = (median(&placed), median(&truth));
        println!("the GPU starts {:.1} us after the submit began (submit times), {:.1} us (calibrated)", a as f64 / 1e3, b as f64 / 1e3);
        // (generous: other programs share the GPU and the CPUs, and the first frames warm up)
        assert!((a - b).abs() < 100_000, "the two ways differ by {} us", (a - b).abs() / 1000);
    }

    /// A tool's picture on top of the frame (the profiler's overlay): its CPU
    /// work goes to the tool's lane, its GPU time to the lane "GPU tools", and
    /// both are tied to the frame.
    #[test]
    fn an_overlay_is_a_tools_work_on_the_cpu_and_the_gpu() {
        let Ok(mut gpu) = VulkanRenderer::new(&VulkanOptions::default()) else { return };
        if gpu.gpu_timing().is_none() {
            eprintln!("SKIPPED: this GPU has no timestamp queries");
            return;
        }
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let mut list = DisplayList::new();
        list.rect(Rect::new(0.0, 0.0, 256.0, 256.0), 0.0, Fill::Solid(0xFF18_1A1E));
        let fonts = FontCollection::new();
        rf_trace::set_enabled(true);
        rf_trace::set_thread_name("overlay-test");
        let mut tool = rf_trace::Lane::new("overlay-tool", LaneKind::Tool);
        let mut collector = rf_trace::Collector::new(60.0);
        rf_trace::frame_mark();
        for frame in 0..3 {
            // (the overlay moves: a frame that shows the same picture as
            // the one before draws nothing, also not the overlay)
            let mut over = DisplayList::new();
            for i in 0..50 {
                over.rect(Rect::new(10.0 + i as f32 * 4.0 + frame as f32, 10.0, 3.0, 200.0), 1.0, Fill::Solid(0xC04A_8CFF));
            }
            let overlay = rf_vulkan::Overlay { list: &over, lane: &mut tool };
            gpu.draw_offscreen_with_overlay(&list, Some(overlay), &fonts, 256, 256, 1.0, 0xFF00_0000, false).unwrap();
            rf_trace::frame_mark();
        }
        gpu.collect_gpu_timing();
        collector.collect();
        rf_trace::set_enabled(false);
        let c = collector.capture();
        let lane = |kind: LaneKind| c.threads.iter().enumerate().find(|(_, t)| t.kind == kind && !t.is_empty()).expect("a lane");
        let (tools, frames) = (lane(LaneKind::GpuTool), lane(LaneKind::Gpu));
        assert_eq!(tools.1.name, "GPU tools");
        let overlays = zones(c, tools.1, 0, "gpu.overlay");
        assert_eq!(overlays.len(), 3);
        // inside the frame's UI pass, on the GPU
        let passes = zones(c, frames.1, 1, "gpu.ui_pass");
        assert!(overlays.iter().all(|o| passes.iter().any(|p| p.start <= o.start && o.end <= p.end)), "the overlay is drawn in the UI pass");
        // tied to the frames that drew them
        let tied: Vec<u64> = c.work.iter().filter(|w| w.thread == tools.0 as u32).map(|w| w.frame).collect();
        assert_eq!(tied, [0, 1, 2]);
        // the CPU work of the overlay is the tool's, not the app's
        let cpu_tool = c.threads.iter().find(|t| t.name == "overlay-tool").unwrap();
        assert_eq!(zones(c, cpu_tool, 0, "gpu.build.overlay").len(), 3);
        let app = c.threads.iter().find(|t| t.name == "overlay-test").unwrap();
        assert!(app.rows.iter().flatten().all(|z| c.name(z.name) != "gpu.build.overlay"));
    }
}
