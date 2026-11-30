//! A `font-weight` animation with the built-in fonts, which have no `wght`
//! axis (the "Font weights" demo of the showcase): the text shows many
//! weights on the way, its width changes smoothly, and the glyph caches
//! keep one glyph per step of 25, not one per frame.
//!
//! One test, so that no other test in this binary changes the process's
//! memory counters meanwhile.
//!
//!   cargo test --release -p renderfi --test weight_animation -- --nocapture

use renderfi::mem::Usage;
use renderfi::{Cmd, NodeId, Ui};
use std::collections::BTreeSet;
use rf_util::time::Instant;

const CSS: &str = "
    .vary { font-size: 30; animation: vary 2s linear infinite alternate }
    .still { font-size: 30; font-weight: 400 }
    @keyframes vary { from { font-weight: 100 } to { font-weight: 900 } }
";

fn new_ui(class: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", CSS).unwrap();
    let root = ui.add(None, "box", "width: 600; height: 100; align-items: flex-start").unwrap();
    ui.set_root(root).unwrap();
    let text = ui.add(Some(root), "text", "").unwrap();
    ui.set(text, "text", "Variable weight").unwrap();
    ui.add_class(text, class).unwrap();
    (ui, text)
}

fn masks(u: &Usage) -> (u64, u64) {
    u.get("text/glyph masks (cpu)").map_or((0, 0), |e| (e.bytes, e.count))
}

/// Draw frames of 1/60 s from `from` seconds on; the time each took.
fn frames(ui: &mut Ui, from: usize, count: usize, mut each: impl FnMut(&mut Ui)) -> f64 {
    let start = Instant::now();
    for i in from..from + count {
        ui.set_time(i as f64 / 60.0);
        ui.update(600.0, 100.0);
        let _ = ui.render(600, 100, 1.0);
        each(ui);
    }
    start.elapsed().as_secs_f64() / count as f64
}

#[test]
fn an_animated_weight_is_smooth_and_its_glyphs_are_few() {
    // (looking at memory once lets the renderers report theirs)
    let _ = Usage::globals();

    // text that does not move: the cost of a frame without the animation
    let (mut still, _) = new_ui("still");
    frames(&mut still, 0, 30, |_| {});
    let still_frame = frames(&mut still, 30, 120, |_| {});
    drop(still);

    let (mut ui, text) = new_ui("vary");
    let before = masks(&ui.memory_usage());
    let mut fonts = BTreeSet::new();
    let mut widths = Vec::new();
    let first = frames(&mut ui, 0, 121, |ui| {
        let list = ui.display_list().flatten();
        for c in &list.cmds {
            if let Cmd::Glyphs { glyphs, .. } = c {
                fonts.extend(glyphs.iter().map(|g| g.font.0));
            }
        }
        widths.push(ui.layout(text).unwrap().rect.width);
    });
    let after_one = masks(&ui.memory_usage());
    // the same animation again (back and forth): no new glyphs
    let again = frames(&mut ui, 121, 240, |_| {});
    let after_three = masks(&ui.memory_usage());

    // many weights show on the way from 100 to 900 (the steps of 25)
    assert!(fonts.len() >= 25, "only {} weights: {fonts:?}", fonts.len());
    // the width grows at every frame or stays, and never jumps
    let steps: Vec<f32> = widths.windows(2).map(|w| w[1] - w[0]).collect();
    let biggest = steps.iter().copied().fold(0.0, f32::max);
    assert!(steps.iter().all(|s| *s >= 0.0), "{widths:?}");
    assert!(biggest < (widths[120] - widths[0]) / 10.0, "a jump of {biggest}: {widths:?}");
    // glyph masks: at most one per glyph, step and position in a pixel,
    // and none more when the animation goes on
    let glyphs = "Variable weight".chars().collect::<BTreeSet<_>>().len() as u64;
    let made = after_one.1 - before.1;
    assert!(made <= glyphs * 33 * 4, "{made} masks");
    assert_eq!(after_three.1, after_one.1, "the animation goes on: no new masks");
    eprintln!(
        "weights shown: {}; glyph masks: {} ({} KB) after one pass, {} after three; frame: {:.3} ms still, {:.3} ms animating (first pass), {:.3} ms (later passes)",
        fonts.len(),
        made,
        (after_one.0 - before.0) / 1024,
        after_three.1 - before.1,
        still_frame * 1e3,
        first * 1e3,
        again * 1e3
    );
}
