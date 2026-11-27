//! glTF 2.0 import: `.gltf` (JSON) and `.glb` (binary).
//!
//! glTF has the same axes (right-handed, y up) and the same UV origin (top
//! left) as this crate, so nothing is flipped.
//!
//! What is read:
//! - The default scene and its node tree, with TRS or matrix transforms (a
//!   matrix is split into TRS; shear is lost).
//! - Meshes with triangle primitives (lists, strips and fans): `POSITION`,
//!   `TEXCOORD_0`, and indices of any allowed type, or none. Vertices with
//!   exactly the same position are merged per primitive, so the result is
//!   an editable surface and not loose triangles.
//! - Materials: base colour factor, metallic and roughness factors, and the
//!   base colour texture.
//! - Images, as encoded bytes in `Scene::textures` (texture `i` is glTF
//!   image `i`). The app decodes them.
//!
//! What is not read: normals and tangents (normals come from the faces),
//! vertex colours, more UV sets, skins, animations, cameras, lights,
//! extensions, point and line primitives. Sparse accessors are refused
//! with an error.

use crate::json::Json;
use crate::math::{Mat4, Quat, Transform, Vec3};
use crate::polymesh::PolyMesh;
use crate::scene::{Material, Object, ObjectId, Scene, Texture};
use crate::util::{base64_decode, fast_map};
use std::sync::Arc;

const GLB_MAGIC: &[u8; 4] = b"glTF";
const CHUNK_JSON: u32 = 0x4e4f_534a;
const CHUNK_BIN: u32 = 0x004e_4942;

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
fn sniff_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        "image/jpeg"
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
    /// Components per element (3 for VEC3).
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
        let b = &self.data[i * self.stride..];
        match self.component {
            5121 => u32::from(b[0]),
            5123 => u32::from(u16::from_le_bytes([b[0], b[1]])),
            _ => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        }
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

struct Importer {
    root: Json,
    buffers: Vec<Vec<u8>>,
    scene: Scene,
    /// Per glTF mesh: its primitives as (mesh, material index). Filled on
    /// first use, so two nodes with the same glTF mesh share the data.
    meshes: Vec<Option<Primitives>>,
}

