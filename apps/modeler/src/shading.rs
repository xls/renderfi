//! How a 3D view looks: the shading modes and the overlays, as draws of a
//! `Scene3d`.
//!
//! This file only turns meshes into draws. It knows `rf_render` and
//! nothing of the modeler's document, so the GPU test suite includes it
//! and compares every mode with the CPU picture
//! (crates/rf-render/tests/gpu/views.rs). The same `Scene3d` is drawn by
//! soft3d on the CPU and by the Vulkan, D3D12 and Metal backends.
//!
//! - **Wireframe**: the edges as lines of constant width; with
//!   `hidden_line` the faces are drawn first in the background color, so
//!   edges behind them are hidden.
//! - **Solid**: one neutral color with a light that follows the camera
//!   (studio light) or a matcap; back faces are tinted.
//! - **Material**: the object's glTF material lit per pixel
//!   (`rf_render::scene3d::Material3d`): the base color, metallic-roughness,
//!   normal, occlusion and emissive maps, alpha (opaque, mask, blend) and
//!   double-sided, with a key light, a fill light and the environment
//!   color as ambient light.
//! - **X-ray**: see-through faces and all edges.
//!
//! Lines and dots are one draw call each, however many there are: the
//! vertex shader makes them as wide as asked (see `rf_render::mesh3d`).

use rf_render::scene3d::{Cull, DrawStyle, Material3d, Primitive, Scene3d, Shade, Texture3d, Wrap};
use rf_render::soft3d::{IDENTITY4, Mat4, Mesh, rotate_yx};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Shading {
    Wire,
    #[default]
    Solid,
    Material,
    Xray,
}

impl Shading {
    pub const ALL: [Shading; 4] = [Shading::Wire, Shading::Solid, Shading::Material, Shading::Xray];

    /// The name in the markup and in the language files (`shading.wire`).
    pub fn name(self) -> &'static str {
        match self {
            Shading::Wire => "wire",
            Shading::Solid => "solid",
            Shading::Material => "material",
            Shading::Xray => "xray",
        }
    }

    pub fn from_name(name: &str) -> Option<Shading> {
        Shading::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The name people read (the pie menu).
    pub fn label(self) -> &'static str {
        match self {
            Shading::Wire => "Wireframe",
            Shading::Solid => "Solid",
            Shading::Material => "Material",
            Shading::Xray => "X-Ray",
        }
    }
}

/// Options of a view that are the same for every object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewLook {
    pub shading: Shading,
    /// Wireframe: hide the edges behind faces.
    pub hidden_line: bool,
    /// Solid: a matcap in place of the studio light.
    pub matcap: bool,
    /// Device pixels per logical pixel: lines and dots keep their size.
    pub scale: f32,
}

impl Default for ViewLook {
    fn default() -> ViewLook {
        ViewLook { shading: Shading::Solid, hidden_line: false, matcap: false, scale: 1.0 }
    }
}

/// How selected an object is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mark {
    #[default]
    None,
    Hover,
    Selected,
    Active,
}

/// The meshes of one object (the document keeps them between frames).
pub struct Parts<'a> {
    /// Triangles with normals (flat or smooth).
    pub solid: &'a Arc<Mesh>,
    /// The edges: two indices per line.
    pub wire: &'a Arc<Mesh>,
    /// Triangles with smooth normals and shared vertices, for the outline.
    pub outline: &'a Arc<Mesh>,
}

/// Colors, straight alpha 0xAARRGGBB.
pub const CLEAR: u32 = 0xFF2A_2D33;
pub const GRID: u32 = 0xFF3A_3E46;
pub const AXIS_X: u32 = 0xFFB0_4048;
pub const AXIS_Y: u32 = 0xFF60_A040;
pub const AXIS_Z: u32 = 0xFF38_6FC0;
pub const SOLID: u32 = 0xFFB0_B6C0;
pub const BACK_FACE: u32 = 0xFF6A_4450;
pub const WIRE: u32 = 0xFF10_1215;
pub const WIRE_LIGHT: u32 = 0xFF9A_A2AE;
pub const SELECTED: u32 = 0xFFE0_6A10;
pub const ACTIVE: u32 = 0xFFFF_A028;
pub const HOVER: u32 = 0xFFF2_E6C8;
pub const VERTEX: u32 = 0xFF10_1215;
pub const FACE_SELECTED: u32 = 0x66FF_A028;
pub const NORMAL: u32 = 0xFF40_C8D8;

