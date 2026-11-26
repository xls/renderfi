//! Loads the markup modeler (examples/modeler). Shared by the golden test
//! and the `modeler_markup` example, so there is one copy of this code.
#![allow(dead_code)]

use renderfi::{NodeId, Ui};
use std::path::{Path, PathBuf};

// The dock and the other widgets (crates/rf-widgets).
use rf_widgets as widgets;

pub fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/modeler")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(dir().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// Build the modeler with a theme ("dark", "light") and a language ("en", "de").
pub fn load(ui: &mut Ui, theme: &str, lang: &str) -> NodeId {
    set_theme(ui, theme);
    // every icons/<name>.svg becomes <svg src="name"/>
    let mut icons: Vec<_> = std::fs::read_dir(dir().join("icons")).unwrap().flatten().map(|e| e.path()).collect();
    icons.sort();
    for p in icons {
        let name = p.file_stem().unwrap().to_string_lossy().to_string();
        ui.add_svg(&name, &std::fs::read_to_string(&p).unwrap()).unwrap_or_else(|e| panic!("{}: {e:?}", p.display()));
    }
    // the widgets' default look first, so modeler.css can change it
    ui.set_stylesheet("widgets", widgets::STYLE).unwrap_or_else(|e| panic!("widgets: {e:?}"));
    ui.set_stylesheet("modeler", &read("modeler.css")).unwrap_or_else(|e| panic!("modeler.css: {e:?}"));
    ui.set_language_text(lang, &read(&format!("lang/{lang}.lang")));
    ui.set_data("status.args", "name=Cube; verts=8");
    // the markup uses the dock and widget node types
    widgets::dock::register(ui).expect("dock types");
    widgets::register(ui).expect("widget types");
    let root = ui.load_markup(&read("modeler.rfml")).unwrap_or_else(|e| panic!("modeler.rfml: {e:#?}"));
    ui.set_root(root).unwrap();
    // add the tab strips and the handles. This `Dock` is dropped: an app that
    // takes input makes its own with `Dock::attach` (see apps/modeler).
    widgets::dock::Dock::attach(ui, dock_node(ui)).unwrap_or_else(|e| panic!("dock: {e}"));
    // build the widgets' parts (arrows, thumbs, ...); dropped like the Dock
    widgets::Widgets::new(ui).unwrap_or_else(|e| panic!("widgets: {e}"));
    root
}

/// The `<dock>` of the work area.
pub fn dock_node(ui: &Ui) -> NodeId {
    ui.find("dock").expect("modeler.rfml has a #dock")
}

/// Swap the theme. The theme slot keeps its place in the cascade.
pub fn set_theme(ui: &mut Ui, theme: &str) {
    ui.set_stylesheet("theme", &read(&format!("themes/{theme}.css"))).unwrap_or_else(|e| panic!("{theme}.css: {e:?}"));
}
