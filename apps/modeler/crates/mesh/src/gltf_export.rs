//! glTF 2.0 export as one `.glb` file (JSON and binary chunk, images
//! inside).
//!
//! What is written:
//! - Every object as a node with its name, translation, rotation and
//!   scale, in the scene's tree.
//! - Each mesh as triangles (`POSITION`, `NORMAL`, `TEXCOORD_0` when it
//!   has UVs) with the mesh's own normals (those of an imported file), or
//!   flat normals when it has none, and `JOINTS_0` / `WEIGHTS_0` when the
//!   object has a skin whose weights fit the mesh.
//! - Every material with its factors, alpha mode, double-sided and the
//!   five maps; a map's sampler and its `KHR_texture_transform`. Images
//!   are written with their encoded bytes (an image without them is left
//!   out).
//! - Skins (joints and inverse bind matrices).
//! - Animations: the channels of objects (translation, rotation, scale).
//!   A channel whose keys all have one interpolation keeps it (LINEAR,
//!   STEP, CUBICSPLINE). Mixed keys become CUBICSPLINE: a linear part gets
//!   the tangents of its straight line, and a step gets one more key just
//!   before the next one. Channels of materials are not written (glTF
//!   needs the extension KHR_animation_pointer for them).

use crate::animation::{Channel, Interp, Key, Property, Target};
use crate::gltf::{CHUNK_BIN, CHUNK_JSON, GLB_MAGIC, sniff_mime};
use crate::material::{MapSlot, TexRef, Wrap};
use crate::render::Normals;
use crate::scene::{ObjectId, Scene};
use std::collections::HashMap;
use std::fmt::Write as _;

/// A JSON string with quotes.
fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Numbers as a JSON array.
fn array(values: &[f32]) -> String {
    let items: Vec<String> = values.iter().map(|v| if v.is_finite() { v.to_string() } else { "0".to_string() }).collect();
    format!("[{}]", items.join(","))
}

/// The binary chunk and the views and accessors into it.
#[derive(Default)]
struct Bin {
    bytes: Vec<u8>,
    views: Vec<String>,
    accessors: Vec<String>,
}

impl Bin {
    /// A buffer view of `data`, 4-byte aligned; returns its index.
    fn view(&mut self, data: &[u8], target: Option<u32>) -> usize {
        while !self.bytes.len().is_multiple_of(4) {
            self.bytes.push(0);
        }
        let target = target.map_or(String::new(), |t| format!(",\"target\":{t}"));
        self.views.push(format!("{{\"buffer\":0,\"byteOffset\":{},\"byteLength\":{}{target}}}", self.bytes.len(), data.len()));
        self.bytes.extend_from_slice(data);
        self.views.len() - 1
    }

    /// An accessor of floats, `width` per element (`kind` is its type).
    fn floats(&mut self, values: &[f32], width: usize, kind: &str, min_max: bool, target: Option<u32>) -> usize {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes, target);
        let count = values.len() / width;
        let mut bounds = String::new();
        if min_max && count > 0 {
            let mut lo = vec![f32::MAX; width];
            let mut hi = vec![f32::MIN; width];
            for e in values.chunks(width) {
                for (d, v) in e.iter().enumerate() {
                    lo[d] = lo[d].min(*v);
                    hi[d] = hi[d].max(*v);
                }
            }
            bounds = format!(",\"min\":{},\"max\":{}", array(&lo), array(&hi));
        }
        self.accessors.push(format!("{{\"bufferView\":{view},\"componentType\":5126,\"count\":{count},\"type\":\"{kind}\"{bounds}}}"));
        self.accessors.len() - 1
    }

    /// An accessor of unsigned integers (`component`: 5121 u8, 5123 u16,
    /// 5125 u32).
    fn uints(&mut self, values: &[u32], component: u32, width: usize, kind: &str, target: Option<u32>) -> usize {
        let bytes: Vec<u8> = match component {
            5121 => values.iter().map(|&v| v as u8).collect(),
            5123 => values.iter().flat_map(|&v| (v as u16).to_le_bytes()).collect(),
            _ => values.iter().flat_map(|v| v.to_le_bytes()).collect(),
        };
        let view = self.view(&bytes, target);
        let count = values.len() / width;
        self.accessors.push(format!("{{\"bufferView\":{view},\"componentType\":{component},\"count\":{count},\"type\":\"{kind}\"}}"));
        self.accessors.len() - 1
    }
}

