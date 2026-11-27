//! Renders the skin gallery (examples/skins) in every built-in skin, dark
//! and light, without a window: the page, and the page with a dialog,
//! toasts and an open menu.
//!
//!   cargo run --release -p rf-widgets --example skins   # -> out/skins-*.png
//!
//! The window app is `cargo run --release -p skins`.

#[path = "../../../examples/skins/demo.rs"]
mod demo;

use renderfi::Ui;
use rf_widgets::skin::{Scheme, Skin};

fn main() {
    std::fs::create_dir_all("out").unwrap();
    for skin in Skin::ALL {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let mut ui = Ui::with_threads(0);
            ui.set_time(0.0);
            let mut g = demo::load(&mut ui, skin, scheme);
            g.settle(&mut ui);
            shot(&mut ui, &format!("out/skins-{}-{}.png", skin.name(), scheme.class()));

            // the overlays: a dialog, toasts and an open menu
            g.show_overlays(&mut ui);
            shot(&mut ui, &format!("out/skins-{}-{}-overlays.png", skin.name(), scheme.class()));
        }
    }
}

fn shot(ui: &mut Ui, path: &str) {
    let (w, h) = demo::SIZE;
    ui.render_to_image(&path, &renderfi::ImageOptions::new(w as u32, h as u32)).unwrap();
    for warning in ui.take_warnings() {
        eprintln!("{path}: {warning}");
    }
    println!("{path}");
}
