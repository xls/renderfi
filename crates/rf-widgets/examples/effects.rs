//! Renders the effects gallery (examples/effects) without a window: the
//! page, and the page with the card turned over and the control morphed.
//!
//!   cargo run --release -p rf-widgets --example effects   # -> out/effects*.png
//!
//! The window app is `cargo run --release -p effects`.

#[path = "../../../examples/effects/demo.rs"]
mod demo;

use renderfi::Ui;

fn main() {
    std::fs::create_dir_all("out").unwrap();
    let mut ui = Ui::with_threads(0);
    ui.set_time(0.0);
    let mut g = demo::load(&mut ui);
    g.settle(&mut ui, 2.0);
    shot(&mut ui, "out/effects.png");

    // the moving parts, at rest after their animations
    g.morph(&mut ui);
    let card = demo::node(&ui, "card");
    g.click(&mut ui, card);
    g.settle(&mut ui, 2.0);
    shot(&mut ui, "out/effects-moved.png");
}

fn shot(ui: &mut Ui, path: &str) {
    let (w, h) = demo::SIZE;
    ui.render_to_image(&path, &renderfi::ImageOptions::new(w as u32, h as u32)).unwrap();
    for warning in ui.take_warnings() {
        eprintln!("{path}: {warning}");
    }
    println!("{path}");
}
