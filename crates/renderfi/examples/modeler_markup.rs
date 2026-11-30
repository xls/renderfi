//! The modeler from markup (examples/modeler), rendered with each theme and language.
//!
//!   cargo run --release -p renderfi --example modeler_markup

#[path = "../tests/common/modeler.rs"]
mod modeler;

use renderfi::{Input, ScrollPhase, ScrollSource, Ui};

fn main() {
    std::fs::create_dir_all("out").ok();
    for (theme, lang) in [("dark", "en"), ("light", "de")] {
        let mut ui = Ui::new();
        let t = rf_util::time::Instant::now();
        // with the first frames, so parts made for the size are there
        // (the parts of the widgets that depend on sizes)
        modeler::load_sized(&mut ui, theme, lang, 1600.0, 1000.0);
        let load_us = t.elapsed().as_micros();
        let path = format!("out/modeler-{theme}-{lang}.png");
        let s = ui.render_to_image(&path, &renderfi::ImageOptions::new(1600, 1000)).expect("write png");
        println!(
            "{path}: load {load_us} us, {} nodes, update {} us (cascade+style {}, flex {}, text+positions {}), render {} us",
            s.nodes, s.layout_micros, s.style_micros, s.flex_micros, s.text_micros, s.render_micros
        );
        // a forced full relayout, measured many times
        let t = rf_util::time::Instant::now();
        for i in 0..100 {
            ui.update(1600.0 + (i % 2) as f32, 1000.0);
        }
        println!("  full relayout: {:.1} us average", t.elapsed().as_micros() as f64 / 100.0);
        // hover across the toolbar: styles change, layout should be kept
        let t = rf_util::time::Instant::now();
        let mut relayouts = 0;
        for i in 0..200 {
            ui.input(Input::PointerMove { x: 20.0 + (i % 40) as f32 * 8.0, y: 45.0 });
            if ui.update(1600.0, 1000.0).relayout {
                relayouts += 1;
            }
            ui.display_list();
        }
        println!("  hover: {:.1} us per move (style + display list), {relayouts} relayouts in 200 moves", t.elapsed().as_micros() as f64 / 200.0);
        for w in ui.take_warnings() {
            println!("  warning: {w}");
        }
    }
    fling();
}

/// A touchpad fling in the outliner (10,000 items): the time of each frame
/// until it rests, as the app runs it (widgets, update, display list).
fn fling() {
    let mut ui = Ui::new();
    let mut m = modeler::open(&mut ui, "dark", "en");
    for _ in 0..3 {
        m.frame(&mut ui, 1600.0, 1000.0);
    }
    // every item open: 10,107 rows to scroll through
    let tree = modeler::outliner_node(&ui);
    let mut model = modeler::outliner_model();
    for id in model.preorder() {
        model.set_expanded(id, true);
    }
    m.widgets.set_tree_model(&mut ui, tree, model).unwrap();
    m.frame(&mut ui, 1600.0, 1000.0);
    let r = ui.layout(tree).expect("outliner laid out").rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let (mut frames, mut total, mut worst, mut relayouts) = (0, 0.0f64, 0.0f64, 0);
    for run in 0..10 {
        let t0 = 100.0 + run as f64 * 10.0;
        ui.set_time(t0);
        m.widgets.input(&mut ui, Input::PointerMove { x, y });
        m.widgets.input(&mut ui, Input::ScrollPhase(ScrollPhase::Began));
        for i in 1..=6 {
            ui.set_time(t0 + i as f64 * 0.01);
            m.widgets.input(&mut ui, Input::Scroll { dx: 0.0, dy: if run % 2 == 0 { 30.0 } else { -30.0 }, source: ScrollSource::Touchpad });
        }
        ui.set_time(t0 + 0.07);
        m.widgets.input(&mut ui, Input::ScrollPhase(ScrollPhase::Ended));
        let mut i = 0;
        while ui.is_animating() {
            i += 1;
            ui.set_time(t0 + 0.07 + i as f64 / 60.0);
            let t = rf_util::time::Instant::now();
            m.frame(&mut ui, 1600.0, 1000.0);
            relayouts += ui.stats().relayout as usize;
            ui.display_list();
            let us = t.elapsed().as_secs_f64() * 1e6;
            (frames, total, worst) = (frames + 1, total + us, worst.max(us));
        }
    }
    println!("outliner fling: {:.1} us per frame average, {worst:.1} us worst, {frames} frames, {relayouts} with layout (rows that came into view)", total / frames as f64);
}
