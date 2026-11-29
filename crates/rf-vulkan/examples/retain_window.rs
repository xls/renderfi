//! A check of the window path: frames that draw only their damage into
//! the window's images leave the same pixels there as frames drawn in full.
//!
//!   cargo run --release -p rf-vulkan --example retain_window [frames]
//!
//! The tests draw offscreen. A window has several images, each with the
//! picture of another frame, and the renderer draws into each one only
//! what changed since that image was drawn. That holds only when the
//! window system keeps the pixels of an image after it was shown. This
//! program checks it on the machine it runs on: it opens a window for a
//! moment (do not touch it; it closes by itself), gives a UI random
//! changes (the ones of the `retain` test), shows each frame, reads the
//! window image back and compares it with the same frame drawn in full,
//! offscreen, by a second renderer. It ends with an error when a pixel
//! differs.

#[path = "../../rf-render/tests/gpu/retain_ui.rs"]
mod retain_ui;

use rf_platform::{Event, Platform, RawHandle, WindowDesc};
use rf_util::Rng;
use rf_vulkan::{VulkanOptions, VulkanRenderer};
use std::time::Duration;

const CLEAR: u32 = 0xFF16_181D;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let frames: u32 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(150);
    let mut platform = Platform::new()?;
    let window = platform.create_window(&WindowDesc { title: "renderfi: check of kept window pictures".into(), width: retain_ui::W as u32, height: retain_ui::H as u32, ..Default::default() })?;
    let mut kept = VulkanRenderer::new(&VulkanOptions::default())?;
    let mut full = VulkanRenderer::new(&VulkanOptions::default())?;
    kept.set_keep(true);
    full.set_keep(false);
    // Declared after the window: the target is dropped before the window is.
    let mut target = match window.raw_handle() {
        RawHandle::Wayland { display, surface } => kept.device_mut().create_wayland_target(display, surface)?,
        RawHandle::Xlib { display, window } => kept.device_mut().create_xlib_target(display, window as _)?,
        _ => return Err("no window system that Vulkan can draw to".into()),
    };
    target.set_readable(true);
    println!("GPU: {}, window system: {:?}", kept.device_name(), platform.backend());

    let mut ui = retain_ui::new_ui();
    let mut r = Rng::new(0x5EED_0000_0001);
    let (mut time, mut note) = (0.0, None);
    let (mut shown, mut partial, mut skipped) = (0u32, 0u32, 0u32);
    let mut sizes: Vec<(u32, u32)> = Vec::new();
    'run: for frame in 0..frames {
        for event in platform.wait_events(Some(Duration::ZERO)) {
            if matches!(event, Event::CloseRequested { .. }) {
                break 'run;
            }
        }
        for _ in 0..r.below(3) {
            retain_ui::change(&mut ui, &mut r, &mut time, &mut note);
        }
        let (width, height, scale) = window.size();
        let (device_width, device_height) = window.physical_size();
        let (list, fonts) = ui.prepare_frame(width as f32, height as f32);
        let Some(picture) = kept.present_and_read(&mut target, list, fonts, device_width, device_height, scale, CLEAR)? else {
            skipped += 1;
            continue;
        };
        let stats = kept.stats();
        let (w, h) = (picture.width(), picture.height());
        let want = full.render_to_surface(list, fonts, w, h, scale, CLEAR)?;
        shown += 1;
        partial += (stats.drawn_pixels < w as u64 * h as u64) as u32;
        if sizes.last() != Some(&(w, h)) {
            sizes.push((w, h));
        }
        let differ: usize = picture.rows().zip(want.rows()).map(|(a, b)| a.iter().zip(b).filter(|(p, q)| p != q).count()).sum();
        if differ > 0 {
            let (y, (got, wanted)) = picture.rows().zip(want.rows()).enumerate().find(|(_, (a, b))| a != b).expect("a row differs");
            let x = got.iter().zip(wanted).position(|(a, b)| a != b).expect("a pixel differs");
            return Err(format!(
                "frame {frame}: the window image differs from the frame drawn in full at pixel {x},{y} ({:08x} against {:08x}); {differ} pixels differ; {} of {} pixels were drawn again",
                got[x],
                wanted[x],
                stats.drawn_pixels,
                w as u64 * h as u64
            )
            .into());
        }
    }
    println!("{shown} frames shown and compared ({skipped} got no image), {partial} drew only a part of the window image; image sizes: {sizes:?}");
    println!("every window image is equal to the frame drawn in full");
    if partial == 0 {
        return Err("no frame drew only a part: nothing was checked".into());
    }
    Ok(())
}
