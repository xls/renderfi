//! A view transition on the GPU (renderfi's `view_transition.rs`): the
//! old pictures are layers with a cache key, so the GPU draws each one
//! into a texture once and keeps it while the parts morph and fade. Every
//! frame must look like fatmap's picture of the same display list.
//!
//! Shared by the GPU backends: each backend's `tests/view_transition.rs`
//! includes this file. `crate::backend` names the renderer under test.

mod common;

use common::{Limits, compare_surfaces, renderer};
use rf_render::{FatmapRenderer, Surface};

const W: f32 = 480.0;
const H: f32 = 320.0;

const CSS: &str = "
    .page { width: 100%; height: 100%; background-color: #1d2028; position: relative }
    .card { position: absolute; left: 20; top: 20; width: 120; height: 80; border-radius: 10; background-color: #3d6fd9;
            padding: 8; view-transition-name: card; color: #ffffff; font-size: 14 }
    .card.open { left: 160; top: 60; width: 280; height: 200; background-color: #d9703d }
    .tag { position: absolute; left: 20; top: 260; width: 60; height: 30; background-color: #40c080; view-transition-name: tag }
    .other { position: absolute; left: 180; top: 40; width: 120; height: 80; border-radius: 10; background-color: #8040c0; view-transition-name: other }
    :has(.card.open)::view-transition-group(card) { z-index: 1 }
    ::view-transition-group(*), ::view-transition-old(*), ::view-transition-new(*) { animation-timing-function: linear }
";

/// Text edges: the GPU and fatmap blend the coverage of glyphs a little
/// differently, and pictures drawn scaled are filtered.
const LIMITS: Limits = Limits { exact: 6, edge_fraction: 0.012, worst: 90 };

#[test]
fn a_view_transition_looks_the_same_on_the_gpu_and_keeps_its_old_pictures() {
    let Some(mut gpu) = renderer() else { return };
    let mut ui = renderfi::Ui::with_threads(0);
    ui.set_stylesheet("vt", CSS).unwrap();
    let page = ui.add(None, "box", "").unwrap();
    ui.set(page, "class", "page").unwrap();
    let card = ui.add(Some(page), "box", "").unwrap();
    ui.set(card, "class", "card").unwrap();
    let label = ui.add(Some(card), "text", "").unwrap();
    ui.set(label, "text", "Card").unwrap();
    let other = ui.add(Some(page), "box", "").unwrap();
    ui.set(other, "class", "other").unwrap();
    let tag = ui.add(Some(page), "box", "").unwrap();
    ui.set(tag, "class", "tag").unwrap();
    ui.set_root(page).unwrap();
    ui.set_time(0.0);
    ui.update(W, H);
    ui.start_view_transition(|ui| {
        ui.set(card, "class", "card open").unwrap();
        ui.destroy(tag).unwrap();
    });
    let mut kept = 0;
    for (i, t) in [0.0, 0.05, 0.1, 0.15, 0.2, 0.249].into_iter().enumerate() {
        ui.set_time(1.0 + t);
        let (list, fonts) = ui.prepare_frame(W, H);
        let mut want = Surface::new(W as u32, H as u32);
        FatmapRenderer::new(0).render(list, fonts, &mut want, 1.0, 0xFF00_0000);
        let got = gpu.render_to_surface(list, fonts, W as u32, H as u32, 1.0, 0xFF00_0000).expect("the GPU renders");
        if i > 0 {
            kept += gpu.stats().build.layers_kept;
        }
        compare_surfaces(&format!("view-transition-{i}"), &want, &got, LIMITS);
    }
    assert!(ui.view_transition_active());
    // the old pictures (the cards, the tag, the window) were drawn once and kept
    assert!(kept >= 3, "kept layers in the frames after the first: {kept}");
}