/// Lines in front of the faces they lie on (in clip space, see
/// `DrawStyle::depth_bias`).
const LINE_BIAS: f32 = 2e-4;
const DOT_BIAS: f32 = 4e-4;

impl Mark {
    fn color(self) -> Option<u32> {
        match self {
            Mark::None => None,
            Mark::Hover => Some(HOVER),
            Mark::Selected => Some(SELECTED),
            Mark::Active => Some(ACTIVE),
        }
    }
}

/// An empty scene for a view: the background and the lights of its mode.
pub fn begin(view: Mat4, projection: Mat4, look: &ViewLook) -> Scene3d {
    let mut scene = Scene3d::new(CLEAR, view, projection);
    if look.shading == Shading::Material {
        // a key light fixed in the world, the environment as ambient light
        scene.light = [-0.4, -1.0, -0.7];
        scene.ambient = 0xFF3A_3E48;
    } else {
        // a studio light that follows the camera, from the upper left
        scene.light = [0.35, -0.45, -0.82];
        scene.light_in_view = true;
        scene.ambient = 0xFF48_4848;
    }
    scene
}

/// A mesh of line segments: two points each.
pub fn line_mesh(segments: &[[[f32; 3]; 2]]) -> Mesh {
    Mesh { positions: segments.iter().flatten().copied().collect(), indices: (0..segments.len() as u32 * 2).collect(), ..Mesh::default() }
}

/// The plane the grid lies in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridPlane {
    /// The ground (perspective and top views).
    Xz,
    /// Front and back views.
    Xy,
    /// Right and left views.
    Zy,
}

/// The grid floor and the axes: made once, shared by all views.
pub struct Floor {
    grid: Arc<Mesh>,
    /// The x, y and z axis as one line each.
    axes: [Arc<Mesh>; 3],
}

impl Floor {
    /// Lines every `step` from -`half` to `half` on the ground.
    pub fn new(half: f32, step: f32) -> Floor {
        let n = (half / step).round() as i32;
        let mut lines = Vec::new();
        for i in (-n..=n).filter(|&i| i != 0) {
            let t = i as f32 * step;
            lines.push([[-half, 0.0, t], [half, 0.0, t]]);
            lines.push([[t, 0.0, -half], [t, 0.0, half]]);
        }
        let axis = |d: [f32; 3]| Arc::new(line_mesh(&[[[-d[0] * half, -d[1] * half, -d[2] * half], [d[0] * half, d[1] * half, d[2] * half]]]));
        Floor { grid: Arc::new(line_mesh(&lines)), axes: [axis([1.0, 0.0, 0.0]), axis([0.0, 1.0, 0.0]), axis([0.0, 0.0, 1.0])] }
    }

    /// Add the grid and the two axes that lie in `plane`.
    pub fn draw(&self, scene: &mut Scene3d, plane: GridPlane, look: &ViewLook) {
        use std::f32::consts::FRAC_PI_2;
        let (model, shown) = match plane {
            GridPlane::Xz => (IDENTITY4, [0, 2]),
            GridPlane::Xy => (rotate_yx(0.0, FRAC_PI_2), [0, 1]),
            GridPlane::Zy => (rotate_yx(FRAC_PI_2, FRAC_PI_2), [2, 1]),
        };
        scene.draw(&self.grid, model, GRID, DrawStyle::lines(look.scale));
        for i in shown {
            scene.draw(&self.axes[i], IDENTITY4, [AXIS_X, AXIS_Y, AXIS_Z][i], DrawStyle { depth_bias: LINE_BIAS, ..DrawStyle::lines(1.5 * look.scale) });
        }
    }
}

fn with_alpha(color: u32, alpha: u32) -> u32 {
    (color & 0x00FF_FFFF) | (alpha << 24)
}

