//! A small 3D scene description: a camera and a list of draw calls.
//!
//! The same [`Scene3d`] is drawn by the CPU ([`Soft3d::render`](crate::soft3d::Soft3d::render))
//! and by GPU backends (`RenderTargets::set_target_scene`), so an app writes
//! its view code once. How a draw looks is its [`DrawStyle`]: the shading,
//! the primitive (triangles, lines, points), culling and depth states. The
//! maths is in [`crate::mesh3d`], and every path runs the same maths.

use crate::soft3d::{IDENTITY4, Mat4, Mesh};
use std::sync::Arc;

/// Part of the light that reaches faces turned away from it ([`Shade::Lit`]).
pub const AMBIENT: f32 = 0.25;

/// How the color of a vertex is made. All lighting is per vertex and in
/// view space (the viewer looks along -z).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shade {
    /// No lighting: the color as it is.
    Flat,
    /// One light: `AMBIENT + (1 - AMBIENT) * max(-n.l, 0)` with `Scene3d::light`.
    #[default]
    Lit,
    /// A material preview: the scene's ambient color, the key light
    /// (`Scene3d::light`), a fixed fill light from the lower left of the
    /// viewer, and a highlight (`DrawStyle::specular`).
    Studio,
    /// A fixed clay look that depends only on where the normal points in
    /// the view: lighter at the top, darker at the rim, a soft highlight.
    /// No light of the scene is used.
    Matcap,
}

/// What the indices of a mesh mean.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Primitive {
    /// Three indices per triangle.
    #[default]
    Triangles,
    /// Two indices per line segment. `width` is in device pixels and does
    /// not change with the distance. The ends are cut straight.
    Lines { width: f32 },
    /// One square dot per index, `size` device pixels wide and high.
    Points { size: f32 },
}

/// Which side of a triangle is not drawn. The front is the side where the
/// corners go counter-clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cull {
    None,
    #[default]
    Back,
    Front,
}

/// How a mesh is drawn. The default is a lit, solid mesh: [`Shade::Lit`],
/// triangles, back faces culled, depth tested and written.
///
/// Lines, points and inflated triangles are always [`Shade::Flat`], and
/// lines and points are never culled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawStyle {
    pub shade: Shade,
    pub primitive: Primitive,
    pub cull: Cull,
    /// Off: the draw shows through everything drawn before it.
    pub depth_test: bool,
    /// Off: later draws are not hidden by this one (transparent faces).
    pub depth_write: bool,
    /// Moves the draw towards the camera (positive) in clip space:
    /// `z -= depth_bias * w`. For lines on top of faces, and for faces that
    /// hide the lines behind them.
    pub depth_bias: f32,
    /// Triangles only: move every vertex this many device pixels along its
    /// normal as it shows on the screen. With `Cull::Front` and one color
    /// this draws an outline around a mesh. The draw is then `Shade::Flat`.
    pub inflate: f32,
    /// Strength of the highlight of `Shade::Studio`, 0..1.
    pub specular: f32,
}

impl Default for DrawStyle {
    fn default() -> Self {
        DrawStyle { shade: Shade::Lit, primitive: Primitive::Triangles, cull: Cull::Back, depth_test: true, depth_write: true, depth_bias: 0.0, inflate: 0.0, specular: 0.0 }
    }
}

impl DrawStyle {
    /// One flat color, both sides (grids, axes).
    pub fn flat() -> DrawStyle {
        DrawStyle { shade: Shade::Flat, cull: Cull::None, ..DrawStyle::default() }
    }

    /// Line segments `width` device pixels wide, in one flat color.
    pub fn lines(width: f32) -> DrawStyle {
        DrawStyle { primitive: Primitive::Lines { width }, ..DrawStyle::flat() }
    }

    /// Square dots `size` device pixels wide, in one flat color.
    pub fn points(size: f32) -> DrawStyle {
        DrawStyle { primitive: Primitive::Points { size }, ..DrawStyle::flat() }
    }
}

/// How texture coordinates outside 0..1 are read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Wrap {
    /// The texture repeats: 1.25 reads the texel of 0.25.
    #[default]
    Repeat,
    /// The texels at the edge go on: 1.25 reads the texel of 1.
    Clamp,
    /// The texture repeats, every second copy mirrored: 1.25 reads the
    /// texel of 0.75.
    Mirror,
}

