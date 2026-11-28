//! Render targets: named textures the UI shows with an image node.
//!
//! See `rf_render::gpu::RenderTargets` for the API and the rules; the
//! bookkeeping is shared code (`rf_render::gpu::GpuRenderer`). Here:
//!
//! - A target's texture is `TARGET_FORMAT` (BGRA8), premultiplied alpha like
//!   every other UI texture, sampled with linear filtering. It lives on the
//!   GPU only. It has all mip levels. Only the first is drawn into; the
//!   smaller ones are made by Metal (`generateMipmapsForTexture:`) in a
//!   frame that shows the target smaller than it is, and never otherwise.
//! - A frame that shows a target makes its texture when it is missing or has
//!   the wrong size (the image in the display list says the size).
//! - Scenes and custom renderers of dirty targets run inside the frame's
//!   command buffer, before the UI pass.
//! - A display list is drawn into a target as a small frame of its own,
//!   with the same code that draws a window frame.


use std::ffi::c_void;

/// What a custom target renderer gets: the Metal objects of the frame, as
/// the pointers Objective-C and Swift code use (`(__bridge id<MTLDevice>)`,
/// `Unmanaged.fromOpaque`).
///
/// The rules for the renderer:
/// - Encode into `command_buffer` only. Do not commit it and do not ask it
///   to present.
/// - No encoder is open. End every encoder you make.
/// - `texture` can be a color attachment and can be sampled. Its content is
///   undefined the first time and after a resize.
/// - Write premultiplied alpha.
/// - Metal keeps what the commands use alive until the frame is done. Data
///   that changes per frame still needs `frames_in_flight` copies when the
///   CPU writes it while an older frame reads it: pick one with `frame_index`.
#[derive(Clone, Copy, Debug)]
pub struct TargetPass {
    /// `id<MTLDevice>`
    pub device: *mut c_void,
    /// `id<MTLCommandBuffer>` of the frame.
    pub command_buffer: *mut c_void,
    /// `id<MTLTexture>` of the target. It has mip levels; draw into the
    /// first one (what a render pass does when it names no level).
    pub texture: *mut c_void,
    /// `MTLPixelFormat` of the texture.
    pub pixel_format: usize,
    /// Size of the texture in pixels.
    pub width: u32,
    pub height: u32,
    /// Which frame in flight this is: `0..frames_in_flight`.
    pub frame_index: u32,
    pub frames_in_flight: u32,
}

/// App code that fills a target. See [`TargetPass`].
pub type TargetRenderer = rf_render::gpu::TargetRenderer<TargetPass>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mtl::color_pass;
    use crate::{MetalOptions, MetalRenderer, TARGET_FORMAT, mtl};
    use rf_objc::{Id, msg};
    use rf_render::DisplayList;
    use rf_text::FontCollection;
    use rf_render::{Image, Rect};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// App code with the raw Metal objects fills a target; the UI shows it.
    /// (Here, because only this crate has Metal bindings to draw with.)
    #[test]
    fn a_custom_renderer_fills_its_target() {
        let Ok(mut gpu) = MetalRenderer::new(&MetalOptions::default()) else {
            eprintln!("SKIPPED: no Metal device");
            return;
        };
        let device = gpu.device().mtl_device() as usize;
        let calls = Arc::new(AtomicU32::new(0));
        let seen = calls.clone();
        gpu.set_target_renderer(
            "mine",
            Some(Box::new(move |pass: &TargetPass| {
                seen.fetch_add(1, Ordering::Relaxed);
                assert_eq!((pass.width, pass.height, pass.pixel_format), (64, 48, TARGET_FORMAT));
                assert!(pass.frame_index < pass.frames_in_flight);
                assert_eq!(pass.device as usize, device);
                // an app's engine would draw here; this one only clears to orange
                unsafe {
                    let clear = mtl::ClearColor { red: 1.0, green: 128.0 / 255.0, blue: 0.0, alpha: 1.0 };
                    let encoder = msg![Id: pass.command_buffer, "renderCommandEncoderWithDescriptor:", color_pass(pass.texture, Some(clear), None) => Id];
                    msg![(): encoder, "endEncoding"];
                }
            })),
        );
        let mut list = DisplayList::new();
        list.image(Rect::new(0.0, 0.0, 64.0, 48.0), Arc::new(Image::target("mine", 64, 48)));
        let fonts = FontCollection::new();
        let picture = gpu.render_to_surface(&list, &fonts, 64, 48, 1.0, 0xFF00_0000).unwrap();
        assert!(picture.rows().all(|row| row[..64].iter().all(|&p| p == 0xFFFF_8000)), "the target's color fills the picture");
        assert_eq!((calls.load(Ordering::Relaxed), gpu.stats().target_fills), (1, 1));
        // not dirty: not called again
        gpu.draw_offscreen(&list, &fonts, 64, 48, 1.0, 0xFF00_0000, false).unwrap();
        assert_eq!((calls.load(Ordering::Relaxed), gpu.stats().target_fills), (1, 0));
        gpu.mark_target_dirty("mine");
        gpu.draw_offscreen(&list, &fonts, 64, 48, 1.0, 0xFF00_0000, false).unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        // without its renderer the target keeps its picture
        gpu.set_target_renderer("mine", None);
        let picture = gpu.render_to_surface(&list, &fonts, 64, 48, 1.0, 0xFF00_0000).unwrap();
        assert_eq!((picture.rows().next().unwrap()[0], calls.load(Ordering::Relaxed)), (0xFFFF_8000, 2));
    }
}
