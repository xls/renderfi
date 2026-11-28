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
//! must fill, are shared code (`rf_render::gpu::GpuRenderer`); this file
//! makes the textures and records the passes.

use crate::device::{DescriptorHeap, Error, HostBuffer, full_area};
use crate::renderer::{D3d12Device, Pipeline, ROOT_CLIPS, ROOT_COLOR, ROOT_CONSTANTS, ROOT_MASK, TARGET_FORMAT};
use crate::sys::*;
use rf_render::gpu::{Clip, FRAMES_IN_FLIGHT, Instance, TargetFill, as_bytes, mipmap_quads};
use rf_render::mip::{level_count, level_size};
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
pub struct TargetTexture {
    pub(crate) texture: Com<ID3D12Resource>,
    /// Slot in the heap of texture views: binds it, with all its mip
    /// levels, to the UI pixel shader.
    shader_view: u32,
    /// How that slot is bound.
    pub(crate) binding: D3D12_GPU_DESCRIPTOR_HANDLE,
    /// Slot in the heap of render target views: to draw into its first level.
    pub(crate) target_view: u32,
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

impl TargetTexture {
    /// A texture of `width x height` with all mip levels, and its views.
    pub(crate) fn new(device: &mut D3d12Device, width: u32, height: u32) -> Result<TargetTexture, Error> {
        let gpu = device.gpu.clone();
        let levels = level_count(width, height);
        // at rest a target is in the state the UI pass reads it in
        let state = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
        let texture = gpu.create_texture_with(width, height, TARGET_FORMAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, 1, levels, state, None)?;
        let (quads, clip) = mipmap_quads(width, height);
        let mut mip_data = gpu.create_host_buffer(size_of_val(&quads[..]) + size_of::<Clip>(), false)?;
        mip_data.write(0, as_bytes(&quads));
        mip_data.write(size_of_val(&quads[..]), as_bytes(&[clip]));
        let (texture_views, target_views) = (&mut device.texture_views, &mut device.target_views);
        // The heaps have room for every view of every target (`MOST_MIP_VIEWS`).
        let (shader_view, target_view) = (texture_views.allocate()?, target_views.allocate()?);
        let binding = texture_views.gpu(shader_view);
        let mut new = TargetTexture { texture, shader_view, binding, target_view, width, height, level_views: Vec::new(), mip_data };
        gpu.write_levels_srv(texture_views, new.shader_view, Some(&new.texture), TARGET_FORMAT, 0, levels);
        gpu.write_rtv(target_views, new.target_view, &new.texture);
        for level in 1..levels.min(MOST_MIP_VIEWS + 1) {
            let (source, level_view) = (texture_views.allocate()?, target_views.allocate()?);
            gpu.write_levels_srv(texture_views, source, Some(&new.texture), TARGET_FORMAT, level - 1, 1);
            gpu.write_level_rtv(target_views, level_view, &new.texture, TARGET_FORMAT, level);
            new.level_views.push((source, level_view));
        }
        Ok(new)
    }

    /// The views go back to their heaps. The GPU must be idle.
    pub(crate) fn release(&self, texture_views: &mut DescriptorHeap, target_views: &mut DescriptorHeap) {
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
    pub(crate) fn make_mipmaps(&self, device: &D3d12Device, pipeline: Pipeline) {
        let (gpu, cmd, texture) = (&device.gpu, &device.cmd, self.texture.as_ptr());
        let (texture_views, target_views) = (&device.texture_views, &device.target_views);
        let quads = self.level_views.len();
        let clips = self.mip_data.address + (quads * size_of::<Instance>()) as u64;
        unsafe {
            cmd.SetDescriptorHeaps(1, &texture_views.raw());
            cmd.SetGraphicsRootSignature(device.root_signature.as_ptr());
            cmd.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            cmd.SetPipelineState(pipeline.0);
            cmd.SetGraphicsRootShaderResourceView(ROOT_CLIPS, clips);
            // the mask slot gets the view of no texture
            cmd.SetGraphicsRootDescriptorTable(ROOT_MASK, texture_views.gpu(device.empty_views[0]));
        }
        for (i, (source, level_view)) in self.level_views.iter().enumerate() {
            let level = i as u32 + 1;
            let (width, height) = level_size(self.width, self.height, level);
            let (viewport, area) = full_area(width, height);
            let size = [width as f32, height as f32];
            let view = target_views.cpu(*level_view);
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
                cmd.SetGraphicsRootDescriptorTable(ROOT_COLOR, texture_views.gpu(*source));
                cmd.DrawInstanced(4, 1, 0, 0);
            }
            gpu.transition_part(cmd, texture, level, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
        }
    }
}

/// Record the pass that fills one target with its scene or its custom
/// renderer. The texture is read by the UI shader before and after.
pub(crate) fn fill(device: &mut D3d12Device, slot: usize, texture: &TargetTexture, width: u32, height: u32, fill: &mut TargetFill<TargetPass>) -> Result<(), Error> {
    let (gpu, cmd) = (device.gpu.clone(), device.cmd.clone());
    let resource = texture.texture.as_ptr();
    let pass = TargetPass {
        device: gpu.device.as_raw(),
        queue: gpu.queue.as_raw(),
        command_list: cmd.as_raw(),
        resource: texture.texture.as_raw(),
        render_target_view: device.target_views.cpu(texture.target_view).ptr,
        format: TARGET_FORMAT,
        width,
        height,
        frame_index: slot as u32,
        frames_in_flight: FRAMES_IN_FLIGHT as u32,
    };
    gpu.transition(&cmd, resource, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
    let drawn = match fill {
        TargetFill::Scene(scene) => device.mesh3d.as_mut().expect("made by prepare_scenes").draw(&gpu, &cmd, &pass, scene),
        TargetFill::Custom(renderer) => {
            renderer(&pass);
            Ok(())
        }
        TargetFill::None => Ok(()),
    };
    gpu.transition(&cmd, resource, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{D3d12Options, D3d12Renderer};
    use rf_render::DisplayList;
    use rf_text::FontCollection;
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
        let device = Expected(gpu.device().gpu.device.as_raw());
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
        assert_eq!(gpu.device().debug_errors(), 0);
    }
}
