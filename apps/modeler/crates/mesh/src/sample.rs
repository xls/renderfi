//! A small glTF file made in code, for the tests of this crate and of the
//! app: no binary files in the repository.
//!
//! [`rigged`] gives a `.glb` with:
//! - a 2x2 PNG (red, green / blue, white) inside the binary chunk as image
//!   1, and a 1x1 PNG as a data URI as image 0. Texture 0 points at image
//!   1 with a sampler (NEAREST, CLAMP_TO_EDGE in u, MIRRORED_REPEAT in
//!   v), texture 1 at image 0: texture and image indices differ;
//! - two materials: "Painted" (base color map = texture 0, a UV scale of
//!   KHR_texture_transform, roughness 0.25, emissive 0.1) and "Plain"
//!   (yellow, metallic, BLEND, double-sided);
//! - nodes: "Rig" with the joints "Root" and "Tip" (one unit up), the
//!   skinned "Body" (a strip of two quads from y 0 to 2: the bottom row
//!   follows Root, the middle row half and half, the top row Tip) and
//!   "Box" (one triangle at x 3);
//! - a skin with the two joints and their inverse bind matrices;
//! - two animations: "Wave" turns Tip a quarter around z (LINEAR, 0 to 1 s)
//!   and moves Box up by 2 (STEP, at 1 s); "Grow" scales Box from 1 to 3
//!   with a CUBICSPLINE curve (0 to 2 s, flat tangents).
#![doc(hidden)]

use crate::gltf::{CHUNK_BIN, CHUNK_JSON, GLB_MAGIC};
use crate::util::base64_decode;

/// A 2x2 PNG: red, green / blue, white.
pub const PNG_2X2: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEklEQVR4nGP4z8DwHwyBNBgAAEnICff5q7YNAAAAAElFTkSuQmCC";
/// A 1x1 PNG.
pub const PNG_1X1: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

/// The bytes of [`PNG_2X2`].
pub fn png_2x2() -> Vec<u8> {
    base64_decode(PNG_2X2).expect("the PNG")
}

/// Builds a binary buffer; each `push` returns (offset, length).
#[derive(Default)]
pub struct Bin(pub Vec<u8>);

impl Bin {
    pub fn push(&mut self, bytes: &[u8]) -> (usize, usize) {
        while !self.0.len().is_multiple_of(4) {
            self.0.push(0);
        }
        self.0.extend_from_slice(bytes);
        (self.0.len() - bytes.len(), bytes.len())
    }

    pub fn floats(&mut self, values: &[f32]) -> (usize, usize) {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.push(&bytes)
    }

