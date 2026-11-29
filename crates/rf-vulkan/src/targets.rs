//! Render targets: named textures the UI shows with an image node.
//!
//! See `rf_render::gpu::RenderTargets` for the API and the rules; the
//! bookkeeping (which target a frame fills, reads of target pixels) is
//! shared code in `rf_render::gpu::GpuRenderer`. Here:
//!
//! - A target's texture is `TARGET_FORMAT`, premultiplied alpha like every
//!   other UI texture, sampled with linear filtering. It has all mip
//!   levels. Only the first is drawn into; the smaller ones are made with
//!   blits (`make_mipmaps`) in a frame that shows the target smaller than
//!   it is, and never otherwise.
//! - Scenes and custom renderers of dirty targets run inside the frame's
//!   command buffer, before the UI pass. The texture is a color attachment
//!   during that time and is read by the UI pass afterwards.

use crate::gpu::{COLOR_LAYERS, Error, Gpu, Image, level_range};
use crate::vk::*;
use crate::{Attachment, VulkanDevice};
use rf_render::gpu::{FRAMES_IN_FLIGHT, TargetFill};
use std::ffi::c_void;
use std::ptr::null;

/// Format of every target: the bytes are B G R A, as in `Surface` pixels.
pub(crate) const TARGET_FORMAT: VkFormat = VK_FORMAT_B8G8R8A8_UNORM;

/// What a custom target renderer gets: raw Vulkan handles, with the types of
/// the Vulkan headers (dispatchable handles are pointers, the others `u64`).
///
/// The rules for the renderer:
/// - Record into `command_buffer` only. Do not begin, end or submit it.
/// - `image` is in `VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL`, with undefined
///   content the first time and after a resize. Leave it in that layout.
/// - No render pass is active. End every pass you begin.
/// - Write premultiplied alpha.
/// - Objects the commands use must live until the frame is done: keep
///   `frames_in_flight` copies of data that changes per frame and pick one
///   with `frame_index`.
#[derive(Clone, Copy, Debug)]
pub struct TargetPass {
    /// `VkInstance`
    pub instance: *mut c_void,
    /// `VkPhysicalDevice`
    pub physical_device: *mut c_void,
    /// `VkDevice`
    pub device: *mut c_void,
    /// Family of the queue the frame is submitted to.
    pub queue_family: u32,
    /// `VkCommandBuffer` of the frame, recording.
    pub command_buffer: *mut c_void,
    /// `VkImage` of the target. It has mip levels; draw into the first one.
    pub image: u64,
    /// `VkImageView` of the first mip level: the one to draw into.
    pub view: u64,
    /// `VkFormat` of the image.
    pub format: i32,
    /// Size of the image in pixels.
    pub width: u32,
    pub height: u32,
    /// Which frame in flight this is: `0..frames_in_flight`.
    pub frame_index: u32,
    pub frames_in_flight: u32,
}

/// App code that fills a target. See [`TargetPass`].
pub type TargetRenderer = rf_render::gpu::TargetRenderer<TargetPass>;

/// A target's texture.
pub struct TargetTexture {
    /// The image with all its mip levels; its view shows all of them (the
    /// UI fragment shader reads through it).
    pub(crate) image: Image,
    /// A view of the first mip level only: what is drawn into.
    first_level: VkImageView,
    /// How many mip levels the image has.
    levels: u32,
    width: u32,
    height: u32,
    /// Binds the texture to the UI fragment shader.
    pub(crate) set: VkDescriptorSet,
}

impl TargetTexture {
    /// A texture of `width x height` with all mip levels, and its set.
    pub(crate) fn new(device: &mut VulkanDevice, width: u32, height: u32) -> Result<TargetTexture, Error> {
        let gpu = device.gpu.clone();
        if device.target_sampler == VK_NULL_HANDLE {
            let info = VkSamplerCreateInfo {
                // trilinear; the shader reads the first level alone unless
                // the target is shown smaller than it is
                magFilter: VK_FILTER_LINEAR,
                minFilter: VK_FILTER_LINEAR,
                mipmapMode: VK_SAMPLER_MIPMAP_MODE_LINEAR,
                addressModeU: VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                addressModeV: VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                addressModeW: VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                maxLod: VK_LOD_CLAMP_NONE,
                ..Default::default()
            };
            crate::gpu::check("vkCreateSampler", unsafe { (gpu.fns.vkCreateSampler)(gpu.device, &info, null(), &mut device.target_sampler) })?;
        }
        // drawn into, read by the UI, and copied from level to level for mipmaps
        let usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
        let levels = rf_render::mip::level_count(width, height);
        let image = gpu.create_mipmapped_image(width, height, TARGET_FORMAT, usage, levels)?;
        let mut texture = TargetTexture { image, first_level: VK_NULL_HANDLE, levels, width, height, set: VK_NULL_HANDLE };
        let made = gpu.create_first_level_view(image.image, TARGET_FORMAT).and_then(|first_level| {
            texture.first_level = first_level;
            device.texture_set(image.view, device.target_sampler)
        });
        match made {
            Ok(set) => {
                texture.set = set;
                Ok(texture)
            }
            Err(e) => {
                texture.destroy(&gpu);
                Err(e)
            }
        }
    }

    /// Free the image and its views (not the set).
    pub(crate) fn destroy(&self, gpu: &Gpu) {
        unsafe { (gpu.fns.vkDestroyImageView)(gpu.device, self.first_level, null()) };
        gpu.destroy_image(&self.image);
    }

