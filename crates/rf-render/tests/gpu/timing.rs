//! GPU timing: while tracing is on, the GPU's work shows up on a "GPU" lane
//! of the trace, on the CPU's clock, tied to the CPU frame that drew it.
//! Skipped without a GPU for the backend.
//!
//! Shared by the GPU backends: `crates/rf-vulkan/tests` and
//! `crates/rf-metal/tests` include this file. `crate::backend` names the
//! renderer under test.

mod common;

use crate::backend::{Gpu, ZONES};
use rf_render::scene3d::Scene3d;
use rf_render::soft3d::{IDENTITY4, Mesh, look_at, perspective};
use rf_render::{DisplayList, Fill, Image, Rect};
use rf_text::FontCollection;
use rf_trace::{Capture, LaneKind, Thread};
use std::sync::Arc;

/// Tracing is one switch for the process: the tests of a backend take turns.
pub static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn zones<'a>(c: &'a Capture, t: &'a Thread, depth: usize, name: &str) -> Vec<&'a rf_trace::ZoneRec> {
    t.rows.get(depth).into_iter().flatten().filter(|z| c.name(z.name) == name).collect()
}

#[test]
fn gpu_work_shows_on_its_own_lane_on_the_cpu_clock() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut gpu) = common::renderer() else { return };
    let Some(calibrated) = gpu.gpu_timing() else {
        eprintln!("SKIPPED: this GPU has no timestamp queries");
        return;
    };
    println!("{}: GPU times mapped by {}", gpu.device_name(), if calibrated { "a comparison of the two clocks" } else { "the submit times" });
    draw_frames(&mut gpu, "timing-test");
}

/// Where one GPU frame was placed on the CPU clock, and the start of its
/// submit call (ns).
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)] // (the Vulkan test reads the fields; the other backends do not)
pub struct Placed {
    pub start: u64,
    pub submit: u64,
}

/// Draw some frames with tracing on (take [`TURN`] first) and check the
/// GPU lane: its zones are on the CPU clock, inside the CPU work around
/// them, and tied to the CPU frame that drew them. Returns each frame.
pub fn draw_frames(gpu: &mut Gpu, thread: &str) -> Vec<Placed> {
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
    if crate::backend::TIMES_PASSES {
        assert_eq!(zones(c, lane, 1, "gpu.ui_pass").len(), FRAMES);
        assert_eq!(zones(c, lane, 1, "gpu.upload").len(), FRAMES);
        assert_eq!(zones(c, lane, 1, "gpu.mesh3d").len(), FRAMES, "the dirty 3D target is filled in every frame");
    }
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
    for part in lane.rows.get(1).into_iter().flatten() {
        assert!(frames.iter().any(|f| f.start <= part.start && part.end <= f.end), "a GPU part is outside every frame");
    }
    // each GPU frame runs between the start of its submit call and the end
    // of the CPU's wait for it (to within what the clock comparison takes)
    let cpu = c.threads.iter().find(|t| t.name == thread).expect("the test's lane");
    let named = |name: &str| cpu.rows.iter().flatten().filter(|z| c.name(z.name) == name).copied().collect::<Vec<_>>();
    let (submits, waits) = (named(&format!("{ZONES}.submit")), named(&format!("{ZONES}.wait_gpu")));
    assert_eq!(named(&format!("{ZONES}.record")).len(), FRAMES);
    assert_eq!(submits.len(), FRAMES);
    assert!(!named("gpu.build").is_empty(), "no CPU zone gpu.build");
    let tolerance = 50_000;
    let mut placed = Vec::new();
    for (i, (submit, frame)) in submits.iter().zip(&frames).enumerate() {
        let wait = waits.iter().find(|w| w.start >= submit.end).expect("the wait after a submit");
        assert!(frame.start + tolerance >= submit.start, "GPU frame {i} starts {} ns before its submit", submit.start - frame.start);
        assert!(frame.end <= wait.end + tolerance, "GPU frame {i} ends {} ns after the CPU saw it done", frame.end - wait.end);
        placed.push(Placed { start: frame.start, submit: submit.start });
        println!("GPU frame {i}: starts {:+.1} us after the submit call began, takes {:.1} us", (frame.start as i64 - submit.start as i64) as f64 / 1e3, frame.duration() as f64 / 1e3);
    }
    let draws = c.counters.iter().find(|t| c.name(t.name) == "draw calls").expect("the draw calls counter");
    assert_eq!(draws.samples.len(), FRAMES);
    let fills = c.counters.iter().find(|t| c.name(t.name) == "target fills").unwrap();
    assert!(fills.samples.iter().all(|s| s.1 == 1.0));
    placed
}