/// A picture on a mesh: the base color texture of a draw, or a map of a
/// [`Material3d`].
///
/// It is read with the texture coordinates of the mesh (`Mesh::uvs`: 0, 0
/// is the top left texel, 1, 1 the bottom right). `wrap` says what happens
/// outside 0..1, and `nearest` whether texels are smoothed (bilinear) or
/// not. It has no mipmaps: a texture shown much smaller than it is
/// flickers.
///
/// Renderers store the texels with premultiplied alpha. So a map that
/// holds data and not colors (normals, roughness, occlusion) must have
/// alpha 255 everywhere.
#[derive(Clone, Debug, PartialEq)]
pub struct Texture3d {
    pub width: u32,
    pub height: u32,
    /// Straight alpha 0xAARRGGBB, `width * height` of them, rows top to bottom.
    pub pixels: Vec<u32>,
    /// How u and v outside 0..1 are read.
    pub wrap: [Wrap; 2],
    /// True: no smoothing between texels, each pixel gets the nearest
    /// texel (glTF `NEAREST`). False: bilinear.
    pub nearest: bool,
}

impl Texture3d {
    /// A texture that repeats and is smoothed between texels.
    pub fn new(width: u32, height: u32, pixels: Vec<u32>) -> Texture3d {
        Texture3d { width, height, pixels, wrap: [Wrap::Repeat; 2], nearest: false }
    }

    /// The texels with premultiplied alpha, as the renderers store them
    /// (smoothing between texels is right only with premultiplied colors).
    pub fn premultiplied(&self) -> Vec<u32> {
        let channel = |p: u32, shift: u32| (((p >> shift) & 0xFF) * (p >> 24) + 127) / 255;
        self.pixels.iter().map(|&p| (p & 0xFF00_0000) | channel(p, 16) << 16 | channel(p, 8) << 8 | channel(p, 0)).collect()
    }

    /// It has texels, and as many as its size says.
    pub fn is_valid(&self) -> bool {
        self.width > 0 && self.height > 0 && self.pixels.len() as u64 == self.width as u64 * self.height as u64
    }
}

/// How the alpha of a [`Material3d`] is used (glTF `alphaMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AlphaMode3d {
    /// Alpha is ignored: the surface is opaque.
    #[default]
    Opaque,
    /// A pixel with alpha below the cutoff is not drawn (and writes no
    /// depth). The other pixels are opaque.
    Mask(f32),
    /// The surface is blended over what is behind it. The app sets
    /// `DrawStyle::depth_write` to false and draws such meshes last.
    Blend,
}

