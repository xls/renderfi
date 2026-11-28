//! The developer tools when the `tools` feature is off: [`install`] and
//! the other calls are there, and none of them does anything. App code is
//! the same with and without the tools, and the profiler, the inspector,
//! the layout editor and the inspection protocol are not in the program
//! at all. (`with_profiler`, `with_inspector` and the tools' types need
//! the feature.) Add-ins of other kinds work as always.

use renderfi::Ui;

/// A UI drawn over the app's ([`crate::Renderer::draw_frame`]). Without the
/// `tools` feature nothing makes one; it has the fields of
/// `rf_tool::OverlayFrame` so the drawing code is the same.
pub struct OverlayFrame<'a> {
    pub ui: &'a mut Ui,
    pub lane: std::sync::MutexGuard<'a, rf_trace::Lane>,
}

/// The frame rate line (`RF_SHOW_FPS`) is a developer tool too: without
/// the `tools` feature there is none.
pub(crate) mod fps {
    use crate::frame_clock::FrameStats;
    use renderfi::Ui;
    use rf_platform as pf;

    pub struct FpsOverlay {
        pub ui: Ui,
        pub lane: std::sync::Mutex<rf_trace::Lane>,
    }

    #[inline]
    pub fn note(_window: pf::WindowId, _stats: FrameStats) {}

    #[inline]
    pub fn take(_window: pf::WindowId, _app: &Ui) -> Option<FpsOverlay> {
        None
    }

    #[inline]
    pub fn put(_window: pf::WindowId, _overlay: FpsOverlay) {}

    /// No overlay: nothing is ever due.
    #[inline]
    pub fn wake_in(_window: pf::WindowId) -> Option<std::time::Duration> {
        None
    }

    /// No overlay: no frame is drawn for it.
    #[inline]
    pub fn idle_due(_window: pf::WindowId) -> bool {
        false
    }
}

/// Which developer tools [`install_with`] would put in. Without the
/// `tools` feature there are none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tools {
    pub profiler: bool,
    pub inspector: bool,
    pub editor: bool,
    pub protocol: Protocol,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools { profiler: true, inspector: true, editor: true, protocol: Protocol::LocalOnly }
    }
}

/// When the socket of the inspection protocol would open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Protocol {
    Off,
    #[default]
    LocalOnly,
    LocalOnlyInRelease,
}

/// No tools in this build: does nothing.
#[inline]
pub fn install(_ui: &mut Ui) {}

/// No tools in this build: does nothing.
#[inline]
pub fn install_with(_ui: &mut Ui, _tools: Tools) {}

#[inline]
pub fn set_app_name(_ui: &mut Ui, _name: &str) {}

#[inline]
pub fn set_editing(_ui: &mut Ui, _on: bool) {}

/// Always false: there is no layout editor.
#[inline]
pub fn is_editing(_ui: &mut Ui) -> bool {
    false
}

#[doc(hidden)]
#[inline]
pub fn set_env_for_tests(_asks: Option<bool>) {}

/// No tools: nothing comes in by itself.
#[inline]
pub(crate) fn auto_install(_ui: &mut Ui) {}
