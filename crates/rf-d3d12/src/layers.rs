//! The pool textures of effect layers (rf-render/src/gpu/layers.rs) and
//! the copy step between them.
//!
//! A pool texture is a render target the UI pipeline also reads. Between
//! the steps of a frame it is in the pixel-shader-resource state. Each
//! texture has a view to read it and a view to draw into it; the slots of
//! both heaps are given back when the texture goes away.

use crate::device::{Error, Gpu};
use crate::renderer::{D3d12Device, TARGET_FORMAT, Texture, whole_texture};
use crate::sys::*;

/// A pool texture of `width x height`.
pub(crate) fn create(device: &mut D3d12Device, width: u32, height: u32) -> Result<Texture, Error> {
    // most steps clear a pool texture to transparent
    let clear = D3D12_CLEAR_VALUE { Format: TARGET_FORMAT, Color: [0.0; 4] };
    let state = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
    let texture = device.gpu.create_texture(width, height, TARGET_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, 1, state, Some(&clear))?;
    let target_view = device.target_views.allocate()?;
    device.gpu.write_rtv(&device.target_views, target_view, &texture);
    match device.shader_texture(texture, TARGET_FORMAT, Some(target_view)) {
        Ok(texture) => Ok(texture),
        Err(e) => {
            device.target_views.release(target_view);
            Err(e)
        }
    }
}

/// `Step::Copy`: the texels `rect` of the pool texture `from` into `to` at `at`.
pub(crate) fn copy(gpu: &Gpu, cmd: &ID3D12GraphicsCommandList, from: &Texture, to: &Texture, rect: [u32; 4], at: [u32; 2]) {
    let (source, target) = (from.texture.as_ptr(), to.texture.as_ptr());
    let read = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
    let texels = D3D12_BOX { left: rect[0], top: rect[1], front: 0, right: rect[2], bottom: rect[3], back: 1 };
    gpu.transition(cmd, source, read, D3D12_RESOURCE_STATE_COPY_SOURCE);
    gpu.transition(cmd, target, read, D3D12_RESOURCE_STATE_COPY_DEST);
    unsafe { cmd.CopyTextureRegion(&whole_texture(target), at[0], at[1], 0, &whole_texture(source), &texels) };
    gpu.transition(cmd, source, D3D12_RESOURCE_STATE_COPY_SOURCE, read);
    gpu.transition(cmd, target, D3D12_RESOURCE_STATE_COPY_DEST, read);
}
