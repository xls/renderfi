//! The frame rate overlay: `RF_SHOW_FPS=1` shows a small line in the top
//! right corner of every window that draws with [`Renderer`](crate::Renderer):
//! frames per second, the time between the last two frames, and (in a
//! window with a [`FrameClock`](crate::FrameClock)) the display's frames
//! that were missed and the latency from input to the screen.
//!
//! It is a UI of its own that is drawn last, after the app and its tools.
//! Its work is recorded on the profiler lane "fps overlay", never as the
//! app's. The numbers change when the app draws a frame anyway. The rate
//! is measured over the frames that come one after the other, never over
//! a time without frames, and only once they span [`RATE_SPAN`](crate::RATE_SPAN)
//! ([`frame_rate`](crate::frame_rate)).
//!
//! When nothing animates, renderfi draws nothing, and a frame rate would
//! stand still or show 0. So [`IDLE`] after the last frame the line says
//! `idle (no frames needed)`: an [`AppWindow`](crate::AppWindow) draws one
//! frame for that ([`wake_in`], [`idle_due`]), and then the app is idle.
//! Loops of their own see the new line with their next frame.

use crate::frame_clock::{FrameStats, frame_rate};
use renderfi::Ui;
use rf_platform as pf;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use rf_util::time::Instant;
use std::time::Duration;

/// True when `RF_SHOW_FPS` asks for the overlay.
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| rf_util::env::on("RF_SHOW_FPS"))
}

/// The overlay of one window.
pub struct FpsOverlay {
    pub ui: Ui,
    pub lane: Mutex<rf_trace::Lane>,
    text: renderfi::NodeId,
    /// The times of the last frames (one second of them at most).
    frames: VecDeque<Instant>,
    stats: Option<FrameStats>,
    shown: String,
    /// The next frame is drawn only to show [`IDLE_LINE`].
    refresh: bool,
}

/// After this long without a frame, the line says [`IDLE_LINE`].
pub const IDLE: Duration = Duration::from_millis(500);

/// The line while the app draws no frames.
pub const IDLE_LINE: &str = "idle (no frames needed)";

const MARKUP: &str = r##"<box style="flex-direction: column; align-items: flex-end; padding: 4; width: 100%; height: 100%">
  <box style="padding: 1 6; border-radius: 3; background-color: #000000c0">
    <text id="fps" style="color: #8dff7a; font-size: 11">-</text>
  </box>
</box>"##;

impl FpsOverlay {
    fn new(app: &Ui) -> Option<FpsOverlay> {
        let mut ui = rf_tool::own_ui(app);
        let root = ui.load_markup(MARKUP).ok()?;
        ui.set_root(root).ok()?;
        let text = ui.find("fps")?;
        Some(FpsOverlay { ui, lane: Mutex::new(rf_trace::Lane::new("fps overlay", rf_trace::LaneKind::Tool)), text, frames: VecDeque::new(), stats: None, shown: String::new(), refresh: false })
    }

    /// A frame is drawn now: count it and bring the line up to date.
    fn frame(&mut self, app: &Ui, now: Instant) {
        if self.ui.fonts().len() != app.fonts().len() {
            rf_tool::share_fonts(&mut self.ui, app);
        }
        let line = if std::mem::take(&mut self.refresh) {
            // (this frame is not counted: it only shows that frames stopped)
            self.frames.clear();
            IDLE_LINE.to_string()
        } else {
            // after a pause, the rate starts again: it is never measured
            // over the time without frames
            if self.frames.back().is_some_and(|t| now.duration_since(*t) >= IDLE) {
                self.frames.clear();
            }
            self.frames.push_back(now);
            while self.frames.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(1)) {
                self.frames.pop_front();
            }
            match line(&self.frames, self.stats) {
                // one frame after a pause: no rate yet; the idle line stays
                _ if self.frames.len() < 2 && self.shown == IDLE_LINE => IDLE_LINE.to_string(),
                l => l,
            }
        };
        if line != self.shown {
            let _ = self.ui.set(self.text, "text", line.as_str());
            self.shown = line;
        }
    }
}

/// The overlay's line for the frame times of the last second.
fn line(frames: &VecDeque<Instant>, stats: Option<FrameStats>) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let n = frames.len();
    match frame_rate(frames) {
        Some(fps) => {
            let _ = write!(out, "{fps:.0} fps");
        }
        None => out.push_str("- fps"),
    }
    if n >= 2 {
        let _ = write!(out, "  {:.1} ms", (frames[n - 1] - frames[n - 2]).as_secs_f64() * 1e3);
    }
    if let Some(s) = stats {
        if s.missed > 0 {
            let _ = write!(out, "  missed {}", s.missed);
        }
        if let Some(latency) = s.latency_shown.or(s.latency) {
            let _ = write!(out, "  input {:.1} ms", latency.as_secs_f64() * 1e3);
        }
    }
    out
}

thread_local! {
    /// The overlays of this thread's windows (windows are drawn on the UI thread).
    static OVERLAYS: RefCell<HashMap<pf::WindowId, FpsOverlay>> = RefCell::default();
}

