//! 3D in render targets from C: meshes by name, scenes (`rfSetTargetScene`)
//! drawn by the GPU window's renderer or by the CPU (`Soft3d`), and app
//! renderers that get the GPU API's own handles (`rfSetTargetRenderer`).
//!
//! This is the C side of `rf_render::scene3d` and
//! `RenderTargets::set_target_scene` / `set_target_renderer`; the modeler's
//! `views.rs` does the same in Rust.

use crate::generated::*;
use crate::owner::{Reg, track};
use crate::{CContext, fail, guard, owner_ui, str_arg};
use rf_render::gpu::RenderTargets;
use rf_render::scene3d::{Cull, Draw3d, DrawStyle, Primitive, Scene3d, Shade};
use rf_render::soft3d::Mesh;
#[cfg(feature = "cpu-renderer")]
use rf_render::soft3d::Soft3d;
use rf_util::FastMap;
use std::ffi::{c_char, c_void};
use std::sync::Arc;

/// The meshes of a context, and the CPU renderers of the targets it drew
/// without a GPU (owner thread only).
#[derive(Default)]
pub(crate) struct Scenes {
    meshes: FastMap<String, Arc<Mesh>>,
    /// By target name: the CPU renderer and the target's size.
    #[cfg(feature = "cpu-renderer")]
    soft: FastMap<String, (Soft3d, u32, u32)>,
}

#[allow(clippy::mut_from_ref)]
fn scenes(c: &CContext) -> &mut Scenes {
    unsafe { &mut *c.scenes.get() }
}

/// A render target is destroyed: the CPU renderer that drew its 3D scene
/// goes too. True when there was one. (Then the target is a plain image
/// of the UI by now, see `rfSetTargetScene`: the caller removes it.)
pub(crate) fn remove_target(c: &CContext, name: &str) -> bool {
    #[cfg(feature = "cpu-renderer")]
    return scenes(c).soft.remove(name).is_some();
    #[cfg(not(feature = "cpu-renderer"))]
    {
        let _ = (c, name);
        false
    }
}

/// For owners: forget a mesh.
pub(crate) fn remove_mesh(c: &CContext, name: &str) {
    scenes(c).meshes.remove(name);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateMesh(context: RfContext, name: *const c_char, nameLength: usize, pVertices: *const RfMeshVertex, vertexCount: u32, pIndices: *const u32, indexCount: u32) -> RfResult {
    guard(|| {
        let (c, _) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(name) = (unsafe { str_arg(name, nameLength) }).filter(|n| !n.is_empty()) else { return crate::bad_text("name") };
        if (pVertices.is_null() && vertexCount > 0) || (pIndices.is_null() && indexCount > 0) {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let vertices = if vertexCount == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(pVertices, vertexCount as usize) } };
        let indices = if indexCount == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(pIndices, indexCount as usize) } };
        if indices.iter().any(|&i| i >= vertexCount) {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateMesh: an index is not below vertexCount");
        }
        let colored = vertices.iter().any(|v| v.color != 0);
        let mesh = Mesh {
            positions: vertices.iter().map(|v| v.position).collect(),
            normals: vertices.iter().map(|v| v.normal).collect(),
            uvs: vertices.iter().map(|v| v.uv).collect(),
            colors: if colored { vertices.iter().map(|v| v.color).collect() } else { Vec::new() },
            indices: indices.to_vec(),
        };
        scenes(c).meshes.insert(name.to_string(), Arc::new(mesh));
        track(c, || Reg::Mesh(name.to_string()));
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyMesh(context: RfContext, name: *const c_char, nameLength: usize) -> RfResult {
    guard(|| {
        let (c, _) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        if scenes(c).meshes.remove(name).is_some() { RF_SUCCESS } else { RF_EMPTY }
    })
}

fn draw_from_c(meshes: &FastMap<String, Arc<Mesh>>, d: &RfDraw3d) -> Result<Draw3d, String> {
    if d.sType != RF_STRUCTURE_TYPE_DRAW_3D {
        return Err("RfDraw3d.sType must be RF_STRUCTURE_TYPE_DRAW_3D".into());
    }
    let name = unsafe { str_arg(d.mesh, d.meshLength) }.ok_or("a mesh name must be UTF-8")?;
    let mesh = meshes.get(name).ok_or_else(|| format!("no mesh named '{name}'"))?;
    let style = DrawStyle {
        shade: match d.shade {
            RF_SHADE_FLAT => Shade::Flat,
            RF_SHADE_LIT => Shade::Lit,
            RF_SHADE_STUDIO => Shade::Studio,
            RF_SHADE_MATCAP => Shade::Matcap,
            _ => return Err("unknown shade".into()),
        },
        primitive: match d.primitive {
            RF_PRIMITIVE_TRIANGLES => Primitive::Triangles,
            RF_PRIMITIVE_LINES => Primitive::Lines { width: d.size },
            RF_PRIMITIVE_POINTS => Primitive::Points { size: d.size },
            _ => return Err("unknown primitive".into()),
        },
        cull: match d.cull {
            RF_CULL_NONE => Cull::None,
            RF_CULL_BACK => Cull::Back,
            RF_CULL_FRONT => Cull::Front,
            _ => return Err("unknown cull".into()),
        },
        depth_test: d.depthTest != 0,
        depth_write: d.depthWrite != 0,
        depth_bias: d.depthBias,
        inflate: d.inflate,
        specular: d.specular,
    };
    Ok(Draw3d { mesh: mesh.clone(), model: d.model, color: d.color, style, texture: None, material: None })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetTargetScene(context: RfContext, name: *const c_char, nameLength: usize, pScene: *const RfScene3d, pDraws: *const RfDraw3d, drawCount: u32) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(name), Some(s)) = (unsafe { str_arg(name, nameLength) }, unsafe { pScene.as_ref() }) else { return RF_ERROR_INVALID_ARGUMENT };
        if s.sType != RF_STRUCTURE_TYPE_SCENE_3D || (pDraws.is_null() && drawCount > 0) {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetTargetScene: RfScene3d.sType must be RF_STRUCTURE_TYPE_SCENE_3D");
        }
        let draws = if drawCount == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(pDraws, drawCount as usize) } };
        let st = scenes(c);
        let mut scene = Scene3d {
            clear: s.clearColor,
            view: s.view,
            projection: s.projection,
            light: s.light,
            light_in_view: s.lightInView != 0,
            ambient: s.ambient,
            samples: if s.samples == 1 { 1 } else { 4 },
            draws: Vec::with_capacity(draws.len()),
        };
        for (i, d) in draws.iter().enumerate() {
            match draw_from_c(&st.meshes, d) {
                Ok(d) => scene.draws.push(d),
                Err(why) => return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfSetTargetScene: draw {i}: {why}")),
            }
        }
        // the size: of the target, or of the pixels the CPU drew for it before
        #[cfg(feature = "cpu-renderer")]
        let drawn_before = st.soft.get(name).map(|s| (s.1, s.2));
        #[cfg(not(feature = "cpu-renderer"))]
        let drawn_before = None;
        let Some((width, height)) = ui.target_size(name).or(drawn_before) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfSetTargetScene: no render target named '{name}' (rfCreateTarget makes one)"));
        };
        let mut scene = Some(scene);
        if crate::app::with_targets(c, |t| t.set_target_scene(name, scene.take().expect("once"))).is_some() {
            ui.create_target(name, width, height); // the CPU may have drawn it before
            return RF_SUCCESS;
        }
        // no GPU: the CPU draws the same scene into pixels under the target's name
        #[cfg(feature = "cpu-renderer")]
        {
            let scene = scene.expect("not given away");
            if ui.target_size(name).is_some() {
                ui.remove_image(name); // from now on plain pixels, not a texture to fill
            }
            let (soft, w, h) = st.soft.entry(name.to_string()).or_insert_with(|| (Soft3d::new(1, 1), width, height));
            (*w, *h) = (width, height);
            soft.set_msaa(scene.samples as u32);
            soft.resize(width, height);
            soft.render(&scene);
            ui.set_image(name, width, height, soft.pixels());
            RF_SUCCESS
        }
        #[cfg(not(feature = "cpu-renderer"))]
        fail(RF_ERROR_FEATURE_NOT_PRESENT, "rfSetTargetScene: no GPU renderer, and this library has no CPU renderer (feature cpu-renderer)")
    })
}

