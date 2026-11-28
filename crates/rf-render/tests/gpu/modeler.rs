//! A real UI: the markup modeler (examples/modeler) drawn by the GPU and by
//! fatmap must agree, in very few draw calls. Also reports timings.
//! Skipped (with a note) on machines without a GPU for the backend.
//!
//! For real numbers run: `cargo test --release -p rf-vulkan (or rf-metal) --test modeler -- --nocapture`
//!
//! Shared by the GPU backends: `crates/rf-vulkan/tests` and
//! `crates/rf-metal/tests` include this file. `crate::backend` names the
//! renderer under test.

mod common;
#[path = "../../../renderfi/tests/common/modeler.rs"]
mod modeler;

use common::{Limits, compare, renderer};
use rf_render::{Cmd, DisplayList, FatmapRenderer, Surface};
use rf_text::FontCollection;
use crate::backend::{Gpu, Options};
use std::time::Instant;

/// The modeler's display list for a 1600 x 1000 logical pixel window.
fn modeler_list(theme: &str) -> (renderfi::Ui, DisplayList) {
    modeler_list_on(theme, None)
}

/// The same for a screen with known color stripes: opaque text is LCD text.
fn modeler_list_on(theme: &str, order: Option<renderfi::SubpixelOrder>) -> (renderfi::Ui, DisplayList) {
    let mut ui = renderfi::Ui::with_threads(0);
    ui.set_subpixel_order(order);
    // the first frames build what depends on sizes: ruler ticks, waveforms and film strips
    modeler::load_sized(&mut ui, theme, "en", 1600.0, 1000.0);
    ui.update(1600.0, 1000.0);
    let list = ui.display_list().clone();
    // the comparison covers the timeline: its waveforms (a filled shape with
    // a point per pixel column) and the pictures of its film strip (what is
    // outside its clip is not in the list: one waveform shows)
    let flat = list.flatten();
    let waves = flat.cmds.iter().filter(|c| matches!(c, Cmd::Path { path, fill: Some(_), .. } if path.verbs.len() > 300)).count();
    let pictures = flat.cmds.iter().filter(|c| matches!(c, Cmd::Image { .. })).count();
    assert!(waves >= 1 && pictures >= 8, "{theme}: {waves} waveforms, {pictures} pictures in the list");
    (ui, list)
}

fn median(mut v: Vec<u128>) -> u128 {
    v.sort_unstable();
    v[v.len() / 2]
}

/// Draw 200 steady frames and print the median times in microseconds.
/// A new renderer is used, so the first frame is a true cold start: it
/// builds the pipeline, draws every sprite and uploads the atlas.
fn report(list: &DisplayList, fonts: &FontCollection, width: u32, height: u32, scale: f32) -> u128 {
    let frames = 200;
    let mut gpu = Gpu::new(&Options { ..Default::default() }).unwrap();
    let first = Instant::now();
    gpu.draw_offscreen(list, fonts, width, height, scale, 0xFF00_0000, false).unwrap();
    let (first_micros, first_stats) = (first.elapsed().as_micros(), gpu.stats());

    let (mut build, mut record, mut submit, mut total) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for _ in 0..frames {
        let t0 = Instant::now();
        gpu.draw_offscreen(list, fonts, width, height, scale, 0xFF00_0000, false).unwrap();
        total.push(t0.elapsed().as_micros());
        let s = gpu.stats();
        assert_eq!((s.atlas_bytes, s.build.sprites_drawn), (0, 0), "a steady frame uploads only instances and clips");
        build.push(s.build.micros);
        record.push(s.record_micros);
        submit.push(s.gpu_micros);
    }
    let s = gpu.stats();
    let mut target = Surface::new(width, height);
    let mut cpu = FatmapRenderer::new(0);
    let fatmap = median(
        (0..20)
            .map(|_| {
                cpu.render(list, fonts, &mut target, scale, 0xFF00_0000);
                cpu.stats().micros
            })
            .collect(),
    );
    // the least of many runs: what batching costs when nothing else runs
    let least = {
        let mut b = rf_render::gpu::Builder::new(Default::default());
        (0..2000).map(|_| b.build(list, fonts, width, height, scale).instances.len()).for_each(drop);
        (0..2000)
            .map(|_| {
                let t0 = Instant::now();
                b.build(list, fonts, width, height, scale);
                t0.elapsed().as_nanos()
            })
            .min()
            .unwrap()
    };
    let build = median(build);
    eprintln!(
        "modeler {width}x{height} (scale {scale}): {} cmds -> {} instances, {} clips, {} draw call(s), {} KiB uploaded per frame\n\
         \x20 first frame: {} us total ({} sprites drawn in {} us, of which {} glyphs in {} us; {} KiB of atlas uploaded)\n\
         \x20 steady frame (median of {frames}): CPU batching {} us (least: {} ns) | upload + record {} us | submit + GPU until done {} us | whole frame {} us\n\
         \x20 fatmap (CPU, all cores) for the same list: {} us",
        list.cmds.len(),
        s.build.instances,
        s.build.clips,
        s.draws,
        s.buffer_bytes / 1024,
        first_micros,
        first_stats.build.sprites_drawn,
        first_stats.build.micros,
        first_stats.build.glyphs_drawn,
        first_stats.build.glyph_micros,
        first_stats.atlas_bytes / 1024,
        build,
        least,
        median(record),
        median(submit),
        median(total),
        fatmap,
    );
    build
}

#[test]
fn modeler_matches_fatmap_and_is_fast() {
    let Some(mut gpu) = renderer() else { return };
    eprintln!("GPU: {} (validation layer: {})", gpu.device_name(), if gpu.validation_enabled() { "on" } else { "off" });
    let (ui, list) = modeler_list("dark");
    let fonts = ui.fonts();

    // Text edges differ a little (glyphs sit at 1/4 pixel steps), flat areas do not.
    let limits = Limits { exact: 2, edge_fraction: 0.012, worst: 40 };
    compare(&mut gpu, "modeler-dark-1x", &list, fonts, 1600, 1000, 1.0, limits);
    assert!(gpu.stats().draws <= 3, "{} draw calls", gpu.stats().draws);
    compare(&mut gpu, "modeler-dark-2x", &list, fonts, 3200, 2000, 2.0, limits);
    assert!(gpu.stats().draws <= 3, "{} draw calls", gpu.stats().draws);

    let (light_ui, light) = modeler_list("light");
    compare(&mut gpu, "modeler-light-1x", &light, light_ui.fonts(), 1600, 1000, 1.0, limits);

    // LCD text: more draw calls (text and large shapes use different blends)
    let (lcd_ui, lcd) = modeler_list_on("dark", Some(renderfi::SubpixelOrder::Rgb));
    if gpu.lcd_text() {
        compare(&mut gpu, "modeler-dark-lcd-1x", &lcd, lcd_ui.fonts(), 1600, 1000, 1.0, limits);
        eprintln!("LCD text: {} draw calls", gpu.stats().draws);
        eprintln!("with LCD text:");
        report(&lcd, lcd_ui.fonts(), 1600, 1000, 1.0);
    }

    let build_1x = report(&list, fonts, 1600, 1000, 1.0);
    let build_2x = report(&list, fonts, 3200, 2000, 2.0);
    // The target is well under 300 us. Debug builds and busy machines get slack.
    let budget = if cfg!(debug_assertions) { 3000 } else { 300 };
    assert!(build_1x < budget && build_2x < budget, "CPU batching took {build_1x} / {build_2x} us (budget {budget})");
}
