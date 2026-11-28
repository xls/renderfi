//! Loading remote UI safely (examples/remote_ui, docs/security.md): an
//! app shows a page from a server in a sandbox. A test server on
//! 127.0.0.1 stands for the server. The page is drawn, both of its
//! buttons are clicked, and what the sandbox stopped is printed:
//!   cargo run --release -p renderfi --example remote_ui [-- out.png]

#[path = "../../../examples/remote_ui/demo.rs"]
mod demo;

use renderfi::{Input, Modifiers, PointerButton, Ui};

fn click(ui: &mut Ui, container: renderfi::NodeId, id: &str) {
    let node = ui.find_in_document(container, id).expect("the button");
    let r = ui.screen_rect(node).expect("laid out");
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut actions = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    actions.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    for a in &actions {
        if let Some(done) = demo::on_action(ui, a) {
            println!("the app: {done}");
        }
    }
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "remote_ui.png".into());
    let base = demo::serve_site();
    let mut ui = Ui::new();
    let container = demo::open_app(&mut ui);
    let size = (400.0, 300.0);
    demo::show_page(&mut ui, container, &format!("{base}/news.rfml"), &demo::policy(true)).expect("the page's address is allowed");
    demo::settle(&mut ui, size);
    click(&mut ui, container, "open");
    click(&mut ui, container, "wipe");
    ui.update(size.0, size.1);
    for line in demo::report(&mut ui) {
        println!("the sandbox: {line}");
    }
    ui.render_to_image(&out, &renderfi::ImageOptions::new(size.0 as u32, size.1 as u32)).expect("write the png");
    println!("wrote {out}");
}
