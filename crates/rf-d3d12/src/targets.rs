//! Render targets: named textures the UI shows with an image node.
//!
//! See `rf_render::gpu::RenderTargets` for the API and the rules. Here:
//!
//! - A target's texture is `TARGET_FORMAT`, premultiplied alpha like every
//!   other UI texture, sampled with linear filtering. It has all mip
//!   levels. Only the first is drawn into. The smaller ones are made in a
//!   frame that shows the target smaller than it is, and never otherwise:
//!   Direct3D 12 has no command for it, so each level is drawn from the
//!   one before with the UI pipeline (`TargetTexture::make_mipmaps`).
//! - A frame that shows a target makes its texture when it is missing or has
//!   the wrong size (the image in the display list says the size).
//! - Scenes and custom renderers of dirty targets run inside the frame's
//!   command list, before the UI pass. The texture is in the render target
//!   state during that time and is read by the UI pass afterwards.
//! - A display list is drawn into a target as a small frame of its own,
//!   with the same code that draws a window frame.
//!
//! The names, sizes and states of the targets, and which of them a frame
//! must fill, are shared code (`rf_render::gpu::TargetTable`); this file
//! makes the textures and records the passes.
//!
//! A renderer without targets holds an empty map and no Direct3D objects.

use crate::device::{DescriptorHeap, Error, Gpu, HostBuffer, full_area};
use crate::mesh3d::Mesh3d;
use crate::renderer::{Attachment, D3d12Renderer, ROOT_CLIPS, ROOT_COLOR, ROOT_CONSTANTS, ROOT_MASK, TARGET_FORMAT};
use crate::sys::*;
use rf_render::DisplayList;
use rf_render::gpu::{Clip, FRAMES_IN_FLIGHT, Instance, PipelineKind, RenderTargets, TargetFill, TargetTable, TargetWork, as_bytes, mipmap_quads};
use rf_render::mip::{level_count, level_size};
use rf_render::scene3d::Scene3d;
use rf_text::FontCollection;
use std::ffi::c_void;

/// What a custom target renderer gets: raw Direct3D 12 pointers, with the
/// types of the Windows headers. They are borrowed: do not `Release` them
/// (`AddRef` first to keep one).
///
/// The rules for the renderer:
/// - Record into `command_list` only. Do not close, reset or execute it.
/// - `resource` is in `D3D12_RESOURCE_STATE_RENDER_TARGET`, with undefined
///   content the first time and after a resize. Leave it in that state.
/// - `render_target_view` is a view of the first mip level: give it to
///   `OMSetRenderTargets`. No render target is set when the renderer is called.
/// - You may set your own root signature, pipeline, descriptor heaps,
///   viewport and so on. The UI pass sets all of its state again afterwards.
/// - Write premultiplied alpha.
/// - Objects the commands use must live until the frame is done: keep
///   `frames_in_flight` copies of data that changes per frame and pick one
///   with `frame_index`.
#[derive(Clone, Copy, Debug)]
pub struct TargetPass {
    /// `ID3D12Device*`
    pub device: *mut c_void,
    /// `ID3D12CommandQueue*` the frame is executed on.
    pub queue: *mut c_void,
    /// `ID3D12GraphicsCommandList*` of the frame, recording.
    pub command_list: *mut c_void,
    /// `ID3D12Resource*` of the target: a 2D texture. It has mip levels;
    /// draw into the first one.
    pub resource: *mut c_void,
    /// `D3D12_CPU_DESCRIPTOR_HANDLE::ptr` of a render target view of the
    /// texture's first mip level.
    pub render_target_view: usize,
    /// `DXGI_FORMAT` of the texture.
    pub format: i32,
    /// Size of the texture in pixels.
    pub width: u32,
    pub height: u32,
    /// Which frame in flight this is: `0..frames_in_flight`.
    pub frame_index: u32,
    pub frames_in_flight: u32,
}

/// App code that fills a target. See [`TargetPass`].
pub type TargetRenderer = rf_render::gpu::TargetRenderer<TargetPass>;

/// The most mip levels below the first one a target can have (a texture
/// is at most 16384 pixels wide): a target has two more views for each.
pub(crate) const MOST_MIP_VIEWS: u32 = 14;

/// The texture of a target and its views.
struct TargetTexture {
    texture: Com<ID3D12Resource>,
    /// Slot in the heap of texture views: binds it, with all its mip
    /// levels, to the UI pixel shader.
    shader_view: u32,
    /// Slot in the heap of render target views: to draw into its first level.
    target_view: u32,
    width: u32,
    height: u32,
    /// For each mip level below the first: (the slot of a texture view of
    /// the level before it alone, the slot of a render target view of the
    /// level). A level is drawn from the one before.
    level_views: Vec<(u32, u32)>,
    /// What the mipmaps are drawn with: one quad per level, then the one
    /// clip entry (`rf_render::gpu::mipmap_quads`). Written once.
    mip_data: HostBuffer,
}

