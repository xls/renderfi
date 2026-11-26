//! The markup modeler in a window, drawn by Vulkan.
//!
//! Shows how a host connects the pieces: rf-platform (or any other window
//! code) gives raw handles, `VulkanRenderer` makes a target from them and
//! `present` draws a display list into it.
//!
//! Run: `cargo run --release -p rf-vulkan --example window [frames]`
//! With `frames` the example exits after that many frames and prints timings.

#[path = "../../renderfi/tests/common/modeler.rs"]
mod modeler;

use rf_platform::{Event, Platform, RawHandle, WindowDesc};
use rf_vulkan::{VulkanOptions, VulkanRenderer};
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let max_frames: Option<u32> = std::env::args().nth(1).and_then(|a| a.parse().ok());
    let mut platform = Platform::new()?;
    let window = platform.create_window(&WindowDesc { title: "renderfi modeler (Vulkan)".into(), width: 1200, height: 760, ..Default::default() })?;
    let mut gpu = VulkanRenderer::new(&VulkanOptions::default())?;
    // Declared after the window: the target is dropped before the window is.
    let mut target = match window.raw_handle() {
        RawHandle::Wayland { display, surface } => gpu.create_wayland_target(display, surface)?,
        RawHandle::Xlib { display, window } => gpu.create_xlib_target(display, window as _)?,
        RawHandle::AppKit { .. } => return Err("no Vulkan surface for AppKit windows (macOS uses Metal)".into()),
        RawHandle::Headless => return Err("no window system".into()),
    };
    println!("GPU: {}, window system: {:?}", gpu.device_name(), platform.backend());

    let mut ui = renderfi::Ui::new();
    modeler::load(&mut ui, "dark", "en");

    let (mut frames, mut cpu_micros, mut sizes) = (0u32, 0u128, Vec::new());
    let started = Instant::now();
    'run: loop {
        // `present` waits for vsync, so do not wait for events here
        for event in platform.wait_events(Some(Duration::ZERO)) {
            if matches!(event, Event::CloseRequested { .. }) {
                break 'run;
            }
        }
        let (width, height, scale) = window.size();
        let (device_width, device_height) = window.physical_size();
        ui.update(width as f32, height as f32);
        let list = ui.display_list().clone();
        gpu.present(&mut target, &list, ui.fonts(), device_width, device_height, scale, 0xFF00_0000)?;
        let s = gpu.stats();
        cpu_micros += s.build.micros + s.record_micros + s.submit_micros;
        if sizes.last() != Some(&target.size()) {
            sizes.push(target.size());
        }
        frames += 1;
        if max_frames.is_some_and(|max| frames >= max) {
            break;
        }
    }
    let seconds = started.elapsed().as_secs_f64();
    println!(
        "{frames} frames in {seconds:.2} s ({:.1} fps, vsync), renderer CPU time {} us per frame",
        frames as f64 / seconds,
        cpu_micros / frames.max(1) as u128
    );
    println!("swapchain sizes used: {sizes:?}; last frame: {:?}", gpu.stats());
    Ok(())
}
