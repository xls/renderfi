//! [`FrameClock`]: the frames of one window in step with its display.
//!
//! The window system says when the display takes a new frame and when
//! that frame will be on the screen (`rf_platform::FrameTime`). The clock
//! turns that into two calls around the drawing code of an event loop:
//!
//! ```no_run
//! # let mut platform = rf_platform::Platform::headless();
//! # let mut window = platform.create_window(&Default::default()).unwrap();
//! # let mut renderer = rf_app::Renderer::new(&window);
//! # let mut ui = renderfi::Ui::new();
//! let mut clock = rf_app::FrameClock::new();
//! loop {
//!     // sleep until an event: no timer while something animates
//!     for event in platform.wait_events(clock.timeout()) {
//!         if clock.event(window.id(), &event) {
//!             continue; // a frame event: the clock took it
//!         }
//!         // ... input for the UI ...
//!     }
//!     // all input is in: may the window draw now?
//!     if clock.begin(&mut window, &mut renderer, &mut ui) {
//!         let ((pw, ph), scale) = (window.physical_size(), window.scale());
//!         let drew = ui.needs_render(pw as f32 / scale, ph as f32 / scale);
//!         if drew {
//!             renderer.draw(&mut ui, &mut window, pw, ph, scale).unwrap();
//!         }
//!         clock.end(&mut window, &mut renderer, &ui, drew);
//!     }
//! #   break;
//! }
//! ```
//!
//! What this gives:
//!
//! - One frame per display frame, at any refresh rate (60 to 240 Hz and
//!   more). The first frame after a pause starts at once.
//! - The UI clock shows the time the frame will be on the screen
//!   (`Ui::set_present_time`), so motion is even.
//! - Input is read as late as it can be: events that come while a frame is
//!   on its way to the screen are all handled before the next frame is
//!   made, and that frame is made when the display asks for it.
//! - Nothing animates: no frame events, no timer, no wake-ups.
//! - Numbers for the profiler and the `RF_SHOW_FPS` overlay
//!   ([`FrameStats`]).
//!
//! [`AppWindow`](crate::AppWindow) has a clock inside; apps with their own
//! loop keep one per window.

use crate::Renderer;
use renderfi::Ui;
use rf_platform as pf;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// What the clock measured, for the profiler and the frame rate overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameStats {
    /// Frames drawn.
    pub frames: u64,
    /// Frames of the display that passed without a frame of the app while
    /// the UI animated (the app or the GPU was too slow for them).
    pub missed: u64,
    /// The display's frame interval, as the last frame time gave it.
    pub interval: Duration,
    /// From the first input of the last frame to the time the frame was
    /// (predicted to be) on the screen.
    pub latency: Option<Duration>,
    /// The same, to the time the display says the frame was shown (window
    /// systems that tell: Wayland).
    pub latency_shown: Option<Duration>,
    /// How far the display's own time of the last reported frame was from
    /// the predicted one, in seconds (positive: shown later).
    pub present_error: Option<f64>,
    /// What drives the frames; `None` before the first frame.
    pub source: Option<pf::FrameSource>,
}

/// A frame that was drawn and that the display has not reported yet.
struct Drawn {
    predicted: Instant,
    /// When the app was done with it (the present returned).
    done: Instant,
    input_at: Option<Instant>,
}

/// The frame clock of one window. See the module text.
#[derive(Default)]
pub struct FrameClock {
    /// The frame time in hand: the window may draw now.
    tick: Option<pf::FrameTime>,
    /// An `Event::Frame` is on its way.
    waiting: bool,
    /// The display does not pace the next frame (nothing was shown, or
    /// nothing paces this window): look again at this time.
    retry_at: Option<Instant>,
    /// The first input since the last drawn frame.
    input_at: Option<Instant>,
    /// When the frame in work was started.
    started: Option<Instant>,
    drawn: VecDeque<Drawn>,
    /// The display frame number of the last drawn frame, while the UI
    /// kept animating after it: a jump from it counts missed frames.
    animating_from: Option<u64>,
    stats: FrameStats,
}

impl FrameClock {
    pub fn new() -> FrameClock {
        FrameClock::default()
    }

    /// Give the clock every event of the loop. True for the frame events
    /// of `window` (`Event::Frame`, `Event::Presented`): the clock used
    /// it and the app has nothing to do with it. Input events of the
    /// window are noted for the latency numbers (and are not taken).
    pub fn event(&mut self, window: pf::WindowId, event: &pf::Event) -> bool {
        if event.window() != window {
            return false;
        }
        match event {
            pf::Event::Frame { time, .. } => {
                self.tick = Some(*time);
                self.waiting = false;
                true
            }
            pf::Event::Presented { time, .. } => {
                self.shown(*time);
                true
            }
            // the window draws at once (the platform's clock was set back)
            pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => {
                self.waiting = false;
                self.retry_at = None;
                false
            }
            pf::Event::PointerMoved { .. }
            | pf::Event::PointerButton { .. }
            | pf::Event::Wheel { .. }
            | pf::Event::ScrollPhase { .. }
            | pf::Event::Pinch { .. }
            | pf::Event::Key { .. }
            | pf::Event::Text { .. }
            | pf::Event::ImePreedit { .. } => {
                self.input_at.get_or_insert_with(Instant::now);
                false
            }
            _ => false,
        }
    }

