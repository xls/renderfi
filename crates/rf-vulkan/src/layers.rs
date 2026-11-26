//! The pool textures of effect layers (rf-render/src/gpu/layers.rs) and
//! the steps that use them.
//!
//! A pool texture is a color target the UI pipeline also reads. Between the
//! steps of a frame it is in the shader-read layout. A slot keeps its
//! descriptor set for good; a new texture for the slot is written into it.

use crate::gpu::{COLOR_LAYERS, Error, Gpu, Image};
use crate::vk::*;
use crate::{OFFSCREEN_FORMAT, VulkanRenderer};
use rf_render::gpu::{LayerTexture, LayerTextures};
use std::ptr::null;

/// A pool texture.
pub(crate) struct Texture {
    pub image: Image,
    /// False until something was drawn or copied into it: no layout yet.
    pub ready: bool,
}

#[derive(Default)]
pub(crate) struct Layers {
    pub textures: LayerTextures<Texture>,
    /// The descriptor set of each slot that ever had a texture.
    pub sets: Vec<VkDescriptorSet>,
}

impl Layers {
    pub fn destroy(&mut self, gpu: &Gpu) {
        for texture in self.textures.drain() {
            gpu.destroy_image(&texture.image);
        }
    }
}

impl VulkanRenderer {
    /// Make the pool textures the frame needs (`Frame::layers`) and free
    /// the ones it gave up. Nothing happens in a steady frame.
    pub(crate) fn prepare_layers(&mut self, wanted: &[LayerTexture]) -> Result<(), Error> {
        if !self.layers.textures.changes(wanted) {
            return Ok(());
        }
        // frames in flight may still read a texture that goes away, and a
        // descriptor set can only be written while no frame uses it
        self.gpu.wait_idle();
        while self.layers.sets.len() < wanted.len() {
            let set = self.allocate_set(self.page_layout)?;
            self.layers.sets.push(set);
        }
        let gpu = self.gpu.clone();
        let usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
        self.layers.textures.sync(
            wanted,
            |width, height| Ok(Texture { image: gpu.create_image(width, height, OFFSCREEN_FORMAT, usage)?, ready: false }),
            |old| gpu.destroy_image(&old.image),
        )?;
        for (slot, set) in self.layers.sets.iter().enumerate() {
            let Some(texture) = self.layers.textures.get(slot).filter(|t| !t.ready) else { continue };
            let info = VkDescriptorImageInfo { sampler: self.sampler, imageView: texture.image.view, imageLayout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL };
            let write = VkWriteDescriptorSet {
                dstSet: *set,
                descriptorCount: 1,
                descriptorType: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
                pImageInfo: &info,
                ..Default::default()
            };
            unsafe { (gpu.fns.vkUpdateDescriptorSets)(gpu.device, 1, &write, 0, null()) };
        }
        Ok(())
    }
}

/// `Step::Copy`: the texels `rect` of the pool texture `from` into `to` at `at`.
pub(crate) fn copy(gpu: &Gpu, textures: &mut LayerTextures<Texture>, cmd: VkCommandBuffer, from: u32, to: u32, rect: [u32; 4], at: [u32; 2]) {
    let (read, src, dst) = (VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
    let Some(source) = textures.get(from as usize).filter(|t| t.ready).map(|t| t.image.image) else { return };
    let Some(target) = textures.get_mut(to as usize) else { return };
    // what the target holds is not needed; texels outside the copy are never read
    let before = if target.ready { read } else { VK_IMAGE_LAYOUT_UNDEFINED };
    target.ready = true;
    let target = target.image.image;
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