/// The app's renderer and its data, called from the frame's GPU work
/// (possibly on the render thread, which the app promised is fine).
struct AppRenderer {
    f: unsafe extern "C" fn(*mut c_void, *const RfTargetPass),
    data: *mut c_void,
}
unsafe impl Send for AppRenderer {}

impl AppRenderer {
    fn call(&self, pass: &rf_app::GpuPass) {
        let p = pass_to_c(&rf_app::NativePass::from(pass));
        unsafe { (self.f)(self.data, &p) };
    }
}

const GPU_API: RfGpuApi = match rf_app::GPU_KIND {
    rf_app::RendererKind::D3d12 => RF_GPU_API_D3D12,
    rf_app::RendererKind::Metal => RF_GPU_API_METAL,
    rf_app::RendererKind::WebGpu => RF_GPU_API_WEBGPU,
    _ => RF_GPU_API_VULKAN,
};

fn pass_to_c(p: &rf_app::NativePass) -> RfTargetPass {
    RfTargetPass {
        sType: RF_STRUCTURE_TYPE_TARGET_PASS,
        pNext: std::ptr::null(),
        api: GPU_API,
        instance: p.instance as *mut c_void,
        physicalDevice: p.physical_device as *mut c_void,
        queueFamily: p.queue_family,
        device: p.device as *mut c_void,
        queue: p.queue as *mut c_void,
        commandBuffer: p.command_buffer as *mut c_void,
        image: p.image,
        view: p.view,
        format: p.format,
        width: p.width,
        height: p.height,
        frameIndex: p.frame_index,
        framesInFlight: p.frames_in_flight,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetTargetRenderer(context: RfContext, name: *const c_char, nameLength: usize, renderer: RfTargetRenderFn, userData: *mut c_void) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        if ui.target_size(name).is_none() {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfSetTargetRenderer: no render target named '{name}' (rfCreateTarget makes one)"));
        }
        let callback = renderer.map(|f| {
            let app = AppRenderer { f, data: userData };
            Box::new(move |pass: &rf_app::GpuPass| app.call(pass)) as rf_render::gpu::TargetRenderer<rf_app::GpuPass>
        });
        let mut callback = Some(callback);
        match crate::app::with_targets(c, |t| t.set_target_renderer(name, callback.take().expect("once"))) {
            Some(()) => RF_SUCCESS,
            None => fail(RF_ERROR_FEATURE_NOT_PRESENT, "rfSetTargetRenderer: no window drawn by the GPU shows this context"),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfMarkTargetDirty(context: RfContext, name: *const c_char, nameLength: usize) -> RfResult {
    guard(|| {
        let (c, _) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        crate::app::with_targets(c, |t| t.mark_target_dirty(name));
        RF_SUCCESS
    })
}
