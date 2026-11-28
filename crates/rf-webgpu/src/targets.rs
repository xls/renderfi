//! Render targets: named textures the UI shows with an image node.
//!
//! See `rf_render::gpu::RenderTargets` for the API and the rules; the
//! bookkeeping is `rf_render::gpu::TargetTable`. Here:
//!
//! - A target's texture is BGRA8, premultiplied alpha like every other UI
//!   texture, sampled with linear filtering. It has one mip level: a target
//!   shown smaller than it is, is filtered from its full size.
//! - A frame that shows a target makes its texture when it is missing or has
//!   the wrong size (the image in the display list says the size).
//! - A display list is drawn into a target as a small frame of its own,
//!   with the same code that draws a window frame.
//! - Custom renderers of dirty targets run before the UI pass. They get the
//!   numbers of the texture and its view in the loader's table
//!   ([`TargetPass`]) and draw with JavaScript of their own.
//! - 3D scenes are not drawn yet: `set_target_scene` keeps the scene and
//!   the target stays empty.

use crate::js;
use crate::renderer::{Attachment, Error, TARGET_FORMAT, WebGpuRenderer};
use rf_render::DisplayList;
use rf_render::gpu::{RenderTargets, TargetFill, TargetTable, TargetWork};
use rf_render::scene3d::Scene3d;
use rf_text::FontCollection;

/// What a custom target renderer gets. The numbers name objects in the
/// table of the page's loader (`renderfi.js`: `runtime.gpuObject(number)`).
#[derive(Clone, Copy, Debug)]
pub struct TargetPass {
    /// The `GPUTexture` of the target.
    pub texture: u32,
    /// A `GPUTextureView` of it.
    pub view: u32,
    /// Size of the texture in pixels.
    pub width: u32,
    pub height: u32,
}

/// App code that fills a target. See [`TargetPass`].
pub type TargetRenderer = rf_render::gpu::TargetRenderer<TargetPass>;

/// The texture of a target, its view, and the bind group that shows it.
pub(crate) struct TargetTexture {
    texture: u32,
    view: u32,
    group: u32,
}

impl TargetTexture {
    pub(crate) fn free(&self) {
        js::destroy(self.group);
        js::destroy(self.view);
        js::destroy(self.texture);
    }
}

#[derive(Default)]
pub(crate) struct Targets {
    pub table: TargetTable<TargetTexture, TargetPass>,
    /// The bind group for each target the current frame shows, by index
    /// into `Builder::targets`.
    pub frame_groups: Vec<u32>,
}

