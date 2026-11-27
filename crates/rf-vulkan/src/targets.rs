//! Render targets: named textures the UI shows with an image node.
//!
//! See `rf_render::gpu::RenderTargets` for the API and the rules. Here:
//!
//! - A target's texture is `TARGET_FORMAT`, premultiplied alpha like every
//!   other UI texture, sampled with linear filtering. It has all mip
//!   levels. Only the first is drawn into; the smaller ones are made with
//!   blits (`make_mipmaps`) in a frame that shows the target smaller than
//!   it is, and never otherwise.
//! - A frame that shows a target makes its texture when it is missing or has
//!   the wrong size (the image in the display list says the size).
//! - Scenes and custom renderers of dirty targets run inside the frame's
//!   command buffer, before the UI pass. The texture is a color attachment
//!   during that time and is read by the UI pass afterwards.
//! - A display list is drawn into a target as a small frame of its own,
//!   with the same code that draws a window frame.
//! - Pixels of a target are read back without a wait
//!   (`request_target_pixels`): the next frame copies them into a buffer
//!   after the fills, and they are handed out when the fence of that frame
//!   has signaled (`take_target_pixels` asks the fence, it does not wait).
//!
//! A renderer without targets holds an empty map and no Vulkan objects.

use crate::gpu::{COLOR_LAYERS, Error, Gpu, HostBuffer, Image, level_range};
use crate::mesh3d::{Mesh3d, sample_class};
use crate::vk::*;
use crate::{Attachment, VulkanRenderer};
use rf_render::gpu::FRAMES_IN_FLIGHT;
use rf_render::DisplayList;
use rf_render::gpu::{FillJob, ReadSource, RenderTargets, TargetFill, TargetPixels, TargetReads, TargetTable, TargetWork, straight_pixels};
use rf_render::scene3d::Scene3d;
use rf_text::FontCollection;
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
#[derive(Clone, Copy)]
struct Texture {
    /// The image with all its mip levels; its view shows all of them (the
    /// UI fragment shader reads through it).
    image: Image,
    /// A view of the first mip level only: what is drawn into.
    first_level: VkImageView,
    /// How many mip levels the image has.
    levels: u32,
    width: u32,
    height: u32,
    /// Binds the texture to the UI fragment shader.
    set: VkDescriptorSet,
}

impl Texture {
    fn destroy(&self, gpu: &Gpu) {
        unsafe { (gpu.fns.vkDestroyImageView)(gpu.device, self.first_level, null()) };
        gpu.destroy_image(&self.image);
    }