/// A glTF metallic-roughness material, lit per pixel.
///
/// All factors are linear. Every map is read with the mesh's one set of
/// texture coordinates (`Mesh::uvs`) and is multiplied with its factor. A
/// map that is `None` counts as white.
///
/// The light is the light of [`Shade::Studio`]: the scene's ambient color,
/// the key light (`Scene3d::light`, `light_in_view`) and the fixed fill
/// light. The viewer looks along -z in view space. Per pixel, in linear
/// light (the constants are in `mesh3d.rs` and `shaders/mesh3d.material.frag`):
///
/// ```text
/// base      = base_color * srgb_to_linear(base_map)       (alpha: not decoded)
/// roughness = roughness * map.g      metallic = metallic * map.b
/// roughness = max(roughness, MIN_ROUGHNESS), made wider where the mesh
///             normal turns fast between pixels (specular anti-aliasing)
/// n         = the mesh normal, bent by the normal map, in view space
/// v         = (0, 0, 1)      nv = clamp(dot(n, v), 0.0001, 1)
/// diffuse   = base.rgb * (1 - metallic)
/// f0        = mix(0.04, base.rgb, metallic)
/// brdf(l)   = ((1 - F) * diffuse + F * D * V * pi) * max(dot(n, l), 0)
///             GGX D, height-correlated Smith V, Schlick F (glTF spec)
/// ambient   = srgb_to_linear(Scene3d::ambient) * mix(1, occlusion_map.r, occlusion_strength)
/// rgb       = STUDIO_KEY * brdf(-light) + STUDIO_FILL * brdf(FILL)
///           + diffuse * ambient + (f0 * A + B) * (ambient + sky)
///             A, B: Karis' fit of the split sum; sky: a soft light from
///             above in the view (STUDIO_SKY), seen only in reflections
///           + emissive * srgb_to_linear(emissive_map)
/// pixel     = linear_to_srgb(tone_map(rgb)), alpha as `alpha` says
/// ```
///
/// `tone_map` is the Khronos PBR Neutral tone mapping: colors up to 0.76
/// stay as they are, brighter ones (highlights) roll off to white. The
/// normal map is in tangent space (glTF: x along u, y up in the picture, z
/// out of the surface). The mesh has no tangents: the tangent frame comes
/// from how the position and the texture coordinates change from one pixel
/// to the next (a cotangent frame); where the texture coordinates span no
/// area the normal map is not used. The mesh normals should be smooth
/// where the surface is smooth: with flat normals each triangle shows as
/// one flat mirror. `srgb_to_linear` and `linear_to_srgb` are the exact
/// sRGB curves. This is a preview, not a full physically based renderer:
/// the light from all around has one color, and there is no shadow.
///
/// The CPU (`Soft3d`), Vulkan, Direct3D 12 and Metal draw it with the same
/// maths. A renderer that cannot make a material's textures (too large,
/// out of memory) prints a warning and draws the mesh in the base color
/// factor ([`Material3d::plain_color`]). WebGPU draws no 3D scenes yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Material3d {
    /// Linear r g b and alpha.
    pub base_color: [f32; 4],
    /// sRGB texels (alpha is linear), multiplied with `base_color`.
    pub base_map: Option<Arc<Texture3d>>,
    pub metallic: f32,
    pub roughness: f32,
    /// Linear: green is the roughness, blue is the metallic part. Both are
    /// multiplied with the factors.
    pub metallic_roughness_map: Option<Arc<Texture3d>>,
    /// Linear, in tangent space (glTF): r g b 0..1 are x y z -1..1. Its x
    /// and y are multiplied with `normal_scale`.
    pub normal_map: Option<Arc<Texture3d>>,
    pub normal_scale: f32,
    /// Linear: red is how much of the ambient light reaches a point.
    pub occlusion_map: Option<Arc<Texture3d>>,
    /// 0: the occlusion map does nothing, 1: all of it.
    pub occlusion_strength: f32,
    /// Light the surface gives off, linear, added after the lighting.
    pub emissive: [f32; 3],
    /// sRGB texels, multiplied with `emissive`.
    pub emissive_map: Option<Arc<Texture3d>>,
    pub alpha: AlphaMode3d,
    /// Back faces are lit with the normal turned around. The app also sets
    /// `DrawStyle::cull` to `Cull::None`, so that back faces are drawn.
    pub double_sided: bool,
}

impl Default for Material3d {
    /// White, not metallic, fully rough, no maps, opaque, one sided: the
    /// glTF defaults, but with a roughness of 1.
    fn default() -> Self {
        Material3d {
            base_color: [1.0; 4],
            base_map: None,
            metallic: 0.0,
            roughness: 1.0,
            metallic_roughness_map: None,
            normal_map: None,
            normal_scale: 1.0,
            occlusion_map: None,
            occlusion_strength: 1.0,
            emissive: [0.0; 3],
            emissive_map: None,
            alpha: AlphaMode3d::Opaque,
            double_sided: false,
        }
    }
}

impl Material3d {
    /// The base color factor as straight alpha 0xAARRGGBB with sRGB
    /// channels. A renderer that cannot draw the material draws this color.
    pub fn plain_color(&self) -> u32 {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        let [r, g, b, a] = self.base_color;
        let a = if self.alpha == AlphaMode3d::Blend { a } else { 1.0 };
        byte(a) << 24 | byte(linear_to_srgb(r)) << 16 | byte(linear_to_srgb(g)) << 8 | byte(linear_to_srgb(b))
    }

    /// The maps with texels, in the order of the texture units of the
    /// renderers: base, metallic-roughness, normal, occlusion, emissive.
    pub fn maps(&self) -> [Option<&Arc<Texture3d>>; MATERIAL_MAPS] {
        [&self.base_map, &self.metallic_roughness_map, &self.normal_map, &self.occlusion_map, &self.emissive_map].map(|m| m.as_ref().filter(|t| t.is_valid()))
    }
}

/// How many maps a [`Material3d`] has.
pub const MATERIAL_MAPS: usize = 5;