/// The primitives of one glTF mesh: (mesh, material index).
type Primitives = Vec<(Arc<PolyMesh>, Option<usize>)>;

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
        };
        importer.meshes.resize(importer.list("meshes").len(), None);
        importer.images(resolve)?;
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

    fn material(&self, index: Option<usize>) -> Material {
        let Some(m) = index.and_then(|i| self.list("materials").get(i)) else {
            return Material::default();
        };
        let pbr = m.get("pbrMetallicRoughness");
        let pbr_field = |key: &str| pbr.and_then(|p| p.get(key));
        let factor = |key: &str| pbr_field(key).and_then(Json::as_f64).unwrap_or(1.0) as f32;
        let mut base_color = [1.0f32; 4];
        let given = pbr_field("baseColorFactor").map_or(&[][..], Json::items);
        for (slot, value) in base_color.iter_mut().zip(given) {
            *slot = value.as_f64().unwrap_or(1.0) as f32;
        }
        // A glTF texture names an image; our texture list is the image list.
        let texture = pbr_field("baseColorTexture")
            .and_then(|t| t.get("index")?.as_usize())
            .and_then(|t| self.list("textures").get(t)?.get("source")?.as_usize())
            .filter(|&image| image < self.scene.textures.len());
        Material {
            name: m
                .get("name")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string(),
            base_color,
            metallic: factor("metallicFactor"),
            roughness: factor("roughnessFactor"),
            texture,
        }
    }

    /// Turns one primitive into a mesh. `None` for a primitive that is not
    /// made of triangles.
    fn primitive(&self, prim: &Json) -> Result<Option<PolyMesh>, String> {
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
        let uvs = match attribute("TEXCOORD_0") {
            Some(a) => {
                Some(self.accessor(a)?).filter(|a| a.width == 2 && a.count >= positions.count)
            }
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
                *merged.entry(key).or_insert_with(|| mesh.add_vertex(p))
            })
            .collect();
        let uv = |i: u32| {
            uvs.as_ref().map_or([0.0; 2], |a| {
                [a.float(i as usize, 0), a.float(i as usize, 1)]
            })
        };
        let mut triangle = |a: u32, b: u32, c: u32| {
            let v = [a, b, c].map(|i| vertex_of[i as usize]);
            if v[0] != v[1] && v[1] != v[2] && v[2] != v[0] {
                mesh.push_face(&v, &[uv(a), uv(b), uv(c)]);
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
        Ok(Some(mesh))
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
            if let Some(mesh) = self.primitive(prim)? {
                out.push((
                    Arc::new(mesh),
                    prim.get("material").and_then(Json::as_usize),
                ));
            }
        }
        if let Some(slot) = self.meshes.get_mut(index) {
            *slot = Some(out.clone());
        }
        Ok(out)
    }

    fn transform(node: &Json) -> Transform {
        let floats = |key: &str| -> Vec<f32> {
            let items = node.get(key).map_or(&[][..], Json::items);
            items
                .iter()
                .map(|v| v.as_f64().unwrap_or(0.0) as f32)
                .collect()
        };
        if let Ok(m) = <[f32; 16]>::try_from(floats("matrix")) {
            return Mat4(m).decompose();
        }
        let mut t = Transform::IDENTITY;
        if let [x, y, z] = floats("translation")[..] {
            t.translation = Vec3::new(x, y, z);
        }
        if let [x, y, z, w] = floats("rotation")[..] {
            t.rotation = Quat::new(x, y, z, w).normalize();
        }
        if let [x, y, z] = floats("scale")[..] {
            t.scale = Vec3::new(x, y, z);
        }
        t
    }

    /// Builds the scene from the node tree.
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
            if let [(mesh, material)] = &prims[..] {
                object.mesh = Some(mesh.clone());
                object.material = self.material(*material);
            }
            let id = self.scene.add(object, parent);
            if prims.len() > 1 {
                for (k, (mesh, material)) in prims.iter().enumerate() {
                    let mut part = Object::new(format!("{name}.{k}"));
                    part.mesh = Some(mesh.clone());
                    part.material = self.material(*material);
                    self.scene.add(part, Some(id));
                }
            }
            stack.extend(children_of(&node).into_iter().rev().map(|c| (c, Some(id))));
        }
        Ok(self.scene)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives;
    use crate::testutil::assert_closed;
    use crate::util::base64_encode;

    /// A 1x1 PNG.
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

    /// Builds a binary buffer; each `push` returns (offset, length).
    #[derive(Default)]
    struct Bin(Vec<u8>);

    impl Bin {
        fn push(&mut self, bytes: &[u8]) -> (usize, usize) {
            while !self.0.len().is_multiple_of(4) {
                self.0.push(0);
            }
            self.0.extend_from_slice(bytes);
            (self.0.len() - bytes.len(), bytes.len())
        }

        fn floats(&mut self, values: &[f32]) -> (usize, usize) {
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            self.push(&bytes)
        }

        fn u16s(&mut self, values: &[u16]) -> (usize, usize) {
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            self.push(&bytes)
        }
    }

    /// Packs JSON and a binary chunk into a GLB file.
    fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
        let mut json = json.as_bytes().to_vec();
        while !json.len().is_multiple_of(4) {
            json.push(b' ');
        }
        let mut bin = bin.to_vec();
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut out = GLB_MAGIC.to_vec();
        for word in [2, total as u32, json.len() as u32, CHUNK_JSON] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out.extend_from_slice(&json);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&CHUNK_BIN.to_le_bytes());
        out.extend_from_slice(&bin);
        out
    }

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
        assert_eq!(object.material, Material::default());
        let mesh = object.mesh.as_deref().unwrap();
        assert_eq!((mesh.vertex_count(), mesh.face_count()), (3, 1));
        assert_eq!(mesh.face(0), &[0, 1, 2]);
        assert_eq!(mesh.face_normal(0), Vec3::Z);
        assert!(!mesh.has_uvs());
    }

    #[test]
    fn cube_in_a_glb_with_a_node_tree() {
        // Flat shaded: 24 split vertices, as exporters write them.
        let source = primitives::cube(2.0).triangulate(false);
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
        assert_eq!(turned.material.name, "red");
        assert_eq!(turned.material.base_color, [1.0, 0.0, 0.0, 0.5]);
        assert_eq!(
            (turned.material.metallic, turned.material.roughness),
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
        assert_eq!(textured.material.texture, Some(0));
        assert_eq!(textured.material.roughness, 0.5);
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
        assert_eq!(plain.material.texture, Some(1));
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
