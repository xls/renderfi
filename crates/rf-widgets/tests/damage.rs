//! Drawing only what changed, in a real UI: the skin gallery (every widget)
//! gets random input: the pointer moves, clicks and drags, the wheel
//! turns, keys are pressed, time passes (animations, tooltips). After each
//! event the window's surface is updated with `Ui::render_changes_into`,
//! which draws only the damage. A full render of the same frame into a new
//! surface must give the same pixels, bit for bit.

#[path = "../../../examples/skins/demo.rs"]
mod demo;

use demo::{Gallery, SIZE};
use renderfi::{Input, Key, Modifiers, PixelRect, PointerButton, Surface, Ui};
use rf_util::Rng;
use rf_widgets::skin::{Scheme, Skin};

fn different(a: &Surface, b: &Surface) -> Option<(u32, u32)> {
    for (y, (ra, rb)) in a.rows().zip(b.rows()).enumerate() {
        if let Some(x) = ra.iter().zip(rb).position(|(p, q)| p != q) {
            return Some((x as u32, y as u32));
        }
    }
    None
}

fn run(seed: u64, scale: f32, threads: u32, events: usize) {
    let (w, h) = SIZE;
    let mut ui = Ui::with_threads(threads);
    ui.set_time(0.0);
    let mut g: Gallery = demo::load(&mut ui, Skin::default(), if seed.is_multiple_of(2) { Scheme::Dark } else { Scheme::Light });
    g.settle(&mut ui);
    let size = ((w * scale).round() as u32, (h * scale).round() as u32);
    let mut kept = Surface::new(size.0, size.1);
    let mut damage: Vec<PixelRect> = Vec::new();
    let mut rng = Rng::new(seed);
    let mods = Modifiers::default();
    let (mut x, mut y) = (w / 2.0, h / 2.0);
    let (mut down, mut time) = (false, 2.0);
    let (mut partial, mut frames) = (0, 0);
    for event in 0..events {
        // most moves are short (a hover goes from one widget to the next)
        match rng.below(16) {
            0 => (x, y) = (rng.below(w as usize) as f32, rng.below(h as usize) as f32),
            1..=7 => (x, y) = ((x + rng.below(41) as f32 - 20.0).clamp(0.0, w - 1.0), (y + rng.below(31) as f32 - 15.0).clamp(0.0, h - 1.0)),
            _ => {}
        }
        let input = match rng.below(16) {
            0..=7 => Some(Input::PointerMove { x, y }),
            8 | 9 if !down => {
                down = true;
                Some(Input::PointerDown { x, y, button: PointerButton::Primary, mods })
            }
            8..=10 if down => {
                down = false;
                Some(Input::PointerUp { x, y, button: PointerButton::Primary })
            }
            11 | 12 => Some(Input::Wheel { dx: 0.0, dy: *rng.pick(&[-40.0, -12.0, 12.0, 40.0]) }),
            13 => Some(Input::Key { key: rng.pick(&[Key::Tab, Key::Down, Key::Up, Key::Right, Key::Escape, Key::Char('a')]).clone(), pressed: true, mods }),
            // time passes: transitions, tooltips and toasts move on
            14 => {
                time += *rng.pick(&[0.008, 0.016, 0.1, 0.7]);
                ui.set_time(time);
                None
            }
            _ => None,
        };
        if let Some(input) = input {
            g.input(&mut ui, input);
        }
        ui.update(w, h);
        g.frame(&mut ui);
        // the frame, drawn in part into the kept surface and in full into a new one
        ui.render_changes_into(&mut kept, scale, &mut damage);
        let mut want = Surface::new(size.0, size.1);
        ui.render_into(&mut want, scale);
        if let Some((px, py)) = different(&kept, &want) {
            panic!("seed {seed}, scale {scale}, threads {threads}, event {event}: pixel ({px}, {py}) is {:08X}, a full render gives {:08X}; damage {damage:?}", kept.pixel(px, py), want.pixel(px, py));
        }
        let area: u64 = damage.iter().map(PixelRect::area).sum();
        frames += (area > 0) as usize;
        partial += (area > 0 && area < size.0 as u64 * size.1 as u64) as usize;
    }
    // most frames that changed were drawn in part: else this test shows nothing
    assert!(frames > events / 10, "seed {seed}: only {frames} of {events} events changed the picture");
    assert!(partial * 4 > frames * 3, "seed {seed}: {partial} of {frames} frames were drawn in part");
}

#[test]
fn the_gallery_drawn_in_part_equals_the_gallery_drawn_in_full() {
    for (seed, scale, threads) in [(1, 1.0, 1), (2, 1.5, 0), (3, 2.0, 1)] {
        run(seed, scale, threads, 220);
    }
}

/// Many more events: `cargo test --release -p rf-widgets --test damage -- --ignored`.
#[test]
#[ignore = "slow: thousands of frames"]
fn the_gallery_drawn_in_part_equals_the_gallery_drawn_in_full_for_long() {
    for seed in 10..22 {
        run(seed, *Rng::new(seed).pick(&[1.0, 1.25, 1.5, 2.0]), (seed % 2) as u32, 1500);
    }
}

/// A window that is resized fast: between two frames the size changes one
/// or more times, as configures come in. Each frame is drawn the way
/// `rf_app::CpuTarget` does it: into the kept surface while the size
/// stays, into a new one when it changed (then in full), only the changes
/// otherwise. It must equal a full render at the size shown, bit for bit.
#[test]
fn a_gallery_resized_fast_equals_the_gallery_drawn_in_full() {
    for (seed, scale) in [(5u64, 1.0f32), (6, 1.5)] {
        let mut ui = Ui::with_threads(1);
        ui.set_time(0.0);
        let mut g: Gallery = demo::load(&mut ui, Skin::default(), Scheme::Dark);
        g.settle(&mut ui);
        let mut rng = Rng::new(seed);
        let mut kept: Option<Surface> = None;
        let mut damage: Vec<PixelRect> = Vec::new();
        let (mut w, mut h) = SIZE;
        let mut time = 2.0;
        for frame in 0..60 {
            // a burst of sizes: only the last one is drawn; sometimes the
            // size stays and only the pointer moves (a frame drawn in part)
            for _ in 0..rng.below(4) {
                w = (w + rng.below(121) as f32 - 60.0).clamp(500.0, 1500.0);
                h = (h + rng.below(81) as f32 - 40.0).clamp(380.0, 1000.0);
            }
            let (x, y) = (rng.below(w as usize) as f32, rng.below(h as usize) as f32);
            g.input(&mut ui, Input::PointerMove { x, y });
            time += 0.004;
            ui.set_time(time);
            let size = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
            if kept.as_ref().is_none_or(|s| (s.width(), s.height()) != size) {
                kept = Some(Surface::new(size.0, size.1));
            }
            let surface = kept.as_mut().expect("made above");
            let _ = ui.needs_render(size.0 as f32 / scale, size.1 as f32 / scale);
            g.frame(&mut ui);
            ui.render_changes_into(surface, scale, &mut damage);
            let mut want = Surface::new(size.0, size.1);
            ui.render_into(&mut want, scale);
            if let Some((px, py)) = different(surface, &want) {
                panic!("seed {seed}, frame {frame} at {}x{}: pixel ({px}, {py}) is {:08X}, a full render gives {:08X}", size.0, size.1, surface.pixel(px, py), want.pixel(px, py));
            }
        }
    }
}
