//! Frames that use what the renderer keeps from the frame before (the
//! instances of unchanged parts, the bytes in its buffers, the picture in
//! its image) show the same pixels as frames that are built, written and
//! drawn in full.
//!
//! A UI gets random changes of the kinds an app makes: a hover, a class,
//! a text, a scroll offset, an animation, a transition, nodes that come
//! and go, an effect that comes and goes. After each change two renderers
//! draw the frame: one keeps everything (the default), the other keeps
//! nothing. The two pictures must be equal, pixel for pixel.
//!
//! `RF_SEED` and `RF_CASES` set the seed and the number of cases. Skipped
//! (with a note) on machines without a GPU for the backend.
//!
//! Shared by the GPU backends: each backend's `tests/retain.rs` includes
//! this file. `crate::backend` names the renderer under test.

mod common;
mod retain_ui;

use common::renderer;
use renderfi::Input;
use retain_ui::{H, W, change, new_ui};
use rf_util::Rng;

fn env_number(name: &str, default: u64) -> u64 {
    rf_util::env::number(name).unwrap_or(default)
}

#[test]
fn kept_frames_show_the_same_pixels_as_full_frames() {
    let (Some(mut kept), Some(mut full)) = (renderer(), renderer()) else { return };
    kept.set_keep(true);
    full.set_keep(false);
    let seed = env_number("RF_SEED", 0x7E7A_1A5E_ED00_0001);
    let mut r = Rng::new(seed);
    let (mut partial, mut frames, mut kept_instances) = (0, 0, 0);
    for case in 0..env_number("RF_CASES", 6) {
        let mut ui = new_ui();
        let scale = *r.pick(&[1.0, 1.0, 1.5]);
        let (width, height) = ((W * scale) as u32, (H * scale) as u32);
        let (mut time, mut note) = (0.0, None);
        for step in 0..60 {
            for _ in 0..r.below(3) {
                change(&mut ui, &mut r, &mut time, &mut note);
            }
            let (list, fonts) = ui.prepare_frame(W, H);
            let a = kept.render_to_surface(list, fonts, width, height, scale, 0xFF16_181D).unwrap();
            let stats = kept.stats();
            let b = full.render_to_surface(list, fonts, width, height, scale, 0xFF16_181D).unwrap();
            frames += 1;
            partial += (stats.drawn_pixels < width as u64 * height as u64) as usize;
            kept_instances += stats.build.kept_instances;
            let (pa, pb): (Vec<u32>, Vec<u32>) = (a.rows().flatten().copied().collect(), b.rows().flatten().copied().collect());
            if pa != pb {
                let differ = pa.iter().zip(&pb).filter(|(x, y)| x != y).count();
                let first = pa.iter().zip(&pb).position(|(x, y)| x != y).unwrap();
                let dir = common::out_dir();
                std::fs::create_dir_all(&dir).unwrap();
                let name = |kind: &str| dir.join(format!("retain-{}-{kind}.png", crate::backend::FILE));
                a.save(&name("kept")).unwrap();
                b.save(&name("full")).unwrap();
                panic!(
                    "RF_SEED={seed} case {case} step {step}: {differ} pixels differ between the kept frame and the full frame, the first at {},{} ({:08x} against {:08x}); {} of {} pixels were drawn again; pictures in {}",
                    first % width as usize,
                    first / width as usize,
                    pa[first],
                    pb[first],
                    stats.drawn_pixels,
                    width as u64 * height as u64,
                    dir.display()
                );
            }
        }
    }
    println!("{}: {frames} frames, {partial} drew only a part, {kept_instances} instances were kept", crate::backend::NAME);
    // the test must test something: most frames change little
    assert!(partial * 3 > frames, "only {partial} of {frames} frames drew a part of the picture");
    assert!(kept_instances > 0, "no instance was kept");
}

/// The GPU side of the budget of a hover frame (the UI and the builder
/// have `renderfi/tests/hover_budget.rs`): the pointer goes from row to
/// row, and each frame draws, writes and records little. The test fails
/// when a change makes a hover frame draw or write more.
#[test]
fn a_hover_frame_draws_and_writes_little() {
    /// The share of the picture's pixels drawn again: two rows of the list.
    const DRAWN: f64 = 0.06;
    /// Bytes of instances and clip entries written to the GPU's buffers.
    const WRITTEN: usize = 8 * 1024;
    /// Draw calls recorded.
    const DRAWS: usize = 12;
    let Some(mut gpu) = renderer() else { return };
    gpu.set_keep(true);
    let mut ui = new_ui();
    let mut frame = |row: usize| {
        ui.input(Input::PointerMove { x: 100.0, y: 47.0 + 22.0 * row as f32 });
        let (list, fonts) = ui.prepare_frame(W, H);
        gpu.draw_offscreen(list, fonts, W as u32, H as u32, 1.0, 0xFF16_181D, false).unwrap();
        gpu.stats()
    };
    // the first moves make the kept pieces and their instances
    for row in 0..8 {
        frame(row);
    }
    let mut worst = (0.0f64, 0, 0);
    for i in 0..60 {
        let k = i % 14;
        let stats = frame(if k < 7 { k } else { 14 - k });
        let drawn = stats.drawn_pixels as f64 / (W * H) as f64;
        assert!(drawn <= DRAWN, "frame {i}: {:.1}% of the picture was drawn again, the budget is {:.1}%", drawn * 100.0, DRAWN * 100.0);
        assert!(stats.bytes_written <= WRITTEN, "frame {i}: {} bytes were written to the buffers, the budget is {WRITTEN}", stats.bytes_written);
        assert!(stats.draws_recorded <= DRAWS, "frame {i}: {} draw calls were recorded, the budget is {DRAWS}", stats.draws_recorded);
        worst = (worst.0.max(drawn), worst.1.max(stats.bytes_written), worst.2.max(stats.draws_recorded));
    }
    println!("{}: a hover frame draws at most {:.1}% of the picture again, writes {} bytes and records {} draw calls (of {})", crate::backend::NAME, worst.0 * 100.0, worst.1, worst.2, gpu.stats().draws);
    assert!(worst.0 > 0.0 && worst.1 > 0, "the hover changed nothing: the test tests nothing");
}