/// The material of an object, for the Material mode.
#[derive(Clone, Copy)]
pub struct Surface<'a> {
    /// Base color, straight alpha 0xAARRGGBB.
    pub color: u32,
    /// How shiny it is, 0..1.
    pub specular: f32,
    /// The base color texture (multiplied with the color).
    pub texture: Option<&'a Arc<Texture3d>>,
    /// The whole material, lit per pixel with all its maps. When it is
    /// there, `color` and `texture` are only for renderers without it.
    pub material: Option<&'a Arc<Material3d>>,
    /// See-through: drawn after what is behind, without depth writes.
    pub blend: bool,
    /// Both sides are drawn and lit (no tinted back faces).
    pub double_sided: bool,
}

impl Surface<'_> {
    /// A plain surface of one color.
    pub fn plain(color: u32, specular: f32) -> Surface<'static> {
        Surface { color, specular, texture: None, material: None, blend: false, double_sided: false }
    }
}

/// A linear color (glTF factors) as the renderers take it: sRGB bytes,
/// straight alpha 0xAARRGGBB.
pub fn srgb_color(c: [f32; 4]) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    let s = |v: f32| b(mesh::material::linear_to_srgb(v));
    (b(c[3]) << 24) | (s(c[0]) << 16) | (s(c[1]) << 8) | s(c[2])
}

/// A decoded image of the scene as the renderers take it. The sampler
/// says how it repeats outside 0..1 and whether it is smoothed.
pub fn texture3d(texture: &mesh::Texture, sampler: mesh::Sampler) -> Texture3d {
    let wrap = |w: mesh::Wrap| match w {
        mesh::Wrap::Repeat => Wrap::Repeat,
        mesh::Wrap::Clamp => Wrap::Clamp,
        mesh::Wrap::Mirror => Wrap::Mirror,
    };
    Texture3d { wrap: sampler.wrap.map(wrap), nearest: sampler.nearest, ..Texture3d::new(texture.width, texture.height, texture.pixels.clone()) }
}

/// Add one object in the view's shading mode. Only the Material mode
/// uses `surface`.
// region: shade-object
pub fn object(scene: &mut Scene3d, parts: &Parts, model: Mat4, look: &ViewLook, mark: Mark, surface: Surface) {
    let line = DrawStyle { depth_bias: LINE_BIAS, ..DrawStyle::lines(look.scale) };
    match look.shading {
        Shading::Wire => {
            if look.hidden_line {
                // faces in the background color hide what is behind them
                scene.draw(parts.solid, model, CLEAR, DrawStyle::flat());
            }
            scene.draw(parts.wire, model, mark.color().unwrap_or(WIRE_LIGHT), line);
        }
        Shading::Solid | Shading::Material => {
            if let Some(c) = mark.color() {
                // the outline: the back faces, pushed out on screen, behind the object
                scene.draw(parts.outline, model, c, DrawStyle { cull: Cull::Front, inflate: 2.0 * look.scale, ..DrawStyle::flat() });
            }
            let (shade, color, specular) = match look.shading {
                Shading::Material => (Shade::Studio, surface.color, surface.specular),
                _ if look.matcap => (Shade::Matcap, SOLID, 0.0),
                _ => (Shade::Studio, SOLID, 0.25),
            };
            let material = look.shading == Shading::Material;
            let mut style = DrawStyle { shade, specular, ..DrawStyle::default() };
            if material && surface.blend {
                style.depth_write = false;
            }
            if material && surface.double_sided {
                style.cull = Cull::None;
            }
            match (surface.material.filter(|_| material), surface.texture.filter(|_| material)) {
                (Some(m), _) => scene.draw_material(parts.solid, model, style, m),
                (None, Some(texture)) => scene.draw_textured(parts.solid, model, color, style, texture),
                (None, None) => scene.draw(parts.solid, model, color, style),
            }
            if !(material && surface.double_sided) {
                // the inside of an open mesh, tinted
                scene.draw(parts.solid, model, BACK_FACE, DrawStyle { cull: Cull::Front, ..DrawStyle::flat() });
            }
        }
        Shading::Xray => {
            scene.draw(parts.solid, model, with_alpha(SOLID, 0x59), DrawStyle { shade: Shade::Studio, cull: Cull::None, depth_write: false, ..DrawStyle::default() });
            scene.draw(parts.wire, model, with_alpha(mark.color().unwrap_or(WIRE), 0xB0), DrawStyle { depth_test: false, ..line });
        }
    }
}
// endregion