    /// Call when all events of the loop turn are handled: may the window
    /// draw a frame now? True: the UI clock is set to the frame's time;
    /// update the UI, draw if the picture changed, and call
    /// [`FrameClock::end`]. False: a frame is still on its way to the
    /// screen (or the render thread is busy with one); the loop is woken
    /// when the display takes the next frame. Then nothing was updated:
    /// input that comes meanwhile is handled first.
    ///
    /// Frames that the render thread finished are shown here
    /// ([`Renderer::finish`]).
    pub fn begin(&mut self, window: &mut pf::Window, renderer: &mut Renderer, ui: &mut Ui) -> bool {
        renderer.finish(window);
        if renderer.busy() {
            return false; // (the render thread wakes the loop when it is free)
        }
        let now = Instant::now();
        if self.tick.is_none() {
            if self.waiting {
                return false;
            }
            self.retry_at = None;
            match window.request_frame() {
                Some(time) => self.tick = Some(time),
                None => {
                    self.waiting = true;
                    return false;
                }
            }
        }
        let Some(time) = self.tick else { return false };
        match time.source {
            // a test's clock is the whole truth
            pf::FrameSource::Virtual(at) => ui.set_time(at.as_secs_f64()),
            pf::FrameSource::Unpaced => {}
            pf::FrameSource::Display | pf::FrameSource::Timer => ui.set_present_time(time.present),
        }
        self.started = Some(now);
        true
    }

    /// After [`FrameClock::begin`] gave true: the frame is done. `drew`:
    /// it was drawn and shown. While the UI animates, the next frame is
    /// asked of the display here; otherwise nothing is asked and the loop
    /// sleeps until an event.
    pub fn end(&mut self, window: &mut pf::Window, renderer: &mut Renderer, ui: &Ui, drew: bool) {
        let Some(time) = self.tick.take() else { return };
        let now = Instant::now();
        let paced = !matches!(time.source, pf::FrameSource::Unpaced);
        if drew {
            self.note_drawn(time, now, paced);
            crate::fps::note(window.id(), self.stats);
        }
        // a frame that the render thread already finished (it runs in
        // step with the caller in tests) is shown now
        renderer.finish(window);
        let animating = ui.is_animating();
        self.animating_from = (animating && drew).then_some(time.seq);
        if !animating {
            return;
        }
        // The next frame. A frame is on its way to the screen: the
        // display's next frame event wakes the loop. Else nothing paces us
        // (nothing was shown, or the window has no display): a timer does.
        match (drew && paced).then(|| window.request_frame()) {
            Some(None) => self.waiting = true,
            _ => self.retry_at = Some(now + time.interval),
        }
    }

    /// How long the loop may sleep for this clock: `None` (until an
    /// event) except when a timer stands in for the display (see
    /// [`FrameClock::end`]). Add it to the loop's other timeouts.
    pub fn timeout(&self) -> Option<Duration> {
        self.retry_at.map(|at| at.saturating_duration_since(Instant::now()))
    }

    /// The numbers so far.
    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    /// A frame for `time` was drawn; the present returned at `now`.
    fn note_drawn(&mut self, time: pf::FrameTime, now: Instant, paced: bool) {
        let s = &mut self.stats;
        s.frames += 1;
        s.interval = time.interval;
        s.source = Some(time.source);
        // display frames that passed since the last frame of a running animation
        let missed = self.animating_from.map_or(0, |last| time.seq.saturating_sub(last + 1));
        if paced && missed > 0 {
            s.missed += missed;
            rf_trace::event!("frames missed", missed);
        }
        let input_at = self.input_at.take();
        s.latency = input_at.map(|at| time.present.saturating_duration_since(at));
        if self.drawn.len() == 8 {
            self.drawn.pop_front(); // the display reports nothing: keep the newest
        }
        self.drawn.push_back(Drawn { predicted: time.present, done: now, input_at });
        if rf_trace::enabled() {
            let ms = |d: Duration| d.as_secs_f64() * 1e3;
            rf_trace::counter!("frame interval ms", ms(time.interval));
            rf_trace::counter!("frames missed (total)", s.missed);
            if let Some(started) = self.started {
                // how long before its display frame the frame was done
                rf_trace::counter!("frame slack ms", ms(time.present.saturating_duration_since(now)));
                rf_trace::counter!("frame work ms", ms(now.saturating_duration_since(started)));
            }
            if let Some(latency) = s.latency {
                rf_trace::counter!("input latency ms", ms(latency));
            }
        }
    }

    /// The display says that a frame was on the screen at `time`.
    fn shown(&mut self, time: Instant) {
        // the newest frame that was done by then is the one shown; older
        // ones were replaced before they got to the screen
        let mut frame = None;
        while self.drawn.front().is_some_and(|d| d.done <= time) {
            frame = self.drawn.pop_front();
        }
        let Some(frame) = frame else { return };
        let error = if time >= frame.predicted { (time - frame.predicted).as_secs_f64() } else { -(frame.predicted - time).as_secs_f64() };
        self.stats.present_error = Some(error);
        self.stats.latency_shown = frame.input_at.map(|at| time.saturating_duration_since(at));
        rf_trace::counter!("present error ms", error * 1e3);
        if let Some(latency) = self.stats.latency_shown {
            rf_trace::counter!("input to screen ms", latency.as_secs_f64() * 1e3);
        }
    }
}
