//! A context without rf-widgets (the `widgets` feature is off). No value
//! of this type exists, so a context's widgets are always `None` and the
//! calls below are never made.

use renderfi::{Action, Input, Ui};

pub enum NoWidgets {}

impl NoWidgets {
    pub fn input(&mut self, _ui: &mut Ui, _input: Input) -> Vec<Action> {
        match *self {}
    }

    pub fn frame(&mut self, _ui: &mut Ui) -> bool {
        match *self {}
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        match *self {}
    }

    pub fn wake_at(&self) -> Option<f64> {
        match *self {}
    }

    pub fn handle_all(&mut self, _ui: &mut Ui, _actions: Vec<Action>) -> Vec<Action> {
        match *self {}
    }
}
