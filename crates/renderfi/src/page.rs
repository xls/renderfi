//! The window's life as the UI sees it: the env signals `env.visible`,
//! `env.focused` and `env.online`, like the web's
//! `document.visibilityState`, `document.hasFocus()` and
//! `navigator.onLine`. rf-app's `AppWindow` keeps them up to date from the
//! platform's lifecycle events; an embedder calls [`Ui::set_page_state`].

use crate::Ui;

/// What [`Ui::set_page_state`] sets. The default: visible, focused, online.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageState {
    /// The window can be seen (not minimized, not covered, not on another
    /// virtual desktop, the app not frozen). `env.visible`.
    pub visible: bool,
    /// The window has the keyboard focus. `env.focused`.
    pub focused: bool,
    /// The network can be reached, as far as the system tells. `env.online`.
    pub online: bool,
}

impl Default for PageState {
    fn default() -> PageState {
        PageState { visible: true, focused: true, online: true }
    }
}

impl Ui {
    /// Tell the UI about its window's life. Markup reads it as
    /// `env.visible`, `env.focused` and `env.online`; the next update
    /// writes the signals that changed. CSS reads the focus as `@media
    /// (window-focus: active)` and `(window-focus: inactive)` (renderfi's,
    /// not of the web): a skin can fade its bars in a window without the
    /// focus. Cheap: nothing happens when the state is the same.
    pub fn set_page_state(&mut self, state: PageState) {
        self.page = state;
        if self.look.window_inactive == state.focused {
            self.set_look(crate::Look { window_inactive: !state.focused, ..self.look });
        }
    }

    /// What [`Ui::set_page_state`] set last.
    pub fn page_state(&self) -> PageState {
        self.page
    }
}

#[cfg(test)]
mod tests {
    use crate::{PageState, Ui};

    #[test]
    fn the_env_signals_follow_the_page_state() {
        let mut ui = Ui::new();
        let root = ui.load_markup(r#"<box><text id="t">{env.visible ? "true" : "false"} {env.focused ? "true" : "false"} {env.online ? "true" : "false"}</text></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.update(200.0, 100.0);
        let t = ui.find("t").unwrap();
        let text = |ui: &Ui| ui.shown_text(t);
        assert_eq!(text(&ui), "true true true");
        ui.set_page_state(PageState { visible: false, focused: false, online: false });
        ui.update(200.0, 100.0);
        assert_eq!(text(&ui), "false false false");
        assert!(!ui.page_state().visible);
    }
}