/// The meshes of the object in edit mode.
pub struct EditParts<'a> {
    /// Every edge with its own two vertices, colored by the selection.
    pub edges: &'a Arc<Mesh>,
    /// One dot per vertex, colored by the selection (vertex mode only).
    pub dots: Option<&'a Arc<Mesh>>,
    /// The selected faces as triangles.
    pub faces: Option<&'a Arc<Mesh>>,
    /// A short line along the normal of each face (optional overlay).
    pub normals: Option<&'a Arc<Mesh>>,
}

/// Add the edit mode overlays of an object: edges, vertex dots, the
/// selected faces and the face normals. X-ray shows them through the mesh.
// region: edit-overlays
pub fn edit_overlays(scene: &mut Scene3d, parts: &EditParts, model: Mat4, look: &ViewLook) {
    let through = look.shading == Shading::Xray;
    if let Some(faces) = parts.faces {
        scene.draw(faces, model, FACE_SELECTED, DrawStyle { depth_bias: LINE_BIAS * 0.5, depth_write: false, depth_test: !through, ..DrawStyle::flat() });
    }
    scene.draw(parts.edges, model, 0xFFFF_FFFF, DrawStyle { depth_bias: LINE_BIAS, depth_test: !through, ..DrawStyle::lines(look.scale) });
    if let Some(normals) = parts.normals {
        scene.draw(normals, model, NORMAL, DrawStyle { depth_bias: LINE_BIAS, ..DrawStyle::lines(look.scale) });
    }
    if let Some(dots) = parts.dots {
        scene.draw(dots, model, 0xFFFF_FFFF, DrawStyle { primitive: Primitive::Points { size: 4.0 * look.scale }, depth_bias: DOT_BIAS, depth_test: !through, ..DrawStyle::flat() });
    }
}
// endregion

/// A dot at the origin of an object, drawn over everything.
pub fn origin(scene: &mut Scene3d, dot: &Arc<Mesh>, model: Mat4, look: &ViewLook, mark: Mark) {
    let style = DrawStyle { primitive: Primitive::Points { size: 5.0 * look.scale }, depth_test: false, depth_write: false, ..DrawStyle::flat() };
    scene.draw(dot, model, mark.color().unwrap_or(WIRE_LIGHT), style);
}

// ---- id pictures: picking on the GPU -------------------------------------------
//
// A view can draw its scene a second time with a number in place of each
// color: every object (or every face) is flat and has its own color, and
// there is no anti-aliasing (`samples: 1`), so each pixel holds exactly
// one number. The app asks the GPU for the pixel under the pointer
// (`RenderTargets::request_target_pixels`) and gets the answer a frame
// later, without waiting. What is in front wins by the depth test, as in
// the picture the user sees.

// region: id-colors
/// An empty id picture for a view.
pub fn begin_ids(view: Mat4, projection: Mat4) -> Scene3d {
    let mut scene = Scene3d::new(0xFF00_0000, view, projection);
    scene.samples = 1;
    scene
}

/// The color that stands for the number `id` (0 is kept for "nothing").
pub fn id_color(id: u32) -> u32 {
    0xFF00_0000 | (id + 1)
}

/// The number a pixel of an id picture stands for.
pub fn id_of(pixel: u32) -> Option<u32> {
    (pixel & 0x00FF_FFFF).checked_sub(1)
}

/// Add a mesh to an id picture. `color` is [`id_color`] of the object,
/// or white for a mesh whose vertex colors are the ids of its faces.
pub fn id_mesh(scene: &mut Scene3d, mesh: &Arc<Mesh>, model: Mat4, color: u32) {
    scene.draw(mesh, model, color, DrawStyle::flat());
}
// endregion

/// The mesh of [`origin`]: one point.
pub fn dot_mesh() -> Mesh {
    Mesh { positions: vec![[0.0; 3]], indices: vec![0], ..Mesh::default() }
}
