//! The modeler as a test app: its parts (widgets, timeline, dock) in one
//! [`Driver`], called the way apps/modeler's event loop calls them.
#![allow(dead_code)]

use crate::modeler::{self, Modeler};
use renderfi::{Action, Input, Ui};
use rf_testkit::{Driver, TestApp};
use rf_widgets::dock::Dock;

pub struct ModelerApp {
    pub m: Modeler,
    pub dock: Dock,
}

impl Driver for ModelerApp {
    fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        // the timeline takes the wheel over it and its own actions, the
        // widgets the rest
        let Modeler { widgets, timeline, scene, .. } = &mut self.m;
        let rest = timeline.input(ui, widgets, scene, event);
        rest.into_iter().filter(|a| !self.dock.handle(ui, a)).collect()
    }

    fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        let Modeler { widgets, timeline, scene, .. } = &mut self.m;
        let rest = widgets.handle_all(ui, actions);
        rest.into_iter().filter(|a| !timeline.handle(ui, widgets, scene, a) && !self.dock.handle(ui, a)).collect()
    }

    fn frame(&mut self, ui: &mut Ui) -> bool {
        let Modeler { widgets, timeline, scene, .. } = &mut self.m;
        widgets.frame(ui) | timeline.frame(ui, widgets, scene) | self.dock.frame(ui)
    }

    fn wake_at(&self) -> Option<f64> {
        self.m.widgets.wake_at()
    }
}

/// The modeler with a theme and a language in a `width x height` window.
pub fn open(theme: &str, lang: &str, size: (f32, f32)) -> TestApp<ModelerApp> {
    let mut ui = Ui::with_threads(0);
    let m = modeler::open(&mut ui, theme, lang);
    let node = modeler::dock_node(&ui);
    let dock = Dock::attach(&mut ui, node).expect("dock");
    TestApp::new(ui, ModelerApp { m, dock }, size)
}
