//! The pool textures of effect layers (rf-render/src/gpu/layers.rs) and
//! the copy step between them.
//!
//! A pool texture is a render target the UI pipeline also reads. Between
//! the steps of a frame it is in the pixel-shader-resource state. Each
//! texture has a view to read it and a view to draw into it; the slots of
//! both heaps are given back when the texture goes away.

use crate::device::{Error, Gpu};
use crate::renderer::{D3d12Renderer, TARGET_FORMAT, whole_texture};
use crate::sys::*;
use rf_render::gpu::{LayerTexture, LayerTextures};
use std::cell::RefCell;

/// A pool texture.
pub(crate) struct Texture {
    pub texture: Com<ID3D12Resource>,
    /// Its slot in the heap of texture views.
    pub shader_view: u32,
    /// Its slot in the heap of render target views.
    pub target_view: u32,
}

#[derive(Default)]
pub(crate) struct Layers {
    pub textures: LayerTextures<Texture>,
    /// Scratch list: the sizes the frame wants (`Frame::layers`).
    sizes: Vec<LayerTexture>,
}

impl D3d12Renderer {
    /// Make the pool textures the frame needs (`Frame::layers`) and free
    /// the ones it gave up. Nothing happens in a steady frame.
    pub(crate) fn prepare_layers(&mut self) -> Result<(), Error> {
        let mut wanted = std::mem::take(&mut self.layers.sizes);
        wanted.clear();
        wanted.extend_from_slice(self.builder.frame().layers);
        let made = self.sync_layers(&wanted);
        self.layers.sizes = wanted;
        made
    }

    fn sync_layers(&mut self, wanted: &[LayerTexture]) -> Result<(), Error> {
        if !self.layers.textures.changes(wanted) {
            return Ok(());
        }
        // frames in flight may still read a texture that goes away
        self.gpu.wait_idle();
        let gpu = self.gpu.clone();
        let heaps = RefCell::new((&mut self.texture_views, &mut self.target_views));
        // most steps clear a pool texture to transparent
        let clear = D3D12_CLEAR_VALUE { Format: TARGET_FORMAT, Color: [0.0; 4] };
        self.layers.textures.sync(
            wanted,
            |width, height| {
                let state = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
                let texture = gpu.create_texture(width, height, TARGET_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, 1, state, Some(&clear))?;
                let mut heaps = heaps.borrow_mut();
                let shader_view = heaps.0.allocate()?;
                let target_view = match heaps.1.allocate() {
                    Ok(view) => view,
                    Err(e) => {
                        heaps.0.release(shader_view);
                        return Err(e);
                    }
                };
                gpu.write_srv(heaps.0, shader_view, Some(&texture), TARGET_FORMAT);
                gpu.write_rtv(heaps.1, target_view, &texture);
                Ok(Texture { texture, shader_view, target_view })
            },
            |old| {
                let mut heaps = heaps.borrow_mut();
                heaps.0.release(old.shader_view);
                heaps.1.release(old.target_view);
            },
        )
    }
}

/// `Step::Copy`: the texels `rect` of the pool texture `from` into `to` at `at`.
pub(crate) fn copy(gpu: &Gpu, cmd: &ID3D12GraphicsCommandList, textures: &LayerTextures<Texture>, from: u32, to: u32, rect: [u32; 4], at: [u32; 2]) {
    let (Some(source), Some(target)) = (textures.get(from as usize), textures.get(to as usize)) else { return };
    let (source, target) = (source.texture.as_ptr(), target.texture.as_ptr());
    let read = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
    let texels = D3D12_BOX { left: rect[0], top: rect[1], front: 0, right: rect[2], bottom: rect[3], back: 1 };
    gpu.transition(cmd, source, read, D3D12_RESOURCE_STATE_COPY_SOURCE);
    gpu.transition(cmd, target, read, D3D12_RESOURCE_STATE_COPY_DEST);
    unsafe { cmd.CopyTextureRegion(&whole_texture(target), at[0], at[1], 0, &whole_texture(source), &texels) };
    gpu.transition(cmd, source, D3D12_RESOURCE_STATE_COPY_SOURCE, read);
    gpu.transition(cmd, target, D3D12_RESOURCE_STATE_COPY_DEST, read);
}