/// The numbers of the window's frame clock, for its overlay.
pub fn note(window: pf::WindowId, stats: FrameStats) {
    if enabled() {
        OVERLAYS.with_borrow_mut(|all| {
            if let Some(o) = all.get_mut(&window) {
                o.stats = Some(stats);
            }
        });
    }
}

/// The overlay of `window` for the frame that is drawn now, taken out of
/// the table: give it back with [`put`] after the frame. `None`: the
/// overlay is off.
pub fn take(window: pf::WindowId, app: &Ui) -> Option<FpsOverlay> {
    if !enabled() {
        return None;
    }
    let mut overlay = OVERLAYS.with_borrow_mut(|all| all.remove(&window)).or_else(|| FpsOverlay::new(app))?;
    overlay.frame(app, Instant::now());
    Some(overlay)
}

pub fn put(window: pf::WindowId, overlay: FpsOverlay) {
    OVERLAYS.with_borrow_mut(|all| all.insert(window, overlay));
}

/// When the overlay of `window` is due to say [`IDLE_LINE`]: [`IDLE`]
/// after its last frame, unless it says so already. Add it to the loop's
/// timeout. `None`: the overlay is off, or nothing is due.
pub fn wake_in(window: pf::WindowId) -> Option<Duration> {
    if !enabled() {
        return None;
    }
    OVERLAYS.with_borrow(|all| {
        let o = all.get(&window)?;
        let last = *o.frames.back()?;
        (o.shown != IDLE_LINE).then(|| (last + IDLE).saturating_duration_since(Instant::now()))
    })
}

/// True when the window must draw one frame now, only so that its overlay
/// says [`IDLE_LINE`] (see [`wake_in`]).
pub fn idle_due(window: pf::WindowId) -> bool {
    if !enabled() {
        return false;
    }
    let due = wake_in(window).is_some_and(|d| d.is_zero());
    if due {
        OVERLAYS.with_borrow_mut(|all| all.get_mut(&window).iter_mut().for_each(|o| o.refresh = true));
    }
    due
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_shows_rate_frame_time_and_the_clocks_numbers() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let frames: VecDeque<Instant> = (0..61).map(|i| t0 + ms(10) * i).collect();
        assert_eq!(line(&frames, None), "100 fps  10.0 ms");
        assert_eq!(line(&VecDeque::from([t0]), None), "- fps");
        // two frames close together after a pause: no rate (it would say 3500 fps)
        assert_eq!(line(&VecDeque::from([t0, t0 + Duration::from_micros(285)]), None), "- fps  0.3 ms");
        assert_eq!(frame_rate(&VecDeque::from([t0, t0 + Duration::from_micros(285)])), None);
        let stats = FrameStats { missed: 3, latency: Some(ms(12)), latency_shown: Some(Duration::from_micros(14_500)), ..Default::default() };
        assert_eq!(line(&frames, Some(stats)), "100 fps  10.0 ms  missed 3  input 14.5 ms");
        assert_eq!(line(&frames, Some(FrameStats { latency: Some(ms(12)), ..Default::default() })), "100 fps  10.0 ms  input 12.0 ms");
    }

    #[test]
    fn the_overlay_is_a_small_ui_with_the_apps_fonts() {
        let app = Ui::with_threads(1);
        let mut o = FpsOverlay::new(&app).expect("the overlay's markup loads");
        let t0 = Instant::now();
        for i in 0..16 {
            o.frame(&app, t0 + Duration::from_millis(20) * i);
        }
        assert_eq!(o.shown, "50 fps  20.0 ms");
        let (list, _) = o.ui.prepare_frame(300.0, 200.0);
        assert!(!list.cmds.is_empty(), "it draws something");
    }

    #[test]
    fn without_frames_the_line_says_idle_and_the_rate_is_never_measured_over_idle_time() {
        let app = Ui::with_threads(1);
        let mut o = FpsOverlay::new(&app).unwrap();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        for i in 0..31 {
            o.frame(&app, t0 + ms(10) * i);
        }
        assert_eq!(o.shown, "100 fps  10.0 ms");
        // no frames for a while: the window draws one frame to say so
        o.refresh = true;
        o.frame(&app, t0 + ms(700));
        assert_eq!(o.shown, IDLE_LINE);
        assert!(o.frames.is_empty(), "that frame is not counted");
        // one frame (a click): still no rate
        o.frame(&app, t0 + ms(2000));
        assert_eq!(o.shown, IDLE_LINE);
        // an animation again: the rate of its frames only, not of the pause
        // (and no rate before its frames span a quarter second)
        o.frame(&app, t0 + ms(2020));
        assert_eq!(o.shown, "- fps  20.0 ms");
        for i in 2..=15 {
            o.frame(&app, t0 + ms(2000 + 20 * i));
        }
        assert_eq!(o.shown, "50 fps  20.0 ms");
        // a pause, then frames again: the pause is not in the rate
        for i in 0..=30 {
            o.frame(&app, t0 + ms(3000 + 10 * i));
        }
        assert_eq!(o.shown, "100 fps  10.0 ms");
    }
}
