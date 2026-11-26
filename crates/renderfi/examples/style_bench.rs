//! Measure styling and layout of the markup modeler (examples/modeler).
//!   cargo run --release -p renderfi --example style_bench [-- out.png]
#[path = "../tests/common/modeler.rs"]
mod modeler;

use renderfi::{Input, Ui};

fn main() {
    let mut ui = Ui::new();
    modeler::load(&mut ui, "dark", "en");
    ui.update(1600.0, 1000.0);
    let n = 200;
    let (mut style, mut flex, mut text) = (0, 0, 0);
    let t = std::time::Instant::now();
    for i in 0..n {
        let s = ui.update(1600.0 + (i % 2) as f32, 1000.0);
        style += s.style_micros;
        flex += s.flex_micros;
        text += s.text_micros;
    }
    let n128 = n as u128;
    println!("{} nodes, full relayout {:.1} us (cascade+style {}, flex {}, text {})", ui.stats().nodes, t.elapsed().as_micros() as f64 / n as f64, style / n128, flex / n128, text / n128);
    let t = std::time::Instant::now();
    for i in 0..n {
        ui.input(Input::PointerMove { x: 20.0 + (i % 40) as f32 * 8.0, y: 45.0 });
        ui.update(1600.0, 1000.0);
        ui.display_list();
    }
    println!("hover move: {:.1} us", t.elapsed().as_micros() as f64 / n as f64);
    if let Some(out) = std::env::args().nth(1) {
        // a picture with the debug overlay on a toolbar button
        ui.set_debug_overlay(true);
        ui.input(Input::PointerMove { x: 150.0, y: 45.0 });
        ui.render_to_png(out.as_ref(), 1600, 1000, 1.0).unwrap();
        println!("wrote {out}");
    }
}