    /// The first mip level as the attachment of a frame.
    pub(crate) fn attachment(&self, width: u32, height: u32) -> Attachment {
        Attachment {
            image: self.image.image,
            view: self.first_level,
            format: TARGET_FORMAT,
            width,
            height,
            final_layout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
            image_index: 0,
            surface: 0,
        }
    }

    /// Record the commands that make the smaller mip levels from the first
    /// one: each level is the one before it, scaled to half the size with
    /// linear filtering. The whole image is in the shader-read layout
    /// before and after.
    pub(crate) fn make_mipmaps(&self, gpu: &Gpu, cmd: VkCommandBuffer) {
        let (read, from, to) = (VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
        let image = self.image.image;
        let size = |level: u32| VkOffset3D { x: (self.width >> level).max(1) as i32, y: (self.height >> level).max(1) as i32, z: 1 };
        for level in 1..self.levels {
            // the level before was just written (or is the first one)
            gpu.transition_range(cmd, image, level_range(level - 1, 1), if level == 1 { read } else { to }, from);
            // what the level holds now is not needed
            gpu.transition_range(cmd, image, level_range(level, 1), VK_IMAGE_LAYOUT_UNDEFINED, to);
            let blit = VkImageBlit {
                srcSubresource: VkImageSubresourceLayers { mipLevel: level - 1, ..COLOR_LAYERS },
                srcOffsets: [VkOffset3D::default(), size(level - 1)],
                dstSubresource: VkImageSubresourceLayers { mipLevel: level, ..COLOR_LAYERS },
                dstOffsets: [VkOffset3D::default(), size(level)],
            };
            unsafe { (gpu.fns.vkCmdBlitImage)(cmd, image, from, image, to, 1, &blit, VK_FILTER_LINEAR) };
        }
        if self.levels > 1 {
            gpu.transition_range(cmd, image, level_range(0, self.levels - 1), from, read);
            gpu.transition_range(cmd, image, level_range(self.levels - 1, 1), to, read);
        }
    }
}

/// Record the pass that fills one target with its scene or its custom renderer.
pub(crate) fn fill(device: &mut VulkanDevice, slot: usize, texture: &TargetTexture, width: u32, height: u32, ready: bool, fill: &mut TargetFill<TargetPass>) -> Result<(), Error> {
    let gpu = device.gpu.clone();
    let cmd = device.slots[slot].cmd;
    let image = texture.image.image;
    let pass = TargetPass {
        instance: gpu.instance,
        physical_device: gpu.physical_device,
        device: gpu.device,
        queue_family: gpu.queue_family,
        command_buffer: cmd,
        image,
        view: texture.first_level,
        format: TARGET_FORMAT,
        width,
        height,
        frame_index: slot as u32,
        frames_in_flight: FRAMES_IN_FLIGHT as u32,
    };
    let old = if ready { VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL } else { VK_IMAGE_LAYOUT_UNDEFINED };
    gpu.transition(cmd, image, old, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
    let drawn = match fill {
        TargetFill::Scene(scene) => device.mesh3d.as_mut().expect("made by prepare_scenes").draw(&gpu, &pass, scene),
        TargetFill::Custom(renderer) => {
            renderer(&pass);
            Ok(())
        }
        TargetFill::None => Ok(()),
    };
    gpu.transition(cmd, image, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{VulkanOptions, VulkanRenderer};
    use rf_render::{DisplayList, Image, Rect};
    use rf_text::FontCollection;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// App code with raw Vulkan handles fills a target; the UI shows it.
    /// (Here, because only this crate has Vulkan bindings to draw with.)
    #[test]
    fn a_custom_renderer_fills_its_target() {
        let Ok(mut gpu) = VulkanRenderer::new(&VulkanOptions::default()) else {
            eprintln!("SKIPPED: no Vulkan device");
            return;
        };
        let device = gpu.device().gpu.clone();
        let calls = Arc::new(AtomicU32::new(0));
        let seen = calls.clone();
        gpu.set_target_renderer(
            "mine",
            Some(Box::new(move |pass: &TargetPass| {
                seen.fetch_add(1, Ordering::Relaxed);
                assert_eq!((pass.width, pass.height, pass.format), (64, 48, TARGET_FORMAT));
                assert!(pass.frame_index < pass.frames_in_flight);
                assert_eq!(pass.device, device.device);
                // an app's engine would draw here; this one only clears to orange
                let attachment = VkRenderingAttachmentInfo {
                    imageView: pass.view,
                    imageLayout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
                    loadOp: VK_ATTACHMENT_LOAD_OP_CLEAR,
                    storeOp: VK_ATTACHMENT_STORE_OP_STORE,
                    clearValue: VkClearValue { color: [1.0, 128.0 / 255.0, 0.0, 1.0] },
                    ..Default::default()
                };
                let area = VkRect2D { offset: VkOffset2D::default(), extent: VkExtent2D { width: pass.width, height: pass.height } };
                let rendering =
                    VkRenderingInfo { renderArea: area, layerCount: 1, colorAttachmentCount: 1, pColorAttachments: &attachment, ..Default::default() };
                unsafe {
                    (device.fns.vkCmdBeginRendering)(pass.command_buffer, &rendering);
                    (device.fns.vkCmdEndRendering)(pass.command_buffer);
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
