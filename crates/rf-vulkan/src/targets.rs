//! Render targets: named textures the UI shows with an image node.
//!
//! See `rf_render::gpu::RenderTargets` for the API and the rules. Here:
//!
//! - A target's texture is `TARGET_FORMAT`, premultiplied alpha like every
//!   other UI texture, sampled with linear filtering.
//! - A frame that shows a target makes its texture when it is missing or has
//!   the wrong size (the image in the display list says the size).
//! - Scenes and custom renderers of dirty targets run inside the frame's
//!   command buffer, before the UI pass. The texture is a color attachment
//!   during that time and is read by the UI pass afterwards.
//! - A display list is drawn into a target as a small frame of its own,
//!   with the same code that draws a window frame.
//!
//! A renderer without targets holds an empty map and no Vulkan objects.

use crate::gpu::{Error, Image};
use crate::mesh3d::Mesh3d;
use crate::vk::*;
use crate::{Attachment, FRAMES_IN_FLIGHT, VulkanRenderer};
use rf_render::DisplayList;
use rf_render::gpu::RenderTargets;
use rf_render::scene3d::Scene3d;
use rf_text::FontCollection;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null;

/// Most render targets at one time.
pub(crate) const MAX_TARGETS: u32 = 64;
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
    /// `VkImage` of the target.
    pub image: u64,
    /// `VkImageView` of the whole image.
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

/// How a target gets its content when it is dirty.
#[derive(Default)]
enum Fill {
    /// Only by `render_to_target`.
    #[default]
    None,
    Scene(Scene3d),
    Custom(TargetRenderer),
}

#[derive(Default)]
struct Target {
    /// `None` until a size is known.
    texture: Option<Image>,
    width: u32,
    height: u32,
    /// Binds the texture to the UI fragment shader.
    set: VkDescriptorSet,
    /// The texture has content and is in the shader-read layout.
    ready: bool,
    dirty: bool,
    fill: Fill,
}

#[derive(Default)]
pub(crate) struct Targets {
    map: HashMap<String, Target>,
    /// Descriptor sets of destroyed targets, to use again.
    free_sets: Vec<VkDescriptorSet>,
    /// Linear filtering. Made with the first target.
    sampler: VkSampler,
    /// Made with the first scene.
    mesh3d: Option<Mesh3d>,
    /// The set to bind for each target the current frame shows, by index
    /// into `Builder::targets`.
    pub frame_sets: Vec<VkDescriptorSet>,
}

impl Targets {
    /// Free everything. The GPU must be idle.
    pub fn destroy(&mut self, gpu: &crate::gpu::Gpu) {
        for target in self.map.values() {
            if let Some(image) = &target.texture {
                gpu.destroy_image(image);
            }
        }
        self.map.clear();
        if let Some(mut mesh3d) = self.mesh3d.take() {
            mesh3d.destroy(gpu);
        }
        unsafe { (gpu.fns.vkDestroySampler)(gpu.device, self.sampler, null()) };
    }
}

