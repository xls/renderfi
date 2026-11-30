//! The app without its window: the UI and what its actions do. The window
//! loop (src/main.rs) and the tests (tests/app.rs) share this code.

pub mod dial;

use renderfi::{Action, Ui};

/// The files of the UI, in the binary. (`renderfi::DirAssets` reads them
/// from the folder instead, for hot reload while you edit them.)
const COMPONENTS: &str = include_str!("../assets/components.rfml");
const PAGE: &str = include_str!("../assets/ui.rfml");
const STYLE: &str = include_str!("../assets/ui.css");

// region: build
/// Make the UI: the widgets, the app's own types, its style and its page.
/// Types come first: markup that uses a type needs it.
pub fn ui() -> Ui {
    let mut ui = Ui::new();
    // rf-widgets: the widget types (button ...), their look and their behaviour.
    // `attach` puts the behaviour into the UI: `ui.input` and `ui.update` run it.
    let widgets = rf_widgets::Widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).expect("widgets");
    dial::register(&mut ui); // a native widget of this app
    ui.load_components(COMPONENTS).expect("components.rfml"); // markup components
    ui.set_stylesheet("app", STYLE).expect("ui.css");
    let root = ui.load_markup(PAGE).expect("ui.rfml");
    ui.set_root(root).expect("root");
    widgets.attach(&mut ui);
    ui
}
// endregion

// region: actions
/// What the app does with an action. The UI never calls the app: input
/// goes in, actions come out, and this code decides.
pub fn action(ui: &mut Ui, a: &Action) {
    match &*a.name {
        "volume.change" => changed(ui, a, "volume-card"),
        "bass.change" => changed(ui, a, "bass-card"),
        "volume.reset" => reset(ui, "volume", 0.6),
        "bass.reset" => reset(ui, "bass", 0.3),
        "theme.toggle" => {
            if let Some(root) = ui.find("app") {
                let light = !ui.has_class(root, "light");
                let _ = ui.set_class(root, "light", light);
            }
        }
        _ => {}
    }
}

/// A dial changed: state for CSS, a class on the dial and a custom state
/// (`:state(changed)`) on its card.
fn changed(ui: &mut Ui, a: &Action, card: &str) {
    let value = a.payload.as_f32().unwrap_or(0.0);
    let _ = ui.set_class(a.node, "warn", value > 0.8);
    if let Some(card) = ui.find(card) {
        let _ = ui.set_custom_state(card, "changed", true);
    }
}

fn reset(ui: &mut Ui, id: &str, value: f64) {
    let Some(dial) = ui.find(id) else { return };
    let _ = ui.set(dial, "value", value); // the dial glides back; no action comes out
    let _ = ui.set_class(dial, "warn", false);
    if let Some(card) = ui.find(&format!("{id}-card")) {
        let _ = ui.set_custom_state(card, "changed", false);
    }
}
// endregion
