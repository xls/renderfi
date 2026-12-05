//! Six 3D views (`rf_render::scene3d`) that use every feature of the
//! built-in 3D pipeline: the shadings, lines, points, outlines, depth
//! states and depth bias, base color textures (repeat, clamp, mirror,
//! nearest), materials with all five maps, alpha mask and blend, double
//! sided faces, an orthographic camera, and scenes with one sample per
//! pixel (exact colors, as for picking).
//!
//! These views are a test, not the demo: the app `web-3d-views`
//! (`src/bin/views.rs`) and the native reference of the WebGPU test
//! (`examples/web_3d_reference.rs`) both take them from here, so they draw the
//! same scenes, and `web/tests/scene3d.mjs` compares the pixels.

use renderfi::Ui;
use rf_render::scene3d::{AlphaMode3d, Cull, DrawStyle, Material3d, Scene3d, Shade, Texture3d, Wrap};
use rf_render::soft3d::{IDENTITY4, Mat4, Mesh, look_at, mat_mul, orthographic, perspective, rotate_yx};
use std::sync::Arc;

/// The size of one view, in pixels.
pub const VIEW: (u32, u32) = (320, 240);
/// The names of the views (the render targets), three in a row.
pub const VIEWS: [&str; 6] = ["styles", "textures", "materials", "ortho", "exact", "ids"];
/// The size of the window: two rows of three views.
pub const SIZE: (u32, u32) = (VIEW.0 * 3, VIEW.1 * 2);

const BACK: u32 = 0xFF2A_2D33;

