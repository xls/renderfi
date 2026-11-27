//! [`ToolHost`] when the `tools` feature is off: the same calls, and none
//! of them does anything. App code is the same with and without the tools,
//! and the profiler, the inspector, the layout editor and the inspection
//! protocol are not in the program at all.

use crate::Renderer;
use renderfi::Ui;
use rf_platform as pf;
use std::time::Duration;

/// A UI drawn over the app's ([`Renderer::draw_frame`]). Without the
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

/// The developer tools, left out of this build (rf-app's `tools` feature
/// is off). Each call does nothing and costs nothing.
#[derive(Debug, Default)]
pub struct ToolHost {
    _private: (),
}

impl ToolHost {
    /// No tools: this never fails.
    #[inline]
    pub fn new(_ui: &mut Ui) -> Result<ToolHost, renderfi::Error> {
        Ok(ToolHost::default())
    }

    #[inline]
    pub fn set_app_name(&mut self, _name: &str) {}

    #[inline]
    pub fn set_editing(&mut self, _ui: &mut Ui, _on: bool) {}

    /// Always false: there is no layout editor.
    #[inline]
    pub fn is_editing(&self) -> bool {
        false
    }

    #[inline]
    pub fn window(&self) -> Option<&pf::Window> {
        None
    }

    #[inline]
    pub fn inspector_window(&self) -> Option<&pf::Window> {
        None
    }

    /// The events as they are: no protocol client sends input.
    #[inline]
    pub fn events(&mut self, _window: &pf::Window, events: Vec<pf::Event>) -> Vec<pf::Event> {
        events
    }

    /// Always false: every event is the app's.
    #[inline]
    pub fn event(&mut self, _ui: &mut Ui, _event: &pf::Event) -> bool {
        false
    }

    #[inline]
    pub fn allow_inspection(&mut self, _allow: bool) {}

    /// Always false: no tool asks for a new frame.
    #[inline]
    pub fn frame(&mut self, _platform: &mut pf::Platform, _main: &Renderer, _ui: &mut Ui) -> bool {
        false
    }

    #[inline]
    pub fn timeout(&self, _ui: &Ui) -> Option<Duration> {
        None
    }

    /// The app's frame ([`Renderer::draw`]).
    #[inline]
    pub fn draw(&mut self, renderer: &mut Renderer, ui: &mut Ui, window: &mut pf::Window, pw: u32, ph: u32, scale: f32) -> Result<(), String> {
        renderer.draw(ui, window, pw, ph, scale)
    }
}
