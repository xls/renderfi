//! The life of an [`AppWindow`]: shown or hidden, the app frozen or not,
//! online or not (`rf_platform::Lifecycle`), and what the window does
//! about it.
//!
//! Like a browser with a page in a background tab:
//!
//! - **Hidden** (the window is minimized, covered, on another virtual
//!   desktop, or the app is frozen by a system sleep): no frames are drawn,
//!   the frame clock asks the display for nothing, so animations and the
//!   GPU stop. The app's own timers ([`crate::WindowUi::timeout`]) wake the
//!   loop at most once a second. Network answers and other wakers still
//!   wake the loop, and each such turn updates the UI (signals, watches,
//!   actions) without drawing.
//! - **Shown again**: one frame at the time it is now (the catch-up
//!   frame); animations go on from there.
//!
//! The UI sees it all as the env signals `env.visible`, `env.focused` and
//! `env.online` (`renderfi::PageState`).

use crate::{AppWindow, WindowUi};
use renderfi::PageState;
use rf_platform as pf;
use std::time::Duration;

/// While hidden the app's own timers wake the loop at most this often.
pub(crate) const HIDDEN_TIMER_MIN: Duration = Duration::from_secs(1);

/// What a window counted of its life, for tests and the profiler: see
/// [`AppWindow::life_stats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LifeStats {
    /// Turns of the loop while the window was hidden (each a wake-up that
    /// drew nothing).
    pub hidden_turns: u64,
    /// Times the window was shown again after it was hidden (each gives
    /// one catch-up frame).
    pub shows: u64,
}

/// The state behind `env.visible` and `env.online`.
pub(crate) struct Life {
    /// The window can be seen (`Lifecycle::Shown` / `Hidden`).
    window_shown: bool,
    /// The app is frozen (`Freeze` .. `Resume`).
    frozen: bool,
    online: bool,
    /// The window has the keyboard (true until the system says otherwise,
    /// as a page has it when it opens).
    pub(crate) focused: bool,
    stats: LifeStats,
}

impl Life {
    pub(crate) fn new(online: bool) -> Life {
        Life { window_shown: true, frozen: false, online, focused: true, stats: LifeStats::default() }
    }

    /// True while the window draws.
    pub(crate) fn shown(&self) -> bool {
        self.window_shown && !self.frozen
    }

    pub(crate) fn page(&self) -> PageState {
        PageState { visible: self.shown(), focused: self.focused, online: self.online }
    }

    /// Apply a change. True when the window was shown again.
    fn apply(&mut self, change: pf::Lifecycle) -> bool {
        let was = self.shown();
        match change {
            pf::Lifecycle::Shown => self.window_shown = true,
            pf::Lifecycle::Hidden => self.window_shown = false,
            pf::Lifecycle::Freeze => self.frozen = true,
            pf::Lifecycle::Resume => self.frozen = false,
            pf::Lifecycle::Online => self.online = true,
            pf::Lifecycle::Offline => self.online = false,
            pf::Lifecycle::LowMemory | pf::Lifecycle::QuitRequested => {}
        }
        let back = !was && self.shown();
        if back {
            self.stats.shows += 1;
        }
        back
    }
}

impl<U: WindowUi> AppWindow<U> {
    /// A lifecycle change of this window or of the app. The app gets the
    /// event too (from its loop): to save on `QuitRequested` or `Freeze`,
    /// to drop caches on `LowMemory`.
    pub(crate) fn lifecycle(&mut self, change: pf::Lifecycle) {
        if self.life.apply(change) {
            // the catch-up frame: draw the state of now at once
            self.force = true;
        }
        let page = self.life.page();
        self.ui.ui_mut().set_page_state(page);
    }

    /// A turn of the loop while the window is hidden: update the UI for
    /// what woke the loop, draw nothing, ask the display for no frame.
    pub(crate) fn hidden_turn(&mut self) {
        rf_trace::zone!("app.hidden");
        self.life.stats.hidden_turns += 1;
        let (w, h, _) = self.window.size();
        let zoom = self.zoom();
        self.ui.ui_mut().update(w as f32 / zoom, h as f32 / zoom);
        self.ui.after_update();
        self.clipboard.serve(&mut self.window, self.ui.ui_mut());
        // no motion sensor while nothing is seen (battery)
        if let Some(platform) = self.window.platform() {
            platform.want_device_tilt(self.window.id(), false);
        }
    }

    /// True while the window draws: it can be seen and the app is not
    /// frozen. `env.visible` in markup.
    pub fn is_shown(&self) -> bool {
        self.life.shown()
    }

    /// What the window counted of its life (hidden turns, shows).
    pub fn life_stats(&self) -> LifeStats {
        self.life.stats
    }
}
