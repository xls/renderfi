//! The effects gallery for the web (see `main.rs`). The window's UI is
//! here, so the test reference (`examples/reference.rs`) drives the same
//! gallery as the app.

#[path = "../../effects/demo.rs"]
pub mod demo;

use demo::Gallery;
use renderfi::{Action, Input, Ui};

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
