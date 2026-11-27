//! Markup components: cards made from one `<component>` (examples/components).
//! Renders the page, clicks the first card's "Visit" badge, renders again:
//!   cargo run --release -p renderfi --example components [-- out.png]

#[path = "../../../examples/components/demo.rs"]
mod demo;

use renderfi::{Input, Modifiers, PointerButton, Ui};

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "components.png".into());
    let mut ui = Ui::new();
    demo::open(&mut ui);
    let (w, h) = (640.0, 300.0);
    ui.update(w, h);
    // the "Visit" badge of Mercury: the last node of the first card's actions row
    let badge = ui.select("#mercury badge").unwrap()[0];
    let r = ui.layout(badge).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut actions = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    actions.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    for a in &actions {
        if let Some(done) = demo::action(&mut ui, a) {
            println!("{done}");
        }
    }
    ui.render_to_image(&out, &renderfi::ImageOptions::new(w as u32, h as u32)).expect("write the png");
    println!("wrote {out}");
}
