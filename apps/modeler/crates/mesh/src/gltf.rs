//! glTF 2.0 import: `.gltf` (JSON) and `.glb` (binary).
//!
//! glTF has the same axes (right-handed, y up) and the same UV origin (top
//! left) as this crate, so nothing is flipped.
//!
//! What is read:
//! - The default scene and its node tree, with TRS or matrix transforms (a
//!   matrix is split into TRS; shear is lost).
//! - Meshes with triangle primitives (lists, strips and fans): `POSITION`,
//!   `NORMAL` (as the mesh's own normals, one per corner; without it the
//!   mesh has none and is drawn flat, as glTF asks), one set of texture
//!   coordinates (`TEXCOORD_n`, the set the base color
//!   map reads), `JOINTS_0` and `WEIGHTS_0`, and indices of any allowed
//!   type, or none. Vertices with exactly the same position are merged per
//!   primitive, so the result is an editable surface and not loose
//!   triangles.
//! - Every material, in file order, into `Scene::materials` (glTF material
//!   `i` is scene material `i`): the factors, the five maps (base color,
//!   metallic-roughness, normal, occlusion, emissive) with their samplers
//!   (wrap and filter), `texCoord` and `KHR_texture_transform`, the alpha
//!   mode and cutoff, double-sided, `KHR_materials_emissive_strength`, and
//!   the diffuse color and texture of `KHR_materials_pbrSpecularGlossiness`.
//! - Images, as encoded bytes in `Scene::textures`. A material map names a
//!   glTF texture, which names an image (`source`, or the `source` of
//!   `EXT_texture_webp`) and a sampler. Here `Scene::textures` is the list
//!   of images, and a map ([`TexRef`]) keeps the image index and the
//!   sampler. The app decodes the images.
//! - Skins: joints and inverse bind matrices into `Scene::skins`, the
//!   joints and weights of each vertex into `Object::skin`.
//! - Animations: translation, rotation and scale channels with LINEAR,
//!   STEP and CUBICSPLINE samplers into `Scene::animations`; the first one
//!   is the active one.
//!
//! What is not read: tangents (the renderer makes the tangent frame per
//! pixel), vertex colours, a second UV set, morph targets and their weights,
//! cameras, lights, other extensions, point and line primitives. Sparse
//! accessors are refused with an error.

use crate::animation::{Animation, Channel, Interp, Key, Property, Skin, SkinBinding, SkinWeights, Target};
use crate::json::Json;
use crate::material::{AlphaMode, Material, Sampler, TexRef, UvTransform, Wrap};
use crate::math::{Mat4, Quat, Transform, Vec3};
use crate::polymesh::PolyMesh;
use crate::scene::{Object, ObjectId, Scene, Texture};
use crate::util::{base64_decode, fast_map};
use std::sync::Arc;

pub(crate) const GLB_MAGIC: &[u8; 4] = b"glTF";
pub(crate) const CHUNK_JSON: u32 = 0x4e4f_534a;
pub(crate) const CHUNK_BIN: u32 = 0x004e_4942;

/// Reads a `.gltf` or `.glb` file; the first bytes tell which one it is.
///
/// `resolve` gets the URI of an external file (a buffer or an image),
/// relative to the glTF file and with `%20`-style escapes decoded, and
/// returns its bytes. Data URIs are decoded here and do not reach
/// `resolve`. A buffer that cannot be loaded is an error; an image that
/// cannot be loaded gives a texture without bytes.
pub fn import(bytes: &[u8], resolve: impl FnMut(&str) -> Option<Vec<u8>>) -> Result<Scene, String> {
    if bytes.starts_with(GLB_MAGIC) {
        import_glb(bytes, resolve)
    } else {
        let text = std::str::from_utf8(bytes).map_err(|_| "the glTF file is not UTF-8 text")?;
        import_gltf(text, resolve)
    }
}

/// Reads the JSON text of a `.gltf` file. See [`import`].
pub fn import_gltf(
    json: &str,
    mut resolve: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<Scene, String> {
    Importer::new(Json::parse(json)?, None, &mut resolve)?.scene()
}

/// Reads a `.glb` file. See [`import`].
pub fn import_glb(
    bytes: &[u8],
    mut resolve: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<Scene, String> {
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    if !bytes.starts_with(GLB_MAGIC) || u32_at(4) != Some(2) {
        return Err("not a GLB version 2 file".to_string());
    }
    let (mut json, mut bin) = (None, None);
    let mut at = 12;
    while let (Some(len), Some(kind)) = (u32_at(at), u32_at(at + 4)) {
        let data = bytes
            .get(at + 8..at + 8 + len as usize)
            .ok_or("a GLB chunk is cut off")?;
        match kind {
            CHUNK_JSON if json.is_none() => json = Some(data),
            CHUNK_BIN if bin.is_none() => bin = Some(data),
            _ => {}
        }
        at += 8 + len as usize;
    }
    let json = json.ok_or("the GLB file has no JSON chunk")?;
    let text = std::str::from_utf8(json).map_err(|_| "the GLB JSON chunk is not UTF-8 text")?;
    Importer::new(Json::parse(text)?, bin, &mut resolve)?.scene()
}

type Resolver<'a> = &'a mut dyn FnMut(&str) -> Option<Vec<u8>>;

/// Decodes `%41`-style escapes of a URI.
fn percent_decode(uri: &str) -> String {
    let bytes = uri.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| {
                uri.get(i + 1..i + 3)
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
            })
            .flatten();
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The bytes behind a URI: a base64 data URI, or a file from `resolve`.
fn load_uri(uri: &str, resolve: Resolver) -> Result<Option<Vec<u8>>, String> {
    if let Some(data) = uri.strip_prefix("data:") {
        let (kind, payload) = data.split_once(',').ok_or("a data URI without ','")?;
        if !kind.ends_with(";base64") {
            return Err("only base64 data URIs are supported".to_string());
        }
        return base64_decode(payload).map(Some);
    }
    Ok(resolve(&percent_decode(uri)))
}

/// The image type from the first bytes of a file.
pub(crate) fn sniff_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        "image/jpeg"
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        ""
    }
}

/// An accessor, checked against its buffer.
struct Accessor<'a> {
    /// The buffer from the first element on.
    data: &'a [u8],
    stride: usize,
    count: usize,
    component: usize,
    /// Components per element (3 for VEC3, 16 for MAT4).
    width: usize,
    normalized: bool,
}

