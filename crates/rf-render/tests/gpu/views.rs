//! The modeler's four 3D views in its four shading modes (wireframe,
//! material, x-ray, solid with a selection outline), as the app draws
//! them (apps/modeler/src/shading.rs): drawn by the GPU into render
//! targets, they must look like the CPU path (soft3d pixels in fatmap),
//! and a frame must be far cheaper. Reports timings.
//! Skipped (with a note) on machines without a GPU for the backend.
//!
//! For real numbers run: `cargo test --release -p rf-vulkan (or rf-metal) --test views -- --nocapture`
//!
//! Shared by the GPU backends: `crates/rf-vulkan/tests` and
//! `crates/rf-metal/tests` include this file. `crate::backend` names the
//! renderer under test.

mod common;
#[path = "../../../renderfi/tests/common/modeler.rs"]
mod modeler;
// how the modeler turns meshes into the draws of a view (app code that
// knows only rf_render)
#[allow(dead_code)]
#[path = "../../../../apps/modeler/src/shading.rs"]
mod shading;

use common::{Limits, compare_surfaces, renderer};
use crate::backend::Gpu;
use rf_render::gpu::RenderTargets;
use rf_render::scene3d::Scene3d;
use rf_render::soft3d::{Mat4, Mesh, Soft3d, look_at, orthographic, perspective, rotate_yx};
use shading::{Floor, GridPlane, Mark, Parts, Shading, Surface, ViewLook};
use std::sync::Arc;
use std::time::Instant;

/// One view: the node in the modeler's markup, its mode, the direction
/// it looks from (None: the perspective view) and the grid's plane.
const VIEWS: [(&str, Shading, Option<[f32; 3]>, GridPlane); 4] = [
    ("view-top", Shading::Wire, Some([0.0, 1.0, 0.0]), GridPlane::Xz),
    ("view-front", Shading::Material, Some([0.0, 0.0, 1.0]), GridPlane::Xy),
    ("view-right", Shading::Xray, Some([1.0, 0.0, 0.0]), GridPlane::Zy),
    ("view-persp", Shading::Solid, None, GridPlane::Xz),
];

/// The meshes of an object: triangles, and their edges as lines.
struct Object {
    solid: Arc<Mesh>,
    wire: Arc<Mesh>,
    place: [f32; 3],
    mark: Mark,
    color: u32,
}

impl Object {
    fn new(mesh: Mesh, place: [f32; 3], mark: Mark, color: u32) -> Object {
        let edges = mesh.indices.chunks(3).flat_map(|t| [t[0], t[1], t[1], t[2], t[2], t[0]]).collect();
        let wire = Mesh { positions: mesh.positions.clone(), indices: edges, ..Mesh::default() };
        Object { solid: Arc::new(mesh), wire: Arc::new(wire), place, mark, color }
    }
}

/// The four views of a small scene: a cube that turns with the frame and
/// a sphere, on the grid floor.
struct Views {
    objects: Vec<Object>,
    floor: Floor,
    frame: f64,
    /// What each view was last drawn for: its size and the frame.
    drawn: [Option<((u32, u32), f64)>; 4],
    soft: [Option<Soft3d>; 4],
}

impl Views {
    fn new() -> Views {
        Views {
            objects: vec![Object::new(Mesh::cube(1.0), [0.0, 1.01, 0.0], Mark::Active, 0xFFB8_7333), Object::new(Mesh::sphere(0.8, 12), [2.4, 0.8, -1.0], Mark::None, 0xFF60_90C0)],
            floor: Floor::new(6.0, 1.0),
            frame: 1.0,
            drawn: [None; 4],
            soft: [None, None, None, None],
        }
    }

    fn set_frame(&mut self, frame: f64) {
        self.frame = frame;
    }