/// The UI: the views in two rows. Each `<image>` shows a render target.
pub fn markup() -> String {
    let row = |names: &[&str]| names.iter().map(|n| format!(r#"<image src="{n}"/>"#)).collect::<Vec<_>>().join("");
    format!(
        r#"<box style="flex-direction: column; width: 100%; height: 100%; background-color: #1d1f23">
  <box style="flex-direction: row">{}</box>
  <box style="flex-direction: row">{}</box>
</box>"#,
        row(&VIEWS[..3]),
        row(&VIEWS[3..])
    )
}

/// A UI with the views, and their targets made.
pub fn ui() -> Ui {
    let mut ui = Ui::new();
    let root = ui.load_markup(&markup()).unwrap_or_else(|e| panic!("the views: {e:#?}"));
    ui.set_root(root).expect("root");
    for name in VIEWS {
        ui.create_target(name, VIEW.0, VIEW.1);
    }
    ui
}

/// The scene of each view, in the order of [`VIEWS`].
pub fn scenes() -> Vec<(&'static str, Scene3d)> {
    let m = Models::new();
    vec![
        ("styles", styles(&m)),
        ("textures", textures(&m, 4)),
        ("materials", materials(&m, false, 4)),
        ("ortho", materials(&m, true, 4)),
        ("exact", textures(&m, 1)),
        ("ids", ids(&m)),
    ]
}

/// The meshes and pictures the scenes share (each uploaded once).
struct Models {
    cube: Arc<Mesh>,
    ball: Arc<Mesh>,
    ground: Arc<Mesh>,
    edges: Arc<Mesh>,
    grid: Arc<Mesh>,
    wood: Arc<Texture3d>,
    tiles: Arc<Texture3d>,
}

impl Models {
    fn new() -> Models {
        Models {
            cube: Arc::new(Mesh::cube(0.8)),
            ball: Arc::new(Mesh::sphere(0.9, 24)),
            // a square on the ground; its texture coordinates go from -1 to 2,
            // so a texture repeats (or is clamped) around it
            ground: Arc::new(Mesh {
                positions: vec![[-1.5, 0.0, -1.5], [-1.5, 0.0, 1.5], [1.5, 0.0, 1.5], [1.5, 0.0, -1.5]],
                normals: vec![[0.0, 1.0, 0.0]; 4],
                uvs: vec![[-1.0, -1.0], [-1.0, 2.0], [2.0, 2.0], [2.0, -1.0]],
                indices: vec![0, 1, 2, 0, 2, 3],
                ..Mesh::default()
            }),
            edges: Arc::new(cube_edges(0.8)),
            grid: Arc::new(grid_lines(3.0, 0.5)),
            wood: checker(4, 4, 0xC09060, 0x805030, false),
            tiles: checker(8, 4, 0xE0E0E0, 0x4060A0, false),
        }
    }
}

/// A camera above and beside the origin, with perspective or without.
fn camera(ortho: bool) -> Scene3d {
    let aspect = VIEW.0 as f32 / VIEW.1 as f32;
    let view = look_at([4.0, 3.0, 6.0], [0.0, 0.4, 0.0], [0.0, 1.0, 0.0]);
    let mut scene = Scene3d::new(BACK, view, if ortho { orthographic(3.0, aspect, 0.1, 100.0) } else { perspective(0.75, aspect, 0.1, 100.0) });
    scene.light = [-0.4, -1.0, -0.7];
    scene
}

fn translate(x: f32, y: f32, z: f32) -> Mat4 {
    let mut m = IDENTITY4;
    (m[12], m[13], m[14]) = (x, y, z);
    m
}

/// The 12 edges of a cube from -s to s, as line segments.
fn cube_edges(s: f32) -> Mesh {
    let mut m = Mesh::default();
    for i in 0..8u32 {
        m.positions.push([if i & 1 == 0 { -s } else { s }, if i & 2 == 0 { -s } else { s }, if i & 4 == 0 { -s } else { s }]);
        m.indices.extend([1, 2, 4].iter().filter(|&&bit| i & bit == 0).flat_map(|&bit| [i, i | bit]));
    }
    m
}

/// Grid lines on the ground from -half to half, every `step`, as segments.
fn grid_lines(half: f32, step: f32) -> Mesh {
    let mut m = Mesh::default();
    let n = (half / step).round() as i32;
    for i in -n..=n {
        let t = i as f32 * step;
        let base = m.positions.len() as u32;
        m.positions.extend([[-half, 0.0, t], [half, 0.0, t], [t, 0.0, -half], [t, 0.0, half]]);
        m.indices.extend([base, base + 1, base + 2, base + 3]);
    }
    m
}

/// A checker of two colors with a few texels of another color; the alpha
/// goes down along the rows when `fade` is set.
fn checker(width: u32, height: u32, a: u32, b: u32, fade: bool) -> Arc<Texture3d> {
    let texel = |x: u32, y: u32| {
        let color = if (x * 7 + y * 3).is_multiple_of(11) { 0x00E0_4030 } else if (x + y).is_multiple_of(2) { a } else { b };
        let alpha = if fade { 255 - y * 200 / height.max(1) } else { 255 };
        alpha << 24 | color
    };
    Arc::new(Texture3d::new(width, height, (0..height).flat_map(|y| (0..width).map(move |x| texel(x, y))).collect()))
}

/// A texture made by `texel(x, y)`, read as `wrap` and `nearest` say.
fn made(width: u32, height: u32, wrap: Wrap, nearest: bool, texel: impl Fn(u32, u32) -> u32) -> Arc<Texture3d> {
    let pixels = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| texel(x, y)).collect();
    Arc::new(Texture3d { wrap: [wrap; 2], nearest, ..Texture3d::new(width, height, pixels) })
}

/// A normal map of round bumps, `cells` across each way.
fn bumps(size: u32, cells: u32) -> Arc<Texture3d> {
    made(size, size, Wrap::Repeat, false, |x, y| {
        let cell = size as f32 / cells as f32;
        let (dx, dy) = (((x as f32 + 0.5) % cell) / cell * 2.0 - 1.0, ((y as f32 + 0.5) % cell) / cell * 2.0 - 1.0);
        let (nx, ny) = (dx * 0.7, -dy * 0.7);
        let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
        let byte = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u32;
        0xFF00_0000 | byte(nx) << 16 | byte(ny) << 8 | byte(nz)
    })
}

/// Every draw style: the four shadings, lines, points, a wireframe on top
/// of its faces (depth bias), an outline (inflate) and a cube seen through
/// everything (no depth test).
fn styles(m: &Models) -> Scene3d {
    let mut scene = camera(false);
    scene.ambient = 0x0030_3030;
    scene.draw(&m.grid, IDENTITY4, 0xFF50_5560, DrawStyle::lines(1.0));
    scene.lit(&m.cube, mat_mul(&translate(-2.0, 0.8, 0.0), &rotate_yx(0.5, 0.2)), 0xFFC0_8040);
    scene.draw(&m.edges, mat_mul(&translate(-2.0, 0.8, 0.0), &rotate_yx(0.5, 0.2)), 0xFFFF_FFFF, DrawStyle { depth_bias: 0.002, ..DrawStyle::lines(2.0) });
    scene.draw(&m.ball, translate(0.0, 0.9, -1.5), 0xFF40_80C0, DrawStyle { shade: Shade::Studio, specular: 0.6, ..DrawStyle::default() });
    scene.draw(&m.ball, translate(2.0, 0.9, 0.0), 0xFFD0_C0B0, DrawStyle { shade: Shade::Matcap, ..DrawStyle::default() });
    // an outline: the back faces, pushed out, in one color
    scene.draw(&m.ball, translate(2.0, 0.9, 0.0), 0xFFFF_C000, DrawStyle { cull: Cull::Front, inflate: 3.0, ..DrawStyle::flat() });
    scene.unlit(&m.cube, mat_mul(&translate(0.0, 0.5, 1.8), &rotate_yx(-0.4, 0.0)), 0xFF60_A060);
    scene.draw(&m.edges, translate(0.0, 0.5, 1.8), 0xFFFF_4040, DrawStyle::points(5.0));
    // seen through what is in front of it
    scene.draw(&m.cube, translate(0.0, 0.9, -1.5), 0x80FF_FFFF, DrawStyle { depth_test: false, depth_write: false, cull: Cull::None, ..DrawStyle::flat() });
    scene
}

/// Base color textures: lit, studio, flat and repeated, matcap, with
/// alpha, and lines that do not use theirs. `samples`: 4, or 1 (exact).
fn textures(m: &Models, samples: u8) -> Scene3d {
    let glass = checker(4, 4, 0xFFFFFF, 0x80C0FF, true);
    let mirrored = made(4, 4, Wrap::Mirror, true, |x, y| if (x + 2 * y) % 3 == 0 { 0xFFE0_A040 } else { 0xFF30_3060 });
    let mut scene = camera(false);
    scene.samples = samples;
    scene.ambient = 0x0030_3030;
    scene.draw_textured(&m.cube, mat_mul(&translate(-1.9, 1.0, 0.0), &rotate_yx(0.5, 0.2)), 0xFFFF_FFFF, DrawStyle::default(), &m.wood);
    scene.draw_textured(&m.ball, translate(1.9, 1.0, 0.0), 0xFFFF_E0C0, DrawStyle { shade: Shade::Studio, specular: 0.5, ..DrawStyle::default() }, &m.tiles);
    scene.draw_textured(&m.ground, translate(0.0, -0.2, 1.0), 0xFFFF_FFFF, DrawStyle::flat(), &m.tiles);
    scene.draw_textured(&m.ground, mat_mul(&translate(1.5, 1.8, -2.5), &rotate_yx(0.0, 1.2)), 0xFFFF_FFFF, DrawStyle { cull: Cull::None, ..DrawStyle::flat() }, &mirrored);
    scene.draw_textured(&m.cube, mat_mul(&translate(0.0, 0.5, -2.5), &rotate_yx(-0.4, 0.0)), 0xFFFF_FFFF, DrawStyle { shade: Shade::Matcap, ..DrawStyle::default() }, &m.tiles);
    scene.draw_textured(&m.cube, mat_mul(&translate(0.0, 0.7, 1.2), &rotate_yx(0.8, 0.0)), 0xFFFF_FFFF, DrawStyle { cull: Cull::None, depth_write: false, ..DrawStyle::flat() }, &glass);
    scene.draw_textured(&m.edges, mat_mul(&translate(-1.9, 1.0, 0.0), &rotate_yx(0.5, 0.2)), 0xFF20_2020, DrawStyle { depth_bias: 0.002, ..DrawStyle::lines(2.0) }, &m.wood);
    scene
}

/// Materials: base color, metallic-roughness, normal, occlusion and
/// emissive maps, an alpha mask with both sides, a blended ball, and a
/// textured draw among them.
fn materials(m: &Models, ortho: bool, samples: u8) -> Scene3d {
    let stripes = made(8, 8, Wrap::Repeat, false, |x, _| if x < 4 { 0xFF00_E000 } else { 0xFF00_40FF });
    let occlusion = made(16, 16, Wrap::Clamp, false, |x, y| {
        let d = ((x as f32 - 7.5).powi(2) + (y as f32 - 7.5).powi(2)).sqrt() / 10.0;
        let v = (255.0 * (1.0 - d).clamp(0.2, 1.0)) as u32;
        0xFF00_0000 | v << 16 | v << 8 | v
    });
    let glow = made(4, 4, Wrap::Mirror, true, |x, y| if (x + y) % 2 == 0 { 0xFFFF_9040 } else { 0xFFB0_6020 });
    let leaves = checker(4, 4, 0x40A040, 0x206020, true);
    let clamped = made(4, 2, Wrap::Clamp, true, |x, y| [0xFFA0_A0A0, 0xFF80_90B0, 0xFFB0_8080, 0xFF80_B080][((x + y) % 4) as usize]);
    let rough_wood = Arc::new(Material3d { base_map: Some(m.wood.clone()), roughness: 0.7, normal_map: Some(bumps(32, 4)), occlusion_map: Some(occlusion), ..Material3d::default() });
    let metal = Arc::new(Material3d { base_color: [0.9, 0.6, 0.3, 1.0], metallic: 1.0, roughness: 0.35, metallic_roughness_map: Some(stripes), ..Material3d::default() });
    let shiny = Arc::new(Material3d { base_color: [0.1, 0.3, 0.8, 1.0], roughness: 0.25, normal_map: Some(bumps(64, 8)), normal_scale: 0.6, ..Material3d::default() });
    let glowing = Arc::new(Material3d { base_color: [0.05, 0.05, 0.05, 1.0], emissive: [1.0, 0.8, 0.6], emissive_map: Some(glow), ..Material3d::default() });
    let cutout = Arc::new(Material3d { base_map: Some(leaves), alpha: AlphaMode3d::Mask(0.6), double_sided: true, ..Material3d::default() });
    let glass = Arc::new(Material3d { base_color: [0.6, 0.8, 1.0, 0.5], roughness: 0.2, alpha: AlphaMode3d::Blend, ..Material3d::default() });
    let floor = Arc::new(Material3d { base_map: Some(clamped.clone()), roughness: 0.9, ..Material3d::default() });
    let mut scene = camera(ortho);
    scene.samples = samples;
    scene.ambient = 0x0040_4850;
    scene.draw_material(&m.ground, translate(0.0, -0.3, 0.0), DrawStyle::default(), &floor);
    scene.draw_material(&m.cube, mat_mul(&translate(-1.9, 0.6, 0.0), &rotate_yx(0.5, 0.2)), DrawStyle::default(), &rough_wood);
    scene.draw_material(&m.ball, translate(0.0, 0.7, -1.6), DrawStyle::default(), &metal);
    scene.draw_material(&m.ball, translate(1.9, 0.7, 0.0), DrawStyle::default(), &shiny);
    scene.draw_material(&m.cube, mat_mul(&translate(0.0, 0.5, 1.9), &rotate_yx(-0.3, 0.0)), DrawStyle::default(), &glowing);
    scene.draw_material(&m.cube, mat_mul(&translate(-0.2, 0.9, 0.2), &rotate_yx(0.9, 0.3)), DrawStyle { cull: Cull::None, ..DrawStyle::default() }, &cutout);
    scene.draw_textured(&m.ground, mat_mul(&translate(2.4, 1.9, -1.5), &rotate_yx(0.0, 1.2)), 0xFFFF_FFFF, DrawStyle { cull: Cull::None, ..DrawStyle::flat() }, &clamped);
    scene.draw_material(&m.ball, translate(-1.6, 1.3, 1.8), DrawStyle { depth_write: false, ..DrawStyle::default() }, &glass);
    scene
}

/// Ids as flat colors with one sample per pixel: the picture of picking.
fn ids(m: &Models) -> Scene3d {
    let mut scene = camera(false);
    scene.clear = 0xFF00_0000;
    scene.samples = 1;
    for (i, x) in [-2.0f32, 0.0, 2.0].into_iter().enumerate() {
        scene.draw(&m.cube, mat_mul(&translate(x, 0.8, 0.0), &rotate_yx(0.3 * i as f32, 0.1)), 0xFF00_0001 + i as u32 * 0x0101, DrawStyle { shade: Shade::Flat, ..DrawStyle::default() });
    }
    scene.draw(&m.ball, translate(0.0, 0.9, -1.6), 0xFF12_3456, DrawStyle { shade: Shade::Flat, ..DrawStyle::default() });
    scene
}
