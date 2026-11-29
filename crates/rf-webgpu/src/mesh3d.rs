//! The built-in 3D pipeline on WebGPU: draws a [`Scene3d`] into a render
//! target with 4x MSAA and a depth buffer, in every draw style, with base
//! color textures and materials. It is the port of rf-vulkan's
//! `mesh3d.rs`, with the same shaders (made from the same GLSL by
//! rf-shadergen), so it gives the same picture.
//!
//! - A WebGPU render pass needs all its attachments of one size. So the
//!   multisampled color texture and the depth texture are made for each
//!   size of target (and sample count) a frame draws. A pair that no frame
//!   drew into for [`KEEP_IMAGES`] frames with scenes is freed.
//! - A scene with `samples: 1` (exact colors, for picking) is drawn
//!   straight into the target's texture, with a depth texture of one sample.
//! - A mesh is uploaded once and found again by its `Arc` pointer (one
//!   buffer: the vertices, then the indices). Lines and points are
//!   uploaded as quads (`rf_render::mesh3d`), so they are triangles too.
//! - WebGPU has no dynamic culling or depth states: there is one pipeline
//!   for each kind of draw (plain, textured, material), sample count,
//!   culling, depth test and depth write. Each is made when first needed.
//! - What Vulkan gives as push constants ([`MeshPush`]) is a uniform
//!   buffer here (group 1), 256 bytes per draw (the offset alignment of
//!   WebGPU), picked with a dynamic offset. The buffer is sized for all
//!   draws of a frame before the frame: the browser runs every write to
//!   a buffer before the commands of the frame, so each draw needs a place
//!   of its own.
//! - Group 0 is empty for plain draws, the texture and its sampler for
//!   textured draws, and the material's uniform buffer, its five maps and
//!   their samplers for draws with a material (a white texel for a map it
//!   does not have).
//! - Textures and materials are shared by all targets, so by all 3D views:
//!   a picture is uploaded once. There is one sampler for each way of
//!   reading (`Texture3d::wrap`, `nearest`), made when first needed.
//! - A texture larger than WebGPU's default limit ([`MAX_TEXTURE_SIDE`])
//!   cannot be made: the draw is drawn without it, in its plain color, and
//!   one warning goes to the browser's console.
//!
//! The shaders are `shaders/wgsl/mesh3d.vert.wgsl` (also with `MATERIAL`),
//! `shaders/wgsl/mesh3d.frag.wgsl` (also with `TEXTURED`) and
//! `shaders/wgsl/mesh3d.material.frag.wgsl`.

use crate::js::{self, json_string};
use crate::renderer::TARGET_FORMAT;
use crate::shaders;
use rf_render::gpu::{FRAMES_IN_FLIGHT, MESH_VERTEX_SIZE, MaterialCache, MaterialUniforms, MeshCache, MeshPush, SAMPLER_KINDS, TextureCache, as_bytes, premultiplied_rgba, sampler_kind, sampler_of_kind, white_texture};
use rf_render::scene3d::{Cull, MATERIAL_MAPS, Material3d, Scene3d, Texture3d, Wrap};
use std::sync::Arc;

/// The format of the depth textures (rf-vulkan picks D32_SFLOAT too).
const DEPTH_FORMAT: &str = "depth32float";

/// Bytes from one draw's [`MeshPush`] to the next in the uniform buffer:
/// a dynamic offset must be a multiple of 256 (WebGPU's default
/// `minUniformBufferOffsetAlignment`).
const PUSH_STRIDE: usize = 256;

/// The largest side of a texture: WebGPU's default `maxTextureDimension2D`
/// (the loader asks for no higher limits).
pub const MAX_TEXTURE_SIDE: u32 = 8192;

/// Frames with scenes that the textures of one target size are kept
/// without a draw into them.
const KEEP_IMAGES: u64 = 3;

const _: () = assert!(size_of::<MeshPush>() <= PUSH_STRIDE && size_of::<MaterialUniforms>() == 64);

/// The vertex buffer layout of `rf_render::mesh3d::MeshVertex`: position,
/// normal, uv, color.
const VERTEX_LAYOUT: &str = r#"{"arrayStride":36,"stepMode":"vertex","attributes":[
{"shaderLocation":0,"offset":0,"format":"float32x3"},
{"shaderLocation":1,"offset":12,"format":"float32x3"},
{"shaderLocation":2,"offset":24,"format":"float32x2"},
{"shaderLocation":3,"offset":32,"format":"unorm8x4"}]}"#;
const _: () = assert!(MESH_VERTEX_SIZE == 36);

