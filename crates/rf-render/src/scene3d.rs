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

/// A picture that colors a mesh: the base color texture of a draw.
///
/// It is read with the texture coordinates of the mesh (`Mesh::uvs`: 0, 0
/// is the top left texel, 1, 1 the bottom right), repeats outside 0..1 and
/// is smoothed between texels (bilinear). It has no mipmaps: a texture
/// shown much smaller than it is flickers.
#[derive(Clone, Debug, PartialEq)]
pub struct Texture3d {
    pub width: u32,
    pub height: u32,
    /// Straight alpha 0xAARRGGBB, `width * height` of them, rows top to bottom.
    pub pixels: Vec<u32>,
}

impl Texture3d {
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
    /// The CPU and Vulkan draw it. Direct3D 12 and Metal do not yet: they
    /// draw the mesh without the texture.
    pub texture: Option<Arc<Texture3d>>,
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
        self.draws.push(Draw3d { mesh: mesh.clone(), model, color, style, texture: None });
    }

    /// Add a mesh with a base color texture (see `Draw3d::texture`).
    pub fn draw_textured(&mut self, mesh: &Arc<Mesh>, model: Mat4, color: u32, style: DrawStyle, texture: &Arc<Texture3d>) {
        self.draws.push(Draw3d { mesh: mesh.clone(), model, color, style, texture: Some(texture.clone()) });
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