fn wrap_code(w: Wrap) -> u32 {
    match w {
        Wrap::Repeat => 10497,
        Wrap::Clamp => 33071,
        Wrap::Mirror => 33648,
    }
}

/// The keys of a channel as one glTF sampler: (interpolation, times,
/// values with tangents for CUBICSPLINE).
fn sampler_keys(c: &Channel) -> (&'static str, Vec<f32>, Vec<f32>) {
    let n = c.property.dims();
    let keys = &c.keys;
    let same = keys.windows(2).all(|w| w[0].interp == w[1].interp) || keys.len() < 2;
    let push = |out: &mut Vec<f32>, v: [f32; 4]| out.extend_from_slice(&v[..n]);
    if same {
        let interp = keys.first().map_or(Interp::Linear, |k| k.interp);
        let times = keys.iter().map(|k| k.time).collect();
        let mut values = Vec::new();
        for k in keys {
            if interp == Interp::Cubic {
                push(&mut values, k.in_tangent);
                push(&mut values, k.value);
                push(&mut values, k.out_tangent);
            } else {
                push(&mut values, k.value);
            }
        }
        let name = match interp {
            Interp::Linear => "LINEAR",
            Interp::Step => "STEP",
            Interp::Cubic => "CUBICSPLINE",
        };
        return (name, times, values);
    }
    // mixed: everything as cubic keys
    let slope = |a: &Key, b: &Key| -> [f32; 4] {
        let dt = (b.time - a.time).max(1e-6);
        std::array::from_fn(|d| (b.value[d] - a.value[d]) / dt)
    };
    let mut out: Vec<Key> = Vec::new();
    for (i, k) in keys.iter().enumerate() {
        let mut key = *k;
        key.in_tangent = match i.checked_sub(1).map(|p| &keys[p]) {
            Some(p) if p.interp == Interp::Linear => slope(p, k),
            Some(p) if p.interp == Interp::Step => [0.0; 4],
            _ => k.in_tangent,
        };
        let next = keys.get(i + 1);
        key.out_tangent = match (k.interp, next) {
            (Interp::Linear, Some(nx)) => slope(k, nx),
            (Interp::Step, _) => [0.0; 4],
            _ => k.out_tangent,
        };
        out.push(key);
        if let (Interp::Step, Some(nx)) = (k.interp, next) {
            // hold the value until just before the next key
            let held = (nx.time - 1e-3).max(k.time + (nx.time - k.time) * 0.5);
            out.push(Key { time: held, value: k.value, interp: Interp::Cubic, in_tangent: [0.0; 4], out_tangent: [0.0; 4] });
        }
    }
    let times = out.iter().map(|k| k.time).collect();
    let mut values = Vec::new();
    for k in &out {
        push(&mut values, k.in_tangent);
        push(&mut values, k.value);
        push(&mut values, k.out_tangent);
    }
    ("CUBICSPLINE", times, values)
}

/// Packs JSON and a binary chunk into a GLB file.
pub fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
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