/// Premultiplied source-over, like the UI.
const BLEND: &str = r#"{"color":{"srcFactor":"one","dstFactor":"one-minus-src-alpha"},"alpha":{"srcFactor":"one","dstFactor":"one-minus-src-alpha"}}"#;

/// Samples per pixel of the two kinds of scene: smooth, and exact
/// (`Scene3d::samples` is 1).
const SAMPLES: [u32; 2] = [4, 1];

/// Which entry of [`SAMPLES`] a scene uses.
fn sample_class(scene: &Scene3d) -> usize {
    (scene.samples == 1) as usize
}

/// The three kinds of draw: each has its shaders and its group 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Plain = 0,
    Textured,
    Material,
}

/// What a pipeline is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PipelineKey {
    kind: Kind,
    class: usize,
    cull: Cull,
    depth_test: bool,
    depth_write: bool,
}

/// The textures one target size needs: the multisampled color texture
/// (none for one sample) and the depth texture.
struct Images {
    class: usize,
    size: (u32, u32),
    color: Option<(u32, u32)>,
    depth: (u32, u32),
    /// The frame (count of frames with scenes) that last drew into them.
    used: u64,
}

impl Images {
    fn free(&self) {
        for (texture, view) in self.color.into_iter().chain([self.depth]) {
            js::destroy(view);
            js::destroy(texture);
        }
    }
}

/// A texture of a 3D draw: a base color texture or a map of a material.
struct Texture {
    texture: u32,
    view: u32,
    /// `sampler_kind` of the texture.
    kind: usize,
    /// Binds the texture alone to the textured pixel shader (group 0).
    /// Made when the texture is first drawn as a base color texture.
    group: u32,
}

/// A material on the GPU: its uniform buffer and its group 0.
struct Material {
    uniforms: u32,
    group: u32,
}

/// One draw of a scene, ready for the pass.
struct Call {
    pipeline: u32,
    /// Group 0.
    group: u32,
    mesh: usize,
    /// Where its `MeshPush` is in the uniform buffer.
    push: u32,
}

pub(crate) struct Mesh3d {
    /// The vertex shader: plain, then with MATERIAL (made when needed).
    vertex: [u32; 2],
    /// The pixel shaders: plain, textured, material (made when needed).
    fragments: [u32; 3],
    /// Group 1 (the push uniforms), then group 0 of each kind: empty,
    /// texture and sampler, material.
    push_layout: u32,
    group_layouts: [u32; 3],
    /// The pipeline layout of each kind.
    layouts: [u32; 3],
    /// The empty group 0 of plain draws.
    empty_group: u32,
    pipelines: Vec<(PipelineKey, u32)>,
    /// The `MeshPush` of each draw of the frame, `PUSH_STRIDE` apart.
    push_buffer: u32,
    push_size: usize,
    /// The group of `push_buffer` (one `MeshPush`, at a dynamic offset).
    push_group: u32,
    /// The next free place in `push_buffer` in this frame.
    push_used: usize,
    /// Scratch: the pushes of one scene.
    pushes: Vec<u8>,
    images: Vec<Images>,
    /// Counts the frames with scenes (for `Images::used`).
    frame: u64,
    meshes: MeshCache<u32>,
    textures: TextureCache<Texture>,
    /// By `sampler_kind`, made when first needed.
    samplers: [u32; SAMPLER_KINDS],
    materials: MaterialCache<Material>,
    /// One white texel: the map of a material that has none.
    white: Arc<Texture3d>,
    /// A texture or material could not be made: the warning was given.
    warned: bool,
}

