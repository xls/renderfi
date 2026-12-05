//! The effects gallery for the web (see `main.rs`). The window's UI is
//! here, so the test reference (`examples/web_effects_reference.rs`) drives the same
//! gallery as the app.

#[path = "../../effects/demo.rs"]
pub mod demo;

use demo::Gallery;
use renderfi::{Action, Input, Key, Ui};

/// Two demos of the showcase (apps/showcase/assets/demos/effects): a cube
/// of six faces in 3D (`preserve-3d`, `translateZ`, perspective) and boxes
/// with a border per side, dashed and dotted borders and an outline. The
/// key D shows them in place of the gallery (the web test draws them). The
/// cube stands still at one angle, so its picture does not depend on time.
pub fn demos_markup() -> String {
    let cube = include_str!("../../../apps/showcase/assets/demos/effects/cube.css").replace("animation: e-cube-turn 8s linear infinite", "transform: rotateX(-20deg) rotateY(35deg)");
    let borders = include_str!("../../../apps/showcase/assets/demos/effects/borders.css");
    format!(
        r#"<box id="demos" style="flex-direction: row; gap: 24; padding: 24; width: 100%; height: 100%; background-color: #1d1f23; color: #d8dbe0">
  <style>
    box {{ flex-direction: column }}
    .row {{ flex-direction: row }}
    #demos {{ --rf-panel: #2a2d33; --rf-accent: #4a8cff }}
    {cube}
    {borders}
  </style>
  {}
  {}
</box>"#,
        include_str!("../../../apps/showcase/assets/demos/effects/cube.rfml"),
        include_str!("../../../apps/showcase/assets/demos/effects/borders.rfml")
    )
}

/// The gallery with its widgets, as the UI of a window: input goes through
/// the widgets, and they take their turn after each update.
pub struct GalleryUi {
    pub ui: Ui,
    pub gallery: Gallery,
}

impl GalleryUi {
    pub fn new() -> GalleryUi {
        let mut ui = Ui::new();
        let gallery = demo::load(&mut ui);
        GalleryUi { ui, gallery }
    }

    /// Show the two showcase demos of [`demos_markup`] in place of the gallery.
    pub fn show_demos(&mut self) {
        let root = self.ui.load_markup(&demos_markup()).unwrap_or_else(|e| panic!("the demos: {e:#?}"));
        self.ui.set_root(root).expect("root");
    }
}

impl Default for GalleryUi {
    fn default() -> GalleryUi {
        GalleryUi::new()
    }
}

impl rf_app::WindowUi for GalleryUi {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, input: Input) -> Vec<Action> {
        if matches!(input, Input::Key { key: Key::Char('d'), pressed: true, .. }) && self.ui.find("demos").is_none() {
            self.show_demos();
            return Vec::new();
        }
        self.gallery.input(&mut self.ui, input);
        Vec::new()
    }
    fn after_update(&mut self) -> bool {
        self.gallery.frame(&mut self.ui)
    }
    fn timeout(&self) -> Option<std::time::Duration> {
        let at = self.gallery.widgets.wake_at()?;
        Some(std::time::Duration::from_secs_f64((at - self.ui.now()).max(0.0)))
    }
}