impl Accessor<'_> {
    /// Component `c` of element `i` as a float.
    fn float(&self, i: usize, c: usize) -> f32 {
        let at = i * self.stride + c * component_size(self.component);
        let b = &self.data[at..];
        let scale = |v: f32, max: f32| {
            if self.normalized {
                (v / max).max(-1.0)
            } else {
                v
            }
        };
        match self.component {
            5120 => scale(f32::from(b[0] as i8), 127.0),
            5121 => scale(f32::from(b[0]), 255.0),
            5122 => scale(f32::from(i16::from_le_bytes([b[0], b[1]])), 32767.0),
            5123 => scale(f32::from(u16::from_le_bytes([b[0], b[1]])), 65535.0),
            5125 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
            _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        }
    }

    /// Element `i` as an index.
    fn index(&self, i: usize) -> u32 {
        self.uint(i, 0)
    }

    /// Component `c` of element `i` as an unsigned integer.
    fn uint(&self, i: usize, c: usize) -> u32 {
        let b = &self.data[i * self.stride + c * component_size(self.component)..];
        match self.component {
            5121 => u32::from(b[0]),
            5123 => u32::from(u16::from_le_bytes([b[0], b[1]])),
            _ => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        }
    }

    /// Element `i` as up to four floats.
    fn vec4(&self, i: usize) -> [f32; 4] {
        let mut v = [0.0; 4];
        for (c, slot) in v.iter_mut().enumerate().take(self.width) {
            *slot = self.float(i, c);
        }
        v
    }
}

fn component_size(component: usize) -> usize {
    match component {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        _ => 0,
    }
}

/// The glTF sampler wrap mode.
fn wrap_of(code: Option<usize>) -> Wrap {
    match code {
        Some(33071) => Wrap::Clamp,
        Some(33648) => Wrap::Mirror,
        _ => Wrap::Repeat,
    }
}

/// Numbers of a JSON array as floats.
fn floats(value: Option<&Json>) -> Vec<f32> {
    value
        .map_or(&[][..], Json::items)
        .iter()
        .map(|v| v.as_f64().unwrap_or(0.0) as f32)
        .collect()
}

struct Importer {
    root: Json,
    buffers: Vec<Vec<u8>>,
    scene: Scene,
    /// Per glTF mesh: its primitives. Filled on first use, so two nodes
    /// with the same glTF mesh share the data.
    meshes: Vec<Option<Primitives>>,
    /// The object of each glTF node, once it is made.
    nodes: Vec<Option<ObjectId>>,
}

/// One triangle primitive of a glTF mesh.
#[derive(Clone)]
struct Primitive {
    mesh: Arc<PolyMesh>,
    material: Option<usize>,
    /// From `JOINTS_0` and `WEIGHTS_0`, one per merged vertex.
    weights: Option<Arc<SkinWeights>>,
}

type Primitives = Vec<Primitive>;

impl Importer {
    fn new(root: Json, bin: Option<&[u8]>, resolve: Resolver) -> Result<Importer, String> {
        let mut buffers = Vec::new();
        for (i, buffer) in root
            .get("buffers")
            .map_or(&[][..], Json::items)
            .iter()
            .enumerate()
        {
            let bytes = match buffer.get("uri").and_then(Json::as_str) {
                Some(uri) => load_uri(uri, &mut *resolve)?
                    .ok_or_else(|| format!("cannot load the buffer '{}'", percent_decode(uri)))?,
                None => match bin {
                    Some(bin) if i == 0 => bin.to_vec(),
                    _ => return Err(format!("buffer {i} has no data")),
                },
            };
            buffers.push(bytes);
        }
        let mut importer = Importer {
            root,
            buffers,
            scene: Scene::new(),
            meshes: Vec::new(),
            nodes: Vec::new(),
        };
        importer.meshes.resize(importer.list("meshes").len(), None);
        importer.nodes.resize(importer.list("nodes").len(), None);
        importer.images(resolve)?;
        importer.scene.materials = (0..importer.list("materials").len())
            .map(|i| importer.material(i))
            .collect();
        Ok(importer)
    }

    /// A top-level array of the document.
    fn list(&self, key: &str) -> &[Json] {
        self.root.get(key).map_or(&[], Json::items)
    }

    /// The bytes of a buffer view and its stride (0 when not given).
    fn view(&self, index: usize) -> Result<(&[u8], usize), String> {
        let view = self
            .list("bufferViews")
            .get(index)
            .ok_or("a buffer view does not exist")?;
        let field = |key: &str| view.get(key).and_then(Json::as_usize);
        let buffer = field("buffer")
            .and_then(|b| self.buffers.get(b))
            .ok_or("a buffer does not exist")?;
        let offset = field("byteOffset").unwrap_or(0);
        let len = field("byteLength").ok_or("a buffer view has no length")?;
        let bytes = offset
            .checked_add(len)
            .and_then(|end| buffer.get(offset..end))
            .ok_or("a buffer view is outside its buffer")?;
        Ok((bytes, field("byteStride").unwrap_or(0)))
    }

