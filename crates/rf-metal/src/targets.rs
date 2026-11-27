//! Render targets: named textures the UI shows with an image node.
//!
//! See `rf_render::gpu::RenderTargets` for the API and the rules; the
//! bookkeeping is `rf_render::gpu::TargetTable`. Here:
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
//!
//! A renderer without targets holds an empty map and no Metal objects.

use crate::mesh3d::Mesh3d;
use crate::mtl::{Error, STORAGE_PRIVATE, USAGE_RENDER_TARGET, USAGE_SHADER_READ};
use rf_objc::{Id, Obj, Pool, msg};
use crate::{Attachment, Destination, MetalRenderer, TARGET_FORMAT};
use rf_render::DisplayList;
use rf_render::gpu::{FRAMES_IN_FLIGHT, RenderTargets, TargetFill, TargetTable, TargetWork};
use rf_render::scene3d::Scene3d;
use rf_text::FontCollection;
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

#[derive(Default)]
pub(crate) struct Targets {
    table: TargetTable<Obj, TargetPass>,
    /// Made with the first scene.
    mesh3d: Option<Mesh3d>,
    /// The texture to bind for each target the current frame shows, by
    /// index into `Builder::targets`.
    pub frame_textures: Vec<Id>,
}

impl MetalRenderer {
    /// Make the render target `name`, or give it a new size in device pixels
    /// (its content is lost and it becomes dirty). The same size again does
    /// nothing. A frame that shows a target calls this by itself.
    pub fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), Error> {
        let (width, height) = (width.max(1), height.max(1));
        if self.targets.table.has_size(name, width, height) {
            return Ok(());
        }
        self.targets.table.room_for(name).map_err(Error::Unsupported)?;
        let _pool = Pool::new();
        let texture = self.gpu.texture_with(TARGET_FORMAT, width, height, USAGE_RENDER_TARGET | USAGE_SHADER_READ, 1, Some(STORAGE_PRIVATE), true)?;
        // a frame that still shows the old texture keeps it alive
        self.targets.table.set_texture(name, texture, width, height);
        Ok(())
    }

    /// Free the target's texture and forget its scene and renderer.
    pub fn destroy_target(&mut self, name: &str) {
        self.targets.table.map.remove(name);
    }

    /// Size of the target's texture in device pixels.
    pub fn target_size(&self, name: &str) -> Option<(u32, u32)> {
        self.targets.table.size(name)
    }

    /// The target's scene or custom renderer draws again in the next frame
    /// that shows the target.
    pub fn mark_target_dirty(&mut self, name: &str) {
        self.targets.table.mark_dirty(name);
    }

    /// Fill the target with a 3D scene: 4x MSAA, depth tested, the same
    /// picture as `Soft3d::render`. Marks the target dirty. The texture may
    /// be made later (by `create_target` or by the first frame that shows it).
    pub fn set_target_scene(&mut self, name: &str, scene: Scene3d) {
        self.targets.table.set_fill(name, TargetFill::Scene(scene));
    }

    /// Fill the target with app code (see [`TargetPass`] for the rules). It
    /// is called in each frame that shows the target while it is dirty.
    /// `None` removes the renderer.
    pub fn set_target_renderer(&mut self, name: &str, renderer: Option<TargetRenderer>) {
        self.targets.table.set_fill(name, renderer.map_or(TargetFill::None, TargetFill::Custom));
    }

    /// Draw `list` into the target now (UI to texture: thumbnails, cached
    /// panels, effects). `scale` = device pixels per logical pixel; `clear`
    /// is straight alpha 0xAARRGGBB. Does not wait for the GPU.
    pub fn render_to_target(&mut self, name: &str, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), Error> {
        let missing = || Error::Unsupported(format!("no render target named '{name}' (make it with create_target)"));
        let target = self.targets.table.map.get(name).ok_or_else(missing)?;
        let texture = target.texture.as_ref().ok_or_else(missing)?.id();
        let attachment = Attachment { to: Destination::Texture(texture), format: TARGET_FORMAT, width: target.width, height: target.height };
        let _pool = Pool::new();
        let slot = self.begin_frame();
        let frame = self.record(slot, &attachment, list, fonts, scale, clear)?;
        self.submit(slot, frame);
        if let Some(target) = self.targets.table.map.get_mut(name) {
            target.filled();
        }
        Ok(())
    }

    /// Before the frame's command buffer is made: make or resize the
    /// textures of the targets the frame shows, and get the 3D pipeline
    /// ready when a scene will be drawn.
    pub(crate) fn prepare_targets(&mut self) -> Result<(), Error> {
        for i in 0..self.builder.targets().len() {
            let image = self.builder.targets()[i].clone();
            if let Some(name) = image.target_name() {
                self.create_target(name, image.width, image.height)?;
            }
        }
        let shown = self.builder.targets().iter().filter_map(|image| image.target_name().map(|name| &**name));
        if self.targets.table.scene_size(shown).is_some() {
            if self.targets.mesh3d.is_none() {
                self.targets.mesh3d = Some(Mesh3d::new(&self.gpu)?);
            }
            self.targets.mesh3d.as_mut().expect("made above").begin_frame();
        }
        Ok(())
    }

    /// Before the UI pass: run the scenes and custom renderers of the dirty
    /// targets this frame shows, and note which texture shows each target.
    /// `attachment` is the texture the frame draws into (or nil): a target
    /// cannot show itself. Returns how many targets were filled.
    pub(crate) fn fill_targets(&mut self, slot: usize, command_buffer: Id, attachment: Id) -> Result<usize, Error> {
        let empty = self.dummies[1].id(); // the transparent color texture
        let gpu = &self.gpu;
        let Targets { table, mesh3d, frame_textures } = &mut self.targets;
        table.fill_shown(
            self.builder.targets(),
            self.builder.targets_minified(),
            frame_textures,
            empty,
            |texture| texture.id() != attachment,
            Obj::id,
            |job| {
                let texture = job.texture.id();
                let fill = match job.work {
                    TargetWork::Fill(fill) => fill,
                    TargetWork::Mipmaps => {
                        // a texture of one pixel has no smaller level to make
                        if job.width.max(job.height) > 1 {
                            unsafe {
                                let blit = msg![Id: command_buffer, "blitCommandEncoder"];
                                msg![(): blit, "generateMipmapsForTexture:", texture => Id];
                                msg![(): blit, "endEncoding"];
                            }
                        }
                        return Ok(());
                    }
                };
                let pass = TargetPass {
                    device: gpu.device.id(),
                    command_buffer,
                    texture,
                    pixel_format: TARGET_FORMAT,
                    width: job.width,
                    height: job.height,
                    frame_index: slot as u32,
                    frames_in_flight: FRAMES_IN_FLIGHT as u32,
                };
                match fill {
                    TargetFill::Scene(scene) => mesh3d.as_mut().expect("made by prepare_targets").draw(gpu, &pass, scene),
                    TargetFill::Custom(renderer) => {
                        renderer(&pass);
                        Ok(())
                    }
                    TargetFill::None => Ok(()),
                }
            },
        )
    }
}

impl RenderTargets for MetalRenderer {
    type Error = Error;
    type Pass = TargetPass;

    fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), Error> {
        MetalRenderer::create_target(self, name, width, height)
    }
    fn destroy_target(&mut self, name: &str) {
        MetalRenderer::destroy_target(self, name)
    }
    fn target_size(&self, name: &str) -> Option<(u32, u32)> {
        MetalRenderer::target_size(self, name)
    }
    fn mark_target_dirty(&mut self, name: &str) {
        MetalRenderer::mark_target_dirty(self, name)
    }
    fn render_to_target(&mut self, name: &str, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), Error> {
        MetalRenderer::render_to_target(self, name, list, fonts, scale, clear)
    }
    fn set_target_scene(&mut self, name: &str, scene: Scene3d) {
        MetalRenderer::set_target_scene(self, name, scene)
    }
    fn set_target_renderer(&mut self, name: &str, renderer: Option<TargetRenderer>) {
        MetalRenderer::set_target_renderer(self, name, renderer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mtl::color_pass;
    use rf_objc::msg;
    use crate::{MetalOptions, mtl};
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
        let device = gpu.device() as usize;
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