    fn scene(&self, view: usize, aspect: f32, scale: f32) -> Scene3d {
        let (_, mode, from, plane) = VIEWS[view];
        let target = [0.0, 0.6, 0.0];
        let (v, p) = match from {
            Some(d) => {
                let up = if d[1] != 0.0 { [0.0, 0.0, -1.0] } else { [0.0, 1.0, 0.0] };
                (look_at([target[0] + d[0] * 20.0, target[1] + d[1] * 20.0, target[2] + d[2] * 20.0], target, up), orthographic(3.2, aspect, 0.1, 100.0))
            }
            None => (look_at([5.2, 4.1, 6.1], target, [0.0, 1.0, 0.0]), perspective(0.75, aspect, 0.1, 100.0)),
        };
        let look = ViewLook { shading: mode, hidden_line: true, matcap: false, scale };
        let mut scene = shading::begin(v, p, &look);
        self.floor.draw(&mut scene, plane, &look);
        let turn = rotate_yx(((self.frame - 1.0) / 250.0 * std::f64::consts::TAU) as f32, 0.15);
        for o in &self.objects {
            let mut model: Mat4 = turn;
            (model[12], model[13], model[14]) = (o.place[0], o.place[1], o.place[2]);
            shading::object(&mut scene, &Parts { solid: &o.solid, wire: &o.wire, outline: &o.solid }, model, &look, o.mark, Surface { color: o.color, specular: 0.4, texture: None });
        }
        scene
    }

    /// Draw the views that changed (size or frame): with `gpu` into render
    /// targets, without into image pixels by the CPU. True: one changed.
    fn update<R: RenderTargets>(&mut self, ui: &mut renderfi::Ui, scale: f32, mut gpu: Option<&mut R>) -> bool {
        let mut changed = false;
        for (i, (id, ..)) in VIEWS.iter().enumerate() {
            let Some(rect) = ui.find(id).and_then(|n| ui.layout(n)).map(|l| l.rect) else { continue };
            let size = (((rect.width * scale).round() as u32).max(1), ((rect.height * scale).round() as u32).max(1));
            if self.drawn[i] == Some((size, self.frame)) {
                continue;
            }
            self.drawn[i] = Some((size, self.frame));
            changed = true;
            let scene = self.scene(i, size.0 as f32 / size.1 as f32, scale);
            let name = format!("{id}-3d");
            match gpu.as_deref_mut() {
                Some(gpu) => {
                    ui.create_target(&name, size.0, size.1);
                    gpu.set_target_scene(&name, scene);
                }
                None => {
                    let soft = self.soft[i].get_or_insert_with(|| {
                        let mut soft = Soft3d::new(1, 1);
                        soft.set_msaa(4);
                        soft
                    });
                    soft.resize(size.0, size.1);
                    soft.render(&scene);
                    ui.set_image(&name, size.0, size.1, soft.pixels());
                }
            }
        }
        changed
    }
}

const CLEAR: u32 = 0xFF00_0000;
const VIEW_COUNT: usize = 4;

/// The modeler at 1600 x 1000 logical pixels with its views drawn once:
/// by `gpu` as render targets, or by the CPU.
fn modeler_with_views(scale: f32, gpu: Option<&mut Gpu>) -> (renderfi::Ui, Views) {
    let mut ui = renderfi::Ui::with_threads(0);
    modeler::load_sized(&mut ui, "dark", "en", 1600.0, 1000.0);
    ui.set_pixel_scale(scale);
    let mut views = Views::new();
    assert!(views.update(&mut ui, scale, gpu), "the first update draws every view");
    ui.update(1600.0, 1000.0);
    (ui, views)
}

fn median(mut v: Vec<u128>) -> u128 {
    v.sort_unstable();
    v[v.len() / 2]
}

