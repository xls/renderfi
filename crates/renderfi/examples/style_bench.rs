//! Measure styling and layout of a markup UI.
//!   cargo run --release -p renderfi --example style_bench -- <dir with modeler.rfml, modeler.css, themes/, icons/>
use renderfi::{Input, Ui};
use std::path::Path;

fn main() {
    let dir = std::env::args().nth(1).expect("usage: style_bench <modeler dir>");
    let dir = Path::new(&dir);
    let read = |p: &str| std::fs::read_to_string(dir.join(p)).unwrap();
    let mut ui = Ui::new();
    ui.set_stylesheet("theme", &read("themes/dark.css")).unwrap();
    for e in std::fs::read_dir(dir.join("icons")).unwrap().flatten() {
        let p = e.path();
        ui.add_svg(&p.file_stem().unwrap().to_string_lossy(), &std::fs::read_to_string(&p).unwrap()).unwrap();
    }
    ui.set_stylesheet("modeler", &read("modeler.css")).unwrap();
    ui.set_data("status.args", "name=Cube; verts=8");
    let root = ui.load_markup(&read("modeler.rfml")).unwrap();
    ui.set_root(root).unwrap();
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
    if let Some(out) = std::env::args().nth(2) {
        // a picture with the debug overlay on a toolbar button
        ui.set_debug_overlay(true);
        ui.input(Input::PointerMove { x: 150.0, y: 45.0 });
        ui.render_to_png(out.as_ref(), 1600, 1000, 1.0).unwrap();
        println!("wrote {out}");
    }
}