/// An sRGB value 0..1 as linear light (the exact sRGB curve).
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// Linear light 0..1 as an sRGB value (the exact sRGB curve).
pub fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// One mesh to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Draw3d {
    /// Shared: GPU backends upload a mesh once and find it again by pointer.
    pub mesh: Arc<Mesh>,
    /// Model to world. Any matrix: lighting uses the normal matrix, so a
    /// model stretched along one axis is lit right.
    pub model: Mat4,
    /// Straight alpha 0xAARRGGBB. The colors of the mesh's vertices
    /// (`Mesh::colors`) are multiplied with it.
    pub color: u32,
    pub style: DrawStyle,
    /// The base color texture: the color of a pixel is the shaded color of
    /// the mesh times the texel. Shared: a renderer uploads a texture once
    /// and finds it again by pointer. Triangles only (not lines, points or
    /// inflated outlines), and the mesh needs `uvs`.
    ///
    /// The CPU, Vulkan, Direct3D 12 and Metal draw it.
    pub texture: Option<Arc<Texture3d>>,
    /// A material lit per pixel ([`Material3d`]). For triangles that are
    /// not inflated it takes the place of `color`, `texture`,
    /// `DrawStyle::shade` and `DrawStyle::specular`: they are ignored, and
    /// so are the colors of the mesh's vertices. Lines, points and inflated
    /// outlines ignore the material. Shared like `texture`.
    pub material: Option<Arc<Material3d>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene3d {
    /// Background, straight alpha 0xAARRGGBB.
    pub clear: u32,
    /// World to camera.
    pub view: Mat4,
    /// Camera to clip space: y up, depth 0..1 (`perspective`, `orthographic`).
    pub projection: Mat4,
    /// Direction of the light, from the light into the scene.
    pub light: [f32; 3],
    /// False: `light` is a direction in the world. True: it is a direction
    /// in the view (x right, y up, -z into the picture), so the light turns
    /// with the camera like a head light.
    pub light_in_view: bool,
    /// The color of the light from all around for `Shade::Studio`
    /// (0xRRGGBB; the top byte is not used).
    pub ambient: u32,
    /// Samples per pixel: 4 (smooth edges) or 1. With 1 nothing is
    /// smoothed: every pixel has exactly the color of one draw (or of the
    /// background). A `Shade::Flat` draw with alpha 255 then puts its exact
    /// 8-bit color into the picture, on the CPU and on the GPU, so an app
    /// can draw ids as colors and read them back (picking).
    pub samples: u8,
    /// Drawn in this order.
    pub draws: Vec<Draw3d>,
}

impl Default for Scene3d {
    fn default() -> Self {
        Scene3d { clear: 0xFF00_0000, view: IDENTITY4, projection: IDENTITY4, light: [0.0, -1.0, 0.0], light_in_view: false, ambient: 0xFF40_4040, samples: 4, draws: Vec::new() }
    }
}

impl Scene3d {
    pub fn new(clear: u32, view: Mat4, projection: Mat4) -> Scene3d {
        Scene3d { clear, view, projection, ..Scene3d::default() }
    }

    /// Add a mesh with any style.
    pub fn draw(&mut self, mesh: &Arc<Mesh>, model: Mat4, color: u32, style: DrawStyle) {
        self.draws.push(Draw3d { mesh: mesh.clone(), model, color, style, texture: None, material: None });
    }

    /// Add a mesh with a base color texture (see `Draw3d::texture`).
    pub fn draw_textured(&mut self, mesh: &Arc<Mesh>, model: Mat4, color: u32, style: DrawStyle, texture: &Arc<Texture3d>) {
        self.draws.push(Draw3d { mesh: mesh.clone(), model, color, style, texture: Some(texture.clone()), material: None });
    }

    /// Add a mesh with a material lit per pixel (see [`Material3d`] and
    /// `Draw3d::material`). The draw's `color` is the material's
    /// [`Material3d::plain_color`]. For a double sided material set
    /// `style.cull` to `Cull::None`; for `AlphaMode3d::Blend` set
    /// `style.depth_write` to false.
    pub fn draw_material(&mut self, mesh: &Arc<Mesh>, model: Mat4, style: DrawStyle, material: &Arc<Material3d>) {
        self.draws.push(Draw3d { mesh: mesh.clone(), model, color: material.plain_color(), style, texture: None, material: Some(material.clone()) });
    }

    /// Add a lit mesh: shaded by the scene's light, back faces culled.
    pub fn lit(&mut self, mesh: &Arc<Mesh>, model: Mat4, color: u32) {
        self.draw(mesh, model, color, DrawStyle::default());
    }

    /// Add a mesh in one flat color, both sides.
    pub fn unlit(&mut self, mesh: &Arc<Mesh>, model: Mat4, color: u32) {
        self.draw(mesh, model, color, DrawStyle::flat());
    }
}
