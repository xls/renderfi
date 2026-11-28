//! The copy step between pool textures of effect layers
//! (rf-render/src/gpu/layers.rs).
//!
//! A pool texture is a color target the UI pipeline also reads. Between the
//! steps of a frame it is in the shader-read layout.

use crate::Texture;
use crate::gpu::{COLOR_LAYERS, Gpu};
use crate::vk::*;

/// `Step::Copy`: the texels `rect` of the pool texture `from` into `to` at `at`.
pub(crate) fn copy(gpu: &Gpu, cmd: VkCommandBuffer, from: &Texture, to: &mut Texture, rect: [u32; 4], at: [u32; 2]) {
    let (read, src, dst) = (VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
    if !from.ready {
        return;
    }
    let source = from.image.image;
    // what the target holds is not needed; texels outside the copy are never read
    let before = if to.ready { read } else { VK_IMAGE_LAYOUT_UNDEFINED };
    to.ready = true;
    let target = to.image.image;
    let corner = |x: u32, y: u32, z: i32| VkOffset3D { x: x as i32, y: y as i32, z };
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    let blit = VkImageBlit {
        srcSubresource: COLOR_LAYERS,
        srcOffsets: [corner(rect[0], rect[1], 0), corner(rect[2], rect[3], 1)],
        dstSubresource: COLOR_LAYERS,
        dstOffsets: [corner(at[0], at[1], 0), corner(at[0] + w, at[1] + h, 1)],
    };
    gpu.transition(cmd, source, read, src);
    gpu.transition(cmd, target, before, dst);
    unsafe { (gpu.fns.vkCmdBlitImage)(cmd, source, src, target, dst, 1, &blit, VK_FILTER_NEAREST) };
    gpu.transition(cmd, source, src, read);
    gpu.transition(cmd, target, dst, read);
}
