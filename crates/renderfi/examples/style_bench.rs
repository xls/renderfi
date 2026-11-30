//! Measure styling and layout of the markup modeler (examples/modeler).
//!   cargo run --release -p renderfi --example style_bench [-- out.png]
#[path = "../tests/common/modeler.rs"]
mod modeler;

use renderfi::{Input, Modifiers, PointerButton, Ui};

fn main() {
    let mut ui = Ui::new();
    modeler::load(&mut ui, "dark", "en");
    ui.update(1600.0, 1000.0);
    let n = 200;
    // (name, what changes before each update)
    type Step = fn(&mut Ui, usize) -> (f32, f32);
    let steps: [(&str, Step); 2] = [
        // everything again: setting the font set drops all that is kept between updates
        ("full restyle + relayout", |ui, _| {
            ui.set_font_set(ui.font_set().unwrap());
            (1600.0, 1000.0)
        }),
        ("resize by one pixel", |_, i| (1600.0 + (i % 2) as f32, 1000.0)),
    ];
    for (name, step) in steps {
        let (mut style, mut flex, mut text) = (0, 0, 0);
        let t = rf_util::time::Instant::now();
        for i in 0..n {
            let (w, h) = step(&mut ui, i);
            let s = ui.update(w, h);
            style += s.style_micros;
            flex += s.flex_micros;
            text += s.text_micros;
        }
        let n128 = n as u128;
        println!("{} nodes, {name}: {:.1} us (cascade+style {}, flex {}, text {})", ui.stats().nodes, t.elapsed().as_micros() as f64 / n as f64, style / n128, flex / n128, text / n128);
    }
    ui.update(1600.0, 1000.0);
    let t = rf_util::time::Instant::now();
    for i in 0..n {
        ui.input(Input::PointerMove { x: 20.0 + (i % 40) as f32 * 8.0, y: 45.0 });
        ui.update(1600.0, 1000.0);
        ui.display_list();
    }
    println!("hover move: {:.1} us", t.elapsed().as_micros() as f64 / n as f64);
    // press and release on toolbar buttons: two inputs, two frames
    let t = rf_util::time::Instant::now();
    for i in 0..n {
        let (x, y) = (20.0 + (i % 40) as f32 * 8.0, 45.0);
        for down in [true, false] {
            ui.input(if down { Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() } } else { Input::PointerUp { x, y, button: PointerButton::Primary } });
            ui.update(1600.0, 1000.0);
            ui.display_list();
        }
    }
    println!("click: {:.1} us", t.elapsed().as_micros() as f64 / n as f64);
    if let Some(out) = std::env::args().nth(1) {
        // a picture with the debug overlay on a toolbar button
        ui.set_debug_overlay(true);
        ui.input(Input::PointerMove { x: 150.0, y: 45.0 });
        ui.render_to_image(&out, &renderfi::ImageOptions::new(1600, 1000)).unwrap();
        println!("wrote {out}");
    }
}