/// Writes the scene as a `.glb` file.
pub fn export_glb(scene: &Scene) -> Vec<u8> {
    let mut bin = Bin::default();
    // nodes in tree order
    let order = scene.hierarchy();
    let node_of: HashMap<ObjectId, usize> = order.iter().enumerate().map(|(i, (id, _))| (*id, i)).collect();
    // images with bytes
    let mut images = Vec::new();
    let mut image_of: HashMap<usize, usize> = HashMap::new();
    for (i, t) in scene.textures.iter().enumerate() {
        if t.encoded.is_empty() {
            continue;
        }
        let view = bin.view(&t.encoded, None);
        let mime = if t.mime.is_empty() { sniff_mime(&t.encoded) } else { t.mime.as_str() };
        let mime = if mime.is_empty() { "image/png" } else { mime };
        images.push(format!("{{\"name\":{},\"bufferView\":{view},\"mimeType\":{}}}", string(&t.name), string(mime)));
        image_of.insert(i, images.len() - 1);
    }
    // a texture per image and sampler
    let mut samplers: Vec<String> = Vec::new();
    let mut textures: Vec<String> = Vec::new();
    let mut texture_of: HashMap<(usize, crate::material::Sampler), usize> = HashMap::new();
    let mut transforms = false;
    let mut texture_info = |t: &TexRef, extra: &str| -> Option<String> {
        let image = *image_of.get(&t.image)?;
        let texture = *texture_of.entry((image, t.sampler)).or_insert_with(|| {
            let filter = if t.sampler.nearest { 9728 } else { 9729 };
            samplers.push(format!("{{\"magFilter\":{filter},\"wrapS\":{},\"wrapT\":{}}}", wrap_code(t.sampler.wrap[0]), wrap_code(t.sampler.wrap[1])));
            textures.push(format!("{{\"source\":{image},\"sampler\":{}}}", samplers.len() - 1));
            textures.len() - 1
        });
        let mut s = format!("{{\"index\":{texture},\"texCoord\":{}{extra}", t.uv_set);
        if !t.transform.is_identity() {
            transforms = true;
            let tr = &t.transform;
            let _ = write!(s, ",\"extensions\":{{\"KHR_texture_transform\":{{\"offset\":{},\"rotation\":{},\"scale\":{}}}}}", array(&tr.offset), tr.rotation, array(&tr.scale));
        }
        s.push('}');
        Some(s)
    };
    let mut materials = Vec::new();
    for m in &scene.materials {
        let mut pbr = format!("\"baseColorFactor\":{},\"metallicFactor\":{},\"roughnessFactor\":{}", array(&m.base_color), m.metallic, m.roughness);
        let mut out = format!("{{\"name\":{}", string(&m.name));
        for (slot, t) in m.maps() {
            let extra = match slot {
                MapSlot::Normal => format!(",\"scale\":{}", m.normal_scale),
                MapSlot::Occlusion => format!(",\"strength\":{}", m.occlusion_strength),
                _ => String::new(),
            };
            let Some(info) = texture_info(t, &extra) else { continue };
            match slot {
                MapSlot::BaseColor => pbr.push_str(&format!(",\"baseColorTexture\":{info}")),
                MapSlot::MetallicRoughness => pbr.push_str(&format!(",\"metallicRoughnessTexture\":{info}")),
                MapSlot::Normal => out.push_str(&format!(",\"normalTexture\":{info}")),
                MapSlot::Occlusion => out.push_str(&format!(",\"occlusionTexture\":{info}")),
                MapSlot::Emissive => out.push_str(&format!(",\"emissiveTexture\":{info}")),
            }
        }
        let _ = write!(out, ",\"pbrMetallicRoughness\":{{{pbr}}},\"emissiveFactor\":{}", array(&m.emissive.map(|c| c.min(1.0))));
        match m.alpha {
            crate::AlphaMode::Opaque => {}
            crate::AlphaMode::Mask(c) => {
                let _ = write!(out, ",\"alphaMode\":\"MASK\",\"alphaCutoff\":{c}");
            }
            crate::AlphaMode::Blend => out.push_str(",\"alphaMode\":\"BLEND\""),
        }
        if m.double_sided {
            out.push_str(",\"doubleSided\":true");
        }
        // emissive above 1: the strength extension
        let strength = m.emissive.iter().copied().fold(1.0f32, f32::max);
        if strength > 1.0 {
            let _ = write!(out, ",\"extensions\":{{\"KHR_materials_emissive_strength\":{{\"emissiveStrength\":{strength}}}}}");
            let fixed = array(&m.emissive.map(|c| c / strength));
            out = out.replace(&format!("\"emissiveFactor\":{}", array(&m.emissive.map(|c| c.min(1.0)))), &format!("\"emissiveFactor\":{fixed}"));
        }
        out.push('}');
        materials.push(out);
    }
    // skins
    let mut skins = Vec::new();
    for skin in &scene.skins {
        let joints: Option<Vec<usize>> = skin.joints.iter().map(|j| node_of.get(j).copied()).collect();
        let Some(joints) = joints else {
            skins.push(None);
            continue;
        };
        let ibm: Vec<f32> = skin.inverse_bind.iter().flat_map(|m| m.0).collect();
        let acc = bin.floats(&ibm, 16, "MAT4", false, None);
        let list: Vec<String> = joints.iter().map(|j| j.to_string()).collect();
        skins.push(Some(format!("{{\"name\":{},\"joints\":[{}],\"inverseBindMatrices\":{acc}}}", string(&skin.name), list.join(","))));
    }
    let skin_index: Vec<Option<usize>> = {
        let mut next = 0;
        skins.iter().map(|s| s.as_ref().map(|_| { next += 1; next - 1 })).collect()
    };
    // nodes and meshes
    let mut nodes = Vec::new();
    let mut meshes = Vec::new();
    for (id, _) in &order {
        let Some(o) = scene.get(*id) else { continue };
        let t = &o.transform;
        let mut node = format!(
            "{{\"name\":{},\"translation\":{},\"rotation\":{},\"scale\":{}",
            string(&o.name),
            array(&t.translation.to_array()),
            array(&[t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w]),
            array(&t.scale.to_array())
        );
        let children: Vec<String> = o.children().iter().filter_map(|c| node_of.get(c)).map(|c| c.to_string()).collect();
        if !children.is_empty() {
            let _ = write!(node, ",\"children\":[{}]", children.join(","));
        }
        if let Some(mesh) = o.mesh.as_deref().filter(|m| m.face_count() > 0) {
            let tris = mesh.triangulate(if mesh.has_normals() { Normals::Own } else { Normals::Flat });
            let positions: Vec<f32> = tris.positions.iter().flatten().copied().collect();
            let normals: Vec<f32> = tris.normals.iter().flatten().copied().collect();
            let mut attributes = format!("\"POSITION\":{},\"NORMAL\":{}", bin.floats(&positions, 3, "VEC3", true, Some(34962)), bin.floats(&normals, 3, "VEC3", false, Some(34962)));
            if mesh.has_uvs() {
                let uvs: Vec<f32> = tris.uvs.iter().flatten().copied().collect();
                let _ = write!(attributes, ",\"TEXCOORD_0\":{}", bin.floats(&uvs, 2, "VEC2", false, Some(34962)));
            }
            let skin = o.skin.as_ref().filter(|s| s.weights.fits(mesh.vertex_count())).and_then(|s| Some((skin_index.get(s.skin).copied().flatten()?, s)));
            if let Some((_, s)) = skin {
                let joints: Vec<u32> = tris.corner_vert.iter().flat_map(|&v| s.weights.joints[v as usize].map(u32::from)).collect();
                let weights: Vec<f32> = tris.corner_vert.iter().flat_map(|&v| s.weights.weights[v as usize]).collect();
                let component = if joints.iter().all(|&j| j < 256) { 5121 } else { 5123 };
                let _ = write!(attributes, ",\"JOINTS_0\":{},\"WEIGHTS_0\":{}", bin.uints(&joints, component, 4, "VEC4", Some(34962)), bin.floats(&weights, 4, "VEC4", false, Some(34962)));
            }
            let indices = bin.uints(&tris.indices, 5125, 1, "SCALAR", Some(34963));
            let material = o.material.filter(|&m| m < scene.materials.len()).map_or(String::new(), |m| format!(",\"material\":{m}"));
            meshes.push(format!("{{\"name\":{},\"primitives\":[{{\"attributes\":{{{attributes}}},\"indices\":{indices}{material}}}]}}", string(&o.name)));
            let _ = write!(node, ",\"mesh\":{}", meshes.len() - 1);
            if let Some((index, _)) = skin {
                let _ = write!(node, ",\"skin\":{index}");
            }
        }
        node.push('}');
        nodes.push(node);
    }
    // animations
    let mut animations = Vec::new();
    for a in &scene.animations {
        let (mut channels, mut samplers_a) = (Vec::new(), Vec::new());
        for c in a.channels.iter().filter(|c| !c.keys.is_empty()) {
            let (Target::Object(id), Some(path)) = (c.target, match c.property {
                Property::Translation => Some("translation"),
                Property::Rotation => Some("rotation"),
                Property::Scale => Some("scale"),
                _ => None,
            }) else {
                continue;
            };
            let Some(&node) = node_of.get(&id) else { continue };
            let (interp, times, values) = sampler_keys(c);
            let kind = if c.property.dims() == 4 { "VEC4" } else { "VEC3" };
            let input = bin.floats(&times, 1, "SCALAR", true, None);
            let output = bin.floats(&values, c.property.dims(), kind, false, None);
            samplers_a.push(format!("{{\"input\":{input},\"output\":{output},\"interpolation\":\"{interp}\"}}"));
            channels.push(format!("{{\"sampler\":{},\"target\":{{\"node\":{node},\"path\":\"{path}\"}}}}", samplers_a.len() - 1));
        }
        if !channels.is_empty() {
            animations.push(format!("{{\"name\":{},\"channels\":[{}],\"samplers\":[{}]}}", string(&a.name), channels.join(","), samplers_a.join(",")));
        }
    }
    while !bin.bytes.len().is_multiple_of(4) {
        bin.bytes.push(0);
    }
    let roots: Vec<String> = scene.roots().iter().filter_map(|r| node_of.get(r)).map(|r| r.to_string()).collect();
    let list = |items: &[String]| format!("[{}]", items.join(","));
    let mut json = format!("{{\"asset\":{{\"version\":\"2.0\",\"generator\":\"renderfi modeler\"}},\"scene\":0,\"scenes\":[{{\"nodes\":[{}]}}]", roots.join(","));
    let mut used = Vec::new();
    if transforms {
        used.push("\"KHR_texture_transform\"");
    }
    if scene.materials.iter().any(|m| m.emissive.iter().any(|&c| c > 1.0)) {
        used.push("\"KHR_materials_emissive_strength\"");
    }
    if !used.is_empty() {
        let _ = write!(json, ",\"extensionsUsed\":[{}]", used.join(","));
    }
    for (key, items) in [("nodes", &nodes), ("meshes", &meshes), ("materials", &materials), ("textures", &textures), ("samplers", &samplers), ("images", &images), ("animations", &animations)] {
        if !items.is_empty() {
            let _ = write!(json, ",\"{key}\":{}", list(items));
        }
    }
    let skins: Vec<String> = skins.into_iter().flatten().collect();
    if !skins.is_empty() {
        let _ = write!(json, ",\"skins\":{}", list(&skins));
    }
    if !bin.bytes.is_empty() {
        let _ = write!(json, ",\"buffers\":[{{\"byteLength\":{}}}],\"bufferViews\":{},\"accessors\":{}", bin.bytes.len(), list(&bin.views), list(&bin.accessors));
    }
    json.push('}');
    glb(&json, &bin.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &Scene) -> Vec<String> {
        s.hierarchy().into_iter().map(|(id, d)| format!("{}{}", " ".repeat(d), s.get(id).unwrap().name)).collect()
    }

    #[test]
    fn the_rigged_sample_survives_export_and_import() {
        let first = crate::gltf::import(&crate::sample::rigged(), |_| None).unwrap();
        let again = crate::gltf::import(&export_glb(&first), |_| None).unwrap();
        assert_eq!(names(&again), names(&first));
        assert_eq!(again.materials, first.materials, "factors, maps, samplers, transforms");
        assert_eq!(again.textures.len(), 2);
        assert_eq!(again.textures[1].encoded, first.textures[1].encoded);
        assert_eq!(again.skins.len(), 1);
        assert_eq!(again.animations.len(), 2);
        let id = |s: &Scene, name: &str| s.iter().find(|(_, o)| o.name == name).map(|(id, _)| id).unwrap();
        // the same pose at the same times
        for (anim, t) in [(0, 0.5), (0, 1.0), (1, 0.7), (1, 1.6)] {
            let (mut a, mut b) = (first.clone(), again.clone());
            a.play(anim, t);
            b.play(anim, t);
            let pa = a.get(id(&a, "Box")).unwrap().transform;
            let pb = b.get(id(&b, "Box")).unwrap().transform;
            assert!(pa.translation.distance(pb.translation) < 1e-4 && pa.scale.distance(pb.scale) < 1e-4, "{anim} {t}");
            let (sa, sb) = (a.skinned_positions(id(&a, "Body")).unwrap(), b.skinned_positions(id(&b, "Body")).unwrap());
            for p in sa {
                assert!(sb.iter().any(|q| q.distance(p) < 1e-4), "{anim} {t} {p:?}");
            }
        }
    }

    #[test]
    fn mixed_keys_become_a_cubic_spline_with_the_same_values() {
        let mut c = Channel::new(Target::Object(ObjectId(0)), Property::Translation);
        c.keys = vec![
            Key::new(0.0, [0.0; 4]),
            Key::new(1.0, [2.0, 0.0, 0.0, 0.0]).with_interp(Interp::Step),
            Key::new(2.0, [5.0, 0.0, 0.0, 0.0]).with_interp(Interp::Cubic),
            Key::new(3.0, [6.0, 0.0, 0.0, 0.0]),
        ];
        let (interp, times, values) = sampler_keys(&c);
        assert_eq!(interp, "CUBICSPLINE");
        let mut back = Channel::new(c.target, c.property);
        for (k, &time) in times.iter().enumerate() {
            let v = |at: usize| [values[at * 3], values[at * 3 + 1], values[at * 3 + 2], 0.0];
            back.keys.push(Key { time, value: v(k * 3 + 1), interp: Interp::Cubic, in_tangent: v(k * 3), out_tangent: v(k * 3 + 2) });
        }
        for t in [0.25, 0.5, 1.2, 1.9, 2.5] {
            let (a, b) = (c.sample(t).unwrap()[0], back.sample(t).unwrap()[0]);
            assert!((a - b).abs() < 1e-3, "{t}: {a} {b}");
        }
    }
}