    /// Record the commands that make the smaller mip levels from the first
    /// one: each level is the one before it, scaled to half the size with
    /// linear filtering. The whole image is in the shader-read layout
    /// before and after.
    fn make_mipmaps(&self, gpu: &Gpu, cmd: VkCommandBuffer) {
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

#[derive(Default)]
pub(crate) struct Targets {
    table: TargetTable<Texture, TargetPass>,
    /// Descriptor sets of destroyed targets, to use again.
    free_sets: Vec<VkDescriptorSet>,
    /// Linear filtering. Made with the first target.
    sampler: VkSampler,
    /// Made with the first scene.
    mesh3d: Option<Mesh3d>,
    /// The set to bind for each target the current frame shows, by index
    /// into `Builder::targets`.
    pub frame_sets: Vec<VkDescriptorSet>,
    /// Pixels on their way back to the app (`request_target_pixels`).
    pub reads: TargetReads<HostBuffer>,
    /// Buffers of finished reads, to use again (a few at most).
    read_buffers: Vec<HostBuffer>,
}

/// How many buffers of finished reads are kept for the next reads.
const KEEP_READ_BUFFERS: usize = 4;

impl Targets {
    /// Free everything. The GPU must be idle.
    pub fn destroy(&mut self, gpu: &crate::gpu::Gpu) {
        for (_, target) in self.table.map.drain() {
            if let Some(texture) = &target.texture {
                texture.destroy(gpu);
            }
        }
        if let Some(mut mesh3d) = self.mesh3d.take() {
            mesh3d.destroy(gpu);
        }
        let flying: Vec<HostBuffer> = self.reads.drain().collect();
        for mut buffer in flying.into_iter().chain(self.read_buffers.drain(..)) {
            gpu.destroy_host_buffer(&mut buffer);
        }
        unsafe { (gpu.fns.vkDestroySampler)(gpu.device, self.sampler, null()) };
    }

    /// The pixels a finished read copied into `buffer`; the buffer is kept
    /// for a later read or freed.
    fn finish_read(gpu: &Gpu, read_buffers: &mut Vec<HostBuffer>, mut buffer: HostBuffer, pixels: usize) -> Vec<u32> {
        let colors = straight_pixels(&buffer.bytes()[..pixels * 4]);
        if read_buffers.len() < KEEP_READ_BUFFERS {
            read_buffers.push(buffer);
        } else {
            gpu.destroy_host_buffer(&mut buffer);
        }
        colors
    }

    /// The GPU finished the last frame of `slot`, and the slot starts a new
    /// frame: the reads of that frame are done.
    pub fn slot_free(&mut self, gpu: &Gpu, slot: usize) {
        let Targets { reads, read_buffers, .. } = self;
        reads.slot_free(slot, |buffer, pixels| Self::finish_read(gpu, read_buffers, buffer, pixels));
    }
}

/// Record the pass that fills one target (its scene or its custom
/// renderer), or the commands that make its mipmaps.
fn do_target_work(gpu: &Gpu, timing: &mut crate::timing::Timing, mesh3d: &mut Option<Mesh3d>, slot: usize, cmd: VkCommandBuffer, job: FillJob<Texture, TargetPass>) -> Result<(), Error> {
    let image = job.texture.image;
    let fill = match job.work {
        TargetWork::Fill(fill) => fill,
        TargetWork::Mipmaps => {
            timing.begin(gpu, slot, cmd, rf_trace::site!("gpu.mipmaps"));
            job.texture.make_mipmaps(gpu, cmd);
            timing.end(gpu, slot, cmd);
            return Ok(());
        }
    };
    let pass = TargetPass {
        instance: gpu.instance,
        physical_device: gpu.physical_device,
        device: gpu.device,
        queue_family: gpu.queue_family,
        command_buffer: cmd,
        image: image.image,
        view: job.texture.first_level,
        format: TARGET_FORMAT,
        width: job.width,
        height: job.height,
        frame_index: slot as u32,
        frames_in_flight: FRAMES_IN_FLIGHT as u32,
    };
    let old = if job.ready { VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL } else { VK_IMAGE_LAYOUT_UNDEFINED };
    gpu.transition(cmd, image.image, old, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
    let site = if matches!(fill, TargetFill::Scene(_)) { rf_trace::site!("gpu.mesh3d") } else { rf_trace::site!("gpu.target") };
    timing.begin(gpu, slot, cmd, site);
    let drawn = match fill {
        TargetFill::Scene(scene) => mesh3d.as_mut().expect("made by prepare_targets").draw(gpu, &pass, scene),
        TargetFill::Custom(renderer) => {
            renderer(&pass);
            Ok(())
        }
        TargetFill::None => Ok(()),
    };
    gpu.transition(cmd, image.image, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
    timing.end(gpu, slot, cmd);
    drawn
}

impl VulkanRenderer {
    /// Make the render target `name`, or give it a new size in device pixels
    /// (its content is lost and it becomes dirty). The same size again does
    /// nothing. A frame that shows a target calls this by itself.
    pub fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), Error> {
        let (width, height) = (width.max(1), height.max(1));
        if self.targets.table.has_size(name, width, height) {
            return Ok(());
        }
        let gpu = self.gpu.clone();
        if self.targets.sampler == VK_NULL_HANDLE {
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
            crate::gpu::check("vkCreateSampler", unsafe { (gpu.fns.vkCreateSampler)(gpu.device, &info, null(), &mut self.targets.sampler) })?;
        }
        let table = &self.targets.table;
        table.room_for(name).map_err(Error::Unsupported)?;
        // a target keeps its set when its texture changes
        let old_set = table.map.get(name).and_then(|t| t.texture.as_ref()).map(|t| t.set);
        if old_set.is_some() {
            gpu.wait_idle(); // no frame may still use the old texture or its set
        }
        let set = match old_set.or_else(|| self.targets.free_sets.pop()) {
            Some(set) => set,
            None => self.allocate_set(self.page_layout)?,
        };
        // drawn into, read by the UI, and copied from level to level for mipmaps
        let usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
        let levels = rf_render::mip::level_count(width, height);
        let made = gpu.create_mipmapped_image(width, height, TARGET_FORMAT, usage, levels).and_then(|image| match gpu.create_first_level_view(image.image, TARGET_FORMAT) {
            Ok(first_level) => Ok((image, first_level)),
            Err(e) => {
                gpu.destroy_image(&image);
                Err(e)
            }
        });
        let (image, first_level) = match made {
            Ok(made) => made,
            Err(e) => {
                // the target keeps its old texture, or the set is free again
                if old_set.is_none() {
                    self.targets.free_sets.push(set);
                }
                return Err(e);
            }
        };
        let info = VkDescriptorImageInfo { sampler: self.targets.sampler, imageView: image.view, imageLayout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL };
        let write = VkWriteDescriptorSet {
            dstSet: set,
            descriptorCount: 1,
            descriptorType: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
            pImageInfo: &info,
            ..Default::default()
        };
        unsafe { (gpu.fns.vkUpdateDescriptorSets)(gpu.device, 1, &write, 0, null()) };
        if let Some(old) = self.targets.table.set_texture(name, Texture { image, first_level, levels, width, height, set }, width, height) {
            old.destroy(&gpu);
        }
        Ok(())
    }

    /// Free the target's texture and forget its scene and renderer.
    pub fn destroy_target(&mut self, name: &str) {
        let Some(target) = self.targets.table.map.remove(name) else { return };
        if let Some(texture) = &target.texture {
            self.gpu.wait_idle();
            texture.destroy(&self.gpu);
            self.targets.free_sets.push(texture.set);
        }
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

    /// Ask for pixels of a target (`RenderTargets::request_target_pixels`):
    /// `rect` is x, y, width, height. Does not wait; the next frame copies
    /// them. `None`: there is no such target.
    pub fn request_target_pixels(&mut self, name: &str, rect: [u32; 4]) -> Option<u64> {
        self.targets.table.size(name)?;
        Some(self.targets.reads.request(name, rect))
    }

    /// The reads that are done (`RenderTargets::take_target_pixels`). Asks
    /// the fences of the frames in flight; does not wait.
    pub fn take_target_pixels(&mut self) -> Vec<TargetPixels> {
        let gpu = self.gpu.clone();
        let fences: Vec<VkFence> = self.slots.iter().map(|s| s.fence).collect();
        let finished = |slot: usize| unsafe { (gpu.fns.vkWaitForFences)(gpu.device, 1, &fences[slot], 1, 0) } == VK_SUCCESS;
        let Targets { reads, read_buffers, .. } = &mut self.targets;
        reads.collect(finished, |buffer, pixels| Targets::finish_read(&gpu, read_buffers, buffer, pixels));
        reads.take()
    }

    /// Fill the target with a 3D scene: 4x MSAA (or none, `Scene3d::samples`), depth tested, the same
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
        let texture = target.texture.ok_or_else(missing)?;
        let attachment = Attachment {
            image: texture.image.image,
            view: texture.first_level,
            format: TARGET_FORMAT,
            width: target.width,
            height: target.height,
            final_layout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
        };
        let slot = self.begin_frame()?;
        self.record(slot, &attachment, list, None, fonts, scale, clear)?;
        self.submit(slot, &[], &[])?;
        if let Some(target) = self.targets.table.map.get_mut(name) {
            target.filled();
        }
        Ok(())
    }

    /// Before the frame's command buffer is begun: make or resize the
    /// textures of the targets the frame shows, and the shared 3D images
    /// for the scenes the frame draws (of the targets it shows or reads).
    pub(crate) fn prepare_targets(&mut self) -> Result<(), Error> {
        for i in 0..self.builder.targets().len() {
            let image = self.builder.targets()[i].clone();
            if let Some(name) = image.target_name() {
                self.create_target(name, image.width, image.height)?;
            }
        }
        // the largest dirty scene of this frame, for each sample count
        let Targets { table, reads, .. } = &self.targets;
        let drawn = || self.builder.targets().iter().filter_map(|image| image.target_name().map(|name| &**name)).chain(reads.waiting_names());
        let sizes = [0, 1].map(|class| table.scene_size_where(drawn(), |scene| sample_class(scene) == class));
        if sizes.iter().any(Option::is_some) {
            let gpu = self.gpu.clone();
            if self.targets.mesh3d.is_none() {
                self.targets.mesh3d = Some(Mesh3d::new(&gpu)?);
            }
            self.targets.mesh3d.as_mut().expect("made above").prepare(&gpu, sizes)?;
        }
        Ok(())
    }

    /// Inside the frame's command buffer, after `fill_targets`: record the
    /// copies of the waiting reads. A dirty target that the frame did not
    /// show is filled first. `attachment` is the image the frame draws
    /// into. Returns how many targets were filled.
    pub(crate) fn read_targets(&mut self, slot: usize, cmd: VkCommandBuffer, attachment: VkImage) -> Result<usize, Error> {
        let gpu = self.gpu.clone();
        let Targets { table, mesh3d, reads, read_buffers, .. } = &mut self.targets;
        let timing = &mut self.timing;
        let (read_layout, copy_layout) = (VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL);
        let mut filled = 0;
        let mut waiting = reads.take_waiting().into_iter();
        let mut result = Ok(());
        for read in waiting.by_ref() {
            let usable = |texture: &Texture| texture.image.image != attachment;
            let source = table.fill_for_read(&read.name, usable, &mut filled, |job| do_target_work(&gpu, timing, mesh3d, slot, cmd, job));
            let (texture, rect) = match source {
                Ok(ReadSource::Ready { texture, width, height }) => (texture.image.image, read.clamped(width, height)),
                Ok(ReadSource::Later) => {
                    reads.wait_more(read);
                    continue;
                }
                Ok(ReadSource::Gone) => {
                    reads.answer_empty(read);
                    continue;
                }
                Err(e) => {
                    reads.wait_more(read);
                    result = Err(e);
                    break;
                }
            };
            let bytes = rect[2] as usize * rect[3] as usize * 4;
            // a buffer of an earlier read that is large enough, or a new one
            let buffer = match read_buffers.iter().position(|b| b.size >= bytes) {
                Some(i) => Ok(read_buffers.swap_remove(i)),
                None => gpu.create_host_buffer(bytes.max(4), VK_BUFFER_USAGE_TRANSFER_DST_BIT, true),
            };
            let buffer = match buffer {
                Ok(buffer) => buffer,
                Err(e) => {
                    reads.wait_more(read);
                    result = Err(e);
                    break;
                }
            };
            if bytes > 0 {
                let copy = VkBufferImageCopy {
                    imageSubresource: COLOR_LAYERS,
                    imageOffset: VkOffset3D { x: rect[0] as i32, y: rect[1] as i32, z: 0 },
                    imageExtent: VkExtent3D { width: rect[2], height: rect[3], depth: 1 },
                    ..Default::default()
                };
                // the first mip level is what was drawn
                gpu.transition_range(cmd, texture, level_range(0, 1), read_layout, copy_layout);
                unsafe { (gpu.fns.vkCmdCopyImageToBuffer)(cmd, texture, copy_layout, buffer.buffer, 1, &copy) };
                gpu.transition_range(cmd, texture, level_range(0, 1), copy_layout, read_layout);
            }
            reads.recorded(read, rect, buffer, slot);
        }
        // after an error: the reads that were not looked at wait for the next frame
        waiting.for_each(|read| reads.wait_more(read));
        result.map(|()| filled)
    }

    /// Inside the frame's command buffer, before the UI pass: run the scenes
    /// and custom renderers of the dirty targets this frame shows, and note
    /// which descriptor set shows each target. `attachment` is the image the
    /// frame draws into: a target cannot show itself. Returns how many
    /// targets were filled.
    pub(crate) fn fill_targets(&mut self, slot: usize, cmd: VkCommandBuffer, attachment: VkImage) -> Result<usize, Error> {
        let gpu = self.gpu.clone();
        let empty = self.dummies[1].set; // the transparent color texture
        let Targets { table, mesh3d, frame_sets, .. } = &mut self.targets;
        let timing = &mut self.timing;
        table.fill_shown(
            self.builder.targets(),
            self.builder.targets_minified(),
            frame_sets,
            empty,
            |texture| texture.image.image != attachment,
            |texture| texture.set,
            |job| do_target_work(&gpu, timing, mesh3d, slot, cmd, job),
        )
    }
}

impl RenderTargets for VulkanRenderer {
    type Error = Error;
    type Pass = TargetPass;

    fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), Error> {
        VulkanRenderer::create_target(self, name, width, height)
    }
    fn destroy_target(&mut self, name: &str) {
        VulkanRenderer::destroy_target(self, name)
    }
    fn target_size(&self, name: &str) -> Option<(u32, u32)> {
        VulkanRenderer::target_size(self, name)
    }
    fn mark_target_dirty(&mut self, name: &str) {
        VulkanRenderer::mark_target_dirty(self, name)
    }
    fn render_to_target(&mut self, name: &str, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), Error> {
        VulkanRenderer::render_to_target(self, name, list, fonts, scale, clear)
    }
    fn set_target_scene(&mut self, name: &str, scene: Scene3d) {
        VulkanRenderer::set_target_scene(self, name, scene)
    }
    fn set_target_renderer(&mut self, name: &str, renderer: Option<TargetRenderer>) {
        VulkanRenderer::set_target_renderer(self, name, renderer)
    }
    fn request_target_pixels(&mut self, name: &str, rect: [u32; 4]) -> Option<u64> {
        VulkanRenderer::request_target_pixels(self, name, rect)
    }
    fn take_target_pixels(&mut self) -> Vec<TargetPixels> {
        VulkanRenderer::take_target_pixels(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VulkanOptions;
    use rf_render::{Image, Rect};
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
        let device = gpu.gpu.clone();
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
