//! The modeler with its four 3D views (apps/modeler/src/views.rs): drawn by
//! the GPU into render targets, it must look like the CPU path (soft3d
//! pixels in fatmap), and a frame must be far cheaper. Reports timings.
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
#[allow(dead_code)]
#[path = "../../../../apps/modeler/src/views.rs"]
mod views;

use common::{Limits, compare_surfaces, renderer};
use crate::backend::Gpu;
use std::time::Instant;
use views::Views;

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
