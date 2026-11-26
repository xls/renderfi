//! GPU timing: while tracing is on, the GPU's work shows up on a "GPU" lane
//! of the trace, on the CPU's clock. Skipped without a Vulkan 1.3 GPU.

mod common;

use rf_render::scene3d::Scene3d;
use rf_render::soft3d::{IDENTITY4, Mesh, look_at, perspective};
use rf_render::{DisplayList, Fill, Image, Rect};
use rf_text::FontCollection;
use rf_trace::{Capture, LaneKind, Thread};
use rf_vulkan::{VulkanOptions, VulkanRenderer};
use std::sync::Arc;

fn zones<'a>(c: &'a Capture, t: &'a Thread, depth: usize, name: &str) -> Vec<&'a rf_trace::ZoneRec> {
    t.rows.get(depth).into_iter().flatten().filter(|z| c.name(z.name) == name).collect()
}

/// Tracing is one switch for the process: the tests take turns.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// How the GPU frames of [`draw_frames`] lie next to the CPU's work.
struct Placement {
    /// Per frame: GPU start minus the start of the CPU's submit call (ns).
    after_submit: Vec<i64>,
}

/// Draw some frames with tracing on and check the GPU lane: its zones are
/// on the CPU clock, inside the CPU work around them, and tied to the CPU
/// frame that recorded them.
fn draw_frames(gpu: &mut VulkanRenderer, thread: &str) -> Placement {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    // a frame that shows a 3D render target and some boxes
    let mut scene = Scene3d::new(0xFF20_2428, look_at([3.0, 3.0, 5.0], [0.0; 3], [0.0, 1.0, 0.0]), perspective(0.8, 1.0, 0.1, 100.0));
    scene.lit(&Arc::new(Mesh::cube(1.0)), IDENTITY4, 0xFFB0_B6C0);
    gpu.set_target_scene("view", scene);
    let mut list = DisplayList::new();
    list.rect(Rect::new(0.0, 0.0, 512.0, 512.0), 0.0, Fill::Solid(0xFF18_1A1E));
    list.image(Rect::new(16.0, 16.0, 256.0, 256.0), Arc::new(Image::target("view", 256, 256)));
    for i in 0..200 {
        list.rect(Rect::new(280.0 + (i % 10) as f32 * 20.0, 16.0 + (i / 10) as f32 * 20.0, 16.0, 16.0), 4.0, Fill::Solid(0xFF4A_8CFF));
    }
    let fonts = FontCollection::new();

    // off: no GPU zones at all
    gpu.draw_offscreen(&list, &fonts, 512, 512, 1.0, 0xFF00_0000, false).unwrap();

    rf_trace::set_enabled(true);
    rf_trace::set_thread_name(thread);
    let mut collector = rf_trace::Collector::new(60.0);
    rf_trace::frame_mark(); // the first frame starts here
    let started = rf_trace::now_ns();
    const FRAMES: usize = 6;
    for _ in 0..FRAMES {
        gpu.mark_target_dirty("view");
        gpu.draw_offscreen(&list, &fonts, 512, 512, 1.0, 0xFF00_0000, false).unwrap();
        rf_trace::frame_mark();
    }
    gpu.collect_gpu_timing(); // the last frames: they are done, draw_offscreen waited
    let ended = rf_trace::now_ns();
    collector.collect();
    rf_trace::set_enabled(false);
    let c = collector.capture();

    let (index, lane) = c.threads.iter().enumerate().find(|(_, t)| t.kind == LaneKind::Gpu && !t.is_empty()).expect("a GPU lane");
    assert_eq!(lane.name, "GPU");
    let frames = zones(c, lane, 0, "gpu.frame");
    assert_eq!(frames.len(), FRAMES, "one GPU frame zone per drawn frame");
    assert_eq!(zones(c, lane, 1, "gpu.ui_pass").len(), FRAMES);
    assert_eq!(zones(c, lane, 1, "gpu.upload").len(), FRAMES);
    assert_eq!(zones(c, lane, 1, "gpu.mesh3d").len(), FRAMES, "the dirty 3D target is filled in every frame");
    // each GPU frame is tied to the CPU frame that drew it
    let work: Vec<_> = c.work.iter().filter(|w| w.thread == index as u32).collect();
    assert_eq!(work.iter().map(|w| w.frame).collect::<Vec<_>>(), (0..FRAMES as u64).collect::<Vec<_>>());
    assert!(work.iter().zip(&frames).all(|(w, f)| (w.start, w.end) == (f.start, f.end)));

    // on the CPU clock: inside the time of the test, in order, and not absurdly long
    let slack = 2_000_000;
    for (i, f) in frames.iter().enumerate() {
        assert!(f.start + slack >= started && f.end <= ended + slack, "GPU frame {i} at {}..{} is outside the test's {started}..{ended}", f.start, f.end);
        assert!(f.duration() > 0 && f.duration() < 500_000_000, "GPU frame {i} took {} ns", f.duration());
    }
    assert!(frames.iter().zip(frames.iter().skip(1)).all(|(a, b)| a.end <= b.start), "GPU frames overlap");
    // the parts are inside their frame
    for part in lane.rows[1].iter() {
        assert!(frames.iter().any(|f| f.start <= part.start && part.end <= f.end), "a GPU part is outside every frame");
    }
    // each GPU frame runs between the start of its submit call and the end
    // of the CPU's wait for it (to within what the clock comparison takes)
    let cpu = c.threads.iter().find(|t| t.name == thread).expect("the test's lane");
    let named = |name: &str| cpu.rows.iter().flatten().filter(|z| c.name(z.name) == name).copied().collect::<Vec<_>>();
    let (submits, waits) = (named("vk.submit"), named("vk.wait_gpu"));
    assert_eq!(named("vk.record").len(), FRAMES);
    assert_eq!(submits.len(), FRAMES);
    let tolerance = 50_000;
    let mut after_submit = Vec::new();
    for (i, (submit, frame)) in submits.iter().zip(&frames).enumerate() {
        let wait = waits.iter().find(|w| w.start >= submit.end).expect("the wait after a submit");
        assert!(frame.start + tolerance >= submit.start, "GPU frame {i} starts {} ns before its submit", submit.start - frame.start);
        assert!(frame.end <= wait.end + tolerance, "GPU frame {i} ends {} ns after the CPU saw it done", frame.end - wait.end);
        after_submit.push(frame.start as i64 - submit.start as i64);
        println!("GPU frame {i}: starts {:+.1} us after the submit call began, takes {:.1} us", after_submit[i] as f64 / 1e3, frame.duration() as f64 / 1e3);
    }
    assert!(!named("gpu.build").is_empty(), "no CPU zone gpu.build");
    let draws = c.counters.iter().find(|t| c.name(t.name) == "draw calls").expect("the draw calls counter");
    assert_eq!(draws.samples.len(), FRAMES);
    let fills = c.counters.iter().find(|t| c.name(t.name) == "target fills").unwrap();
    assert!(fills.samples.iter().all(|s| s.1 == 1.0));
    Placement { after_submit }
}

