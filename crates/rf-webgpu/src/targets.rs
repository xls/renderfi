//! Render targets: named textures the UI shows with an image node.
//!
//! See `rf_render::gpu::RenderTargets` for the API and the rules; the
//! bookkeeping is shared code (`rf_render::gpu::GpuRenderer`). Here:
//!
//! - A target's texture is BGRA8, premultiplied alpha like every other UI
//!   texture, sampled with linear filtering. It has one mip level: a target
//!   shown smaller than it is, is filtered from its full size.
//! - Custom renderers of dirty targets run before the UI pass. They get the
//!   numbers of the texture and its view in the loader's table
//!   ([`TargetPass`]) and draw with JavaScript of their own.
//! - A target with a 3D scene (`set_target_scene`) is drawn by the
//!   built-in 3D pipeline (`mesh3d.rs`) before the UI pass.

use crate::js;
use crate::renderer::{CanvasTarget, Error, TARGET_FORMAT, WebGpuDevice};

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
pub struct TargetTexture {
    pub(crate) texture: u32,
    pub(crate) view: u32,
    pub(crate) group: u32,
}

impl TargetTexture {
    /// A texture of `width x height`: drawn into, shown, and read back.
    pub(crate) fn new(device: &WebGpuDevice, width: u32, height: u32) -> TargetTexture {
        let usage = js::TEXTURE_RENDER_ATTACHMENT | js::TEXTURE_BINDING | js::TEXTURE_COPY_SRC;
        let json = format!(r#"{{"size":[{width},{height}],"format":"{TARGET_FORMAT}","usage":{usage}}}"#);
        let texture = js::create_sized(js::KIND_TEXTURE, &json, width as usize * height as usize * 4);
        let view = js::create(js::KIND_TEXTURE_VIEW, &format!(r#"{{"texture":{{"$":{texture}}}}}"#));
        TargetTexture { texture, view, group: device.color_group(view) }
    }

    /// Frames that were given to the GPU keep the texture until they are done.
    pub(crate) fn free(&self) {
        js::destroy(self.group);
        js::destroy(self.view);
        js::destroy(self.texture);
    }
}

impl WebGpuDevice {
    /// The canvas of the page as a window target.
    pub fn create_canvas_target(&mut self) -> Result<CanvasTarget, Error> {
        Ok(CanvasTarget::new(js::canvas(0, 0)))
    }
}
