//! A window that is resized fast, on the GPU: the skin gallery gets a new
//! size in every frame (a burst of sizes between two frames, as configures
//! come in), and each frame is drawn by one renderer that keeps its atlas,
//! pool textures and caches from frame to frame. A new renderer that sees
//! only that frame must give the same pixels, bit for bit: nothing kept
//! for one size may show at another.

#[path = "../../../examples/skins/demo.rs"]
mod demo;

use renderfi::{Surface, SubpixelOrder, Ui};
use rf_vulkan::{VulkanOptions, VulkanRenderer};
use rf_widgets::skin::{Scheme, Skin};

fn renderer() -> Option<VulkanRenderer> {
    match VulkanRenderer::new(&VulkanOptions::default()) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("SKIPPED: no Vulkan device ({e})");
            None
        }
    }
}

fn different(a: &Surface, b: &Surface) -> Option<(u32, u32)> {
    for (y, (ra, rb)) in a.rows().zip(b.rows()).enumerate() {
        if let Some(x) = ra.iter().zip(rb).position(|(p, q)| p != q) {
            return Some((x as u32, y as u32));
        }
    }
    None
}

#[test]
fn a_gallery_resized_fast_equals_a_frame_drawn_from_nothing() {
    let Some(mut gpu) = renderer() else { return };
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let mut g = demo::load(&mut ui, Skin::default(), Scheme::Dark);
    g.settle(&mut ui);
    // LCD text, as on most screens at scale 1
    ui.set_subpixel_order(Some(SubpixelOrder::Rgb));
    let mut time = ui.now();
    for frame in 0..24u32 {
        let scale = if frame < 16 { 1.0 } else { 1.5 };
        let (w, h) = (600 + (frame * 37) % 600, 400 + (frame * 23) % 400);
        let (pw, ph) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
        time += 0.004;
        ui.set_time(time);
        ui.set_pixel_scale(scale);
        // the loop of a window: the update, the widgets' frame, the list
        let _ = ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        g.frame(&mut ui);
        let (list, fonts) = ui.prepare_frame(pw as f32 / scale, ph as f32 / scale);
        let kept = gpu.render_to_surface(list, fonts, pw, ph, scale, 0xFF00_0000).expect("render");
        let mut fresh = renderer().expect("a second renderer");
        let want = fresh.render_to_surface(list, fonts, pw, ph, scale, 0xFF00_0000).expect("render");
        if let Some((x, y)) = different(&kept, &want) {
            panic!("frame {frame} at {pw}x{ph}: pixel ({x}, {y}) is {:08X}, a new renderer gives {:08X}", kept.pixel(x, y), want.pixel(x, y));
        }
    }
}