/// What `make_mipmaps` needs from the renderer.
struct MipmapPass<'a> {
    gpu: &'a Gpu,
    cmd: &'a ID3D12GraphicsCommandList,
    texture_views: &'a DescriptorHeap,
    target_views: &'a DescriptorHeap,
    root_signature: *const ID3D12RootSignature,
    /// The plain UI pipeline for `TARGET_FORMAT`.
    pipeline: *const ID3D12PipelineState,
    /// The view of no texture that the mask slot gets.
    empty_mask: D3D12_GPU_DESCRIPTOR_HANDLE,
}

impl TargetTexture {
    /// The views go back to their heaps. The GPU must be idle.
    fn release(&self, texture_views: &mut DescriptorHeap, target_views: &mut DescriptorHeap) {
        texture_views.release(self.shader_view);
        target_views.release(self.target_view);
        for (source, level) in &self.level_views {
            texture_views.release(*source);
            target_views.release(*level);
        }
    }

    /// Record the passes that make the smaller mip levels from the first
    /// one. Each level is the one before it drawn at half the size with the
    /// UI pipeline: one quad that shows the level before, with linear
    /// filtering. The whole texture is in the pixel shader state before
    /// and after. The UI pass sets all of its state again afterwards.
    fn make_mipmaps(&self, pass: &MipmapPass) {
        let (gpu, cmd, texture) = (pass.gpu, pass.cmd, self.texture.as_ptr());
        let quads = self.level_views.len();
        let clips = self.mip_data.address + (quads * size_of::<Instance>()) as u64;
        unsafe {
            cmd.SetDescriptorHeaps(1, &pass.texture_views.raw());
            cmd.SetGraphicsRootSignature(pass.root_signature);
            cmd.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            cmd.SetPipelineState(pass.pipeline);
            cmd.SetGraphicsRootShaderResourceView(ROOT_CLIPS, clips);
            cmd.SetGraphicsRootDescriptorTable(ROOT_MASK, pass.empty_mask);
        }
        for (i, (source, level_view)) in self.level_views.iter().enumerate() {
            let level = i as u32 + 1;
            let (width, height) = level_size(self.width, self.height, level);
            let (viewport, area) = full_area(width, height);
            let size = [width as f32, height as f32];
            let view = pass.target_views.cpu(*level_view);
            // the quad of this level
            let vertices = D3D12_VERTEX_BUFFER_VIEW {
                BufferLocation: self.mip_data.address + (i * size_of::<Instance>()) as u64,
                SizeInBytes: size_of::<Instance>() as u32,
                StrideInBytes: size_of::<Instance>() as u32,
            };
            gpu.transition_part(cmd, texture, level, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
            unsafe {
                cmd.OMSetRenderTargets(1, &view, 0, std::ptr::null());
                // the quad is blended over what is there: start from nothing
                cmd.ClearRenderTargetView(view, &[0.0; 4], 0, std::ptr::null());
                cmd.RSSetViewports(1, &viewport);
                cmd.RSSetScissorRects(1, &area);
                cmd.IASetVertexBuffers(0, 1, &vertices);
                cmd.SetGraphicsRoot32BitConstants(ROOT_CONSTANTS, 2, size.as_ptr() as *const c_void, 0);
                cmd.SetGraphicsRootDescriptorTable(ROOT_COLOR, pass.texture_views.gpu(*source));
                cmd.DrawInstanced(4, 1, 0, 0);
            }
            gpu.transition_part(cmd, texture, level, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
        }
    }
}

#[derive(Default)]
pub(crate) struct Targets {
    table: TargetTable<TargetTexture, TargetPass>,
    /// Made with the first scene.
    mesh3d: Option<Mesh3d>,
    /// What to bind for each target the current frame shows, by index into
    /// `Builder::targets`.
    pub frame_views: Vec<D3D12_GPU_DESCRIPTOR_HANDLE>,
}

impl D3d12Renderer {
    /// Make the render target `name`, or give it a new size in device pixels
    /// (its content is lost and it becomes dirty). The same size again does
    /// nothing. A frame that shows a target calls this by itself.
    pub fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), Error> {
        let (width, height) = (width.max(1), height.max(1));
        if self.targets.table.has_size(name, width, height) {
            return Ok(());
        }
        self.targets.table.room_for(name).map_err(Error::Unsupported)?;
        let gpu = self.gpu.clone();
        // Make everything new first: when a step fails, the target keeps
        // what it has.
        let levels = level_count(width, height);
        // at rest a target is in the state the UI pass reads it in
        let state = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
        let texture = gpu.create_texture_with(width, height, TARGET_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, 1, levels, state, None)?;
        let (quads, clip) = mipmap_quads(width, height);
        let mut mip_data = gpu.create_host_buffer(size_of_val(&quads[..]) + size_of::<Clip>(), false)?;
        mip_data.write(0, as_bytes(&quads));
        mip_data.write(size_of_val(&quads[..]), as_bytes(&[clip]));
        // no frame may still use the old texture or its views
        if let Some(old) = self.targets.table.map.get_mut(name).and_then(|t| t.texture.take()) {
            gpu.wait_idle();
            old.release(&mut self.texture_views, &mut self.target_views);
        }
        // The heaps have room for every view of every target (`MOST_MIP_VIEWS`).
        let mut new = TargetTexture { texture, shader_view: self.texture_views.allocate()?, target_view: self.target_views.allocate()?, width, height, level_views: Vec::new(), mip_data };
        gpu.write_levels_srv(&self.texture_views, new.shader_view, Some(&new.texture), TARGET_FORMAT, 0, levels);
        gpu.write_rtv(&self.target_views, new.target_view, &new.texture);
        for level in 1..levels.min(MOST_MIP_VIEWS + 1) {
            let (source, level_view) = (self.texture_views.allocate()?, self.target_views.allocate()?);
            gpu.write_levels_srv(&self.texture_views, source, Some(&new.texture), TARGET_FORMAT, level - 1, 1);
            gpu.write_level_rtv(&self.target_views, level_view, &new.texture, TARGET_FORMAT, level);
            new.level_views.push((source, level_view));
        }
        self.targets.table.set_texture(name, new, width, height);
        Ok(())
    }

    /// Free the target's texture and forget its scene and renderer.
    pub fn destroy_target(&mut self, name: &str) {
        if let Some(texture) = self.targets.table.map.remove(name).and_then(|t| t.texture) {
            self.gpu.wait_idle();
            texture.release(&mut self.texture_views, &mut self.target_views);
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

    /// Fill the target with a 3D scene: 4x MSAA, depth tested, the same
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
        let texture = target.texture.as_ref().ok_or_else(missing)?;
        let attachment = Attachment {
            texture: texture.texture.as_ptr(),
            view: self.target_views.cpu(texture.target_view),
            format: TARGET_FORMAT,
            width: target.width,
            height: target.height,
            state: D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
        };
        let slot = self.begin_frame()?;
        self.record(slot, &attachment, list, fonts, scale, clear)?;
        self.submit(slot)?;
        if let Some(target) = self.targets.table.map.get_mut(name) {
            target.filled();
        }
        Ok(())
    }

    /// Before the frame's commands are recorded: make or resize the
    /// textures of the targets the frame shows, and the shared 3D images.
    pub(crate) fn prepare_targets(&mut self) -> Result<(), Error> {
        for i in 0..self.builder.targets().len() {
            let image = self.builder.targets()[i].clone();
            if let Some(name) = image.target_name() {
                self.create_target(name, image.width, image.height)?;
            }
        }
        // the largest dirty scene of this frame
        let shown = self.builder.targets().iter().filter_map(|image| image.target_name().map(|name| &**name));
        let scene_size = self.targets.table.scene_size(shown);
        if let Some((width, height)) = scene_size {
            let gpu = self.gpu.clone();
            if self.targets.mesh3d.is_none() {
                self.targets.mesh3d = Some(Mesh3d::new(&gpu)?);
            }
            self.targets.mesh3d.as_mut().expect("made above").prepare(&gpu, width, height)?;
        }
        Ok(())
    }

    /// Inside the frame's command list, before the UI pass: run the scenes
    /// and custom renderers of the dirty targets this frame shows, and note
    /// which view shows each target. `attachment` is the texture the frame
    /// draws into: a target cannot show itself. Returns how many targets
    /// were filled.
    pub(crate) fn fill_targets(&mut self, slot: usize, attachment: *const ID3D12Resource) -> Result<usize, Error> {
        let gpu = self.gpu.clone();
        let cmd = self.cmd.clone();
        // mipmaps are drawn with the plain UI pipeline
        let minified = self.builder.targets_minified().contains(&true);
        let mip_pipeline = if minified { self.pipeline(TARGET_FORMAT, PipelineKind::Plain)? } else { std::ptr::null() };
        let empty = self.texture_views.gpu(self.empty_views[1]); // the transparent color texture
        let (texture_views, target_views) = (&self.texture_views, &self.target_views);
        let mipmaps = MipmapPass {
            gpu: &gpu,
            cmd: &cmd,
            texture_views,
            target_views,
            root_signature: self.root_signature.as_ptr(),
            pipeline: mip_pipeline,
            empty_mask: texture_views.gpu(self.empty_views[0]),
        };
        let Targets { table, mesh3d, frame_views } = &mut self.targets;
        let timing = &mut self.timing;
        table.fill_shown(
            self.builder.targets(),
            self.builder.targets_minified(),
            frame_views,
            empty,
            |texture| texture.texture.as_ptr() != attachment,
            |texture| texture_views.gpu(texture.shader_view),
            |job| {
                let fill = match job.work {
                    TargetWork::Fill(fill) => fill,
                    TargetWork::Mipmaps => {
                        timing.begin(slot, &cmd, rf_trace::site!("gpu.mipmaps"));
                        job.texture.make_mipmaps(&mipmaps);
                        timing.end(slot, &cmd);
                        return Ok(());
                    }
                };
                let texture = job.texture.texture.as_ptr();
                let pass = TargetPass {
                    device: gpu.device.as_raw(),
                    queue: gpu.queue.as_raw(),
                    command_list: cmd.as_raw(),
                    resource: job.texture.texture.as_raw(),
                    render_target_view: target_views.cpu(job.texture.target_view).ptr,
                    format: TARGET_FORMAT,
                    width: job.width,
                    height: job.height,
                    frame_index: slot as u32,
                    frames_in_flight: FRAMES_IN_FLIGHT as u32,
                };
                gpu.transition(&cmd, texture, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
                let site = if matches!(fill, TargetFill::Scene(_)) { rf_trace::site!("gpu.mesh3d") } else { rf_trace::site!("gpu.target") };
                timing.begin(slot, &cmd, site);
                let drawn = match fill {
                    TargetFill::Scene(scene) => mesh3d.as_mut().expect("made by prepare_targets").draw(&gpu, &cmd, &pass, scene),
                    TargetFill::Custom(renderer) => {
                        renderer(&pass);
                        Ok(())
                    }
                    TargetFill::None => Ok(()),
                };
                gpu.transition(&cmd, texture, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
                timing.end(slot, &cmd);
                drawn
            },
        )
    }
}

impl RenderTargets for D3d12Renderer {
    type Error = Error;
    type Pass = TargetPass;

    fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), Error> {
        D3d12Renderer::create_target(self, name, width, height)
    }
    fn destroy_target(&mut self, name: &str) {
        D3d12Renderer::destroy_target(self, name)
    }
    fn target_size(&self, name: &str) -> Option<(u32, u32)> {
        D3d12Renderer::target_size(self, name)
    }
    fn mark_target_dirty(&mut self, name: &str) {
        D3d12Renderer::mark_target_dirty(self, name)
    }
    fn render_to_target(&mut self, name: &str, list: &DisplayList, fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), Error> {
        D3d12Renderer::render_to_target(self, name, list, fonts, scale, clear)
    }
    fn set_target_scene(&mut self, name: &str, scene: Scene3d) {
        D3d12Renderer::set_target_scene(self, name, scene)
    }
    fn set_target_renderer(&mut self, name: &str, renderer: Option<TargetRenderer>) {
        D3d12Renderer::set_target_renderer(self, name, renderer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::D3d12Options;
    use rf_render::{Image, Rect};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// What the test's renderer is called with. The pointers are only
    /// compared and used on the thread that draws.
    struct Expected(*mut c_void);
    // SAFETY: see above; the closure must be `Send` for the API.
    unsafe impl Send for Expected {}

    /// App code with raw Direct3D pointers fills a target; the UI shows it.
    /// (Here, because only this crate has Direct3D bindings to draw with.)
    #[test]
    fn a_custom_renderer_fills_its_target() {
        let mut gpu = match D3d12Renderer::new(&D3d12Options::default()) {
            Ok(gpu) => gpu,
            // a shader that does not compile is our bug, not a missing GPU
            Err(e @ Error::Shader(_)) => panic!("{e}"),
            Err(e) => {
                eprintln!("SKIPPED: no Direct3D 12 device ({e})");
                return;
            }
        };
        let device = Expected(gpu.gpu.device.as_raw());
        let calls = Arc::new(AtomicU32::new(0));
        let seen = calls.clone();
        gpu.set_target_renderer(
            "mine",
            Some(Box::new(move |pass: &TargetPass| {
                let device = &device;
                seen.fetch_add(1, Ordering::Relaxed);
                assert_eq!((pass.width, pass.height, pass.format), (64, 48, TARGET_FORMAT));
                assert!(pass.frame_index < pass.frames_in_flight);
                assert_eq!(pass.device, device.0);
                // an app's engine would draw here; this one only clears to orange
                let view = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.render_target_view };
                // SAFETY: the pass holds a recording command list.
                let list = unsafe { &*(pass.command_list as *const ID3D12GraphicsCommandList) };
                unsafe { list.ClearRenderTargetView(view, &[1.0, 128.0 / 255.0, 0.0, 1.0], 0, std::ptr::null()) };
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
        assert_eq!(gpu.debug_errors(), 0);
    }
}
