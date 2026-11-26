//! Loads the markup modeler (examples/modeler). Shared by the golden test
//! and the `modeler_markup` example, so there is one copy of this code.
#![allow(dead_code)]

use renderfi::{NodeId, Ui};
use std::path::{Path, PathBuf};

// The dock and the other widgets (crates/rf-widgets).
use rf_widgets as widgets;
// The timeline panel (crates/rf-timeline).
use rf_timeline as timeline;

/// The loaded modeler: its root node, and the parts that take input.
pub struct Modeler {
    pub root: NodeId,
    pub widgets: widgets::Widgets,
    /// The timeline panel and the animation it shows.
    pub timeline: timeline::TimelineView,
    pub scene: timeline::Timeline,
}

impl Modeler {
    /// One frame as an app runs it: lay out, then let the widgets and the
    /// timeline react (ruler ticks, waveforms and film strips are made
    /// for the sizes on screen). Returns true if something changed.
    pub fn frame(&mut self, ui: &mut Ui, width: f32, height: f32) -> bool {
        ui.update(width, height);
        self.widgets.frame(ui) | self.timeline.frame(ui, &self.scene)
    }
}

pub fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/modeler")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(dir().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// Build the modeler with a theme ("dark", "light") and a language ("en", "de").
/// Without the [`Modeler`] parts nothing reacts to sizes: use [`open`] or
/// [`load_sized`] for a complete picture.
pub fn load(ui: &mut Ui, theme: &str, lang: &str) -> NodeId {
    open(ui, theme, lang).root
}

/// Load, lay out at `width x height` and let the widgets react (like an
/// app's first frames): parts that depend on sizes are made.
#[allow(dead_code)]
pub fn load_sized(ui: &mut Ui, theme: &str, lang: &str, width: f32, height: f32) -> NodeId {
    let mut m = open(ui, theme, lang);
    for _ in 0..3 {
        m.frame(ui, width, height);
    }
    m.root
}

/// Build the modeler and give back its parts, for apps that take input.
pub fn open(ui: &mut Ui, theme: &str, lang: &str) -> Modeler {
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
    ui.set_stylesheet("timeline", timeline::STYLE).unwrap_or_else(|e| panic!("timeline: {e:?}"));
    ui.set_stylesheet("modeler", &read("modeler.css")).unwrap_or_else(|e| panic!("modeler.css: {e:?}"));
    ui.set_language_text(lang, &read(&format!("lang/{lang}.lang")));
    ui.set_data("status.args", "name=Cube; verts=8");
    // the markup uses the dock and widget node types
    widgets::dock::register(ui).expect("dock types");
    widgets::register(ui).expect("widget types");
    timeline::register(ui).expect("timeline types");
    let root = ui.load_markup(&read("modeler.rfml")).unwrap_or_else(|e| panic!("modeler.rfml: {e:#?}"));
    ui.set_root(root).unwrap();
    // add the tab strips and the handles. This `Dock` is dropped: an app that
    // takes input makes its own with `Dock::attach` (see apps/modeler).
    widgets::dock::Dock::attach(ui, dock_node(ui)).unwrap_or_else(|e| panic!("dock: {e}"));
    // build the widgets' parts (arrows, thumbs, ...)
    let widgets = widgets::Widgets::new(ui).unwrap_or_else(|e| panic!("widgets: {e}"));
    // the timeline panel shows a demo animation
    let scene = timeline::demo::timeline();
    let node = ui.find("timeline").expect("modeler.rfml has a #timeline");
    let timeline = timeline::TimelineView::new(ui, &widgets, node, &scene).unwrap_or_else(|e| panic!("timeline: {e}"));
    Modeler { root, widgets, timeline, scene }
}

/// The `<dock>` of the work area.
pub fn dock_node(ui: &Ui) -> NodeId {
    ui.find("dock").expect("modeler.rfml has a #dock")
}

/// Swap the theme. The theme slot keeps its place in the cascade.
pub fn set_theme(ui: &mut Ui, theme: &str) {
    ui.set_stylesheet("theme", &read(&format!("themes/{theme}.css"))).unwrap_or_else(|e| panic!("{theme}.css: {e:?}"));
}