impl WebGpuRenderer {
    /// Make the render target `name`, or give it a new size in device pixels
    /// (its content is lost and it becomes dirty). The same size again does
    /// nothing. A frame that shows a target calls this by itself.
    pub fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), Error> {
        let (width, height) = (width.max(1), height.max(1));
        if self.targets.table.has_size(name, width, height) {
            return Ok(());
        }
        self.targets.table.room_for(name).map_err(Error)?;
        let usage = js::TEXTURE_RENDER_ATTACHMENT | js::TEXTURE_BINDING | js::TEXTURE_COPY_SRC;
        let json = format!(r#"{{"size":[{width},{height}],"format":"{TARGET_FORMAT}","usage":{usage}}}"#);
        let texture = js::create_sized(js::KIND_TEXTURE, &json, width as usize * height as usize * 4);
        let view = js::create(js::KIND_TEXTURE_VIEW, &format!(r#"{{"texture":{{"$":{texture}}}}}"#));
        let group = self.color_group(view);
        // frames that were given to the GPU keep the old texture until they are done
        if let Some(old) = self.targets.table.set_texture(name, TargetTexture { texture, view, group }, width, height) {
            old.free();
        }
        Ok(())
    }

    /// Free the target's texture and forget its scene and renderer.
    pub fn destroy_target(&mut self, name: &str) {
        if let Some(texture) = self.targets.table.map.remove(name).and_then(|t| t.texture) {
            texture.free();
        }
    }

    /// Size of the target's texture in device pixels.
    pub fn target_size(&self, name: &str) -> Option<(u32, u32)> {
        self.targets.table.size(name)
    }

    /// The target's custom renderer draws again in the next frame that
    /// shows the target.
    pub fn mark_target_dirty(&mut self, name: &str) {
        self.targets.table.mark_dirty(name);
    }

    /// Not drawn yet on the web: the scene is kept and the target stays
    /// empty (see the module text).
    pub fn set_target_scene(&mut self, name: &str, scene: Scene3d) {
        self.targets.table.set_fill(name, TargetFill::Scene(scene));
    }

    /// Fill the target with app code (see [`TargetPass`]). It is called in
    /// each frame that shows the target while it is dirty. `None` removes
    /// the renderer.
    pub fn set_target_renderer(&mut self, name: &str, renderer: Option<TargetRenderer>) {
        self.targets.table.set_fill(name, renderer.map_or(TargetFill::None, TargetFill::Custom));
    }

    /// Draw `list` into the target now (UI to texture: thumbnails, cached
    /// panels, effects). `scale` = device pixels per logical pixel; `clear`
    /// is straight alpha 0xAARRGGBB.
    pub fn render_to_target(&mut self, name: &str, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), Error> {
        let missing = || Error(format!("no render target named '{name}' (make it with create_target)"));
        let target = self.targets.table.map.get(name).ok_or_else(missing)?;
        let view = target.texture.as_ref().ok_or_else(missing)?.view;
        let attachment = Attachment { view, format: TARGET_FORMAT, width: target.width, height: target.height };
        self.record(&attachment, list, fonts, scale, clear)?;
        if let Some(target) = self.targets.table.map.get_mut(name) {
            target.filled();
        }
        Ok(())
    }

    /// Before the frame is drawn: make or resize the textures of the
    /// targets the frame shows.
    pub(crate) fn prepare_targets(&mut self) -> Result<(), Error> {
        for i in 0..self.builder.targets().len() {
            let image = self.builder.targets()[i].clone();
            if let Some(name) = image.target_name() {
                self.create_target(name, image.width, image.height)?;
            }
        }
        Ok(())
    }

    /// Before the UI pass: run the custom renderers of the dirty targets
    /// this frame shows, and note which bind group shows each target.
    /// `attachment` is the view the frame draws into: a target cannot show
    /// itself. Returns how many targets were filled.
    pub(crate) fn fill_targets(&mut self, attachment: u32) -> Result<usize, Error> {
        let empty = self.dummy_color_group();
        let Targets { table, frame_groups } = &mut self.targets;
        table.fill_shown(
            self.builder.targets(),
            self.builder.targets_minified(),
            frame_groups,
            empty,
            |texture| texture.view != attachment,
            |texture| texture.group,
            |job| {
                let pass = TargetPass { texture: job.texture.texture, view: job.texture.view, width: job.width, height: job.height };
                match job.work {
                    TargetWork::Fill(TargetFill::Custom(renderer)) => renderer(&pass),
                    // no 3D pipeline and one mip level: see the module text
                    TargetWork::Fill(_) | TargetWork::Mipmaps => {}
                }
                Ok(())
            },
        )
    }
}

impl RenderTargets for WebGpuRenderer {
    type Error = Error;
    type Pass = TargetPass;

    fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), Error> {
        WebGpuRenderer::create_target(self, name, width, height)
    }
    fn destroy_target(&mut self, name: &str) {
        WebGpuRenderer::destroy_target(self, name)
    }
    fn target_size(&self, name: &str) -> Option<(u32, u32)> {
        WebGpuRenderer::target_size(self, name)
    }
    fn mark_target_dirty(&mut self, name: &str) {
        WebGpuRenderer::mark_target_dirty(self, name)
    }
    fn render_to_target(&mut self, name: &str, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), Error> {
        WebGpuRenderer::render_to_target(self, name, list, fonts, scale, clear)
    }
    fn set_target_scene(&mut self, name: &str, scene: Scene3d) {
        WebGpuRenderer::set_target_scene(self, name, scene)
    }
    fn set_target_renderer(&mut self, name: &str, renderer: Option<TargetRenderer>) {
        WebGpuRenderer::set_target_renderer(self, name, renderer)
    }
}
