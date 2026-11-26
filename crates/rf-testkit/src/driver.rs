//! How an app plugs its own loop into a [`TestApp`](crate::TestApp).

use renderfi::{Action, Input, Ui};
use rf_widgets::Widgets;
use rf_widgets::dock::Dock;

/// The parts of an app loop between input and the screen: the widgets, a
/// dock, a timeline, and the app's own logic. A [`TestApp`](crate::TestApp)
/// calls these the way an app's event loop does.
///
/// Every method has a default, so a plain `Ui` app is `()`. Parts combine
/// as tuples: `(Widgets, Dock)` gives each event to the widgets first and
/// the actions they do not take to the dock.
pub trait Driver {
    /// Feed one input event. Returns the actions that no part took: they go
    /// to [`Driver::handle`] and to the test.
    fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        let actions = ui.input(event);
        self.take(ui, actions)
    }

    /// Actions that did not come from [`Driver::input`] (made during a
    /// frame): the parts handle theirs and return the rest.
    fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        let _ = ui;
        actions
    }

    /// Called after each `Ui::update`: let the parts react to the new
    /// layout. True if something changed and another round is needed.
    fn frame(&mut self, ui: &mut Ui) -> bool {
        let _ = ui;
        false
    }

    /// The app's own logic for an action no part took (what an app does
    /// with `file.save`).
    fn handle(&mut self, ui: &mut Ui, action: &Action) {
        let _ = (ui, action);
    }

    /// When a part needs a frame without input (a tooltip that waits), as
    /// a time of `Ui::now`.
    fn wake_at(&self) -> Option<f64> {
        None
    }
}

/// A UI with no app parts.
impl Driver for () {}

/// The widgets of `rf-widgets`: menus, fields, popups, tooltips.
impl Driver for Widgets {
    fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        Widgets::input(self, ui, event)
    }
    fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        self.handle_all(ui, actions)
    }
    fn frame(&mut self, ui: &mut Ui) -> bool {
        Widgets::frame(self, ui)
    }
    fn wake_at(&self) -> Option<f64> {
        Widgets::wake_at(self)
    }
}

/// The docking of `rf-widgets`: tab drags, splits and resizing.
impl Driver for Dock {
    fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        actions.into_iter().filter(|a| !self.handle(ui, a)).collect()
    }
    fn frame(&mut self, ui: &mut Ui) -> bool {
        Dock::frame(self, ui)
    }
}

/// Two parts: `A` sees each event first, `B` gets what `A` did not take.
impl<A: Driver, B: Driver> Driver for (A, B) {
    fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        let rest = self.0.input(ui, event);
        self.1.take(ui, rest)
    }
    fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        let rest = self.0.take(ui, actions);
        self.1.take(ui, rest)
    }
    fn frame(&mut self, ui: &mut Ui) -> bool {
        // both run every round
        self.0.frame(ui) | self.1.frame(ui)
    }
    fn handle(&mut self, ui: &mut Ui, action: &Action) {
        self.0.handle(ui, action);
        self.1.handle(ui, action);
    }
    fn wake_at(&self) -> Option<f64> {
        [self.0.wake_at(), self.1.wake_at()].into_iter().flatten().reduce(f64::min)
    }
}
