//! The draw styles of the built-in 3D pipeline (`rf_render::scene3d::DrawStyle`):
//! shading, lines, points, culling, depth states, depth bias and outlines.
//! One scene per feature; the GPU's picture must look like the CPU's
//! (soft3d), within the limits of the other 3D tests. Also 100 000 points
//! and 100 000 lines in two draw calls, with the time of a frame.
//! Skipped (with a note) on machines without a GPU for the backend.
//!
//! For the numbers run: `cargo test --release -p rf-vulkan --test scene3d -- --nocapture`
//!
//! Shared by the GPU backends: `crates/rf-vulkan/tests`, `crates/rf-d3d12/tests`
//! and `crates/rf-metal/tests` include this file. `crate::backend` names
//! the renderer under test.

mod common;

use crate::backend::{Gpu, NAME};
use common::{CLEAR, EDGES_3D, Limits, compare_surfaces, cpu, renderer, soft};
use rf_render::gpu::TargetPixels;
// a backend that cannot read targets back has these calls only in the trait
#[allow(unused_imports)]
use rf_render::gpu::RenderTargets;
use rf_render::scene3d::{AlphaMode3d, Cull, DrawStyle, Material3d, Scene3d, Shade, Texture3d, Wrap};
use rf_render::soft3d::{IDENTITY4, Mat4, Mesh, Soft3d, look_at, mat_mul, orthographic, perspective, rotate_yx};
use rf_render::{DisplayList, Fill, Image, Rect, Surface};
use rf_text::FontCollection;
use std::sync::Arc;
use rf_util::time::Instant;

const WIDTH: u32 = 320;
const HEIGHT: u32 = 240;
const BACK: u32 = 0xFF2A_2D33;

/// A list that shows `image` and nothing else.
fn only(image: Arc<Image>, width: u32, height: u32) -> DisplayList {
    let mut dl = DisplayList::new();
    dl.image(Rect::new(0.0, 0.0, width as f32, height as f32), image);
    dl
}

/// Draw `scene` into a target with the GPU and return the picture.
fn gpu_picture(gpu: &mut Gpu, scene: &Scene3d, width: u32, height: u32) -> Surface {
    gpu.set_target_scene("style", scene.clone());
    let got = gpu.render_to_surface(&only(Arc::new(Image::target("style", width, height)), width, height), &FontCollection::new(), width, height, 1.0, CLEAR).unwrap();
    assert_eq!(gpu.stats().target_fills, 1);
    got
}

/// The GPU's picture of `scene` must look like the CPU's.
fn check(gpu: &mut Gpu, name: &str, scene: &Scene3d) -> Surface {
    let got = gpu_picture(gpu, scene, WIDTH, HEIGHT);
    let want = cpu(&only(soft(scene, WIDTH, HEIGHT), WIDTH, HEIGHT), WIDTH, HEIGHT);
    compare_surfaces(name, &want, &got, EDGES_3D);
    got
}