    pub fn u16s(&mut self, values: &[u16]) -> (usize, usize) {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.push(&bytes)
    }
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

/// The `.glb` file described in the module docs.
pub fn rigged() -> Vec<u8> {
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let mut bin = Bin::default();
    // the body: rows at y = 0, 1, 2, two vertices each (x = -0.5, 0.5)
    #[rustfmt::skip]
    let (p_at, p_len) = bin.floats(&[
        -0.5, 0.0, 0.0,  0.5, 0.0, 0.0,
        -0.5, 1.0, 0.0,  0.5, 1.0, 0.0,
        -0.5, 2.0, 0.0,  0.5, 2.0, 0.0,
    ]);
    #[rustfmt::skip]
    let (t_at, t_len) = bin.floats(&[0.0, 1.0, 1.0, 1.0,  0.0, 0.5, 1.0, 0.5,  0.0, 0.0, 1.0, 0.0]);
    let (j_at, j_len) = bin.push(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
    #[rustfmt::skip]
    let (w_at, w_len) = bin.floats(&[
        1.0, 0.0, 0.0, 0.0,  1.0, 0.0, 0.0, 0.0,
        0.5, 0.5, 0.0, 0.0,  0.5, 0.5, 0.0, 0.0,
        1.0, 0.0, 0.0, 0.0,  1.0, 0.0, 0.0, 0.0,
    ]);
    let (i_at, i_len) = bin.u16s(&[0, 1, 3, 0, 3, 2, 2, 3, 5, 2, 5, 4]);
    // the box triangle
    let (b_at, b_len) = bin.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    // inverse bind matrices: identity, and one unit down
    #[rustfmt::skip]
    let (m_at, m_len) = bin.floats(&[
        1.0, 0.0, 0.0, 0.0,  0.0, 1.0, 0.0, 0.0,  0.0, 0.0, 1.0, 0.0,  0.0, 0.0, 0.0, 1.0,
        1.0, 0.0, 0.0, 0.0,  0.0, 1.0, 0.0, 0.0,  0.0, 0.0, 1.0, 0.0,  0.0, -1.0, 0.0, 1.0,
    ]);
    // animation inputs and outputs
    let (k1_at, k1_len) = bin.floats(&[0.0, 1.0]);
    let (r_at, r_len) = bin.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, half, half]);
    let (s_at, s_len) = bin.floats(&[3.0, 0.0, 0.0, 3.0, 2.0, 0.0]);
    let (k2_at, k2_len) = bin.floats(&[0.0, 2.0]);
    // CUBICSPLINE: in tangent, value, out tangent per key
    #[rustfmt::skip]
    let (c_at, c_len) = bin.floats(&[
        0.0, 0.0, 0.0,  1.0, 1.0, 1.0,  0.0, 0.0, 0.0,
        0.0, 0.0, 0.0,  3.0, 3.0, 3.0,  0.0, 0.0, 0.0,
    ]);
    let png = base64_decode(PNG_2X2).expect("the PNG");
    let (png_at, png_len) = bin.push(&png);
    let json = format!(
        r#"{{
  "asset": {{"version": "2.0"}},
  "extensionsUsed": ["KHR_texture_transform"],
  "scene": 0,
  "scenes": [{{"nodes": [0, 4]}}],
  "nodes": [
    {{"name": "Rig", "children": [1, 3]}},
    {{"name": "Root", "children": [2]}},
    {{"name": "Tip", "translation": [0, 1, 0]}},
    {{"name": "Body", "mesh": 0, "skin": 0}},
    {{"name": "Box", "mesh": 1, "translation": [3, 0, 0]}}],
  "meshes": [
    {{"primitives": [{{"attributes": {{"POSITION": 0, "TEXCOORD_0": 1, "JOINTS_0": 2, "WEIGHTS_0": 3}}, "indices": 4, "material": 0}}]}},
    {{"primitives": [{{"attributes": {{"POSITION": 5}}, "material": 1}}]}}],
  "skins": [{{"name": "Arm", "joints": [1, 2], "inverseBindMatrices": 6}}],
  "materials": [
    {{"name": "Painted", "pbrMetallicRoughness": {{"baseColorTexture": {{"index": 0,
        "extensions": {{"KHR_texture_transform": {{"scale": [2, 1]}}}}}}, "roughnessFactor": 0.25, "metallicFactor": 0}},
      "emissiveFactor": [0.1, 0.1, 0.1]}},
    {{"name": "Plain", "pbrMetallicRoughness": {{"baseColorFactor": [1, 1, 0, 0.5], "metallicFactor": 1}},
      "alphaMode": "BLEND", "doubleSided": true}}],
  "textures": [{{"source": 1, "sampler": 0}}, {{"source": 0}}],
  "samplers": [{{"magFilter": 9728, "wrapS": 33071, "wrapT": 33648}}],
  "images": [
    {{"uri": "data:image/png;base64,{PNG_1X1}"}},
    {{"name": "checker", "bufferView": 13, "mimeType": "image/png"}}],
  "animations": [
    {{"name": "Wave",
      "channels": [{{"sampler": 0, "target": {{"node": 2, "path": "rotation"}}}},
                   {{"sampler": 1, "target": {{"node": 4, "path": "translation"}}}}],
      "samplers": [{{"input": 7, "output": 8}}, {{"input": 7, "output": 9, "interpolation": "STEP"}}]}},
    {{"name": "Grow",
      "channels": [{{"sampler": 0, "target": {{"node": 4, "path": "scale"}}}}],
      "samplers": [{{"input": 10, "output": 11, "interpolation": "CUBICSPLINE"}}]}}],
  "buffers": [{{"byteLength": {}}}],
  "bufferViews": [
    {{"buffer": 0, "byteOffset": {p_at}, "byteLength": {p_len}}},
    {{"buffer": 0, "byteOffset": {t_at}, "byteLength": {t_len}}},
    {{"buffer": 0, "byteOffset": {j_at}, "byteLength": {j_len}}},
    {{"buffer": 0, "byteOffset": {w_at}, "byteLength": {w_len}}},
    {{"buffer": 0, "byteOffset": {i_at}, "byteLength": {i_len}}},
    {{"buffer": 0, "byteOffset": {b_at}, "byteLength": {b_len}}},
    {{"buffer": 0, "byteOffset": {m_at}, "byteLength": {m_len}}},
    {{"buffer": 0, "byteOffset": {k1_at}, "byteLength": {k1_len}}},
    {{"buffer": 0, "byteOffset": {r_at}, "byteLength": {r_len}}},
    {{"buffer": 0, "byteOffset": {s_at}, "byteLength": {s_len}}},
    {{"buffer": 0, "byteOffset": {k2_at}, "byteLength": {k2_len}}},
    {{"buffer": 0, "byteOffset": {c_at}, "byteLength": {c_len}}},
    {{"buffer": 0, "byteOffset": 0, "byteLength": 0}},
    {{"buffer": 0, "byteOffset": {png_at}, "byteLength": {png_len}}}],
  "accessors": [
    {{"bufferView": 0, "componentType": 5126, "count": 6, "type": "VEC3"}},
    {{"bufferView": 1, "componentType": 5126, "count": 6, "type": "VEC2"}},
    {{"bufferView": 2, "componentType": 5121, "count": 6, "type": "VEC4"}},
    {{"bufferView": 3, "componentType": 5126, "count": 6, "type": "VEC4"}},
    {{"bufferView": 4, "componentType": 5123, "count": 12, "type": "SCALAR"}},
    {{"bufferView": 5, "componentType": 5126, "count": 3, "type": "VEC3"}},
    {{"bufferView": 6, "componentType": 5126, "count": 2, "type": "MAT4"}},
    {{"bufferView": 7, "componentType": 5126, "count": 2, "type": "SCALAR"}},
    {{"bufferView": 8, "componentType": 5126, "count": 2, "type": "VEC4"}},
    {{"bufferView": 9, "componentType": 5126, "count": 2, "type": "VEC3"}},
    {{"bufferView": 10, "componentType": 5126, "count": 2, "type": "SCALAR"}},
    {{"bufferView": 11, "componentType": 5126, "count": 6, "type": "VEC3"}}]
}}"#,
        bin.0.len()
    );
    glb(&json, &bin.0)
}
