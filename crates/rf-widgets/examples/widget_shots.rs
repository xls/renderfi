//! Renders the modeler with each kind of popup open, to look at the
//! widgets without a window. Everything is headless: the input events go
//! only to the `Ui`.
//!
//!   cargo run --release -p rf-widgets --example widget_shots   # -> out/widgets-*.png

#[path = "../../renderfi/tests/common/modeler.rs"]
mod modeler;

use renderfi::{Input, Modifiers, PointerButton, Ui};
use rf_widgets::Widgets;

const W: f32 = 1600.0;
const H: f32 = 1000.0;

fn main() {
    std::fs::create_dir_all("out").unwrap();
    for (theme, lang) in [("dark", "en"), ("light", "de")] {
        shot(theme, lang, "menu", |ui, w| click_id(ui, w, None, Some("menu.edit")));
        shot(theme, lang, "select", |ui, w| click_id(ui, w, Some("shading"), None));
        shot(theme, lang, "color", |ui, w| {
            let at = center(ui, property_editor(ui, w, "color", 0));
            w.input(ui, Input::PointerMove { x: at.0, y: at.1 });
            click(ui, w, at);
        });
        shot(theme, lang, "context", |ui, w| {
            let view = ui.find("view-persp").unwrap();
            let r = ui.layout(view).unwrap().rect;
            let menu = ui.find("view-menu").unwrap();
            w.open_context_menu(ui, menu, r.x + 200.0, r.y + 120.0).unwrap();
        });
        shot(theme, lang, "tooltip", |ui, w| {
            let (x, y) = center(ui, ui.find("snap").unwrap());
            w.input(ui, Input::PointerMove { x, y });
            frame(ui, w);
            ui.set_time(1.0);
        });
        shot(theme, lang, "editing", |ui, w| {
            let (x, y) = center(ui, property_editor(ui, w, "location", 1));
            w.input(ui, Input::PointerMove { x, y });
            click(ui, w, (x, y));
        });
    }
}

/// Load the modeler, do `act`, render to out/widgets-<name>-<theme>.png.
fn shot(theme: &str, lang: &str, name: &str, act: impl FnOnce(&mut Ui, &mut Widgets)) {
    let mut ui = Ui::with_threads(0);
    ui.set_time(0.0);
    let mut m = modeler::open(&mut ui, theme, lang);
    // the first frames: the rows of the Properties panel get their editors once they are laid out
    for _ in 0..3 {
        m.frame(&mut ui, W, H);
    }
    act(&mut ui, &mut m.widgets);
    frame(&mut ui, &mut m.widgets);
    // past the popups' fade-in
    ui.set_time(ui.now() + 1.0);
    frame(&mut ui, &mut m.widgets);
    // the timeline's waveforms and film strip
    m.frame(&mut ui, W, H);
    let path = format!("out/widgets-{name}-{theme}.png");
    ui.render_to_image(&path, &renderfi::ImageOptions::new(W as u32, H as u32)).unwrap();
    for warning in ui.take_warnings() {
        eprintln!("{name}: {warning}");
    }
    println!("{path}");
}

/// An editor of the Properties panel (a property-grid).
fn property_editor(ui: &Ui, w: &Widgets, field: &str, cell: usize) -> renderfi::NodeId {
    w.property_grid(modeler::properties_node(ui)).unwrap().editors(field)[cell]
}

fn frame(ui: &mut Ui, w: &mut Widgets) {
    for _ in 0..3 {
        ui.update(W, H);
        w.frame(ui);
    }
    ui.update(W, H);
}

fn center(ui: &Ui, n: renderfi::NodeId) -> (f32, f32) {
    let r = ui.layout(n).unwrap().rect;
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn click(ui: &mut Ui, w: &mut Widgets, (x, y): (f32, f32)) {
    w.input(ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    w.input(ui, Input::PointerUp { x, y, button: PointerButton::Primary });
    frame(ui, w);
}

/// Click the node with this id, or the menu with this title-key.
fn click_id(ui: &mut Ui, w: &mut Widgets, id: Option<&str>, title_key: Option<&str>) {
    let node = match (id, title_key) {
        (Some(id), _) => ui.find(id).unwrap(),
        (_, Some(key)) => ui.context().tree().iter().find(|n| ui.context().get_set(n.id, ui.context().intern("title-key")).and_then(|v| v.as_str()) == Some(key)).unwrap().id,
        _ => unreachable!(),
    };
    let at = center(ui, node);
    w.input(ui, Input::PointerMove { x: at.0, y: at.1 });
    click(ui, w, at);
}
