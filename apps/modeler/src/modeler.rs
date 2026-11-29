//! The modeler's UI with its timeline panel. The shared loader of
//! examples/modeler (crates/renderfi/tests/common/modeler.rs) builds the
//! rest; the timeline (crates/timeline) is app code, so it is added here.
//! The app and its tests use this file.
#![allow(dead_code)]

#[path = "../../../crates/renderfi/tests/common/modeler.rs"]
mod shared;

// (the app and each test use some of these)
#[allow(unused_imports)]
pub use shared::{dir, dock_node, fill_outliner, fill_properties, outliner_model, outliner_node, properties_node, properties_schema, set_theme};

use renderfi::{NodeId, Ui};
use rf_widgets::Widgets;
use timeline::{Timeline, TimelineView};

/// The loaded modeler: its root node, and the parts that take input.
pub struct Modeler {
    pub root: NodeId,
    pub widgets: Widgets,
    /// The timeline panel and the animation it shows.
    pub timeline: TimelineView,
    pub scene: Timeline,
}

impl Modeler {
    /// One frame as an app runs it: lay out, then let the widgets and the
    /// timeline react (ruler ticks and curves are made for the sizes on
    /// screen). Returns true if something changed.
    pub fn frame(&mut self, ui: &mut Ui, width: f32, height: f32) -> bool {
        ui.update(width, height);
        self.widgets.frame(ui) | self.timeline.frame(ui, &self.widgets, &mut self.scene)
    }
}

/// The timeline as a panel of the shared loader.
const TIMELINE: shared::Panel = shared::Panel { name: "timeline", style: timeline::STYLE, register: |ui| timeline::register(ui).expect("timeline types") };

/// Build the modeler with a theme ("dark", "light") and a language ("en",
/// "de") and give back its parts, for apps that take input.
pub fn open(ui: &mut Ui, theme: &str, lang: &str) -> Modeler {
    let shared::Modeler { root, widgets } = shared::open_with(ui, theme, lang, Some(&TIMELINE));
    // the timeline shows the scene's active animation (the app fills it,
    // apps/modeler/src/anim.rs); without the compositing columns of the
    // demo (blend modes, mattes, parents, audio, shy layers)
    let scene = Timeline::new(mesh::scene::DEFAULT_FPS as f64, 0.0, 250.0);
    let node = ui.find("timeline").expect("modeler.rfml has a #timeline");
    ui.set_class(node, "tl-plain", true).expect("timeline");
    let timeline = TimelineView::new(ui, &widgets, node, &scene).unwrap_or_else(|e| panic!("timeline: {e}"));
    Modeler { root, widgets, timeline, scene }
}

/// Build the modeler; only the root node is kept. Without the parts
/// nothing reacts to sizes: use [`open`] or [`load_sized`] for a complete
/// picture.
pub fn load(ui: &mut Ui, theme: &str, lang: &str) -> NodeId {
    open(ui, theme, lang).root
}

/// Load, lay out at `width x height` and let the widgets and the timeline
/// react (like an app's first frames): parts that depend on sizes are made.
pub fn load_sized(ui: &mut Ui, theme: &str, lang: &str, width: f32, height: f32) -> NodeId {
    let mut m = open(ui, theme, lang);
    for _ in 0..3 {
        m.frame(ui, width, height);
    }
    m.root
}