    fn accessor(&self, index: usize) -> Result<Accessor<'_>, String> {
        let acc = self
            .list("accessors")
            .get(index)
            .ok_or("an accessor does not exist")?;
        if acc.get("sparse").is_some() {
            return Err("sparse accessors are not supported".to_string());
        }
        let field = |key: &str| acc.get(key).and_then(Json::as_usize);
        let view = field("bufferView").ok_or("an accessor has no buffer view")?;
        let (bytes, view_stride) = self.view(view)?;
        let count = field("count").ok_or("an accessor has no count")?;
        let component = field("componentType").unwrap_or(0);
        let width = match acc.get("type").and_then(Json::as_str) {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            Some("MAT4") => 16,
            _ => return Err("an accessor has a type that is not supported".to_string()),
        };
        let size = component_size(component) * width;
        if size == 0 {
            return Err("an accessor has an unknown component type".to_string());
        }
        let stride = if view_stride == 0 { size } else { view_stride };
        let data = bytes.get(field("byteOffset").unwrap_or(0)..).unwrap_or(&[]);
        // The last element must end inside the view.
        let needed = match count {
            0 => Some(0),
            n => (n - 1)
                .checked_mul(stride)
                .and_then(|b| b.checked_add(size)),
        };
        if stride < size || needed.is_none_or(|n| n > data.len()) {
            return Err("an accessor is outside its buffer view".to_string());
        }
        let normalized = acc.get("normalized") == Some(&Json::Bool(true));
        Ok(Accessor {
            data,
            stride,
            count,
            component,
            width,
            normalized,
        })
    }

    /// Loads every image into `scene.textures`, in glTF order.
    fn images(&mut self, resolve: Resolver) -> Result<(), String> {
        let mut textures = Vec::new();
        for (i, image) in self.list("images").iter().enumerate() {
            let uri = image.get("uri").and_then(Json::as_str);
            let encoded = match (uri, image.get("bufferView").and_then(Json::as_usize)) {
                (Some(uri), _) => load_uri(uri, &mut *resolve)?.unwrap_or_default(),
                (None, Some(view)) => self.view(view)?.0.to_vec(),
                (None, None) => Vec::new(),
            };
            let name = match (image.get("name").and_then(Json::as_str), uri) {
                (Some(name), _) => name.to_string(),
                (None, Some(uri)) if !uri.starts_with("data:") => percent_decode(uri),
                _ => format!("image {i}"),
            };
            let mime = match image.get("mimeType").and_then(Json::as_str) {
                Some(mime) => mime,
                None => sniff_mime(&encoded),
            };
            let texture = Texture {
                name,
                mime: mime.to_string(),
                encoded,
                ..Texture::default()
            };
            textures.push(Arc::new(texture));
        }
        self.scene.textures = textures;
        Ok(())
    }

    /// A map from a glTF texture info (`{"index": t, "texCoord": n, ...}`).
    /// The texture names the image and the sampler.
    fn tex_ref(&self, info: Option<&Json>) -> Option<TexRef> {
        let info = info?;
        let texture = self.list("textures").get(info.get("index")?.as_usize()?)?;
        let webp = texture.get("extensions").and_then(|e| e.get("EXT_texture_webp"));
        let image = texture
            .get("source")
            .or_else(|| webp?.get("source"))?
            .as_usize()
            .filter(|&i| i < self.scene.textures.len())?;
        let mut sampler = Sampler::default();
        if let Some(s) = texture
            .get("sampler")
            .and_then(Json::as_usize)
            .and_then(|s| self.list("samplers").get(s))
        {
            let code = |key: &str| s.get(key).and_then(Json::as_usize);
            sampler.wrap = [wrap_of(code("wrapS")), wrap_of(code("wrapT"))];
            sampler.nearest = code("magFilter") == Some(9728);
        }
        let mut uv_set = info.get("texCoord").and_then(Json::as_usize).unwrap_or(0) as u32;
        let mut transform = UvTransform::default();
        if let Some(t) = info.get("extensions").and_then(|e| e.get("KHR_texture_transform")) {
            if let [x, y] = floats(t.get("offset"))[..] {
                transform.offset = [x, y];
            }
            if let [x, y] = floats(t.get("scale"))[..] {
                transform.scale = [x, y];
            }
            transform.rotation = t.get("rotation").and_then(Json::as_f64).unwrap_or(0.0) as f32;
            if let Some(n) = t.get("texCoord").and_then(Json::as_usize) {
                uv_set = n as u32;
            }
        }
        Some(TexRef {
            image,
            sampler,
            uv_set,
            transform,
        })
    }

    /// glTF material `index` as a scene material.
    fn material(&self, index: usize) -> Material {
        let Some(m) = self.list("materials").get(index) else {
            return Material::default();
        };
        let pbr = m.get("pbrMetallicRoughness");
        let pbr_field = |key: &str| pbr.and_then(|p| p.get(key));
        let factor = |key: &str| pbr_field(key).and_then(Json::as_f64).unwrap_or(1.0) as f32;
        let number = |key: &str, default: f64| m.get(key).and_then(Json::as_f64).unwrap_or(default) as f32;
        let mut out = Material {
            name: m.get("name").and_then(Json::as_str).unwrap_or("").to_string(),
            metallic: factor("metallicFactor"),
            roughness: factor("roughnessFactor"),
            base_map: self.tex_ref(pbr_field("baseColorTexture")),
            metallic_roughness_map: self.tex_ref(pbr_field("metallicRoughnessTexture")),
            normal_map: self.tex_ref(m.get("normalTexture")),
            occlusion_map: self.tex_ref(m.get("occlusionTexture")),
            emissive_map: self.tex_ref(m.get("emissiveTexture")),
            double_sided: m.get("doubleSided") == Some(&Json::Bool(true)),
            ..Material::default()
        };
        let mut base = [1.0f32; 4];
        for (slot, value) in base.iter_mut().zip(floats(pbr_field("baseColorFactor"))) {
            *slot = value;
        }
        out.base_color = base;
        let scale = |key: &str, field: &str| m.get(key).and_then(|t| t.get(field)).and_then(Json::as_f64);
        out.normal_scale = scale("normalTexture", "scale").unwrap_or(1.0) as f32;
        out.occlusion_strength = scale("occlusionTexture", "strength").unwrap_or(1.0) as f32;
        if let [r, g, b] = floats(m.get("emissiveFactor"))[..] {
            out.emissive = [r, g, b];
        }
        let extensions = m.get("extensions");
        let extension = |name: &str| extensions.and_then(|e| e.get(name));
        if let Some(strength) = extension("KHR_materials_emissive_strength")
            .and_then(|e| e.get("emissiveStrength"))
            .and_then(Json::as_f64)
        {
            out.emissive = out.emissive.map(|c| c * strength as f32);
        }
        // the older specular-glossiness model: keep its diffuse color
        if let Some(sg) = extension("KHR_materials_pbrSpecularGlossiness").filter(|_| pbr.is_none()) {
            if let Ok(diffuse) = <[f32; 4]>::try_from(floats(sg.get("diffuseFactor"))) {
                out.base_color = diffuse;
            }
            out.base_map = self.tex_ref(sg.get("diffuseTexture"));
            out.metallic = 0.0;
            out.roughness = 1.0 - sg.get("glossinessFactor").and_then(Json::as_f64).unwrap_or(1.0) as f32;
        }
        out.alpha = match m.get("alphaMode").and_then(Json::as_str) {
            Some("MASK") => AlphaMode::Mask(number("alphaCutoff", 0.5)),
            Some("BLEND") => AlphaMode::Blend,
            _ => AlphaMode::Opaque,
        };
        out
    }

    /// Turns one primitive into a mesh. `None` for a primitive that is not
    /// made of triangles.
    fn primitive(&self, prim: &Json) -> Result<Option<Primitive>, String> {
        let mode = prim.get("mode").and_then(Json::as_usize).unwrap_or(4);
        if !(4..=6).contains(&mode) {
            return Ok(None);
        }
        let attribute = |name: &str| prim.get("attributes")?.get(name)?.as_usize();
        let positions =
            self.accessor(attribute("POSITION").ok_or("a primitive has no POSITION")?)?;
        if positions.width != 3 {
            return Err("POSITION must be VEC3".to_string());
        }
        let material = prim.get("material").and_then(Json::as_usize);
        // the UV set of the base color map (else of the first map)
        let uv_set = self
            .scene
            .material(material)
            .maps()
            .next()
            .map_or(0, |(_, t)| t.uv_set);
        let uv_attribute = attribute(&format!("TEXCOORD_{uv_set}")).or_else(|| attribute("TEXCOORD_0"));
        let uvs = match uv_attribute {
            Some(a) => {
                Some(self.accessor(a)?).filter(|a| a.width == 2 && a.count >= positions.count)
            }
            None => None,
        };
        let normals = match attribute("NORMAL") {
            Some(a) => Some(self.accessor(a)?).filter(|a| a.width == 3 && a.count >= positions.count),
            None => None,
        };
        let joints = match attribute("JOINTS_0") {
            Some(a) => Some(self.accessor(a)?).filter(|a| a.width == 4 && a.count >= positions.count && matches!(a.component, 5121 | 5123)),
            None => None,
        };
        let weights = match attribute("WEIGHTS_0") {
            Some(a) => Some(self.accessor(a)?).filter(|a| a.width == 4 && a.count >= positions.count),
            None => None,
        };
        let indices: Vec<u32> = match prim.get("indices").and_then(Json::as_usize) {
            Some(a) => {
                let a = self.accessor(a)?;
                if a.width != 1 || !matches!(a.component, 5121 | 5123 | 5125) {
                    return Err("indices must be unsigned integers".to_string());
                }
                (0..a.count).map(|i| a.index(i)).collect()
            }
            None => (0..positions.count as u32).collect(),
        };
        if indices.iter().any(|&i| i as usize >= positions.count) {
            return Err("a primitive has an index outside its vertices".to_string());
        }
        // Merge vertices with the same position bits. Exporters split
        // vertices for normals and UVs; the UVs stay per corner here.
        let mut mesh = if uvs.is_some() {
            PolyMesh::with_uvs()
        } else {
            PolyMesh::new()
        };
        let mut skin = SkinWeights::default();
        let mut merged = fast_map::<(u32, u32, u32), u32>(positions.count);
        let vertex_of: Vec<u32> = (0..positions.count)
            .map(|i| {
                let p = Vec3::new(
                    positions.float(i, 0),
                    positions.float(i, 1),
                    positions.float(i, 2),
                );
                // `+ 0.0` turns -0.0 into 0.0, so the two merge.
                let key = (
                    (p.x + 0.0).to_bits(),
                    (p.y + 0.0).to_bits(),
                    (p.z + 0.0).to_bits(),
                );
                *merged.entry(key).or_insert_with(|| {
                    // a merged vertex keeps the joints of its first copy
                    if let (Some(j), Some(w)) = (&joints, &weights) {
                        skin.joints.push([0, 1, 2, 3].map(|c| j.uint(i, c) as u16));
                        skin.weights.push(w.vec4(i));
                    }
                    mesh.add_vertex(p)
                })
            })
            .collect();
        let uv = |i: u32| {
            uvs.as_ref().map_or([0.0; 2], |a| {
                [a.float(i as usize, 0), a.float(i as usize, 1)]
            })
        };
        // the file's normals, one per corner (set on the mesh at the end)
        let mut corner_normals: Vec<Vec3> = Vec::new();
        let mut triangle = |a: u32, b: u32, c: u32| {
            let v = [a, b, c].map(|i| vertex_of[i as usize]);
            if v[0] != v[1] && v[1] != v[2] && v[2] != v[0] {
                mesh.push_face(&v, &[uv(a), uv(b), uv(c)]);
                if let Some(n) = &normals {
                    let [pa, pb, pc] = v.map(|i| mesh.position(i));
                    let face = (pb - pa).cross(pc - pa).normalize();
                    for i in [a, b, c] {
                        let i = i as usize;
                        let normal = Vec3::new(n.float(i, 0), n.float(i, 1), n.float(i, 2)).normalize();
                        // a broken normal (zero, not a number): the face's
                        corner_normals.push(if normal.is_finite() && normal != Vec3::ZERO { normal } else { face });
                    }
                }
            }
        };
        match mode {
            4 => indices
                .as_chunks::<3>()
                .0
                .iter()
                .for_each(|t| triangle(t[0], t[1], t[2])),
            5 => {
                // A strip: every second triangle is turned around.
                for (k, t) in indices.windows(3).enumerate() {
                    if k % 2 == 0 {
                        triangle(t[0], t[1], t[2])
                    } else {
                        triangle(t[1], t[0], t[2])
                    }
                }
            }
            _ => indices
                .windows(2)
                .skip(1)
                .for_each(|t| triangle(indices[0], t[0], t[1])),
        }
        if normals.is_some() {
            mesh.set_normals(Some(corner_normals));
        }
        let weights = (!skin.joints.is_empty()).then(|| Arc::new(skin));
        Ok(Some(Primitive {
            mesh: Arc::new(mesh),
            material: material.filter(|&m| m < self.scene.materials.len()),
            weights,
        }))
    }

    /// The primitives of a glTF mesh, converted once.
    fn mesh(&mut self, index: usize) -> Result<Primitives, String> {
        if let Some(Some(done)) = self.meshes.get(index) {
            return Ok(done.clone());
        }
        let mut out = Vec::new();
        let prims = self
            .list("meshes")
            .get(index)
            .and_then(|m| m.get("primitives"));
        for prim in prims.map_or(&[][..], Json::items) {
            if let Some(p) = self.primitive(prim)? {
                out.push(p);
            }
        }
        if let Some(slot) = self.meshes.get_mut(index) {
            *slot = Some(out.clone());
        }
        Ok(out)
    }

    fn transform(node: &Json) -> Transform {
        if let Ok(m) = <[f32; 16]>::try_from(floats(node.get("matrix"))) {
            return Mat4(m).decompose();
        }
        let mut t = Transform::IDENTITY;
        if let [x, y, z] = floats(node.get("translation"))[..] {
            t.translation = Vec3::new(x, y, z);
        }
        if let [x, y, z, w] = floats(node.get("rotation"))[..] {
            t.rotation = Quat::new(x, y, z, w).normalize();
        }
        if let [x, y, z] = floats(node.get("scale"))[..] {
            t.scale = Vec3::new(x, y, z);
        }
        t
    }

    /// Builds the scene from the node tree, then the skins and animations.
    fn scene(mut self) -> Result<Scene, String> {
        let node_count = self.list("nodes").len();
        let children_of = |node: &Json| -> Vec<usize> {
            let items = node.get("children").map_or(&[][..], Json::items);
            items.iter().filter_map(Json::as_usize).collect()
        };
        let default = self.root.get("scene").and_then(Json::as_usize).unwrap_or(0);
        let roots: Vec<usize> = match self.list("scenes").get(default) {
            Some(scene) => {
                let nodes = scene.get("nodes").map_or(&[][..], Json::items);
                nodes.iter().filter_map(Json::as_usize).collect()
            }
            None => {
                // No scene: every node that is nobody's child is a root.
                let mut is_child = vec![false; node_count];
                for node in self.list("nodes") {
                    for c in children_of(node) {
                        if let Some(flag) = is_child.get_mut(c) {
                            *flag = true;
                        }
                    }
                }
                (0..node_count).filter(|&n| !is_child[n]).collect()
            }
        };
        // (object, its skin) of the skinned objects; joints are found later
        let mut skinned: Vec<(ObjectId, usize, Arc<SkinWeights>)> = Vec::new();
        // Each node is used once; this also stops loops in a broken file.
        let mut seen = vec![false; node_count];
        let mut stack: Vec<(usize, Option<ObjectId>)> =
            roots.into_iter().rev().map(|n| (n, None)).collect();
        while let Some((index, parent)) = stack.pop() {
            if index >= node_count || std::mem::replace(&mut seen[index], true) {
                continue;
            }
            let node = self.list("nodes")[index].clone();
            let mesh_index = node.get("mesh").and_then(Json::as_usize);
            let prims = match mesh_index {
                Some(m) => self.mesh(m)?,
                None => Vec::new(),
            };
            let skin = node.get("skin").and_then(Json::as_usize);
            let mesh_name = mesh_index
                .and_then(|m| self.list("meshes").get(m)?.get("name")?.as_str())
                .map(str::to_string);
            let name = match node.get("name").and_then(Json::as_str) {
                Some(name) => name.to_string(),
                None => mesh_name.unwrap_or_else(|| format!("node {index}")),
            };
            let mut object = Object::new(name.clone());
            object.transform = Importer::transform(&node);
            // One primitive sits on the node itself. More primitives (one
            // per material) become children.
            let mut with_mesh = Vec::new();
            if let [p] = &prims[..] {
                object.mesh = Some(p.mesh.clone());
                object.material = p.material;
            }
            let id = self.scene.add(object, parent);
            if let Some(slot) = self.nodes.get_mut(index) {
                *slot = Some(id);
            }
            if let [p] = &prims[..] {
                with_mesh.push((id, p.weights.clone()));
            }
            if prims.len() > 1 {
                for (k, p) in prims.iter().enumerate() {
                    let mut part = Object::new(format!("{name}.{k}"));
                    part.mesh = Some(p.mesh.clone());
                    part.material = p.material;
                    let part = self.scene.add(part, Some(id));
                    with_mesh.push((part, p.weights.clone()));
                }
            }
            if let Some(skin) = skin {
                for (object, weights) in with_mesh {
                    if let Some(w) = weights {
                        skinned.push((object, skin, w));
                    }
                }
            }
            stack.extend(children_of(&node).into_iter().rev().map(|c| (c, Some(id))));
        }
        self.skins(skinned)?;
        self.animations()?;
        Ok(self.scene)
    }

    /// The skins the objects use, with their joints as scene objects.
    fn skins(&mut self, skinned: Vec<(ObjectId, usize, Arc<SkinWeights>)>) -> Result<(), String> {
        // glTF skin index -> scene skin index
        let mut made: Vec<Option<usize>> = vec![None; self.list("skins").len()];
        for (object, skin, weights) in skinned {
            let Some(json) = self.list("skins").get(skin) else { continue };
            let index = match made[skin] {
                Some(i) => i,
                None => {
                    let joints: Vec<ObjectId> = json
                        .get("joints")
                        .map_or(&[][..], Json::items)
                        .iter()
                        .map(|j| j.as_usize().and_then(|n| *self.nodes.get(n)?).unwrap_or(ObjectId(u32::MAX)))
                        .collect();
                    let mut inverse_bind = vec![Mat4::IDENTITY; joints.len()];
                    if let Some(a) = json.get("inverseBindMatrices").and_then(Json::as_usize) {
                        let a = self.accessor(a)?;
                        if a.width != 16 {
                            return Err("inverse bind matrices must be MAT4".to_string());
                        }
                        for (i, m) in inverse_bind.iter_mut().enumerate().take(a.count) {
                            *m = Mat4(std::array::from_fn(|c| a.float(i, c)));
                        }
                    }
                    let name = json.get("name").and_then(Json::as_str).unwrap_or("").to_string();
                    self.scene.skins.push(Skin { name, joints, inverse_bind });
                    made[skin] = Some(self.scene.skins.len() - 1);
                    self.scene.skins.len() - 1
                }
            };
            if let Some(o) = self.scene.get_mut(object) {
                o.skin = Some(SkinBinding { skin: index, weights });
            }
        }
        Ok(())
    }

    /// The node animations (translation, rotation, scale).
    fn animations(&mut self) -> Result<(), String> {
        let mut animations = Vec::new();
        for (i, a) in self.list("animations").iter().enumerate() {
            let samplers = a.get("samplers").map_or(&[][..], Json::items);
            let name = a.get("name").and_then(Json::as_str).map_or_else(|| format!("Animation {i}"), str::to_string);
            let mut animation = Animation::new(name, 0.0);
            for c in a.get("channels").map_or(&[][..], Json::items) {
                let target = c.get("target");
                let node = target.and_then(|t| t.get("node")).and_then(Json::as_usize);
                let Some(id) = node.and_then(|n| *self.nodes.get(n)?) else { continue };
                let property = match target.and_then(|t| t.get("path")).and_then(Json::as_str) {
                    Some("translation") => Property::Translation,
                    Some("rotation") => Property::Rotation,
                    Some("scale") => Property::Scale,
                    _ => continue, // morph weights and pointers are not read
                };
                let Some(sampler) = c.get("sampler").and_then(Json::as_usize).and_then(|s| samplers.get(s)) else { continue };
                let interp = match sampler.get("interpolation").and_then(Json::as_str) {
                    Some("STEP") => Interp::Step,
                    Some("CUBICSPLINE") => Interp::Cubic,
                    _ => Interp::Linear,
                };
                let input = self.accessor(sampler.get("input").and_then(Json::as_usize).ok_or("an animation sampler has no input")?)?;
                let output = self.accessor(sampler.get("output").and_then(Json::as_usize).ok_or("an animation sampler has no output")?)?;
                let per_key = if interp == Interp::Cubic { 3 } else { 1 };
                if input.width != 1 || output.width != property.dims() || output.count < input.count * per_key {
                    return Err("an animation sampler has the wrong number of values".to_string());
                }
                let mut channel = Channel::new(Target::Object(id), property);
                for k in 0..input.count {
                    let time = input.float(k, 0);
                    let mut key = Key::new(time, output.vec4(k * per_key + per_key / 2)).with_interp(interp);
                    if interp == Interp::Cubic {
                        key.in_tangent = output.vec4(k * 3);
                        key.out_tangent = output.vec4(k * 3 + 2);
                    }
                    channel.keys.push(key);
                }
                channel.sort_keys();
                animation.channels.push(channel);
            }
            animation.range = (0.0, animation.duration());
            animations.push(animation);
        }
        self.scene.active_animation = (!animations.is_empty()).then_some(0);
        self.scene.animations = animations;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives;
    use crate::render::Normals;
    use crate::testutil::assert_closed;
    use crate::util::base64_encode;

    use crate::sample::{Bin, PNG_1X1 as PNG, glb};


    fn no_files(_: &str) -> Option<Vec<u8>> {
        None
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-4
    }

    #[test]
    fn triangle_from_a_data_uri() {
        let mut bin = Bin::default();
        let (p_at, p_len) = bin.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let (i_at, i_len) = bin.u16s(&[0, 1, 2]);
        let json = format!(
            r#"{{
            "asset": {{"version": "2.0"}},
            "buffers": [{{"byteLength": {}, "uri": "data:application/octet-stream;base64,{}"}}],
            "bufferViews": [
                {{"buffer": 0, "byteOffset": {p_at}, "byteLength": {p_len}}},
                {{"buffer": 0, "byteOffset": {i_at}, "byteLength": {i_len}}}],
            "accessors": [
                {{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}},
                {{"bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR"}}],
            "meshes": [{{"name": "tri", "primitives": [{{"attributes": {{"POSITION": 0}}, "indices": 1}}]}}],
            "nodes": [{{"mesh": 0}}]
            }}"#,
            bin.0.len(),
            base64_encode(&bin.0)
        );
        let scene = import(json.as_bytes(), no_files).unwrap();
        assert_eq!(scene.len(), 1);
        let (_, object) = scene.iter().next().unwrap();
        // No node name: the mesh name is used. No scene: the node is a root.
        assert_eq!(object.name, "tri");
        assert_eq!(object.material, None);
        let mesh = object.mesh.as_deref().unwrap();
        assert_eq!((mesh.vertex_count(), mesh.face_count()), (3, 1));
        assert_eq!(mesh.face(0), &[0, 1, 2]);
        assert_eq!(mesh.face_normal(0), Vec3::Z);
        assert!(!mesh.has_uvs());
    }

    #[test]
    fn cube_in_a_glb_with_a_node_tree() {
        // Flat shaded: 24 split vertices, as exporters write them.
        let source = primitives::cube(2.0).triangulate(crate::render::Normals::Flat);
        let mut bin = Bin::default();
        let (p_at, p_len) = bin.floats(source.positions.as_flattened());
        let (t_at, t_len) = bin.floats(source.uvs.as_flattened());
        let indices: Vec<u8> = source
            .indices
            .iter()
            .flat_map(|i| i.to_le_bytes())
            .collect();
        let (i_at, i_len) = bin.push(&indices);
        let half = 0.5f32.sqrt();
        let json = format!(
            r#"{{
            "asset": {{"version": "2.0"}},
            "scene": 0,
            "scenes": [{{"nodes": [0, 3]}}, {{"nodes": [4]}}],
            "nodes": [
                {{"name": "root", "translation": [1, 2, 3], "children": [1, 2]}},
                {{"name": "turned", "rotation": [0, {half}, 0, {half}], "scale": [2, 2, 2], "mesh": 0}},
                {{"name": "by matrix", "matrix": [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,5,0,1], "mesh": 0}},
                {{"name": "second root"}},
                {{"name": "other scene"}}],
            "meshes": [{{"primitives": [{{
                "attributes": {{"POSITION": 0, "TEXCOORD_0": 1}}, "indices": 2, "material": 0}}]}}],
            "materials": [{{"name": "red", "pbrMetallicRoughness": {{
                "baseColorFactor": [1, 0, 0, 0.5], "metallicFactor": 0.25}}}}],
            "buffers": [{{"byteLength": {}}}],
            "bufferViews": [
                {{"buffer": 0, "byteOffset": {p_at}, "byteLength": {p_len}}},
                {{"buffer": 0, "byteOffset": {t_at}, "byteLength": {t_len}}},
                {{"buffer": 0, "byteOffset": {i_at}, "byteLength": {i_len}}}],
            "accessors": [
                {{"bufferView": 0, "componentType": 5126, "count": 24, "type": "VEC3"}},
                {{"bufferView": 1, "componentType": 5126, "count": 24, "type": "VEC2"}},
                {{"bufferView": 2, "componentType": 5125, "count": 36, "type": "SCALAR"}}]
            }}"#,
            bin.0.len()
        );
        let scene = import(&glb(&json, &bin.0), no_files).unwrap();
        let names: Vec<(&str, usize)> = scene
            .hierarchy()
            .into_iter()
            .map(|(id, depth)| (scene.get(id).unwrap().name.as_str(), depth))
            .collect();
        assert_eq!(
            names,
            [
                ("root", 0),
                ("turned", 1),
                ("by matrix", 1),
                ("second root", 0)
            ]
        );
        let ids: Vec<ObjectId> = scene.hierarchy().into_iter().map(|h| h.0).collect();

        let turned = scene.get(ids[1]).unwrap();
        let mesh = turned.mesh.as_deref().unwrap();
        // The split vertices are merged again: a closed cube of triangles.
        assert_eq!((mesh.vertex_count(), mesh.face_count()), (8, 12));
        assert_closed(mesh, 2);
        assert!((mesh.signed_volume() - 8.0).abs() < 1e-4);
        assert_eq!(mesh.uvs().unwrap().len(), 36);
        assert_eq!(scene.material(turned.material).name, "red");
        assert_eq!(scene.material(turned.material).base_color, [1.0, 0.0, 0.0, 0.5]);
        assert_eq!(
            (scene.material(turned.material).metallic, scene.material(turned.material).roughness),
            (0.25, 1.0)
        );
        assert_eq!(turned.transform.scale, Vec3::splat(2.0));
        // Local +x: a quarter turn around y gives -z, times 2, plus the
        // parent offset.
        let world = scene.world_matrix(ids[1]);
        assert!(close(
            world.transform_point(Vec3::X),
            Vec3::new(1.0, 2.0, 1.0)
        ));

        let by_matrix = scene.get(ids[2]).unwrap();
        assert_eq!(by_matrix.transform.translation, Vec3::new(0.0, 5.0, 0.0));
        assert!(close(
            scene.world_matrix(ids[2]).transform_point(Vec3::ZERO),
            Vec3::new(1.0, 7.0, 3.0)
        ));
        // Both nodes use the same glTF mesh, so they share one mesh.
        assert!(Arc::ptr_eq(
            turned.mesh.as_ref().unwrap(),
            by_matrix.mesh.as_ref().unwrap()
        ));
        assert!(scene.get(ids[3]).unwrap().mesh.is_none());
    }

    #[test]
    fn textured_quad_with_external_buffer_and_embedded_png() {
        let png = base64_decode(PNG).unwrap();
        // Position and UV in one view with a stride; u8 indices; the PNG
        // in the same buffer.
        let mut bin = Bin::default();
        #[rustfmt::skip]
        let (v_at, v_len) = bin.floats(&[
            0.0, 0.0, 0.0,  0.0, 1.0,
            1.0, 0.0, 0.0,  1.0, 1.0,
            1.0, 1.0, 0.0,  1.0, 0.0,
            0.0, 1.0, 0.0,  0.0, 0.0,
        ]);
        let (i_at, i_len) = bin.push(&[0, 1, 2, 0, 2, 3]);
        let (png_at, png_len) = bin.push(&png);
        let json = format!(
            r#"{{
            "asset": {{"version": "2.0"}},
            "scenes": [{{"nodes": [0]}}],
            "nodes": [{{"name": "quad", "mesh": 0}}],
            "meshes": [{{"primitives": [
                {{"attributes": {{"POSITION": 0, "TEXCOORD_0": 1}}, "indices": 2, "material": 0}},
                {{"attributes": {{"POSITION": 0}}, "material": 1, "mode": 4}},
                {{"attributes": {{"POSITION": 0}}, "mode": 1}}]}}],
            "materials": [
                {{"name": "photo", "pbrMetallicRoughness": {{"baseColorTexture": {{"index": 1}}, "roughnessFactor": 0.5}}}},
                {{"pbrMetallicRoughness": {{"baseColorTexture": {{"index": 0}}}}}}],
            "textures": [{{"source": 1}}, {{"source": 0}}],
            "images": [
                {{"bufferView": 3, "mimeType": "image/png", "name": "pixel"}},
                {{"uri": "data:image/png;base64,{PNG}"}},
                {{"uri": "missing.jpg"}}],
            "buffers": [{{"byteLength": {}, "uri": "quad%20data.bin"}}],
            "bufferViews": [
                {{"buffer": 0, "byteOffset": {v_at}, "byteLength": {v_len}, "byteStride": 20}},
                {{"buffer": 0, "byteOffset": {i_at}, "byteLength": {i_len}}},
                {{"buffer": 0, "byteOffset": 0, "byteLength": 0}},
                {{"buffer": 0, "byteOffset": {png_at}, "byteLength": {png_len}}}],
            "accessors": [
                {{"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3"}},
                {{"bufferView": 0, "byteOffset": 12, "componentType": 5126, "count": 4, "type": "VEC2"}},
                {{"bufferView": 1, "componentType": 5121, "count": 6, "type": "SCALAR"}}]
            }}"#,
            bin.0.len()
        );
        let mut asked = Vec::new();
        let scene = import_gltf(&json, |uri| {
            asked.push(uri.to_string());
            (uri == "quad data.bin").then(|| bin.0.clone())
        })
        .unwrap();
        assert_eq!(asked, ["quad data.bin", "missing.jpg"]);

        // Texture i is image i, with the encoded bytes kept.
        assert_eq!(scene.textures.len(), 3);
        assert_eq!(
            (
                scene.textures[0].name.as_str(),
                scene.textures[0].mime.as_str()
            ),
            ("pixel", "image/png")
        );
        assert_eq!(scene.textures[0].encoded, png);
        assert_eq!(scene.textures[1].encoded, png);
        assert_eq!(scene.textures[1].mime, "image/png");
        assert_eq!(scene.textures[2].name, "missing.jpg");
        assert!(scene.textures[2].encoded.is_empty());

        // Two triangle primitives: the node gets one child per primitive.
        // The line primitive is skipped.
        let order = scene.hierarchy();
        let names: Vec<&str> = order
            .iter()
            .map(|h| scene.get(h.0).unwrap().name.as_str())
            .collect();
        assert_eq!(names, ["quad", "quad.0", "quad.1"]);
        assert!(scene.get(order[0].0).unwrap().mesh.is_none());
        let textured = scene.get(order[1].0).unwrap();
        // glTF texture 1 points at image 0.
        assert_eq!(scene.material(textured.material).base_map.map(|t| t.image), Some(0));
        assert_eq!(scene.material(textured.material).roughness, 0.5);
        let mesh = textured.mesh.as_deref().unwrap();
        assert_eq!((mesh.vertex_count(), mesh.face_count()), (4, 2));
        assert_eq!(mesh.face(1), &[0, 2, 3]);
        assert_eq!(
            mesh.face_uvs(1).unwrap(),
            &[[0.0, 1.0], [1.0, 0.0], [0.0, 0.0]]
        );
        assert_eq!(mesh.face_normal(0), Vec3::Z);
        // The second primitive has no indices: vertices 0, 1, 2 make one
        // triangle, the fourth vertex is left over.
        let plain = scene.get(order[2].0).unwrap();
        assert_eq!(scene.material(plain.material).base_map.map(|t| t.image), Some(1));
        assert_eq!(plain.mesh.as_deref().unwrap().face_count(), 1);
        assert!(!plain.mesh.as_deref().unwrap().has_uvs());
        // The scene with textures survives the scene file format.
        assert_eq!(Scene::load(&scene.save()).unwrap(), scene);
    }

    #[test]
    fn strips_fans_and_normalized_uvs() {
        let mut bin = Bin::default();
        // A square as four corners: 0 1 / 3 2 around the centre.
        let (p_at, p_len) =
            bin.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0]);
        let (t_at, t_len) = bin.u16s(&[0, 0, 65535, 0, 65535, 65535, 0, 65535]);
        let (s_at, s_len) = bin.u16s(&[0, 1, 3, 2]);
        let json = format!(
            r#"{{
            "nodes": [{{"mesh": 0}}],
            "meshes": [{{"primitives": [
                {{"attributes": {{"POSITION": 0, "TEXCOORD_0": 1}}, "indices": 2, "mode": 5}},
                {{"attributes": {{"POSITION": 0}}, "mode": 6}}]}}],
            "buffers": [{{"byteLength": {}}}],
            "bufferViews": [
                {{"buffer": 0, "byteOffset": {p_at}, "byteLength": {p_len}}},
                {{"buffer": 0, "byteOffset": {t_at}, "byteLength": {t_len}}},
                {{"buffer": 0, "byteOffset": {s_at}, "byteLength": {s_len}}}],
            "accessors": [
                {{"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3"}},
                {{"bufferView": 1, "componentType": 5123, "normalized": true, "count": 4, "type": "VEC2"}},
                {{"bufferView": 2, "componentType": 5123, "count": 4, "type": "SCALAR"}}]
            }}"#,
            bin.0.len()
        );
        let scene = import(&glb(&json, &bin.0), no_files).unwrap();
        let meshes: Vec<&PolyMesh> = scene
            .iter()
            .filter_map(|(_, o)| o.mesh.as_deref())
            .collect();
        assert_eq!(meshes.len(), 2);
        for mesh in &meshes {
            assert_eq!(mesh.face_count(), 2);
            let report = mesh.validate().unwrap();
            assert!(report.is_manifold(), "{report:?}");
            assert!((0..2).all(|f| mesh.face_normal(f) == Vec3::Z));
        }
        assert_eq!(
            meshes[0].face_uvs(0).unwrap(),
            &[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]
        );
    }

    #[test]
    fn normals_are_read_per_corner_and_kept() {
        let mut bin = Bin::default();
        // A square of two triangles that share an edge (0 2), with smooth
        // normals that lean out, and a second copy of corner 2 with a
        // normal of its own (a hard edge in the file).
        let (p_at, p_len) = bin.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0]);
        let s = 0.6f32;
        let c = (1.0 - s * s).sqrt();
        let (n_at, n_len) = bin.floats(&[-s, 0.0, c, s, 0.0, c, s, 0.0, c, -s, 0.0, c, 0.0, 0.0, 1.0]);
        let (i_at, i_len) = bin.u16s(&[0, 1, 2, 0, 4, 3]);
        let json = format!(
            r#"{{
            "nodes": [{{"mesh": 0}}, {{"mesh": 1}}],
            "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0, "NORMAL": 1}}, "indices": 2}}]}},
                       {{"primitives": [{{"attributes": {{"POSITION": 0}}, "indices": 2}}]}}],
            "buffers": [{{"byteLength": {}}}],
            "bufferViews": [
                {{"buffer": 0, "byteOffset": {p_at}, "byteLength": {p_len}}},
                {{"buffer": 0, "byteOffset": {n_at}, "byteLength": {n_len}}},
                {{"buffer": 0, "byteOffset": {i_at}, "byteLength": {i_len}}}],
            "accessors": [
                {{"bufferView": 0, "componentType": 5126, "count": 5, "type": "VEC3"}},
                {{"bufferView": 1, "componentType": 5126, "count": 5, "type": "VEC3"}},
                {{"bufferView": 2, "componentType": 5123, "count": 6, "type": "SCALAR"}}]
            }}"#,
            bin.0.len()
        );
        let scene = import(&glb(&json, &bin.0), no_files).unwrap();
        let meshes: Vec<&PolyMesh> = scene.iter().filter_map(|(_, o)| o.mesh.as_deref()).collect();
        let (with, without) = (meshes[0], meshes[1]);
        // the position of corner 2 and 4 is the same: one vertex
        assert_eq!(with.vertex_count(), 4);
        assert!(!without.has_normals(), "a primitive without NORMAL has no normals of its own");
        let normals = with.normals().expect("the file's normals");
        assert_eq!(normals.len(), 6);
        assert_eq!(normals[0], Vec3::new(-s, 0.0, c));
        assert_eq!(normals[4], Vec3::new(0.0, 0.0, 1.0));
        // drawn with them: the shared vertex at (1, 1) is split, the one
        // at (0, 0) is not
        let tris = with.triangulate(Normals::Own);
        assert_eq!(tris.positions.len(), 5);
        assert!(tris.normals.contains(&[-s, 0.0, c]));
        // flat and computed smooth normals do not use them
        assert!(with.triangulate(Normals::Smooth).normals.iter().all(|n| (n[2] - 1.0).abs() < 1e-6));
        // export writes them, and they come back
        let again = import(&crate::gltf_export::export_glb(&scene), no_files).unwrap();
        let back = again.iter().find_map(|(_, o)| o.mesh.as_deref().filter(|m| m.has_normals())).unwrap();
        let tris_back = back.triangulate(Normals::Own);
        assert_eq!(tris_back.normals.len(), tris.normals.len());
        for n in &tris.normals {
            assert!(tris_back.normals.iter().any(|m| (0..3).all(|k| (m[k] - n[k]).abs() < 1e-6)));
        }
    }

    #[test]
    fn rigged_sample_with_maps_skin_and_animations() {
        let scene = import(&crate::sample::rigged(), no_files).unwrap();
        let id = |name: &str| scene.iter().find(|(_, o)| o.name == name).map(|(id, _)| id).unwrap();
        let (body, boxed, root, tip) = (id("Body"), id("Box"), id("Root"), id("Tip"));
        // texture 0 points at image 1 (the 2x2 PNG), with its sampler
        assert_eq!(scene.textures.len(), 2);
        assert_eq!(scene.textures[1].name, "checker");
        let painted = scene.object_material(body);
        assert_eq!(painted.name, "Painted");
        let map = painted.base_map.unwrap();
        assert_eq!(map.image, 1);
        assert_eq!(map.sampler, Sampler { wrap: [Wrap::Clamp, Wrap::Mirror], nearest: true });
        assert_eq!(map.transform.scale, [2.0, 1.0]);
        assert_eq!((painted.roughness, painted.metallic, painted.emissive), (0.25, 0.0, [0.1; 3]));
        let plain = scene.object_material(boxed);
        assert_eq!((plain.name.as_str(), plain.base_color, plain.metallic), ("Plain", [1.0, 1.0, 0.0, 0.5], 1.0));
        assert_eq!((plain.alpha, plain.double_sided), (AlphaMode::Blend, true));
        assert_eq!(scene.materials.len(), 2);
        // the skin: two joints, weights per merged vertex
        assert_eq!(scene.skins.len(), 1);
        assert_eq!(scene.skins[0].joints, [root, tip]);
        let binding = scene.get(body).unwrap().skin.clone().unwrap();
        assert_eq!(binding.weights.joints.len(), 6);
        assert_eq!(binding.weights.weights[2], [0.5, 0.5, 0.0, 0.0]);
        // the animations
        assert_eq!(scene.animations.len(), 2);
        assert_eq!(scene.active_animation, Some(0));
        let wave = &scene.animations[0];
        assert_eq!((wave.name.as_str(), wave.range), ("Wave", (0.0, 1.0)));
        assert_eq!(wave.channels.len(), 2);
        assert_eq!(wave.channels[1].keys[0].interp, Interp::Step);
        let grow = &scene.animations[1];
        assert_eq!(grow.channels[0].keys[0].interp, Interp::Cubic);
        // play Wave at 1 s: the tip turns a quarter, the top of the body
        // swings to -x; the box jumped up (STEP)
        let mut posed = scene.clone();
        assert!(posed.play(0, 1.0));
        let top = posed.skinned_positions(body).unwrap()[4];
        assert!(top.distance(Vec3::new(-1.0, 0.5, 0.0)) < 1e-4, "{top:?}");
        assert_eq!(posed.get(boxed).unwrap().transform.translation, Vec3::new(3.0, 2.0, 0.0));
        let mut half = scene.clone();
        half.play(0, 0.5);
        assert_eq!(half.get(boxed).unwrap().transform.translation, Vec3::new(3.0, 0.0, 0.0));
        // Grow at 1 s: half way on a flat-tangent cubic is the middle
        let mut grown = scene.clone();
        grown.play(1, 1.0);
        assert!(grown.get(boxed).unwrap().transform.scale.distance(Vec3::splat(2.0)) < 1e-5);
        // everything survives the scene file
        assert_eq!(Scene::load(&scene.save()).unwrap(), scene);
    }

    #[test]
    fn bad_files_give_errors() {
        assert!(import(b"glTF\x01\0\0\0", no_files).is_err());
        assert!(import(b"not json", no_files).is_err());
        assert!(import(&[0xff, 0xfe], no_files).is_err());
        assert!(import_glb(&glb("{}", &[])[..20], no_files).is_err());
        // An empty document is an empty scene.
        assert!(import(&glb("{}", &[]), no_files).unwrap().is_empty());

        let file = |accessor: &str, buffer: &str| {
            format!(
                r#"{{"nodes": [{{"mesh": 0}}],
                "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0}}}}]}}],
                "buffers": [{{"byteLength": 36{buffer}}}],
                "bufferViews": [{{"buffer": 0, "byteLength": 36}}],
                "accessors": [{{"bufferView": 0, "componentType": 5126, "type": "VEC3", {accessor}}}]}}"#
            )
        };
        let bin = [0u8; 36];
        assert!(import(&glb(&file("\"count\": 3", ""), &bin), no_files).is_ok());
        let err = |accessor: &str, buffer: &str| {
            import(&glb(&file(accessor, buffer), &bin), no_files).unwrap_err()
        };
        assert!(err("\"count\": 4", "").contains("outside"));
        assert!(err("\"count\": 3, \"sparse\": {}", "").contains("sparse"));
        assert!(err("\"count\": 3, \"byteOffset\": 99", "").contains("outside"));
        assert!(err("\"count\": 3", ", \"uri\": \"gone.bin\"").contains("gone.bin"));
        assert!(err("\"count\": 3", ", \"uri\": \"data:text/plain,abc\"").contains("base64"));
        // A loop in the node tree ends.
        let looped =
            r#"{"scenes": [{"nodes": [0]}], "nodes": [{"children": [1]}, {"children": [0]}]}"#;
        assert_eq!(import_gltf(looped, no_files).unwrap().len(), 2);
    }
}
