//! The pool textures of effect layers (rf-render/src/gpu/layers.rs).
//!
//! A pool texture is a color target the UI pipeline also reads, in the
//! format of render targets. Each one has two bind groups: one for the
//! mask slot (group 1) and one for the color slot (group 2), because the
//! two groups have different layouts here (in Vulkan one set fits both).
//!
//! WebGPU needs less care than Vulkan: there are no layouts to move a
//! texture between, and the browser keeps a texture that is freed until
//! the frames that use it are done.

use crate::js;
use crate::renderer::{TARGET_FORMAT, WebGpuRenderer};
use rf_render::gpu::{LayerTexture, LayerTextures};

/// A pool texture, its view and its two bind groups (mask, color).
pub(crate) struct PoolTexture {
    pub texture: u32,
    pub view: u32,
    pub groups: [u32; 2],
}

impl PoolTexture {
    fn free(&self) {
        for id in self.groups {
            js::destroy(id);
        }
        js::destroy(self.view);
        js::destroy(self.texture);
    }
}

#[derive(Default)]
pub(crate) struct Layers {
    pub textures: LayerTextures<PoolTexture>,
    /// Scratch list: the sizes the frame wants (`Frame::layers`).
    wanted: Vec<LayerTexture>,
}

impl Layers {
    pub fn free(&mut self) {
        for texture in self.textures.drain() {
            texture.free();
        }
    }

    /// The bind group of `slot` for group 1 (`index` 0) or 2 (`index` 1).
    pub fn group(&self, slot: usize, index: usize) -> Option<u32> {
        self.textures.get(slot).map(|t| t.groups[index])
    }
}

impl WebGpuRenderer {
    /// Make the pool textures the frame needs (`Frame::layers`) and free
    /// the ones it gave up. Nothing happens in a steady frame.
    pub(crate) fn prepare_layers(&mut self) {
        let mut wanted = std::mem::take(&mut self.layers.wanted);
        wanted.clear();
        wanted.extend_from_slice(self.builder.frame().layers);
        let usage = js::TEXTURE_RENDER_ATTACHMENT | js::TEXTURE_BINDING | js::TEXTURE_COPY_SRC | js::TEXTURE_COPY_DST;
        let mut textures = std::mem::take(&mut self.layers.textures);
        let Ok(()) = textures.sync::<std::convert::Infallible>(
            &wanted,
            |width, height| {
                let json = format!(r#"{{"size":[{width},{height}],"format":"{TARGET_FORMAT}","usage":{usage}}}"#);
                let texture = js::create_sized(js::KIND_TEXTURE, &json, width as usize * height as usize * 4);
                let view = js::create(js::KIND_TEXTURE_VIEW, &format!(r#"{{"texture":{{"$":{texture}}}}}"#));
                Ok(PoolTexture { texture, view, groups: [self.mask_group(view), self.color_group(view)] })
            },
            |old| old.free(),
        );
        self.layers.textures = textures;
        self.layers.wanted = wanted;
    }
}
