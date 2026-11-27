//! CSS 3D transforms from the UI to the picture: a card that flips.
//!
//! The card is `transform-style: preserve-3d` inside a scene with
//! `perspective`. It has two faces with `backface-visibility: hidden`; the
//! back face is turned by half a turn. Turning the card shows the front,
//! then the back, never both. Each step is drawn by fatmap and by the GPU.
//!
//! Shared by the GPU backends: each backend's `tests/flip.rs` includes this
//! file. `crate::backend` names the renderer under test.

mod common;

use common::{Limits, renderer};
use rf_render::{FatmapRenderer, Surface};

const SIZE: (u32, u32) = (400, 300);
const CLEAR: u32 = 0xFF10_1418;

/// fatmap draws what is inside a perspective flat and warps it, so its
/// edges are about a pixel soft; the GPU's are sharp. Flat areas agree.
/// The faces hold text, which the two draw from different glyph pictures
/// under a transform.
const LIMITS: Limits = Limits { exact: 8, edge_fraction: 0.01, worst: 150 };

fn card_ui(turn: f32) -> renderfi::Ui {
    let mut ui = renderfi::Ui::with_threads(1);
    let css = format!(
        ".scene {{ width: 400; height: 300; background-color: #101418; align-items: center; justify-content: center; perspective: 500px }}
         .card {{ width: 200; height: 120; transform-style: preserve-3d; transform: rotateY({turn}deg) }}
         .face {{ position: absolute; left: 0; top: 0; width: 200; height: 120; border-radius: 12; backface-visibility: hidden; align-items: center; justify-content: center }}
         .front {{ background-color: #d03030 }}
         .back {{ background-color: #3050d0; transform: rotateY(180deg) }}
         .label {{ color: #ffffff; font-size: 24 }}"
    );
    ui.set_stylesheet("flip", &css).unwrap();
    let root = ui
        .load_markup(
            r#"<box class="scene">
                 <box id="card" class="card">
                   <box id="front" class="face front"><text class="label" text="Front"/></box>
                   <box id="back" class="face back"><text class="label" text="Back"/></box>
                 </box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(SIZE.0 as f32, SIZE.1 as f32);
    ui
}

/// The colour (0xRRGGBB) of a pixel of a premultiplied, opaque picture.
fn rgb(s: &Surface, x: u32, y: u32) -> u32 {
    s.pixel(x, y) & 0x00FF_FFFF
}

#[test]
fn a_card_flips_from_its_front_to_its_back() {
    let Some(mut gpu) = renderer() else { return };
    let (red, blue, ground) = (0xD0_3030, 0x30_50D0, 0x10_1418);
    // (the turn, the colour of the card, the face that takes a click)
    for (turn, color, face) in [(0.0, red, "front"), (50.0, red, "front"), (130.0, blue, "back"), (180.0, blue, "back"), (230.0, blue, "back"), (310.0, red, "front")] {
        let mut ui = card_ui(turn);
        let (list, fonts) = ui.prepare_frame(SIZE.0 as f32, SIZE.1 as f32);
        let mut cpu = Surface::new(SIZE.0, SIZE.1);
        FatmapRenderer::new(0).render(list, fonts, &mut cpu, 1.0, CLEAR);
        let got = gpu.render_to_surface(list, fonts, SIZE.0, SIZE.1, 1.0, CLEAR).expect("the GPU renders");
        common::compare_surfaces(&format!("flip-{turn}"), &cpu, &got, LIMITS);
        // away from the text: the face's colour, on both renderers
        for picture in [&cpu, &got] {
            assert_eq!(rgb(picture, 200, 105), color, "turned by {turn}");
            assert_eq!(rgb(picture, 200, 20), ground);
            assert_eq!(rgb(picture, 30, 150), ground);
        }
        // only one face is there to click
        assert_eq!(ui.hit_test(200.0, 105.0), ui.find(face), "turned by {turn}");
    }
    // seen from its edge the card is gone, and nothing takes the click
    let mut ui = card_ui(90.0);
    let (list, fonts) = ui.prepare_frame(SIZE.0 as f32, SIZE.1 as f32);
    let got = gpu.render_to_surface(list, fonts, SIZE.0, SIZE.1, 1.0, CLEAR).expect("the GPU renders");
    assert!((0..SIZE.0).step_by(7).all(|x| rgb(&got, x, 150) == ground || x.abs_diff(200) < 3), "only a line in the middle");
    // the near side of a turned card is taller than the far side
    let mut ui = card_ui(50.0);
    let (list, fonts) = ui.prepare_frame(SIZE.0 as f32, SIZE.1 as f32);
    let got = gpu.render_to_surface(list, fonts, SIZE.0, SIZE.1, 1.0, CLEAR).expect("the GPU renders");
    let height_at = |x: u32| (0..SIZE.1).filter(|y| rgb(&got, x, *y) == red).count();
    let front = ui.screen_rect(ui.find("front").unwrap()).unwrap();
    let (left, right) = (height_at(front.x as u32 + 6), height_at((front.x + front.width) as u32 - 6));
    assert!(left > right + 10 && right > 60, "left {left}, right {right}");
}