/// A shader module from WGSL source.
fn shader(source: &str) -> u32 {
    js::create(js::KIND_SHADER, &format!(r#"{{"code":{}}}"#, json_string(source)))
}

fn layout(entries: &[String]) -> u32 {
    js::create(js::KIND_BIND_GROUP_LAYOUT, &format!(r#"{{"entries":[{}]}}"#, entries.join(",")))
}

fn entry(binding: u32, stages: u32, what: &str) -> String {
    format!(r#"{{"binding":{binding},"visibility":{stages},{what}}}"#)
}

const TEXTURE_ENTRY: &str = r#""texture":{"sampleType":"float"}"#;
const SAMPLER_ENTRY: &str = r#""sampler":{"type":"filtering"}"#;

impl Mesh3d {
    pub(crate) fn new() -> Mesh3d {
        let push_layout = layout(&[entry(0, js::STAGE_VERTEX | js::STAGE_FRAGMENT, r#""buffer":{"type":"uniform","hasDynamicOffset":true}"#)]);
        let empty_layout = layout(&[]);
        let mut m = Mesh3d {
            vertex: [shader(&shaders::cut(shaders::MESH_VERTEX, &[])), 0],
            fragments: [shader(&shaders::cut(shaders::MESH_FRAGMENT, &[])), 0, 0],
            push_layout,
            group_layouts: [empty_layout, 0, 0],
            layouts: [0; 3],
            empty_group: js::create(js::KIND_BIND_GROUP, &format!(r#"{{"layout":{{"$":{empty_layout}}},"entries":[]}}"#)),
            pipelines: Vec::new(),
            push_buffer: 0,
            push_size: 0,
            push_group: 0,
            push_used: 0,
            pushes: Vec::new(),
            images: Vec::new(),
            frame: 0,
            meshes: MeshCache::default(),
            textures: TextureCache::default(),
            samplers: [0; SAMPLER_KINDS],
            materials: MaterialCache::default(),
            white: white_texture(),
            warned: false,
        };
        m.layouts[0] = m.pipeline_layout(Kind::Plain);
        m
    }

    /// The pipeline layout of `kind`: its group 0, then the push uniforms.
    fn pipeline_layout(&self, kind: Kind) -> u32 {
        let groups = [self.group_layouts[kind as usize], self.push_layout];
        js::create(js::KIND_PIPELINE_LAYOUT, &format!(r#"{{"bindGroupLayouts":[{{"$":{}}},{{"$":{}}}]}}"#, groups[0], groups[1]))
    }

    /// Make the shaders and layouts of `kind` if they are not there yet.
    fn make_kind(&mut self, kind: Kind) {
        let k = kind as usize;
        if self.layouts[k] != 0 {
            return;
        }
        let fragment = js::STAGE_FRAGMENT;
        match kind {
            Kind::Plain => {}
            Kind::Textured => {
                self.fragments[k] = shader(&shaders::cut(shaders::MESH_FRAGMENT, &["TEXTURED"]));
                self.group_layouts[k] = layout(&[entry(0, fragment, TEXTURE_ENTRY), entry(1, fragment, SAMPLER_ENTRY)]);
            }
            Kind::Material => {
                self.vertex[1] = shader(&shaders::cut(shaders::MESH_VERTEX, &["MATERIAL"]));
                self.fragments[k] = shader(&shaders::cut(shaders::MESH_MATERIAL_FRAGMENT, &[]));
                // binding 0: the uniform buffer; 1 to 5: the maps; 6 to 10: their samplers
                let mut entries = vec![entry(0, fragment, r#""buffer":{"type":"uniform"}"#)];
                entries.extend((1..=MATERIAL_MAPS as u32).map(|b| entry(b, fragment, TEXTURE_ENTRY)));
                entries.extend((1..=MATERIAL_MAPS as u32).map(|b| entry(b + MATERIAL_MAPS as u32, fragment, SAMPLER_ENTRY)));
                self.group_layouts[k] = layout(&entries);
            }
        }
        self.layouts[k] = self.pipeline_layout(kind);
    }

    /// The pipeline for `key`, made when first needed.
    fn pipeline(&mut self, key: PipelineKey) -> u32 {
        if let Some((_, p)) = self.pipelines.iter().find(|(k, _)| *k == key) {
            return *p;
        }
        self.make_kind(key.kind);
        let k = key.kind as usize;
        let vertex = self.vertex[(key.kind == Kind::Material) as usize];
        let cull = match key.cull {
            Cull::None => "none",
            Cull::Back => "back",
            Cull::Front => "front",
        };
        // A draw without the depth test compares with "always", so it can
        // still write depth (as in rf-vulkan).
        let compare = if key.depth_test { "less-equal" } else { "always" };
        // Front faces are counter-clockwise with y up, as in rf-vulkan.
        let json = format!(
            r#"{{"layout":{{"$":{}}},"vertex":{{"module":{{"$":{vertex}}},"entryPoint":"main","buffers":[{VERTEX_LAYOUT}]}},"fragment":{{"module":{{"$":{}}},"entryPoint":"main","targets":[{{"format":"{TARGET_FORMAT}","blend":{BLEND}}}]}},"primitive":{{"topology":"triangle-list","frontFace":"ccw","cullMode":"{cull}"}},"depthStencil":{{"format":"{DEPTH_FORMAT}","depthWriteEnabled":{},"depthCompare":"{compare}"}},"multisample":{{"count":{}}}}}"#,
            self.layouts[k], self.fragments[k], key.depth_write, SAMPLES[key.class]
        );
        let pipeline = js::create(js::KIND_RENDER_PIPELINE, &json);
        self.pipelines.push((key, pipeline));
        pipeline
    }

    /// The sampler that reads textures of `kind` (`sampler_kind`).
    fn sampler(&mut self, kind: usize) -> u32 {
        if self.samplers[kind] == 0 {
            let (wrap, nearest) = sampler_of_kind(kind);
            let address = |w: Wrap| match w {
                Wrap::Repeat => "repeat",
                Wrap::Clamp => "clamp-to-edge",
                Wrap::Mirror => "mirror-repeat",
            };
            let filter = if nearest { "nearest" } else { "linear" };
            // no mipmaps: the first level
            let json = format!(r#"{{"addressModeU":"{}","addressModeV":"{}","magFilter":"{filter}","minFilter":"{filter}","mipmapFilter":"nearest"}}"#, address(wrap[0]), address(wrap[1]));
            self.samplers[kind] = js::create(js::KIND_SAMPLER, &json);
        }
        self.samplers[kind]
    }

    /// Once per frame that draws scenes, before its commands: free what
    /// the app dropped and what no frame drew into for a while, and make
    /// the uniform buffer large enough for every draw of `scenes`.
    pub(crate) fn prepare(&mut self, scenes: &mut dyn Iterator<Item = (&Scene3d, u32, u32)>) {
        self.frame += 1;
        self.meshes.begin_frame(FRAMES_IN_FLIGHT, |buffer| js::destroy(*buffer));
        // materials first: their groups hold the maps
        self.materials.begin_frame(FRAMES_IN_FLIGHT, |m| {
            js::destroy(m.group);
            js::destroy(m.uniforms);
        });
        self.textures.begin_frame(FRAMES_IN_FLIGHT, |t| {
            js::destroy(t.group);
            js::destroy(t.view);
            js::destroy(t.texture);
        });
        let frame = self.frame;
        self.images.retain(|i| {
            let keep = frame - i.used <= KEEP_IMAGES;
            if !keep {
                i.free();
            }
            keep
        });
        let draws: usize = scenes.map(|(scene, _, _)| scene.draws.len()).sum();
        self.push_used = 0;
        let need = draws.max(1) * PUSH_STRIDE;
        if need > self.push_size {
            js::destroy(self.push_group);
            js::destroy(self.push_buffer);
            self.push_size = need.next_power_of_two().max(16 * PUSH_STRIDE);
            let json = format!(r#"{{"size":{},"usage":{}}}"#, self.push_size, js::BUFFER_UNIFORM | js::BUFFER_COPY_DST);
            self.push_buffer = js::create_sized(js::KIND_BUFFER, &json, self.push_size);
            self.push_group = js::create(
                js::KIND_BIND_GROUP,
                &format!(r#"{{"layout":{{"$":{}}},"entries":[{{"binding":0,"resource":{{"buffer":{{"$":{}}},"size":{}}}}}]}}"#, self.push_layout, self.push_buffer, size_of::<MeshPush>()),
            );
        }
    }

    /// The multisampled color and the depth textures for a target of
    /// `size` in sample class `class`.
    fn images(&mut self, class: usize, size: (u32, u32)) -> &Images {
        let frame = self.frame;
        let at = match self.images.iter().position(|i| i.class == class && i.size == size) {
            Some(at) => at,
            None => {
                let make = |format: &str, bytes: usize| {
                    let json = format!(r#"{{"size":[{},{}],"format":"{format}","usage":{},"sampleCount":{}}}"#, size.0, size.1, js::TEXTURE_RENDER_ATTACHMENT, SAMPLES[class]);
                    let texture = js::create_sized(js::KIND_TEXTURE, &json, size.0 as usize * size.1 as usize * bytes * SAMPLES[class] as usize);
                    (texture, js::create(js::KIND_TEXTURE_VIEW, &format!(r#"{{"texture":{{"$":{texture}}}}}"#)))
                };
                let color = (SAMPLES[class] > 1).then(|| make(TARGET_FORMAT, 4));
                let depth = make(DEPTH_FORMAT, 4);
                self.images.push(Images { class, size, color, depth, used: frame });
                self.images.len() - 1
            }
        };
        self.images[at].used = frame;
        &self.images[at]
    }

    /// The index of `texture` in the texture cache; a new one is made and
    /// its texels written.
    fn texture(&mut self, texture: &Arc<Texture3d>) -> Result<usize, String> {
        self.textures.get(texture, (), || {
            if texture.width > MAX_TEXTURE_SIDE || texture.height > MAX_TEXTURE_SIDE {
                return Err(format!("{} x {} texels, more than {MAX_TEXTURE_SIDE} on a side", texture.width, texture.height));
            }
            let (width, height) = (texture.width, texture.height);
            let usage = js::TEXTURE_BINDING | js::TEXTURE_COPY_DST;
            // B G R A bytes with premultiplied alpha, like every color texture of the UI
            let json = format!(r#"{{"size":[{width},{height}],"format":"{TARGET_FORMAT}","usage":{usage}}}"#);
            let id = js::create_sized(js::KIND_TEXTURE, &json, width as usize * height as usize * 4);
            js::write_texture(id, 0, 0, width, height, as_bytes(&texture.premultiplied()), width as usize * 4);
            let view = js::create(js::KIND_TEXTURE_VIEW, &format!(r#"{{"texture":{{"$":{id}}}}}"#));
            Ok(Texture { texture: id, view, kind: sampler_kind(texture), group: 0 })
        })
    }

    /// Group 0 of a textured draw.
    fn texture_group(&mut self, texture: &Arc<Texture3d>) -> Result<u32, String> {
        let index = self.texture(texture)?;
        let kind = self.textures.value(index).kind;
        let sampler = self.sampler(kind);
        let layout = self.group_layouts[Kind::Textured as usize];
        let t = self.textures.values_mut().nth(index).expect("made above");
        if t.group == 0 {
            t.group = js::create(
                js::KIND_BIND_GROUP,
                &format!(r#"{{"layout":{{"$":{layout}}},"entries":[{{"binding":0,"resource":{{"$":{}}}}},{{"binding":1,"resource":{{"$":{sampler}}}}}]}}"#, t.view),
            );
        }
        Ok(t.group)
    }

    /// Group 0 of a draw with `material`: its uniforms and its maps.
    fn material_group(&mut self, material: &Arc<Material3d>) -> Result<u32, String> {
        // the maps, white where the material has none (made first: a
        // map that cannot be made leaves no material behind)
        let white = self.white.clone();
        let mut maps = [(0, 0); MATERIAL_MAPS];
        for (slot, map) in maps.iter_mut().zip(material.maps()) {
            let index = self.texture(map.unwrap_or(&white))?;
            let (view, kind) = (self.textures.value(index).view, self.textures.value(index).kind);
            *slot = (view, self.sampler(kind));
        }
        let layout = self.group_layouts[Kind::Material as usize];
        let index = self.materials.get(material, (), || -> Result<Material, String> {
            let size = size_of::<MaterialUniforms>();
            let uniforms = js::create_sized(js::KIND_BUFFER, &format!(r#"{{"size":{size},"usage":{}}}"#, js::BUFFER_UNIFORM | js::BUFFER_COPY_DST), size);
            js::write_buffer(uniforms, 0, as_bytes(std::slice::from_ref(&MaterialUniforms::new(material))));
            let mut entries = vec![format!(r#"{{"binding":0,"resource":{{"buffer":{{"$":{uniforms}}}}}}}"#)];
            for (i, (view, sampler)) in maps.iter().enumerate() {
                entries.push(format!(r#"{{"binding":{},"resource":{{"$":{view}}}}}"#, i + 1));
                entries.push(format!(r#"{{"binding":{},"resource":{{"$":{sampler}}}}}"#, i + 1 + MATERIAL_MAPS));
            }
            let group = js::create(js::KIND_BIND_GROUP, &format!(r#"{{"layout":{{"$":{layout}}},"entries":[{}]}}"#, entries.join(",")));
            Ok(Material { uniforms, group })
        })?;
        Ok(self.materials.value(index).group)
    }

    /// The kind of `d` and its group 0. A draw whose texture or material
    /// cannot be made is drawn plain (and a warning goes out once).
    fn draw_kind(&mut self, d: &rf_render::scene3d::Draw3d) -> (Kind, u32) {
        let made = if let Some(material) = d.material() {
            self.make_kind(Kind::Material);
            self.material_group(material).map(|g| (Kind::Material, g))
        } else if let Some(texture) = d.base_texture() {
            self.make_kind(Kind::Textured);
            self.texture_group(texture).map(|g| (Kind::Textured, g))
        } else {
            Ok((Kind::Plain, self.empty_group))
        };
        made.unwrap_or_else(|e| {
            if !self.warned {
                self.warned = true;
                js::log(1, &format!("[webgpu] a 3D draw's texture or material cannot be made ({e}); it is drawn in its plain color"));
            }
            (Kind::Plain, self.empty_group)
        })
    }

    /// Record the pass that draws `scene` into the target texture `view`
    /// of `width x height`. `prepare` was called for this frame.
    pub(crate) fn draw(&mut self, scene: &Scene3d, view: u32, width: u32, height: u32) {
        let class = sample_class(scene);
        // everything the draws need, before the pass: uploads and pipelines
        let mut calls = Vec::with_capacity(scene.draws.len());
        self.pushes.clear();
        let first = self.push_used;
        for d in scene.draws.iter().filter(|d| d.index_count() > 0) {
            let at = first + self.pushes.len();
            if at + PUSH_STRIDE > self.push_size {
                // (prepare counted every draw: this does not happen)
                break;
            }
            let (kind, group) = self.draw_kind(d);
            let state = d.style.state();
            let pipeline = self.pipeline(PipelineKey { kind, class, cull: state.cull, depth_test: state.depth_test, depth_write: state.depth_write });
            let mesh = self.meshes.get(&d.mesh, d.style.primitive.kind(), |vertices, indices| -> Result<u32, std::convert::Infallible> {
                let size = (vertices.len() + indices.len()).max(4);
                let json = format!(r#"{{"size":{size},"usage":{}}}"#, js::BUFFER_VERTEX | js::BUFFER_INDEX | js::BUFFER_COPY_DST);
                let buffer = js::create_sized(js::KIND_BUFFER, &json, size);
                js::write_buffer(buffer, 0, vertices);
                js::write_buffer(buffer, vertices.len(), indices);
                Ok(buffer)
            });
            let Ok(mesh) = mesh;
            let push = MeshPush::new(scene, d, (width, height));
            self.pushes.extend_from_slice(as_bytes(std::slice::from_ref(&push)));
            self.pushes.resize(self.pushes.len().next_multiple_of(PUSH_STRIDE), 0);
            calls.push(Call { pipeline, group, mesh, push: at as u32 });
        }
        js::write_buffer(self.push_buffer, first, &self.pushes);
        self.push_used = first + self.pushes.len();

        let images = self.images(class, (width, height));
        let clear = premultiplied_rgba(scene.clear);
        match images.color {
            // the samples are averaged into the target's texture at the end of the pass
            Some((_, color)) => js::begin_3d(color, view, images.depth.1, clear),
            // one sample: straight into the target's texture
            None => js::begin_3d(view, 0, images.depth.1, clear),
        }
        let (mut pipeline, mut group, mut mesh) = (0, 0, usize::MAX);
        for call in &calls {
            if call.pipeline != pipeline {
                js::set_pipeline(call.pipeline);
                pipeline = call.pipeline;
            }
            if call.group != group {
                js::set_bind_group(0, call.group, js::NO_OFFSET);
                group = call.group;
            }
            js::set_bind_group(1, self.push_group, call.push);
            let m = self.meshes.mesh(call.mesh);
            if call.mesh != mesh {
                js::set_vertex_buffer(0, m.buffer);
                js::set_index_buffer(m.buffer, m.index_offset as u32);
                mesh = call.mesh;
            }
            js::draw_indexed(m.index_count);
        }
        js::end();
    }
}

impl Drop for Mesh3d {
    fn drop(&mut self) {
        for i in &self.images {
            i.free();
        }
        for buffer in self.meshes.drain() {
            js::destroy(buffer);
        }
        for m in self.materials.drain() {
            js::destroy(m.group);
            js::destroy(m.uniforms);
        }
        for t in self.textures.drain() {
            for id in [t.group, t.view, t.texture] {
                js::destroy(id);
            }
        }
        for id in self.pipelines.iter().map(|p| p.1).chain(self.samplers).chain([self.push_group, self.push_buffer, self.empty_group, self.push_layout]) {
            js::destroy(id);
        }
        for id in self.layouts.into_iter().chain(self.group_layouts).chain(self.vertex).chain(self.fragments) {
            js::destroy(id);
        }
    }
}
