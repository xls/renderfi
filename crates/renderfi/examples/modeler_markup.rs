//! The modeler from markup (examples/modeler), rendered with each theme and language.
//!
//!   cargo run --release -p renderfi --example modeler_markup

#[path = "../tests/common/modeler.rs"]
mod modeler;

use renderfi::Ui;

fn main() {
    std::fs::create_dir_all("out").ok();
    for (theme, lang) in [("dark", "en"), ("light", "de")] {
        let mut ui = Ui::new();
        let t = std::time::Instant::now();
        modeler::load(&mut ui, theme, lang);
        let load_us = t.elapsed().as_micros();
        let path = format!("out/modeler-{theme}-{lang}.png");
        let s = ui.render_to_png(path.as_ref(), 1600, 1000, 1.0).expect("write png");
        println!(
            "{path}: load {load_us} us, {} nodes, cascade+style+layout {} us, render {} us",
            s.nodes, s.layout_micros, s.render_micros
        );
        for w in ui.take_warnings() {
            println!("  warning: {w}");
        }
    }
}
