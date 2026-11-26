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

use crate::backend::Gpu;
use common::{CLEAR, EDGES_3D, Limits, compare_surfaces, cpu, renderer, soft};
use rf_render::scene3d::{Cull, DrawStyle, Scene3d, Shade};
use rf_render::soft3d::{IDENTITY4, Mat4, Mesh, look_at, mat_mul, orthographic, perspective, rotate_yx};
use rf_render::{DisplayList, Image, Rect, Surface};
use rf_text::FontCollection;
use std::sync::Arc;
use std::time::Instant;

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
