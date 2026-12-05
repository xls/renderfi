//! `mix-blend-mode` inside a group with `isolation: isolate`: the group
//! starts transparent, so a disc with `multiply` blends with nothing and
//! shows its own colour (CSS Compositing: Cs' = (1 - ab) Cs + ab B(Cb, Cs),
//! with ab = 0). Nothing else in the group's box changes. A disc that is
//! not in such a group still multiplies with the card under it. On Vulkan
//! and on the CPU, at 1 and 2 pixels per point.
//!
//! The disc moves a little in every frame (as in the showcase demo). After
//! a few frames the group's picture is not kept and goes into a sheet: the
//! copy of what is behind the disc must read that sheet cleared, not the
//! picture of the frame before (that made the disc darker in each frame,
//! until it was black, with a square of old pixels around it).

use renderfi::{Surface, Ui};
use rf_vulkan::{VulkanOptions, VulkanRenderer};

/// Enough frames for a layer that changes in every frame to go into a sheet.
const FRAMES: u32 = 8;
const PAGE: u32 = 0xFF20_2428;
const CARD: u32 = 0xFFE0_C080;
const DISC: u32 = 0xFF40_80C0;

const ISOLATED: &str = r#"<box class="group"><box class="disc"/></box>"#;
const PLAIN: &str = r#"<box class="disc"/>"#;
const BARE: &str = r#"<box class="group"/>"#;

/// `inner`: what is in the card (`ISOLATED`: the disc in a group with
/// `isolation: isolate`). `gradient`: the card is the gradient of the
/// showcase demo instead of one colour.
fn page(inner: &str, gradient: bool) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let card = if gradient { "background-image: linear-gradient(#00000000 35%, #1a103380), linear-gradient(100deg, #ffd56b, #ff7a8a 40%, #9b6bff 72%, #3fc8ff)" } else { "background-color: #e0c080" };
    let css = format!(
        "#card {{ position: absolute; left: 20; top: 20; width: 130; height: 100; border-radius: 10; overflow: hidden; {card} }}
         .group {{ width: 100%; height: 100%; isolation: isolate }}
         .disc {{ position: absolute; left: 35; top: 20; width: 60; height: 60; border-radius: 30; background-color: #4080c0; mix-blend-mode: multiply; animation: nudge 1s linear infinite alternate }}
         @keyframes nudge {{ from {{ left: 34 }} to {{ left: 36 }} }}"
    );
    ui.set_stylesheet("t", &css).unwrap();
    let root = ui.load_markup(&format!(r#"<box style="width: 170; height: 140; background-color: #202428"><box id="card">{inner}</box></box>"#)).unwrap();
    ui.set_root(root).unwrap();
    ui.update(170.0, 140.0);
    ui
}

fn near(a: u32, b: u32, tolerance: i32) -> bool {
    (0..4).all(|i| ((a >> (i * 8)) as u8 as i32 - (b >> (i * 8)) as u8 as i32).abs() <= tolerance)
}

/// Multiply of two opaque colours, channel by channel.
fn multiply(a: u32, b: u32) -> u32 {
    let ch = |i: u32| ((((a >> i) & 0xFF) * ((b >> i) & 0xFF) + 127) / 255) << i;
    0xFF00_0000 | ch(16) | ch(8) | ch(0)
}

fn pictures(ui: &mut Ui, gpu: &mut Option<VulkanRenderer>, scale: f32) -> Vec<(&'static str, Surface)> {
    let (w, h) = ((170.0 * scale) as u32, (140.0 * scale) as u32);
    let (list, fonts) = ui.prepare_frame(170.0, 140.0);
    let mut cpu = Surface::new(w, h);
    rf_render::FatmapRenderer::new(0).render(list, fonts, &mut cpu, scale, PAGE);
    let mut out = vec![("CPU", cpu)];
    if let Some(gpu) = gpu.as_mut() {
        out.push(("Vulkan", gpu.render_to_surface(list, fonts, w, h, scale, PAGE).expect("Vulkan renders")));
    }
    out
}

fn vulkan() -> Option<VulkanRenderer> {
    match VulkanRenderer::new(&VulkanOptions::default()) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("SKIPPED Vulkan: no device ({e})");
            None
        }
    }
}

/// Points in the disc's box, outside the disc, and one away from it.
const AROUND: [(f32, f32); 5] = [(57.0, 42.0), (113.0, 42.0), (57.0, 98.0), (113.0, 98.0), (30.0, 30.0)];

#[test]
fn multiply_in_an_isolated_group_shows_the_source_colour() {
    let mut gpu = vulkan();
    let mut failed = Vec::new();
    for isolated in [true, false] {
        for scale in [1.0f32, 2.0] {
            let mut ui = page(if isolated { ISOLATED } else { PLAIN }, false);
            for frame in 0..FRAMES {
                ui.set_time(frame as f64 * 0.1);
                for (name, pic) in pictures(&mut ui, &mut gpu, scale) {
                    let at = |x: f32, y: f32| pic.pixel((x * scale) as u32, (y * scale) as u32);
                    let what = format!("{name}, {}, scale {scale}, frame {frame}", if isolated { "isolated" } else { "not isolated" });
                    // the middle of the disc (card corner 20,20 + disc 35,20 + radius 30)
                    let disc = at(85.0, 70.0);
                    let want = if isolated { DISC } else { multiply(DISC, CARD) };
                    if !near(disc, want, 3) {
                        failed.push(format!("{what}: the disc is {disc:08x}, not {want:08x}"));
                    }
                    for (x, y) in AROUND {
                        let p = at(x, y);
                        if !near(p, CARD, 2) {
                            failed.push(format!("{what}: {p:08x} at {x}, {y}, not the card {CARD:08x}"));
                        }
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{} wrong pixels:\n{}", failed.len(), failed.join("\n"));
}

/// The showcase demo's card: a gradient under the disc. In the isolated
/// group the disc keeps its colour, and around it the card is the same
/// as in the picture without the disc.
#[test]
fn the_demo_card_has_no_square_and_the_disc_its_own_colour() {
    let mut gpu = vulkan();
    let mut failed = Vec::new();
    for scale in [1.0f32, 2.0] {
        let mut ui = page(ISOLATED, true);
        // (the card does not move: one picture of it, before the frames, so
        // the frames of the disc follow each other on the GPU)
        let cards = pictures(&mut page(BARE, true), &mut gpu, scale);
        for frame in 0..FRAMES {
            ui.set_time(frame as f64 * 0.1);
            for ((name, pic), (_, card)) in pictures(&mut ui, &mut gpu, scale).into_iter().zip(&cards) {
                let at = |s: &Surface, x: f32, y: f32| s.pixel((x * scale) as u32, (y * scale) as u32);
                let disc = at(&pic, 85.0, 70.0);
                if !near(disc, DISC, 3) {
                    failed.push(format!("{name}, scale {scale}, frame {frame}: the disc is {disc:08x}, not {DISC:08x}"));
                }
                for (x, y) in AROUND {
                    let (p, want) = (at(&pic, x, y), at(card, x, y));
                    if !near(p, want, 2) {
                        failed.push(format!("{name}, scale {scale}, frame {frame}: {p:08x} at {x}, {y}, not the card {want:08x}"));
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{} wrong pixels:\n{}", failed.len(), failed.join("\n"));
}
