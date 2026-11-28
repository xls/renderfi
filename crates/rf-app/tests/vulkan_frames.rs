//! The frame clock and the render thread on a real Vulkan swapchain, under
//! the validation layer with its synchronization checks: no message.
//!
//! This opens a small window for about a second, so it does not run with
//! the other tests. Run it by hand (one test at a time: the validation
//! settings are process wide):
//!
//! ```sh
//! cargo test --release -p rf-app --test vulkan_frames -- --ignored --test-threads=1
//! ```
//!
//! It passes without a check where there is no display, no Vulkan or no
//! validation layer (it says so).
#![cfg(all(unix, not(target_vendor = "apple")))]

use renderfi::Ui;
use rf_app::{AppOptions, AppWindow, PresentMode, Renderer};
use rf_platform as pf;
use std::time::{Duration, Instant};

const SHEET: &str = "
@keyframes pulse { from { opacity: 0.2 } to { opacity: 1 } }
.pulse { animation: pulse 300ms infinite }
";

/// Runs an animated window for `run_for` and returns (frames drawn,
/// validation messages), or `None` when this machine cannot run the test.
fn run(options: AppOptions, run_for: Duration) -> Option<(u64, u64)> {
    // the layer, with synchronization validation (before the instance is made)
    // SAFETY: tests of this file run one at a time (see the file text).
    unsafe {
        std::env::set_var("RF_VULKAN_VALIDATION", "1");
        std::env::set_var("VK_LAYER_VALIDATE_SYNC", "1");
    }
    let Ok(mut platform) = pf::Platform::new() else {
        eprintln!("skipped: no window system");
        return None;
    };
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", SHEET).unwrap();
    let root = ui
        .load_markup(r##"<box style="width: 100%; height: 100%; padding: 20; gap: 10; background-color: #202428"><box id="a" class="pulse" style="width: 80; height: 80; background-color: #ff8800"/><text style="color: #ffffff">validation</text></box>"##)
        .unwrap();
    ui.set_root(root).unwrap();
    let desc = pf::WindowDesc { title: "renderfi validation".into(), width: 320, height: 200, ..Default::default() };
    let mut app = AppWindow::open_with(&mut platform, &desc, ui, None, &options).ok()?;
    let validating = match &mut app.renderer {
        Renderer::Gpu { gpu, .. } => gpu.validation_enabled(),
        // (the render thread has the renderer: the messages are counted for the process)
        Renderer::Threaded { .. } => app.renderer.is_gpu(),
        Renderer::Cpu(..) => false,
    };
    if !validating {
        eprintln!("skipped: no Vulkan renderer with the validation layer here ({})", app.renderer.name());
        return None;
    }
    let before = rf_vulkan::VulkanRenderer::validation_message_count();
    let started = Instant::now();
    let mut resized = false;
    while started.elapsed() < run_for {
        for event in platform.wait_events(app.timeout().or(Some(Duration::from_millis(50)))) {
            app.event(&event);
        }
        if !resized && started.elapsed() > run_for / 2 {
            // a new swapchain in the middle of the run
            resized = true;
            app.window.set_size(360, 240);
        }
        app.draw();
    }
    let frames = app.clock.stats().frames;
    drop(app); // the swapchain and the device go: their messages count too
    Some((frames, rf_vulkan::VulkanRenderer::validation_message_count() - before))
}

fn check(render_thread: bool, mode: PresentMode) {
    let Some((frames, messages)) = run(AppOptions { render_thread, present_mode: Some(mode), max_animation_fps: None }, Duration::from_millis(1200)) else { return };
    assert!(frames > 10, "the animation ran: {frames} frames");
    assert_eq!(messages, 0, "validation messages (see stderr)");
}

#[test]
#[ignore = "opens a window; run with --ignored --test-threads=1"]
fn the_frame_clock_is_clean_under_validation() {
    check(false, PresentMode::LowLatency);
}

#[test]
#[ignore = "opens a window; run with --ignored --test-threads=1"]
fn fifo_is_clean_under_validation() {
    check(false, PresentMode::Vsync);
}

#[test]
#[ignore = "opens a window; run with --ignored --test-threads=1"]
fn the_render_thread_is_clean_under_validation() {
    check(true, PresentMode::LowLatency);
}