/// Compare the two paths and time them at one scale. Returns the median
/// time in microseconds of (a GPU frame that draws all views, the CPU
/// drawing all views).
fn check(gpu: &mut Gpu, name: &str, scale: f32) -> (u128, u128) {
    let (width, height) = ((1600.0 * scale) as u32, (1000.0 * scale) as u32);
    let (mut ui, mut views) = modeler_with_views(scale, Some(gpu));
    let (list, fonts) = ui.prepare_frame(1600.0, 1000.0);
    let got = gpu.render_to_surface(list, fonts, width, height, scale, CLEAR).unwrap();
    assert_eq!(gpu.stats().target_fills, VIEW_COUNT, "every view is a render target");
    assert!(gpu.stats().draws <= 3 + VIEW_COUNT, "{} draw calls", gpu.stats().draws);

    // the CPU path: soft3d pixels, drawn by fatmap
    let (mut cpu_ui, mut cpu_views) = modeler_with_views(scale, None::<&mut Gpu>);
    let want = cpu_ui.render(1600, 1000, scale);
    // text edges as in the modeler test, plus the edges of the 3D views
    compare_surfaces(name, &want, &got, Limits { exact: 3, edge_fraction: 0.015, worst: 90 });

    // an idle frame: no view changed, so no target is filled
    assert!(!views.update(&mut ui, scale, Some(&mut *gpu)));
    let frames = 200;
    let mut idle = Vec::new();
    for _ in 0..frames {
        let (list, fonts) = ui.prepare_frame(1600.0, 1000.0);
        let t0 = Instant::now();
        gpu.draw_offscreen(list, fonts, width, height, scale, CLEAR, false).unwrap();
        idle.push(t0.elapsed().as_micros());
        assert_eq!(gpu.stats().target_fills, 0, "an idle frame does no target work");
    }
    // every frame the timeline moves: all four views are drawn again
    let (mut scenes, mut record, mut total) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..frames {
        views.set_frame(2.0 + i as f64);
        let t0 = Instant::now();
        assert!(views.update(&mut ui, scale, Some(&mut *gpu)));
        scenes.push(t0.elapsed().as_micros());
        let (list, fonts) = ui.prepare_frame(1600.0, 1000.0);
        gpu.draw_offscreen(list, fonts, width, height, scale, CLEAR, false).unwrap();
        total.push(t0.elapsed().as_micros());
        let s = gpu.stats();
        assert_eq!(s.target_fills, VIEW_COUNT);
        assert_eq!((s.atlas_bytes, s.build.sprites_drawn), (0, 0), "views in targets upload no pixels");
        record.push(s.build.micros + s.record_micros);
    }
    // the same on the CPU: only the views (soft3d, 4x MSAA), without the UI
    let cpu = median(
        (0..20)
            .map(|i| {
                cpu_views.set_frame(2.0 + i as f64);
                let t0 = Instant::now();
                assert!(cpu_views.update(&mut cpu_ui, scale, None::<&mut Gpu>));
                t0.elapsed().as_micros()
            })
            .collect(),
    );
    let total = median(total);
    eprintln!(
        "modeler with 4 views {width}x{height} (scale {scale}):\n\
         \x20 GPU frame, all views dirty (median of {frames}): scenes {} us | CPU batching + record {} us | whole frame until the GPU is done {} us\n\
         \x20 GPU frame, views idle: {} us\n\
         \x20 CPU path, the 4 views alone (soft3d, 4x MSAA): {} us",
        median(scenes),
        median(record),
        total,
        median(idle),
        cpu,
    );
    (total, cpu)
}

#[test]
fn modeler_views_on_the_gpu_match_the_cpu_and_are_fast() {
    let Some(mut gpu) = renderer() else { return };
    eprintln!("GPU: {} (validation layer: {})", gpu.device_name(), if gpu.validation_enabled() { "on" } else { "off" });
    let (gpu_1x, cpu_1x) = check(&mut gpu, "modeler-views-1x", 1.0);
    let (gpu_2x, cpu_2x) = check(&mut gpu, "modeler-views-2x", 2.0);
    // The whole GPU frame (UI and views) must beat the CPU drawing only the
    // views. Debug builds and the validation layer change the balance.
    if !cfg!(debug_assertions) && !gpu.validation_enabled() {
        assert!(gpu_1x < cpu_1x && gpu_2x < cpu_2x, "GPU frames {gpu_1x} / {gpu_2x} us, CPU views {cpu_1x} / {cpu_2x} us");
    }
}