#[test]
fn gpu_work_shows_on_its_own_lane_on_the_cpu_clock() {
    let Some(mut gpu) = common::renderer() else { return };
    let Some(calibrated) = gpu.gpu_timing() else {
        eprintln!("SKIPPED: this GPU has no timestamp queries");
        return;
    };
    println!("{}: GPU times mapped by {}", gpu.device_name(), if calibrated { "VK_EXT_calibrated_timestamps" } else { "the submit times" });
    draw_frames(&mut gpu, "timing-test");
}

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
    let (a, b) = (median(&placed.after_submit), median(&truth.after_submit));
    println!("the GPU starts {:.1} us after the submit began (submit times), {:.1} us (calibrated)", a as f64 / 1e3, b as f64 / 1e3);
    // (generous: other programs share the GPU and the CPUs, and the first frames warm up)
    assert!((a - b).abs() < 100_000, "the two ways differ by {} us", (a - b).abs() / 1000);
}

/// A tool's picture on top of the frame (the profiler's overlay): its CPU
/// work goes to the tool's lane, its GPU time to the lane "GPU tools", and
/// both are tied to the frame.
#[test]
fn an_overlay_is_a_tools_work_on_the_cpu_and_the_gpu() {
    let Some(mut gpu) = common::renderer() else { return };
    if gpu.gpu_timing().is_none() {
        eprintln!("SKIPPED: this GPU has no timestamp queries");
        return;
    }
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = DisplayList::new();
    list.rect(Rect::new(0.0, 0.0, 256.0, 256.0), 0.0, Fill::Solid(0xFF18_1A1E));
    let mut over = DisplayList::new();
    for i in 0..50 {
        over.rect(Rect::new(10.0 + i as f32 * 4.0, 10.0, 3.0, 200.0), 1.0, Fill::Solid(0xC04A_8CFF));
    }
    let fonts = FontCollection::new();
    rf_trace::set_enabled(true);
    rf_trace::set_thread_name("overlay-test");
    let mut tool = rf_trace::Lane::new("overlay-tool", LaneKind::Tool);
    let mut collector = rf_trace::Collector::new(60.0);
    rf_trace::frame_mark();
    for _ in 0..3 {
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