/// A camera above and beside the origin, with perspective or without.
fn camera(ortho: bool) -> Scene3d {
    let aspect = WIDTH as f32 / HEIGHT as f32;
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
        // one segment to each corner that differs in one higher axis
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

/// A pseudo random number 0..1 (the same on every run).
fn random(state: &mut u32) -> f32 {
    *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    (*state >> 8) as f32 / (1 << 24) as f32
}

#[test]
fn shades_match_the_cpu() {
    let Some(mut gpu) = renderer() else { return };
    let ball = Arc::new(Mesh::sphere(0.9, 24));
    let cube = Arc::new(Mesh::cube(0.6));
    for (name, ortho, light_in_view) in [("style-shades", false, false), ("style-shades-ortho", true, false), ("style-shades-headlight", false, true)] {
        let mut scene = camera(ortho);
        (scene.light_in_view, scene.ambient) = (light_in_view, 0x0020_2838);
        if light_in_view {
            scene.light = [0.3, -0.2, -1.0];
        }
        let style = |shade: Shade, specular: f32| DrawStyle { shade, specular, ..DrawStyle::default() };
        scene.draw(&ball, translate(-2.2, 0.9, 0.0), 0xFFC8_6040, style(Shade::Lit, 0.0));
        scene.draw(&ball, translate(0.0, 0.9, 0.0), 0xFFC8_6040, style(Shade::Studio, 0.8));
        scene.draw(&ball, translate(2.2, 0.9, 0.0), 0xFFB0_B0B0, style(Shade::Matcap, 0.0));
        scene.draw(&ball, translate(0.0, 0.9, -2.4), 0xFF40_90C0, style(Shade::Flat, 0.0));
        // a stretched and turned cube: the normal matrix in view space
        let stretch = [2.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        let slab = mat_mul(&translate(0.0, 0.6, 2.4), &mat_mul(&rotate_yx(0.6, -0.4), &stretch));
        scene.draw(&cube, slab, 0xFF60_C080, style(Shade::Studio, 0.3));
        scene.draw(&cube, translate(-2.4, 0.6, 2.2), 0xFFD0_D0D0, style(Shade::Matcap, 0.0));
        check(&mut gpu, name, &scene);
    }
}

#[test]
fn lines_match_the_cpu() {
    let Some(mut gpu) = renderer() else { return };
    let grid = Arc::new(grid_lines(40.0, 1.0));
    let mut axes = Mesh { positions: vec![[-40.0, 0.0, 0.0], [40.0, 0.0, 0.0], [0.0, 0.0, -40.0], [0.0, 0.0, 40.0], [0.0, 0.0, 0.0], [0.0, 3.0, 0.0]], indices: vec![0, 1, 2, 3, 4, 5], ..Mesh::default() };
    // a color per vertex: each axis fades along its length
    axes.colors = vec![0xFFFF_4040, 0xFF80_2020, 0xFF40_40FF, 0xFF20_2080, 0xFF40_FF40, 0xFFFF_FFFF];
    let axes = Arc::new(axes);
    for (name, ortho) in [("style-lines", false), ("style-lines-ortho", true)] {
        // The camera is low and inside the grid: many lines pass behind it.
        let mut scene = camera(ortho);
        scene.view = look_at([3.0, 1.2, 5.0], [0.0, 0.3, 0.0], [0.0, 1.0, 0.0]);
        scene.draw(&grid, IDENTITY4, 0xFF50_5660, DrawStyle::lines(1.0));
        scene.draw(&axes, translate(0.0, 0.002, 0.0), 0xFFFF_FFFF, DrawStyle::lines(3.0));
        // thick, half transparent, turned
        scene.draw(&Arc::new(cube_edges(0.8)), mat_mul(&translate(-1.0, 1.0, 0.0), &rotate_yx(0.5, 0.3)), 0xA0FF_C040, DrawStyle::lines(6.0));
        check(&mut gpu, name, &scene);
    }
}

#[test]
fn points_match_the_cpu() {
    let Some(mut gpu) = renderer() else { return };
    // the vertices of a ball as dots, each with its own color
    let mut ball = Mesh::sphere(1.5, 12);
    ball.indices = (0..ball.positions.len() as u32).collect();
    ball.colors = ball.positions.iter().map(|p| 0xFF00_0000 | ((p[0] * 60.0 + 128.0) as u32) << 16 | ((p[1] * 60.0 + 128.0) as u32) << 8 | 0xC0).collect();
    let ball = Arc::new(ball);
    let cube = Arc::new(Mesh::cube(0.8));
    for (name, ortho) in [("style-points", false), ("style-points-ortho", true)] {
        let mut scene = camera(ortho);
        // a cube in the middle hides the dots behind it
        scene.lit(&cube, translate(0.0, 0.8, 0.0), 0xFF80_8890);
        scene.draw(&ball, translate(0.0, 0.8, 0.0), 0xFFFF_FFFF, DrawStyle::points(5.0));
        // dots that show through everything, and tiny ones
        scene.draw(&ball, mat_mul(&translate(-2.5, 1.0, 1.0), &rotate_yx(0.3, 0.0)), 0xFFFF_D020, DrawStyle { depth_test: false, ..DrawStyle::points(2.0) });
        check(&mut gpu, name, &scene);
    }
}

#[test]
fn wireframes_and_depth_bias_match_the_cpu() {
    let Some(mut gpu) = renderer() else { return };
    let cube = Arc::new(Mesh::cube(1.0));
    let edges = Arc::new(cube_edges(1.0));
    for (name, ortho) in [("style-wire", false), ("style-wire-ortho", true)] {
        let mut scene = camera(ortho);
        // Edges over faces: the lines lie in the faces. A bias pulls them
        // in front, so no face cuts into its edges.
        let left = mat_mul(&translate(-1.8, 1.0, 0.0), &rotate_yx(0.4, 0.0));
        scene.lit(&cube, left, 0xFF70_90B0);
        scene.draw(&edges, left, 0xFFFF_FFFF, DrawStyle { depth_bias: 0.002, ..DrawStyle::lines(2.0) });
        // Hidden lines: faces in the background color, pushed back a
        // little, hide the edges behind them.
        let right = mat_mul(&translate(1.8, 1.0, 0.0), &rotate_yx(-0.5, 0.2));
        scene.draw(&cube, right, BACK, DrawStyle { depth_bias: -0.002, ..DrawStyle::flat() });
        scene.draw(&edges, right, 0xFFE0_C060, DrawStyle::lines(2.0));
        let got = check(&mut gpu, name, &scene);
        // the white edges of the left cube are on top of its faces
        let white = |p: u32| (0..3).all(|c| (p >> (c * 8)) & 0xFF > 0xE0);
        assert!(got.rows().flatten().filter(|&&p| white(p)).count() > 150, "the edges are not cut by their faces");
    }
}

#[test]
fn outlines_match_the_cpu() {
    let Some(mut gpu) = renderer() else { return };
    let ball = Arc::new(Mesh::sphere(1.0, 24));
    for (name, ortho) in [("style-outline", false), ("style-outline-ortho", true)] {
        let mut scene = camera(ortho);
        // The colors are not too far from the background: where the outline
        // folds at the silhouette there are triangles a quarter of a pixel
        // thin, and such a triangle can take or miss two samples of a pixel.
        for (x, pixels, color) in [(-1.6, 3.0, 0xFFD0_8820), (1.6, 6.0, 0xFF30_A0D8)] {
            let model = mat_mul(&translate(x, 1.0, 0.0), &[1.0, 0.0, 0.0, 0.0, 0.0, 0.7, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
            // the back faces, moved outwards on the screen, in one color
            scene.draw(&ball, model, color, DrawStyle { cull: Cull::Front, inflate: pixels, ..DrawStyle::flat() });
            scene.draw(&ball, model, 0xFF90_9498, DrawStyle { shade: Shade::Matcap, ..DrawStyle::default() });
        }
        check(&mut gpu, name, &scene);
    }
}

#[test]
fn xray_and_culling_match_the_cpu() {
    let Some(mut gpu) = renderer() else { return };
    let cube = Arc::new(Mesh::cube(1.0));
    let ball = Arc::new(Mesh::sphere(0.6, 16));
    let mut scene = camera(false);
    // something solid inside and behind
    scene.lit(&ball, translate(-1.6, 1.0, 0.0), 0xFFE0_6040);
    scene.lit(&ball, translate(1.6, 1.0, 0.0), 0xFFE0_6040);
    // x-ray: both sides, half transparent, no depth written
    let glass = DrawStyle { cull: Cull::None, depth_write: false, ..DrawStyle::default() };
    scene.draw(&cube, mat_mul(&translate(-1.6, 1.0, 0.0), &rotate_yx(0.5, 0.0)), 0x6060_A0E0, glass);
    // the inside of a box: front faces culled
    scene.draw(&cube, mat_mul(&translate(1.6, 1.0, 0.0), &rotate_yx(0.3, 0.0)), 0xFF80_C080, DrawStyle { cull: Cull::Front, ..DrawStyle::default() });
    // on top of everything: no depth test
    scene.draw(&ball, translate(0.0, 0.3, -3.0), 0xC0FF_FF40, DrawStyle { depth_test: false, ..DrawStyle::flat() });
    // drawn last, behind the glass: the glass wrote no depth, so it shows in front
    scene.lit(&ball, translate(-1.2, 1.0, 1.6), 0xFF40_E0A0);
    check(&mut gpu, "style-xray", &scene);
}

#[test]
fn many_points_and_lines_are_two_draw_calls() {
    let Some(mut gpu) = renderer() else { return };
    const COUNT: usize = 100_000;
    let (width, height) = (800, 600);
    let mut seed = 7;
    // dots on a ball, and short lines around it
    let mut dots = Mesh::default();
    let mut lines = Mesh::default();
    for i in 0..COUNT {
        let y = 1.0 - 2.0 * (i as f32 + 0.5) / COUNT as f32;
        let (r, angle) = ((1.0 - y * y).sqrt(), i as f32 * 2.399_963);
        let p = [r * angle.cos() * 2.0, y * 2.0, r * angle.sin() * 2.0];
        dots.positions.push(p);
        dots.colors.push(0xFF00_0000 | ((random(&mut seed) * 255.0) as u32) << 16 | 0x8040 | ((i % 256) as u32));
        let q: [f32; 3] = std::array::from_fn(|k| p[k] * 1.4 + (random(&mut seed) - 0.5) * 0.3);
        lines.positions.extend([[p[0] * 1.3, p[1] * 1.3, p[2] * 1.3], q]);
    }
    dots.indices = (0..COUNT as u32).collect();
    lines.indices = (0..2 * COUNT as u32).collect();
    let mut scene = Scene3d::new(BACK, look_at([3.0, 2.0, 6.0], [0.0; 3], [0.0, 1.0, 0.0]), perspective(0.8, width as f32 / height as f32, 0.1, 100.0));
    scene.draw(&Arc::new(dots), IDENTITY4, 0xFFFF_FFFF, DrawStyle::points(2.0));
    scene.draw(&Arc::new(lines), IDENTITY4, 0x80FF_E080, DrawStyle::lines(1.0));
    assert_eq!(scene.draws.iter().map(|d| d.index_count()).collect::<Vec<_>>(), [6 * COUNT, 6 * COUNT], "two draw calls of 200 000 triangles each");

    // the first frame uploads the two meshes (as quads)
    let t0 = Instant::now();
    let got = gpu_picture(&mut gpu, &scene, width, height);
    let first = t0.elapsed().as_micros();
    // the CPU draws the same picture; nearly every pixel is on an edge here
    let t0 = Instant::now();
    let image = soft(&scene, width, height);
    let cpu_time = t0.elapsed().as_micros();
    let want = cpu(&only(image, width, height), width, height);
    compare_surfaces("style-many", &want, &got, Limits { exact: 3, edge_fraction: 0.25, worst: 255 });

    // later frames: the camera turns, nothing is uploaded, two draw calls
    let list = only(Arc::new(Image::target("style", width, height)), width, height);
    let fonts = FontCollection::new();
    let mut times = Vec::new();
    for i in 0..60 {
        scene.view = look_at([3.0 + i as f32 * 0.02, 2.0, 6.0], [0.0; 3], [0.0, 1.0, 0.0]);
        let t0 = Instant::now();
        gpu.set_target_scene("style", scene.clone());
        gpu.draw_offscreen(&list, &fonts, width, height, 1.0, CLEAR, false).unwrap();
        times.push(t0.elapsed().as_micros());
        let s = gpu.stats();
        assert_eq!((s.target_fills, s.atlas_bytes), (1, 0));
    }
    times.sort_unstable();
    eprintln!(
        "100 000 points and 100 000 lines, {width}x{height}, 4x MSAA, 2 draw calls ({}; validation layer: {}):\n\
         \x20 first GPU frame (uploads 2 x 400 000 vertices, reads the picture back): {first} us\n\
         \x20 later GPU frames, the camera moves (median of {}; until the GPU is done): {} us\n\
         \x20 CPU (soft3d): {cpu_time} us",
        gpu.device_name(),
        if gpu.validation_enabled() { "on" } else { "off" },
        times.len(),
        times[times.len() / 2],
    );
}

// ---- base color textures ----------------------------------------------------------

/// A texture of `width x height` texels: a checker of two colors with a
/// few texels of other colors, and the alpha going down along the rows
/// when `fade` is set.
fn checker(width: u32, height: u32, a: u32, b: u32, fade: bool) -> Arc<Texture3d> {
    let texel = |x: u32, y: u32| {
        let color = if (x * 7 + y * 3).is_multiple_of(11) { 0x00E0_4030 } else if (x + y).is_multiple_of(2) { a & 0x00FF_FFFF } else { b & 0x00FF_FFFF };
        let alpha = if fade { 255 - y * 200 / height.max(1) } else { 255 };
        alpha << 24 | color
    };
    Arc::new(Texture3d::new(width, height, (0..height).flat_map(|y| (0..width).map(move |x| texel(x, y))).collect()))
}

/// The backend draws a scene with `samples: 1` with one sample (Vulkan).
/// Direct3D 12 and Metal draw every scene with four.
const EXACT_SCENES: bool = matches!(NAME.as_bytes(), b"Vulkan");

#[test]
fn textures_match_the_cpu() {
    let Some(mut gpu) = renderer() else { return };
    let cube = Arc::new(Mesh::cube(1.0));
    let ball = Arc::new(Mesh::sphere(1.0, 24));
    // a square on the ground; the texture is on it three times each way,
    // from -1 to 2: it repeats also below 0
    let ground = Arc::new(Mesh {
        positions: vec![[-1.5, 0.0, -1.5], [-1.5, 0.0, 1.5], [1.5, 0.0, 1.5], [1.5, 0.0, -1.5]],
        normals: vec![[0.0, 1.0, 0.0]; 4],
        uvs: vec![[-1.0, -1.0], [-1.0, 2.0], [2.0, 2.0], [2.0, -1.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Mesh::default()
    });
    let (wood, tiles, glass) = (checker(4, 4, 0xC09060, 0x805030, false), checker(8, 4, 0xE0E0E0, 0x4060A0, false), checker(4, 4, 0xFFFFFF, 0x80C0FF, true));
    for (name, ortho, samples) in [("style-textures", false, 4), ("style-textures-ortho", true, 4), ("style-textures-exact", false, 1)] {
        if samples == 1 && !EXACT_SCENES {
            continue;
        }
        let mut scene = camera(ortho);
        scene.samples = samples;
        scene.ambient = 0x0030_3030;
        // lit, and the color of the draw tints the texture
        scene.draw_textured(&cube, mat_mul(&translate(-1.9, 1.0, 0.0), &rotate_yx(0.5, 0.2)), 0xFFFF_FFFF, DrawStyle::default(), &wood);
        scene.draw_textured(&ball, translate(1.9, 1.0, 0.0), 0xFFFF_E0C0, DrawStyle { shade: Shade::Studio, specular: 0.5, ..DrawStyle::default() }, &tiles);
        // flat, both sides, repeated
        scene.draw_textured(&ground, translate(0.0, -0.2, 1.0), 0xFFFF_FFFF, DrawStyle::flat(), &tiles);
        // the same mesh with another texture, and without one
        scene.draw_textured(&cube, mat_mul(&translate(0.0, 0.5, -2.5), &rotate_yx(-0.4, 0.0)), 0xFFFF_FFFF, DrawStyle { shade: Shade::Matcap, ..DrawStyle::default() }, &tiles);
        scene.lit(&cube, mat_mul(&translate(2.2, 0.5, -2.8), &rotate_yx(0.3, 0.0)), 0xFF70_9050);
        // texels with alpha: what is behind shows through
        scene.draw_textured(&cube, mat_mul(&translate(0.0, 0.7, 1.2), &rotate_yx(0.8, 0.0)), 0xFFFF_FFFF, DrawStyle { cull: Cull::None, depth_write: false, ..DrawStyle::flat() }, &glass);
        // lines do not use a texture
        scene.draw_textured(&Arc::new(cube_edges(1.0)), mat_mul(&translate(-1.9, 1.0, 0.0), &rotate_yx(0.5, 0.2)), 0xFF20_2020, DrawStyle { depth_bias: 0.002, ..DrawStyle::lines(2.0) }, &wood);
        if samples == 1 {
            // without anti-aliasing a pixel on an edge is of one side or the
            // other, and the two rasterizers do not always agree which
            let got = gpu_picture(&mut gpu, &scene, WIDTH, HEIGHT);
            let want = cpu(&only(soft(&scene, WIDTH, HEIGHT), WIDTH, HEIGHT), WIDTH, HEIGHT);
            compare_surfaces(name, &want, &got, Limits { exact: 3, edge_fraction: 0.002, worst: 255 });
        } else {
            check(&mut gpu, name, &scene);
        }
    }
    // A texture the app dropped is freed some frames later; one it still
    // holds is used again without a new upload. (The validation layer
    // checks that nothing is freed while a frame uses it.)
    let held = Arc::downgrade(&wood);
    drop(wood);
    let mut scene = camera(false);
    scene.draw_textured(&cube, IDENTITY4, 0xFFFF_FFFF, DrawStyle::default(), &tiles);
    for _ in 0..6 {
        gpu_picture(&mut gpu, &scene, WIDTH, HEIGHT);
    }
    assert!(held.upgrade().is_none(), "the renderer let go of the texture the app dropped");
    check(&mut gpu, "style-textures-again", &scene);
}

// ---- materials lit per pixel -------------------------------------------------------

/// A texture made by `texel(x, y)`, read as `wrap` and `nearest` say.
fn made(width: u32, height: u32, wrap: Wrap, nearest: bool, texel: impl Fn(u32, u32) -> u32) -> Arc<Texture3d> {
    let pixels = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| texel(x, y)).collect();
    Arc::new(Texture3d { wrap: [wrap; 2], nearest, ..Texture3d::new(width, height, pixels) })
}

/// A normal map of round bumps, `cells` across each way (tangent space,
/// glTF: r g b are x y z).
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

#[test]
fn materials_match_the_cpu() {
    let Some(mut gpu) = renderer() else { return };
    let cube = Arc::new(Mesh::cube(0.8));
    let ball = Arc::new(Mesh::sphere(0.9, 32));
    let ground = Arc::new(Mesh {
        positions: vec![[-2.5, 0.0, -2.5], [-2.5, 0.0, 2.5], [2.5, 0.0, 2.5], [2.5, 0.0, -2.5]],
        normals: vec![[0.0, 1.0, 0.0]; 4],
        uvs: vec![[-0.5, -0.5], [-0.5, 1.5], [1.5, 1.5], [1.5, -0.5]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Mesh::default()
    });
    let wood = checker(4, 4, 0xC09060, 0x805030, false);
    // roughness in green and metal in blue, in stripes
    let stripes = made(8, 8, Wrap::Repeat, false, |x, _| if x < 4 { 0xFF00_E000 } else { 0xFF00_40FF });
    let occlusion = made(16, 16, Wrap::Clamp, false, |x, y| {
        let d = ((x as f32 - 7.5).powi(2) + (y as f32 - 7.5).powi(2)).sqrt() / 10.0;
        let v = (255.0 * (1.0 - d).clamp(0.2, 1.0)) as u32;
        0xFF00_0000 | v << 16 | v << 8 | v
    });
    // Nearest maps have colors close to each other: on a texel border the
    // CPU and the GPU may pick different texels.
    let glow = made(4, 4, Wrap::Mirror, true, |x, y| if (x + y) % 2 == 0 { 0xFFFF_9040 } else { 0xFFB0_6020 });
    let leaves = checker(4, 4, 0x40A040, 0x206020, true);
    let tiles_clamped = made(4, 2, Wrap::Clamp, true, |x, y| [0xFFA0_A0A0, 0xFF80_90B0, 0xFFB0_8080, 0xFF80_B080][((x + y) % 4) as usize]);
    let rough_wood = Arc::new(Material3d { base_map: Some(wood.clone()), roughness: 0.7, normal_map: Some(bumps(32, 4)), occlusion_map: Some(occlusion), ..Material3d::default() });
    let metal = Arc::new(Material3d { base_color: [0.9, 0.6, 0.3, 1.0], metallic: 1.0, roughness: 0.35, metallic_roughness_map: Some(stripes), ..Material3d::default() });
    let shiny = Arc::new(Material3d { base_color: [0.1, 0.3, 0.8, 1.0], roughness: 0.25, normal_map: Some(bumps(64, 8)), normal_scale: 0.6, ..Material3d::default() });
    let glowing = Arc::new(Material3d { base_color: [0.05, 0.05, 0.05, 1.0], emissive: [1.0, 0.8, 0.6], emissive_map: Some(glow), ..Material3d::default() });
    let cutout = Arc::new(Material3d { base_map: Some(leaves.clone()), alpha: AlphaMode3d::Mask(0.6), double_sided: true, ..Material3d::default() });
    let glass = Arc::new(Material3d { base_color: [0.6, 0.8, 1.0, 0.5], roughness: 0.2, alpha: AlphaMode3d::Blend, ..Material3d::default() });
    let floor = Arc::new(Material3d { base_map: Some(tiles_clamped.clone()), roughness: 0.9, ..Material3d::default() });
    for (name, ortho, samples) in [("style-materials", false, 4), ("style-materials-ortho", true, 4), ("style-materials-exact", false, 1)] {
        if samples == 1 && !EXACT_SCENES {
            continue;
        }
        let mut scene = camera(ortho);
        scene.samples = samples;
        scene.ambient = 0x0040_4850;
        scene.draw_material(&ground, translate(0.0, -0.3, 0.0), DrawStyle::default(), &floor);
        scene.draw_material(&cube, mat_mul(&translate(-1.9, 0.6, 0.0), &rotate_yx(0.5, 0.2)), DrawStyle::default(), &rough_wood);
        scene.draw_material(&ball, translate(0.0, 0.7, -1.6), DrawStyle::default(), &metal);
        scene.draw_material(&ball, translate(1.9, 0.7, 0.0), DrawStyle::default(), &shiny);
        scene.draw_material(&cube, mat_mul(&translate(0.0, 0.5, 1.9), &rotate_yx(-0.3, 0.0)), DrawStyle::default(), &glowing);
        // cut out, both sides drawn: the inside shows through the holes
        scene.draw_material(&cube, mat_mul(&translate(-0.2, 0.9, 0.2), &rotate_yx(0.9, 0.3)), DrawStyle { cull: Cull::None, ..DrawStyle::default() }, &cutout);
        // the old path with a clamped, nearest texture
        scene.draw_textured(&ground, mat_mul(&translate(2.4, 1.9, -1.5), &rotate_yx(0.0, 1.2)), 0xFFFF_FFFF, DrawStyle { cull: Cull::None, ..DrawStyle::flat() }, &tiles_clamped);
        // blended last, without depth writes
        scene.draw_material(&ball, translate(-1.6, 1.3, 1.8), DrawStyle { depth_write: false, ..DrawStyle::default() }, &glass);
        if samples == 1 {
            // without anti-aliasing a pixel on an edge is of one side or the
            // other, and the two rasterizers do not always agree which
            let got = gpu_picture(&mut gpu, &scene, WIDTH, HEIGHT);
            let want = cpu(&only(soft(&scene, WIDTH, HEIGHT), WIDTH, HEIGHT), WIDTH, HEIGHT);
            compare_surfaces(name, &want, &got, Limits { exact: 3, edge_fraction: 0.002, worst: 255 });
        } else {
            check(&mut gpu, name, &scene);
        }
    }
    // A material the app dropped is freed some frames later, and so are
    // its maps; the validation layer checks that nothing is freed while a
    // frame uses it.
    let held = (Arc::downgrade(&rough_wood), Arc::downgrade(&wood));
    drop((rough_wood, wood));
    let mut scene = camera(false);
    scene.draw_material(&ball, IDENTITY4, DrawStyle::default(), &metal);
    for _ in 0..6 {
        gpu_picture(&mut gpu, &scene, WIDTH, HEIGHT);
    }
    assert!(held.0.upgrade().is_none() && held.1.upgrade().is_none(), "the renderer let go of the material and the map the app dropped");
    check(&mut gpu, "style-materials-again", &scene);
}

/// A normal map of one texel: the tangent space normal (x, y, z), -1..1.
fn flat_normal_map(x: f32, y: f32, z: f32) -> Arc<Texture3d> {
    let byte = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u32;
    made(1, 1, Wrap::Repeat, true, move |_, _| 0xFF00_0000 | byte(x) << 16 | byte(y) << 8 | byte(z))
}

/// The mean brightness (r + g + b) and the number of white pixels (every
/// channel 250 or more) of a picture, over the pixels that are not the
/// background.
fn brightness(s: &Surface) -> (f64, usize) {
    let (mut sum, mut count, mut white) = (0.0, 0usize, 0usize);
    for y in 0..s.height() {
        for x in 0..s.width() {
            let p = s.pixel(x, y);
            if p & 0xFF_FFFF == BACK & 0xFF_FFFF {
                continue;
            }
            let c = [(p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF];
            sum += f64::from(c[0] + c[1] + c[2]);
            count += 1;
            white += usize::from(c.iter().all(|&v| v >= 250));
        }
    }
    (sum / count.max(1) as f64, white)
}

/// One sphere with `material`, seen from the front, lit from above.
fn one_ball(ball: &Arc<Mesh>, material: &Arc<Material3d>) -> Scene3d {
    let aspect = WIDTH as f32 / HEIGHT as f32;
    let mut scene = Scene3d::new(BACK, look_at([0.0, 0.0, 3.2], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]), perspective(0.75, aspect, 0.1, 100.0));
    scene.light = [0.0, -1.0, -0.2];
    scene.ambient = 0x0030_3438;
    scene.draw_material(ball, IDENTITY4, DrawStyle::default(), material);
    scene
}

/// The glTF lighting of materials, on the GPU as on the CPU: a sweep of
/// roughness (from a mirror to fully rough) on plastic and on metal, and
/// the conventions of the normal map. A flat normal map (0, 0, 1) changes
/// nothing; one that tilts the normals up (green, glTF: y is up in the
/// picture) makes a sphere lit from above brighter, and turning green
/// around makes it darker, so a flipped tangent frame shows. A smooth
/// sphere has a small round highlight that rolls off: no large area is
/// pure white.
#[test]
fn materials_follow_gltf() {
    let Some(mut gpu) = renderer() else { return };
    let ball = Arc::new(Mesh::sphere(0.7, 32));
    let mut sweep = camera(false);
    sweep.ambient = 0x0030_3438;
    for (k, roughness) in [0.0, 0.1, 0.25, 0.5, 0.75, 1.0].into_iter().enumerate() {
        for (row, metallic) in [0.0, 1.0].into_iter().enumerate() {
            let m = Arc::new(Material3d { base_color: [0.8, 0.5, 0.2, 1.0], metallic, roughness, ..Material3d::default() });
            let small = Arc::new(Mesh::sphere(0.35, 24));
            sweep.draw_material(&small, translate(-2.0 + 0.8 * k as f32, 0.4 + 0.9 * row as f32, 0.0), DrawStyle::default(), &m);
        }
    }
    check(&mut gpu, "style-materials-roughness", &sweep);

    let plain = Arc::new(Material3d { base_color: [0.6, 0.6, 0.6, 1.0], roughness: 0.5, ..Material3d::default() });
    let with_map = |map: Arc<Texture3d>| Arc::new(Material3d { normal_map: Some(map), ..(*plain).clone() });
    let pictures: Vec<(Surface, Surface)> = [plain.clone(), with_map(flat_normal_map(0.0, 0.0, 1.0)), with_map(flat_normal_map(0.0, 0.6, 0.8)), with_map(flat_normal_map(0.0, -0.6, 0.8))]
        .iter()
        .zip(["style-normal-none", "style-normal-flat", "style-normal-up", "style-normal-down"])
        .map(|(m, name)| {
            let scene = one_ball(&ball, m);
            let want = cpu(&only(soft(&scene, WIDTH, HEIGHT), WIDTH, HEIGHT), WIDTH, HEIGHT);
            (want, check(&mut gpu, name, &scene))
        })
        .collect();
    for (k, (want, got)) in pictures.iter().enumerate() {
        eprintln!("normal map {k}: CPU {:?}, GPU {:?}", brightness(want), brightness(got));
    }
    // a flat normal map is the same as none (on the CPU and on the GPU)
    for which in [0, 1] {
        let pick = |k: usize| if which == 0 { &pictures[k].0 } else { &pictures[k].1 };
        compare_surfaces("style-normal-flat-is-none", pick(0), pick(1), Limits { exact: 2, edge_fraction: 0.0, worst: 2 });
        let (up, down, none) = (brightness(pick(2)).0, brightness(pick(3)).0, brightness(pick(0)).0);
        assert!(up > none + 10.0 && down < none - 10.0, "normals tilted up are lit more from above: up {up:.1}, none {none:.1}, down {down:.1}");
    }

    // a mirror-smooth sphere: one small highlight, not a white area
    let mirror = Arc::new(Material3d { base_color: [0.1, 0.1, 0.12, 1.0], roughness: 0.0, ..Material3d::default() });
    let scene = one_ball(&ball, &mirror);
    let got = check(&mut gpu, "style-materials-mirror", &scene);
    let (_, white) = brightness(&got);
    assert!(white < 60, "{white} pixels of the smooth sphere are pure white");
}

// ---- exact colors and reading a target back (picking) -----------------------------

const ID_WIDTH: u32 = 96;
const ID_HEIGHT: u32 = 64;

/// Objects drawn in flat colors that are their ids, without anti-aliasing:
/// what an app draws to find the object under the pointer.
fn id_scene() -> Scene3d {
    let view = look_at([0.0, 1.5, 6.0], [0.0; 3], [0.0, 1.0, 0.0]);
    let mut scene = Scene3d::new(0xFF00_0000, view, perspective(0.8, ID_WIDTH as f32 / ID_HEIGHT as f32, 0.1, 100.0));
    scene.samples = 1;
    let id = |n: u32| 0xFF00_0000 | n;
    // ids with bits in every channel; lit styles would change them, flat ones do not
    scene.draw(&Arc::new(Mesh::cube(1.0)), rotate_yx(0.5, 0.3), id(0x01_02_03), DrawStyle { cull: Cull::Back, ..DrawStyle::flat() });
    scene.draw(&Arc::new(Mesh::sphere(0.8, 12)), translate(-2.2, 0.0, 0.0), id(0xFE_80_7F), DrawStyle::flat());
    scene.draw(&Arc::new(cube_edges(0.7)), translate(2.2, 0.0, 0.0), id(0x00_00_01), DrawStyle::lines(3.0));
    let mut dots = Mesh::sphere(1.6, 6);
    dots.indices = (0..dots.positions.len() as u32).collect();
    scene.draw(&Arc::new(dots), IDENTITY4, id(0x12_34_56), DrawStyle::points(3.0));
    scene
}

/// Draw a frame that shows no target and does not wait for the GPU.
fn frame(gpu: &mut Gpu) {
    gpu.create_target("frame", 8, 8).unwrap();
    gpu.render_to_target("frame", &DisplayList::new(), &FontCollection::new(), 1.0, 0xFF00_0000).unwrap();
}

/// Draw frames until the answer for `ticket` is there. Returns it, how
/// many frames were drawn, and what else arrived.
fn wait_for(gpu: &mut Gpu, ticket: u64) -> (TargetPixels, usize, Vec<TargetPixels>) {
    let mut others = Vec::new();
    for frames in 1..=20 {
        frame(gpu);
        // an app asks once per frame; here a moment later, as its next frame would
        std::thread::sleep(std::time::Duration::from_millis(5));
        for answer in gpu.take_target_pixels() {
            if answer.ticket == ticket {
                return (answer, frames, others);
            }
            others.push(answer);
        }
    }
    panic!("the pixels of ticket {ticket} did not arrive");
}

#[test]
fn ids_drawn_as_colors_are_read_back_exactly() {
    let Some(mut gpu) = renderer() else { return };
    let scene = id_scene();
    gpu.create_target("ids", ID_WIDTH, ID_HEIGHT).unwrap();
    gpu.set_target_scene("ids", scene.clone());
    let Some(all) = gpu.request_target_pixels("ids", [0, 0, ID_WIDTH, ID_HEIGHT]) else {
        eprintln!("SKIPPED: {NAME} cannot read targets back");
        return;
    };
    // a part, and a part that hangs over the edge
    let part = gpu.request_target_pixels("ids", [40, 28, 5, 5]).unwrap();
    let over = gpu.request_target_pixels("ids", [ID_WIDTH - 3, ID_HEIGHT - 2, 10, 10]).unwrap();
    assert!(all < part && part < over, "tickets count up");
    assert_eq!(gpu.request_target_pixels("no such target", [0, 0, 1, 1]), None);
    assert!(gpu.take_target_pixels().is_empty(), "nothing before a frame was drawn");

    // No frame shows the target: the read alone makes the scene draw.
    let (over, frames, others) = wait_for(&mut gpu, over);
    assert_eq!(frames, 1, "the answer is there after one frame");
    let [all, part] = <[TargetPixels; 2]>::try_from(others).expect("the three reads of one frame arrive together, in order");
    assert_eq!((all.name.as_str(), all.rect, all.pixels.len()), ("ids", [0, 0, ID_WIDTH, ID_HEIGHT], (ID_WIDTH * ID_HEIGHT) as usize));
    assert_eq!((part.rect, over.rect), ([40, 28, 5, 5], [ID_WIDTH - 3, ID_HEIGHT - 2, 3, 2]));

    // The CPU draws the same ids, pixel for pixel. (4x MSAA is asked for,
    // but a scene with one sample is never smoothed.)
    let mut cpu = Soft3d::new(ID_WIDTH, ID_HEIGHT);
    cpu.set_msaa(4);
    cpu.render(&scene);
    let want = cpu.pixels();
    let at = |x: u32, y: u32| all.pixels[(y * ID_WIDTH + x) as usize];
    // The same picture. The two rasterizers place vertices on grids of
    // different fineness, so a pixel whose middle is on an edge can go to
    // either side: a few pixels may have the id of the pixel next to them.
    let differ: Vec<(u32, u32)> = (0..ID_HEIGHT).flat_map(|y| (0..ID_WIDTH).map(move |x| (x, y))).filter(|&(x, y)| at(x, y) != want[(y * ID_WIDTH + x) as usize]).collect();
    eprintln!("ids: {} of {} pixels differ between the GPU and the CPU (pixels on edges)", differ.len(), want.len());
    assert!(differ.len() <= want.len() / 100, "{} pixels of the GPU differ from the CPU's", differ.len());
    for &(x, y) in &differ {
        let near = (y.saturating_sub(1)..=(y + 1).min(ID_HEIGHT - 1)).flat_map(|ny| (x.saturating_sub(1)..=(x + 1).min(ID_WIDTH - 1)).map(move |nx| (ny * ID_WIDTH + nx) as usize));
        assert!(near.into_iter().any(|i| want[i] == at(x, y)), "pixel {x},{y}: {:#x} is not next to it in the CPU's picture", at(x, y));
    }
    // every pixel is the background or one of the ids, and each id is there
    let ids = [0xFF00_0000, 0xFF01_0203, 0xFFFE_807F, 0xFF00_0001, 0xFF12_3456];
    assert!(all.pixels.iter().all(|p| ids.contains(p)), "a color that is no id: something was blended");
    for id in ids {
        assert!(all.pixels.iter().filter(|&&p| p == id).count() >= 9, "{id:#x} is missing");
    }
    // known places: the corner, the cube in the middle, the ball on the left
    assert_eq!((at(0, 0), at(48, 32), at(21, 32)), (0xFF00_0000, 0xFF01_0203, 0xFFFE_807F));
    // the parts are cut from the same picture
    let cut = |rect: [u32; 4]| -> Vec<u32> { (rect[1]..rect[1] + rect[3]).flat_map(|y| (rect[0]..rect[0] + rect[2]).map(move |x| (x, y))).map(|(x, y)| at(x, y)).collect() };
    assert_eq!((part.pixels, over.pixels), (cut(part.rect), cut(over.rect)));

    // A frame that shows the target: the picture on the screen has the ids too.
    let shown = gpu.render_to_surface(&only(Arc::new(Image::target("ids", ID_WIDTH, ID_HEIGHT)), ID_WIDTH, ID_HEIGHT), &FontCollection::new(), ID_WIDTH, ID_HEIGHT, 1.0, CLEAR).unwrap();
    assert_eq!(gpu.stats().target_fills, 0, "the read filled the target already");
    assert!(shown.rows().flat_map(|row| &row[..ID_WIDTH as usize]).eq(all.pixels.iter()));
    // a new scene and a read in a frame that also shows the target: one fill
    let mut moved = scene.clone();
    moved.view = look_at([1.0, 1.5, 6.0], [0.0; 3], [0.0, 1.0, 0.0]);
    gpu.set_target_scene("ids", moved.clone());
    let ticket = gpu.request_target_pixels("ids", [0, 0, ID_WIDTH, ID_HEIGHT]).unwrap();
    gpu.render_to_surface(&only(Arc::new(Image::target("ids", ID_WIDTH, ID_HEIGHT)), ID_WIDTH, ID_HEIGHT), &FontCollection::new(), ID_WIDTH, ID_HEIGHT, 1.0, CLEAR).unwrap();
    assert_eq!(gpu.stats().target_fills, 1);
    let answers = gpu.take_target_pixels();
    assert_eq!(answers.len(), 1, "the frame was waited for: its read is done");
    cpu.render(&moved);
    let differ = answers[0].pixels.iter().zip(&cpu.pixels()).filter(|(a, b)| a != b).count();
    assert!(answers[0].ticket == ticket && differ <= want.len() / 100, "{differ} pixels differ");
    assert!(answers[0].pixels != all.pixels, "the new scene was drawn");
}

#[test]
fn a_read_does_not_wait_and_a_destroyed_target_is_safe() {
    let Some(mut gpu) = renderer() else { return };
    let fonts = FontCollection::new();
    // a target filled by a display list: opaque colors come back as they are
    let mut list = DisplayList::new();
    list.rect(Rect::new(0.0, 0.0, 64.0, 64.0), 0.0, Fill::Solid(0xFF11_2233));
    list.rect(Rect::new(8.0, 8.0, 16.0, 16.0), 0.0, Fill::Solid(0xFFFE_0180));
    gpu.create_target("panel", 64, 64).unwrap();
    gpu.render_to_target("panel", &list, &fonts, 1.0, 0xFF00_0000).unwrap();
    let t0 = Instant::now();
    let Some(ticket) = gpu.request_target_pixels("panel", [6, 6, 4, 4]) else {
        eprintln!("SKIPPED: {NAME} cannot read targets back");
        return;
    };
    let request = t0.elapsed();
    // the request only queues: no frame was drawn for it, so there is no answer
    assert!(gpu.take_target_pixels().is_empty());
    assert!(request.as_micros() < 1000, "the request took {request:?}");
    let (answer, frames, _) = wait_for(&mut gpu, ticket);
    let (a, b) = (0xFF11_2233, 0xFFFE_0180);
    assert_eq!((frames, answer.rect, answer.pixels), (1, [6, 6, 4, 4], vec![a, a, a, a, a, a, a, a, a, a, b, b, a, a, b, b]));

    // a target that was never filled has no pixels to give
    gpu.create_target("empty", 16, 16).unwrap();
    let never = gpu.request_target_pixels("empty", [0, 0, 4, 4]).unwrap();
    // the target is destroyed before a frame could copy: an answer without pixels
    let gone = gpu.request_target_pixels("panel", [0, 0, 64, 64]).unwrap();
    gpu.destroy_target("panel");
    assert_eq!(gpu.target_size("panel"), None);
    let (answer, _, others) = wait_for(&mut gpu, gone);
    assert_eq!((answer.rect, answer.pixels.len(), answer.name.as_str()), ([0; 4], 0, "panel"));
    assert_eq!(others.iter().map(|o| (o.ticket, o.rect, o.pixels.len())).collect::<Vec<_>>(), [(never, [0; 4], 0)]);

    // the target is destroyed while the copy is on its way: the pixels still arrive
    gpu.create_target("panel", 64, 64).unwrap();
    gpu.render_to_target("panel", &list, &fonts, 1.0, 0xFF00_0000).unwrap();
    let flying = gpu.request_target_pixels("panel", [0, 0, 64, 64]).unwrap();
    frame(&mut gpu);
    gpu.destroy_target("panel");
    let answers = gpu.take_target_pixels();
    assert_eq!(answers.len(), 1);
    assert!(answers[0].ticket == flying && answers[0].pixels.len() == 64 * 64 && answers[0].pixels[8 * 64 + 8] == b && answers[0].pixels[0] == a);

    // How long an answer takes: from the request to the pixels, with a
    // frame that is not waited for, asking again and again.
    gpu.create_target("ids", ID_WIDTH, ID_HEIGHT).unwrap();
    gpu.set_target_scene("ids", id_scene());
    frame(&mut gpu);
    for (name, rect) in [("5x5", [40, 28, 5, 5]), ("64x64", [16, 0, 64, 64])] {
        let (mut total, mut submit) = (Vec::new(), Vec::new());
        for _ in 0..50 {
            gpu.mark_target_dirty("ids");
            let t0 = Instant::now();
            let ticket = gpu.request_target_pixels("ids", rect).unwrap();
            frame(&mut gpu);
            submit.push(t0.elapsed().as_micros());
            let answer = loop {
                if let Some(answer) = gpu.take_target_pixels().pop() {
                    break answer;
                }
                std::hint::spin_loop();
            };
            total.push(t0.elapsed().as_micros());
            assert_eq!((answer.ticket, answer.pixels.len()), (ticket, (rect[2] * rect[3]) as usize));
        }
        total.sort_unstable();
        submit.sort_unstable();
        eprintln!(
            "reading {name} pixels of a {ID_WIDTH}x{ID_HEIGHT} id target that is drawn again: the frame is recorded and given to the GPU after {} us, the pixels are there after {} us (medians of 50; 1 frame)",
            submit[25], total[25]
        );
    }
    // reads that nobody takes are freed with the renderer
    gpu.request_target_pixels("ids", [0, 0, 8, 8]).unwrap();
    frame(&mut gpu);
    gpu.request_target_pixels("ids", [0, 0, 8, 8]).unwrap();
}
