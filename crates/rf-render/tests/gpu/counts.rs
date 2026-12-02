//! The numbers of a frame ([`RenderStats`]): draw calls, render passes,
//! pipeline and texture binds, copies, bytes written. And the same numbers
//! without a GPU: a [`FrameCounter`] that gets the same display lists
//! gives what the GPU renderer gives, frame by frame. So a harness that
//! runs headless can read the GPU costs of its pages.
//!
//! Shared by the GPU backends: each backend's `tests/counts.rs` includes
//! this file. `crate::backend` names the renderer under test.

use crate::backend::{Gpu, Options};
use renderfi::Ui;
use rf_render::gpu::{BuilderOptions, FrameCounter, RenderStats};

const SIZE: (f32, f32) = (200.0, 300.0);
const SCALE: f32 = 2.0;
const CLEAR: u32 = 0xFF10_1418;

/// A page with what makes passes, binds and uploads: pictures, text, a
/// shadow under a card, group opacity, and a bar with a backdrop filter.
fn ui(glass: bool) -> (Ui, renderfi::NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_pixel_scale(SCALE);
    ui.load_default_fonts();
    ui.set_stylesheet(
        "counts",
        ".page { position: relative; width: 200; height: 300; background-color: #101418 }
         .scroll { position: absolute; left: 0; top: 0; width: 200; height: 300; overflow-y: scroll; scrollbar-width: none; flex-direction: column }
         .strip { flex-direction: column; flex-shrink: 0; gap: 8; padding: 8 }
         .card { flex-shrink: 0; flex-direction: column; border-radius: 8; overflow: hidden; background-color: #1c232b; box-shadow: 0 2px 6px #00000080 }
         .card image { width: 184; height: 60 }
         .card text { font-size: 13; color: #ffffff; margin: 4 }
         .faded { opacity: 0.5 }
         .bar { position: absolute; left: 0; top: 0; width: 200; height: 40; background-color: #20283080; backdrop-filter: blur(6px) }",
    )
    .unwrap();
    let mut markup = String::from(r#"<box class="page"><box id="scroll" class="scroll"><box class="strip">"#);
    for i in 0..20u32 {
        ui.set_image(&format!("p{i}"), 92, 30, vec![0xFF00_0000 | (i * 12) << 16 | (255 - i * 9) << 8 | 0x40; 92 * 30]);
        let faded = if i % 4 == 3 { " faded" } else { "" };
        markup += &format!(r#"<box class="card{faded}"><image src="p{i}"/><text>Card {i} of the page</text></box>"#);
    }
    markup += "</box></box>";
    if glass {
        markup += r#"<box class="bar"/>"#;
    }
    markup += "</box>";
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    let scroll = ui.find("scroll").unwrap();
    (ui, scroll)
}

fn options() -> BuilderOptions {
    // (a counter cannot ask a GPU for its memory: the budget is given)
    BuilderOptions { picture_budget: Some(64 << 20), ..Default::default() }
}

fn gpu() -> Option<Gpu> {
    match Gpu::new(&Options { builder: options(), ..Default::default() }) {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("SKIPPED: no {} device ({e})", crate::backend::NAME);
            None
        }
    }
}

/// The scroll offsets of a run: at rest, down by parts of a pixel, at rest.
fn offsets() -> Vec<f32> {
    let mut at = vec![0.0; 12];
    at.extend((1..28).map(|n| n as f32 * 7.3));
    at.extend([200.0; 12]);
    at
}

fn run(glass: bool, keep: bool) -> Option<Vec<(RenderStats, RenderStats)>> {
    let mut gpu = gpu()?;
    let mut counter = FrameCounter::new(options(), gpu.lcd_text());
    gpu.set_keep(keep);
    counter.set_keep(keep);
    let (mut ui, scroll) = ui(glass);
    let (w, h) = ((SIZE.0 * SCALE) as u32, (SIZE.1 * SCALE) as u32);
    let mut frames = Vec::new();
    for at in offsets() {
        ui.set_scroll_offset(scroll, 0.0, at);
        ui.update(SIZE.0, SIZE.1);
        let (list, fonts) = ui.prepare_frame(SIZE.0, SIZE.1);
        gpu.render_to_surface(list, fonts, w, h, SCALE, CLEAR).unwrap();
        let counted = counter.frame(list, fonts, w, h, SCALE, CLEAR);
        frames.push((gpu.render_stats(), counted));
    }
    Some(frames)
}

#[test]
fn a_frame_counter_gives_the_numbers_of_the_gpu_renderer() {
    for (glass, keep) in [(false, true), (true, true), (true, false)] {
        let Some(frames) = run(glass, keep) else { return };
        for (n, (gpu, counted)) in frames.iter().enumerate() {
            // (a backend may put a few bytes between the regions it uploads)
            assert!(gpu.upload_bytes.abs_diff(counted.upload_bytes) < 64 && (gpu.upload_bytes == 0) == (counted.upload_bytes == 0), "frame {n}: {gpu:?} {counted:?}");
            let mut counted = *counted;
            counted.upload_bytes = gpu.upload_bytes;
            // a backend writes all of a buffer that it had to make larger
            assert!(counted.buffer_bytes <= gpu.buffer_bytes, "frame {n}: {gpu:?} {counted:?}");
            counted.buffer_bytes = gpu.buffer_bytes;
            assert_eq!(*gpu, counted, "frame {n} (glass {glass}, keep {keep})");
        }
    }
}

#[test]
fn the_numbers_of_a_frame() {
    let Some(frames) = run(false, true) else { return };
    let (first, rest, last) = (frames[0].0, frames[11].0, frames.last().unwrap().0);
    // the first frame: everything is drawn, the pictures in sight are made
    assert_eq!(first.drawn_pixels, 400 * 600);
    assert!(first.draw_calls >= 1 && first.pipeline_switches >= 1 && first.texture_binds >= 2, "{first:?}");
    assert!(first.instances > 20 && first.buffer_bytes > 0 && first.upload_bytes > 0 && first.pictures_made > 0, "{first:?}");
    assert!(first.render_passes >= 1 && first.layer_copies == 0, "{first:?}");
    // at rest: nothing is written or uploaded, and only the boxes of the
    // cards with group opacity are drawn again (a layer counts as changed)
    for s in [rest, last] {
        assert_eq!((s.buffer_bytes, s.upload_bytes, s.pictures_made), (0, 0, 0), "{s:?}");
        assert!(s.drawn_pixels < 400 * 600 / 2 && s.draw_calls <= first.draw_calls, "{s:?}");
    }
    // a bar of glass: the page goes into a texture, the pixels behind the
    // bar are copied, and the blur is a row of small passes
    let Some(glass) = run(true, true) else { return };
    let scrolling = glass[20].0;
    assert!(scrolling.layer_copies == 1 && scrolling.render_passes > 4, "{scrolling:?}");
    assert!(scrolling.render_passes > frames[20].0.render_passes, "{scrolling:?}");
}
