//! The modeler from markup (examples/modeler), rendered with each theme and language.
//!
//!   cargo run --release -p renderfi --example modeler_markup

#[path = "../tests/common/modeler.rs"]
mod modeler;

use renderfi::{Input, Ui};

fn main() {
    std::fs::create_dir_all("out").ok();
    for (theme, lang) in [("dark", "en"), ("light", "de")] {
        let mut ui = Ui::new();
        let t = std::time::Instant::now();
        // with the first frames, so parts made for the size are there
        // (ruler ticks, the timeline's waveforms and film strip)
        modeler::load_sized(&mut ui, theme, lang, 1600.0, 1000.0);
        let load_us = t.elapsed().as_micros();
        let path = format!("out/modeler-{theme}-{lang}.png");
        let s = ui.render_to_png(path.as_ref(), 1600, 1000, 1.0).expect("write png");
        println!(
            "{path}: load {load_us} us, {} nodes, update {} us (cascade+style {}, flex {}, text+positions {}), render {} us",
            s.nodes, s.layout_micros, s.style_micros, s.flex_micros, s.text_micros, s.render_micros
        );
        // a forced full relayout, measured many times
        let t = std::time::Instant::now();
        for i in 0..100 {
            ui.update(1600.0 + (i % 2) as f32, 1000.0);
        }
        println!("  full relayout: {:.1} us average", t.elapsed().as_micros() as f64 / 100.0);
        // hover across the toolbar: styles change, layout should be kept
        let t = std::time::Instant::now();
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
}