impl VulkanRenderer {
    /// Make the render target `name`, or give it a new size in device pixels
    /// (its content is lost and it becomes dirty). The same size again does
    /// nothing. A frame that shows a target calls this by itself.
    pub fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), Error> {
        let (width, height) = (width.max(1), height.max(1));
        if self.targets.map.get(name).is_some_and(|t| t.texture.is_some() && (t.width, t.height) == (width, height)) {
            return Ok(());
        }
        let gpu = self.gpu.clone();
        if self.targets.sampler == VK_NULL_HANDLE {
            let info = VkSamplerCreateInfo {
                magFilter: VK_FILTER_LINEAR,
                minFilter: VK_FILTER_LINEAR,
                mipmapMode: VK_SAMPLER_MIPMAP_MODE_NEAREST,
                addressModeU: VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                addressModeV: VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                addressModeW: VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                ..Default::default()
            };
            crate::gpu::check("vkCreateSampler", unsafe { (gpu.fns.vkCreateSampler)(gpu.device, &info, null(), &mut self.targets.sampler) })?;
        }
        if !self.targets.map.contains_key(name) && self.targets.map.len() as u32 >= MAX_TARGETS {
            return Err(Error::Unsupported(format!("more than {MAX_TARGETS} render targets")));
        }
        let mut set = self.targets.map.get(name).map_or(VK_NULL_HANDLE, |t| t.set);
        if set == VK_NULL_HANDLE {
            set = match self.targets.free_sets.pop() {
                Some(set) => set,
                None => self.allocate_set(self.page_layout)?,
            };
        }
        // from here the target owns the set, also when a later step fails
        let target = self.targets.map.entry(name.to_string()).or_default();
        target.set = set;
        if let Some(old) = target.texture.take() {
            gpu.wait_idle(); // no frame may still use the old texture
            gpu.destroy_image(&old);
        }
        let usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT;
        let image = gpu.create_image(width, height, TARGET_FORMAT, usage)?;
        let info = VkDescriptorImageInfo { sampler: self.targets.sampler, imageView: image.view, imageLayout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL };
        let write = VkWriteDescriptorSet {
            dstSet: set,
            descriptorCount: 1,
            descriptorType: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
            pImageInfo: &info,
            ..Default::default()
        };
        unsafe { (gpu.fns.vkUpdateDescriptorSets)(gpu.device, 1, &write, 0, null()) };
        (target.texture, target.width, target.height) = (Some(image), width, height);
        (target.ready, target.dirty) = (false, true);
        Ok(())
    }

    /// Free the target's texture and forget its scene and renderer.
    pub fn destroy_target(&mut self, name: &str) {
        let Some(target) = self.targets.map.remove(name) else { return };
        if let Some(image) = &target.texture {
            self.gpu.wait_idle();
            self.gpu.destroy_image(image);
        }
        if target.set != VK_NULL_HANDLE {
            self.targets.free_sets.push(target.set);
        }
    }

    /// Size of the target's texture in device pixels.
    pub fn target_size(&self, name: &str) -> Option<(u32, u32)> {
        self.targets.map.get(name).filter(|t| t.texture.is_some()).map(|t| (t.width, t.height))
    }

    /// The target's scene or custom renderer draws again in the next frame
    /// that shows the target.
    pub fn mark_target_dirty(&mut self, name: &str) {
        if let Some(target) = self.targets.map.get_mut(name) {
            target.dirty = true;
        }
    }

    /// Fill the target with a 3D scene: 4x MSAA, depth tested, the same
    /// picture as `Soft3d::render`. Marks the target dirty. The texture may
    /// be made later (by `create_target` or by the first frame that shows it).
    pub fn set_target_scene(&mut self, name: &str, scene: Scene3d) {
        self.set_fill(name, Fill::Scene(scene));
    }

    /// Fill the target with app code (see [`TargetPass`] for the rules). It
    /// is called in each frame that shows the target while it is dirty.
    /// `None` removes the renderer.
    pub fn set_target_renderer(&mut self, name: &str, renderer: Option<TargetRenderer>) {
        self.set_fill(name, renderer.map_or(Fill::None, Fill::Custom));
    }

    fn set_fill(&mut self, name: &str, fill: Fill) {
        let target = match self.targets.map.get_mut(name) {
            Some(target) => target,
            None => self.targets.map.entry(name.to_string()).or_default(),
        };
        (target.fill, target.dirty) = (fill, true);
    }

    /// Draw `list` into the target now (UI to texture: thumbnails, cached
    /// panels, effects). `scale` = device pixels per logical pixel; `clear`
    /// is straight alpha 0xAARRGGBB. Does not wait for the GPU.
    pub fn render_to_target(&mut self, name: &str, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), Error> {
        let missing = || Error::Unsupported(format!("no render target named '{name}' (make it with create_target)"));
        let target = self.targets.map.get(name).ok_or_else(missing)?;
        let image = target.texture.ok_or_else(missing)?;
        let attachment = Attachment {
            image: image.image,
            view: image.view,
            format: TARGET_FORMAT,
            width: target.width,
            height: target.height,
            final_layout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
        };
        let slot = self.begin_frame()?;
        self.record(slot, &attachment, list, None, fonts, scale, clear)?;
        self.submit(slot, &[], &[])?;
        if let Some(target) = self.targets.map.get_mut(name) {
            (target.ready, target.dirty) = (true, false);
        }
        Ok(())
    }

    /// Before the frame's command buffer is begun: make or resize the
    /// textures of the targets the frame shows, and the shared 3D images.
    pub(crate) fn prepare_targets(&mut self) -> Result<(), Error> {
        // the largest dirty scene of this frame
        let mut scene_size = None::<(u32, u32)>;
        for i in 0..self.builder.targets().len() {
            let image = self.builder.targets()[i].clone();
            let Some(name) = image.target_name() else { continue };
            self.create_target(name, image.width, image.height)?;
            let target = &self.targets.map[&**name];
            if target.dirty && matches!(target.fill, Fill::Scene(_)) {
                let (w, h) = scene_size.unwrap_or((0, 0));
                scene_size = Some((w.max(target.width), h.max(target.height)));
            }
        }
        if let Some((width, height)) = scene_size {
            let gpu = self.gpu.clone();
            if self.targets.mesh3d.is_none() {
                self.targets.mesh3d = Some(Mesh3d::new(&gpu)?);
            }
            self.targets.mesh3d.as_mut().expect("made above").prepare(&gpu, width, height)?;
        }
        Ok(())
    }

    /// Inside the frame's command buffer, before the UI pass: run the scenes
    /// and custom renderers of the dirty targets this frame shows, and note
    /// which descriptor set shows each target. `attachment` is the image the
    /// frame draws into: a target cannot show itself. Returns how many
    /// targets were filled.
    pub(crate) fn fill_targets(&mut self, slot: usize, cmd: VkCommandBuffer, attachment: VkImage) -> Result<usize, Error> {
        let gpu = self.gpu.clone();
        let empty = self.dummies[1].set; // the transparent color texture
        let targets = &mut self.targets;
        targets.frame_sets.clear();
        let mut filled = 0;
        for shown in self.builder.targets() {
            let target = shown.target_name().and_then(|name| targets.map.get_mut(&**name));
            let Some((target, image)) = target.and_then(|t| t.texture.map(|image| (t, image))).filter(|(_, i)| i.image != attachment) else {
                targets.frame_sets.push(empty);
                continue;
            };
            if target.dirty && !matches!(target.fill, Fill::None) {
                let pass = TargetPass {
                    instance: gpu.instance,
                    physical_device: gpu.physical_device,
                    device: gpu.device,
                    queue_family: gpu.queue_family,
                    command_buffer: cmd,
                    image: image.image,
                    view: image.view,
                    format: TARGET_FORMAT,
                    width: target.width,
                    height: target.height,
                    frame_index: slot as u32,
                    frames_in_flight: FRAMES_IN_FLIGHT as u32,
                };
                let old = if target.ready { VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL } else { VK_IMAGE_LAYOUT_UNDEFINED };
                gpu.transition(cmd, image.image, old, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
                let site = if matches!(target.fill, Fill::Scene(_)) { rf_trace::site!("gpu.mesh3d") } else { rf_trace::site!("gpu.target") };
                self.timing.begin(&gpu, slot, cmd, site);
                let drawn = match &mut target.fill {
                    Fill::Scene(scene) => targets.mesh3d.as_mut().expect("made by prepare_targets").draw(&gpu, &pass, scene),
                    Fill::Custom(renderer) => {
                        renderer(&pass);
                        Ok(())
                    }
                    Fill::None => Ok(()),
                };
                gpu.transition(cmd, image.image, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
                self.timing.end(&gpu, slot, cmd);
                (target.ready, target.dirty) = (true, false);
                drawn?;
                filled += 1;
            }
            targets.frame_sets.push(if target.ready { target.set } else { empty });
        }
        Ok(filled)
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
