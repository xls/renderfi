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
//! # In the profiler
//!
//! While the profiler records, each drawn frame is on the lane "frame
//! clock": a zone `frame` from the frame event to the present, and after
//! it a zone `to screen` from there to the predicted time on the screen
//! (or to the next frame's start, when that comes first), so a frame that
//! waits long for the display is easy to see. The
//! counters draw as graphs: `frame interval ms`, `frame work ms`, `frame
//! slack ms` (how long before its display frame the frame was done),
//! `input latency ms` (input to the predicted time), and where the window
//! system reports shown frames `present error ms` (shown minus predicted)
//! and `input to screen ms`. `frames missed` is an event with the count,
//! and `frames missed (total)` a counter.
//!
//! [`AppWindow`](crate::AppWindow) has a clock inside; apps with their own
//! loop keep one per window.
//!
//! # Add-ins
//!
//! The clock is where the UI's add-ins ([`crate::add_in`], the developer
//! tools) join a loop of the app's own, with no line for them:
//! [`FrameClock::event`] takes their events (the events of their own
//! windows, their shortcuts, keys while one of them has the keyboard),
//! [`FrameClock::begin`] gives them their turn, and
//! [`FrameClock::timeout`] wakes the loop for them.
//!
//! # A frame rate cap
//!
//! An animation asks for every frame the display has: 240 frames a
//! second on a 240 Hz display. [`FrameClock::set_max_fps`] (or
//! `RF_MAX_FPS=n` in the environment, or `AppOptions::max_animation_fps`)
//! caps that on every platform: frames that only an animation asks for
//! come at most `n` times a second, on a whole number of display frames.
//! Input does not wait: a frame after a pointer move, a key or a wheel
//! step starts at once, so a drag still gets every display frame. Without
//! a cap (the default) nothing changes.
//!
//! `RF_FRAME_CLOCK=off` turns the pacing off, for comparing and for
//! finding problems: a window then draws whenever its loop turns, and a
//! timer of 8 ms wakes the loop while something animates (the loop that
//! renderfi had before the frame clock). `RF_FRAME_CLOCK=timer` keeps the
//! clock but drives it with a timer at the refresh rate
//! (`rf_platform::Window::request_frame`).

use crate::Renderer;
use renderfi::Ui;
use rf_platform as pf;
use std::collections::VecDeque;
use rf_util::time::Instant;
use std::time::Duration;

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
    /// The window's count of frames after this one (`Window::frame_count`).
    frame: u64,
    predicted: Instant,
    input_at: Option<Instant>,
    /// It came right after another frame of a running animation.
    follows: bool,
}

/// A rate needs frames over at least this long: two frames that come
/// close together (a click after a pause) say nothing about the rate.
pub const RATE_SPAN: Duration = Duration::from_millis(250);

/// The frame rate of the frames drawn at these times (oldest first, the
/// last second at most), in frames per second: the frames between the
/// first and the last, over that time. `None` while they span less than
/// [`RATE_SPAN`]. The `RF_SHOW_FPS` overlay and
/// the showcase's line use it.
pub fn frame_rate(frames: &VecDeque<Instant>) -> Option<f64> {
    let (first, last) = (*frames.front()?, *frames.back()?);
    let span = last.saturating_duration_since(first);
    (span >= RATE_SPAN).then(|| (frames.len() - 1) as f64 / span.as_secs_f64())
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
    /// The time of the last drawn frame, while the UI kept animating
    /// after it: more than one interval to the next frame's time counts
    /// missed frames.
    animating_from: Option<Instant>,
    /// `RF_FRAME_CLOCK=off`: never ask the display.
    off: bool,
    /// When the display said the last frame was shown (`Event::Presented`).
    /// While it tells, missed frames are counted from its times.
    last_shown: Option<Instant>,
    /// The profiler lane "frame clock", once the profiler recorded a frame.
    lane: Option<rf_trace::Lane>,
    /// The last frame's present and its predicted time, for its zone.
    last_way: Option<(Instant, Instant)>,
    stats: FrameStats,
    /// When the UI's add-ins want their next turn.
    add_ins_wake: Option<Instant>,
    /// At most this many frames per second for animations (see the
    /// module text). `None`: every display frame.
    max_fps: Option<u32>,
    /// With a cap: an animation gets no frame before this time.
    not_before: Option<Instant>,
    /// The time the clock reads instead of the system's ([`FrameClock::set_time`]).
    time: Option<Instant>,
    /// The time on the screen of the last frame begun: the UI clock shows
    /// it until the clock gets there ([`FrameClock::ui_timeout`]).
    shown_at: Option<Instant>,
}

/// `RF_MAX_FPS=n`: the cap of every clock that is not given one.
fn env_max_fps() -> Option<u32> {
    static FPS: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *FPS.get_or_init(|| rf_util::env::number::<u32>("RF_MAX_FPS").filter(|n| (1..=1000).contains(n)))
}

/// With a cap of `max_fps`: how long after the start of a frame the next
/// frame of an animation may start, on a display with frames of
/// `interval` (`paced`: the display paces the frames). `None`: at the next
/// display frame, as without a cap.
///
/// A paced frame takes a whole number of display frames: the smallest
/// number that keeps the rate at or under the cap (a cap of 60 on 240 Hz:
/// every fourth frame; a cap of 120 on 144 Hz: every second one). The wait
/// ends half a display frame before that frame, so that a timer that is a
/// little late still wakes the loop in time for it.
fn cap_wait(max_fps: u32, interval: Duration, paced: bool) -> Option<Duration> {
    let period = Duration::from_secs_f64(1.0 / max_fps.max(1) as f64);
    if !paced || interval.is_zero() {
        return (period > interval).then_some(period);
    }
    // (a little slack: a cap of 60 on a display of 59.94 Hz is no cap)
    let frames = (period.as_secs_f64() / interval.as_secs_f64() - 0.1).ceil();
    (frames >= 2.0).then(|| interval.mul_f64(frames - 0.5))
}

/// The timer of a clock that is off, while something animates.
const UNPACED_FRAME: Duration = Duration::from_millis(8);

/// The longest wait [`FrameClock::ui_timeout`] gives: one year. A UI wait
/// that is longer, or infinite, counts as this. It is short enough to add
/// to an `Instant` without an overflow.
const LONGEST_WAIT: Duration = Duration::from_secs(365 * 24 * 3600);

impl FrameClock {
    /// A clock for one window. `RF_FRAME_CLOCK=off` gives one that is
    /// [`FrameClock::unpaced`].
    pub fn new() -> FrameClock {
        static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let off = *OFF.get_or_init(|| rf_util::env::choice("RF_FRAME_CLOCK") == Some("off"));
        FrameClock { off, max_fps: env_max_fps(), ..FrameClock::default() }
    }

    /// At most `fps` frames per second while only an animation asks for
    /// frames (see the module text); `None`: every display frame. A new
    /// clock has the cap of `RF_MAX_FPS`, else none.
    pub fn set_max_fps(&mut self, fps: Option<u32>) {
        self.max_fps = fps.filter(|n| *n > 0);
        if self.max_fps.is_none() {
            self.not_before = None;
        }
    }

    /// The cap ([`FrameClock::set_max_fps`]).
    pub fn max_fps(&self) -> Option<u32> {
        self.max_fps
    }

    /// Tests: the clock reads `at` as the time now, instead of the
    /// system's clock (the cap, the timers, the frame times it notes);
    /// `None`: the system's clock again. A test that moves it on runs the
    /// same on a fast machine and on a slow one.
    pub fn set_time(&mut self, at: Option<Instant>) {
        self.time = at;
    }

    fn now(&self) -> Instant {
        self.time.unwrap_or_else(Instant::now)
    }

    /// A clock that never asks the display: every [`FrameClock::begin`]
    /// says "draw now", and a timer of 8 ms stands in while the UI
    /// animates. The numbers ([`FrameStats`]) are still kept, so the two
    /// ways can be compared.
    pub fn unpaced() -> FrameClock {
        FrameClock { off: true, max_fps: env_max_fps(), ..FrameClock::default() }
    }

    /// Give the clock every event of the loop. True for the frame events
    /// of `window` (`Event::Frame`, `Event::Presented`) and for the events
    /// that the UI's add-ins take (see the module text): the app has
    /// nothing to do with it. Input events of the window are noted for
    /// the latency numbers.
    pub fn event(&mut self, window: pf::WindowId, event: &pf::Event) -> bool {
        if crate::add_in::claim(Some(window), event) {
            let now = self.now();
            self.input_at.get_or_insert(now);
            return true;
        }
        if event.window() != window {
            return false;
        }
        match event {
            pf::Event::Frame { time, .. } => {
                self.tick = Some(*time);
                self.waiting = false;
                true
            }
            pf::Event::Presented { time, frame, .. } => {
                self.shown(*time, *frame);
                true
            }
            // the window draws at once (the platform's clock was set back)
            pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => {
                self.waiting = false;
                self.retry_at = None;
                self.not_before = None;
                false
            }
            // (Pointer: touch and pen, every phase)
            pf::Event::PointerMoved { .. }
            | pf::Event::PointerButton { .. }
            | pf::Event::Pointer { .. }
            | pf::Event::Wheel { .. }
            | pf::Event::ScrollPhase { .. }
            | pf::Event::Pinch { .. }
            | pf::Event::Key { .. }
            | pf::Event::Text { .. }
            | pf::Event::Autofill { .. }
            | pf::Event::ImePreedit { .. }
            | pf::Event::ImeFinish { .. } => {
                let now = self.now();
                self.input_at.get_or_insert(now);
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
    /// ([`Renderer::finish`]), and the UI's add-ins get their turn, before
    /// the display is asked (their own windows draw whatever it says).
    pub fn begin(&mut self, window: &mut pf::Window, renderer: &mut Renderer, ui: &mut Ui) -> bool {
        renderer.finish(window);
        self.add_ins_wake = crate::add_in::frame(ui, window, renderer);
        if renderer.busy() {
            return false; // (the render thread wakes the loop when it is free)
        }
        let now = self.now();
        if self.tick.is_none() {
            if self.waiting {
                return false;
            }
            // the cap: an animation waits for its time (the timer of
            // `timeout` wakes the loop then); input does not wait
            if let Some(at) = self.not_before.filter(|at| now < *at && self.input_at.is_none()) {
                self.retry_at = Some(at);
                return false;
            }
            self.not_before = None;
            self.retry_at = None;
            let asked = if self.off { Some(pf::FrameTime { interval: UNPACED_FRAME, ..pf::FrameTime::unpaced() }) } else { window.request_frame() };
            match asked {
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
        // (a test's virtual frame times compare with the time now only
        // when the test gives the clock its time too: `set_time`)
        let comparable = match time.source {
            pf::FrameSource::Unpaced => false,
            pf::FrameSource::Virtual(_) => self.time.is_some(),
            pf::FrameSource::Display | pf::FrameSource::Timer => true,
        };
        self.shown_at = comparable.then_some(time.present);
        self.started = Some(now);
        true
    }

    /// After [`FrameClock::begin`] gave true: the frame is done. `drew`:
    /// it was drawn and shown. While the UI animates, the next display
    /// frame is asked for here, right after the frame (the request comes
    /// first: never from a timer). A UI whose next frame is due within one
    /// display frame (`Ui::next_frame_in`: an animated image, a scroll
    /// snap) counts as animating. Otherwise nothing is asked and the loop
    /// sleeps until an event or [`FrameClock::timeout`].
    pub fn end(&mut self, window: &mut pf::Window, renderer: &mut Renderer, ui: &Ui, drew: bool) {
        let Some(time) = self.tick.take() else { return };
        let now = self.now();
        let paced = !matches!(time.source, pf::FrameSource::Unpaced);
        if drew {
            self.note_drawn(time, now, paced, window.frame_count());
            crate::fps::note(window.id(), self.stats);
        }
        // a frame that the render thread already finished (it runs in
        // step with the caller in tests) is shown now
        renderer.finish(window);
        // (new pictures the renderer left for later come in the next frames)
        // (and the numbers of the glass of a frame on the GPU: the loop
        // turns until they are in, and draws only if they change the picture)
        let animating = ui.is_animating() || within_a_frame(ui.next_frame_in(), time.interval) || renderer.images_waiting() || renderer.glass_pending();
        self.animating_from = (animating && drew).then_some(time.present);
        if !animating {
            return;
        }
        // With a cap, the next frame of the animation is not asked of the
        // display now: a timer wakes the loop when it may start. (Not
        // with a test's clock: its frames are the test's.)
        let capped = self.max_fps.filter(|_| !matches!(time.source, pf::FrameSource::Virtual(_))).and_then(|fps| cap_wait(fps, time.interval, paced && drew));
        if let Some(at) = capped.map(|wait| self.started.unwrap_or(now) + wait).filter(|at| *at > now) {
            self.not_before = Some(at);
            self.retry_at = Some(at);
            // (the display frames in between are left out, not missed)
            self.animating_from = None;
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

    /// An input event happened at `at` (earlier than now: it waited in a
    /// queue). The latency numbers count from the first input since the
    /// last frame. [`FrameClock::event`] notes the window's input events
    /// with the time it sees them; call this first when the true time is
    /// known.
    pub fn note_input(&mut self, at: Instant) {
        self.input_at = Some(self.input_at.map_or(at, |old| old.min(at)));
    }

    /// How long the loop may sleep for this clock: `None` (until an
    /// event) except when a timer stands in for the display (see
    /// [`FrameClock::end`]) or the UI's add-ins want a turn. Add it to the
    /// loop's other timeouts.
    pub fn timeout(&self) -> Option<Duration> {
        let now = self.now();
        [self.retry_at, self.add_ins_wake].into_iter().flatten().min().map(|at| at.saturating_duration_since(now))
    }

    /// A timeout of the UI (`Ui::next_frame_in`, in seconds) as a timeout
    /// of the loop. While the display paces the frames, a frame that is
    /// due within one display frame needs no timer: [`FrameClock::end`]
    /// asked for the next display frame, and its frame event wakes the
    /// loop in time. (A timer for it would be one more wake-up, out of
    /// step with the display.)
    ///
    /// The UI clock shows the time the last frame is on the screen, which
    /// is a little ahead of the time now, and stands still until the time
    /// gets there. A wait of the UI counts from that time: a timer due
    /// just after the frame's time ends the sleep after it, not at once
    /// and again and again (a loop that turned every few microseconds,
    /// with an update each time, until the time caught up).
    pub fn ui_timeout(&self, next_frame_in: Option<f64>) -> Option<Duration> {
        // a wait of "never" (infinite, or too long for a Duration) is the longest wait
        let wait = Duration::try_from_secs_f64(next_frame_in?.max(0.0)).unwrap_or(LONGEST_WAIT).min(LONGEST_WAIT);
        let paced = self.waiting && !self.off;
        let interval = if self.stats.interval.is_zero() { Duration::from_micros(16_667) } else { self.stats.interval };
        // how far the UI clock is ahead of the time now (at most a second,
        // as the UI clock takes it: `Ui::set_present_time`)
        let ahead = self.shown_at.map_or(Duration::ZERO, |at| at.saturating_duration_since(self.now()).min(Duration::from_secs(1)));
        (!(paced && wait <= interval)).then_some(wait.saturating_add(ahead).min(LONGEST_WAIT))
    }

    /// The numbers so far.
    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    /// A frame for `time` was drawn; the present returned at `now`.
    fn note_drawn(&mut self, time: pf::FrameTime, now: Instant, paced: bool, frame: u64) {
        let s = &mut self.stats;
        s.frames += 1;
        s.interval = time.interval;
        s.source = Some(time.source);
        // Display frames that passed since the last frame of a running
        // animation. (By the frame times, not by `seq`: the display's
        // count can start anywhere, and it starts with its first report.)
        // A display that reports its frames is counted there (`shown`):
        // its times are exact, the predicted ones are not.
        let follows = self.animating_from.is_some();
        if paced && self.last_shown.is_none() {
            let missed = self.animating_from.map_or(0, |last| frames_between(last, time.present, time.interval));
            Self::count_missed(s, missed);
        }
        let input_at = self.input_at.take();
        s.latency = input_at.map(|at| time.present.saturating_duration_since(at));
        if self.drawn.len() == 8 {
            self.drawn.pop_front(); // the display reports nothing: keep the newest
        }
        self.drawn.push_back(Drawn { frame, predicted: time.present, input_at, follows });
        if rf_trace::enabled() {
            // the frame on its lane: its work, then its way to the screen
            let lane = self.lane.get_or_insert_with(|| rf_trace::Lane::new("frame clock", rf_trace::LaneKind::Tool));
            let (trace_now, started) = (rf_trace::now_ns(), self.started.unwrap_or(now));
            let at = |t: Instant| if t >= now { trace_now + (t - now).as_nanos() as u64 } else { trace_now.saturating_sub((now - t).as_nanos() as u64) };
            // (the way of the frame before ends where this frame starts:
            // zones of a lane do not overlap)
            if let Some((done, predicted)) = self.last_way.take().filter(|(done, _)| *done < started) {
                lane.zone(rf_trace::site!("to screen"), at(done), at(predicted.min(started)), 0);
            }
            lane.zone(rf_trace::site!("frame"), at(started), trace_now, 0);
            self.last_way = Some((now, time.present));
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

    fn count_missed(stats: &mut FrameStats, missed: u64) {
        if missed > 0 {
            stats.missed += missed;
            rf_trace::event!("frames missed", missed);
        }
    }

    /// The display says that frame number `frame` of the window is on the
    /// screen at `time`.
    fn shown(&mut self, time: Instant, frame: u64) {
        // (older frames were replaced before they got to the screen)
        while self.drawn.front().is_some_and(|d| d.frame < frame) {
            self.drawn.pop_front();
        }
        let Some(frame) = self.drawn.pop_front_if(|d| d.frame == frame) else { return };
        if let Some(last) = self.last_shown.filter(|_| frame.follows) {
            let missed = frames_between(last, time, self.stats.interval);
            Self::count_missed(&mut self.stats, missed);
        }
        self.last_shown = Some(time);
        let error = if time >= frame.predicted { (time - frame.predicted).as_secs_f64() } else { -(frame.predicted - time).as_secs_f64() };
        self.stats.present_error = Some(error);
        self.stats.latency_shown = frame.input_at.map(|at| time.saturating_duration_since(at));
        rf_trace::counter!("present error ms", error * 1e3);
        if let Some(latency) = self.stats.latency_shown {
            rf_trace::counter!("input to screen ms", latency.as_secs_f64() * 1e3);
        }
    }
}

/// True when a frame that is due in `next` seconds (`Ui::next_frame_in`)
/// is due within the display frame of `interval`: the next display frame
/// is in time for it.
fn within_a_frame(next: Option<f64>, interval: Duration) -> bool {
    next.is_some_and(|s| s <= interval.as_secs_f64())
}

/// How many frames of the display lie between two frames of the app that
/// were (or will be) on the screen at `a` and at `b`: 0 for neighbours.
fn frames_between(a: Instant, b: Instant, interval: Duration) -> u64 {
    let apart = b.saturating_duration_since(a).as_secs_f64() / interval.as_secs_f64().max(1e-6);
    (apart.round() as u64).saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_touch_is_input() {
        let window = pf::WindowId(1);
        for phase in [pf::PointerPhase::Down, pf::PointerPhase::Moved, pf::PointerPhase::Up, pf::PointerPhase::Cancelled] {
            let mut clock = FrameClock::new();
            let touch = pf::Event::Pointer { window, x: 1.0, y: 1.0, phase, kind: pf::PointerKind::Touch, id: 1, button: pf::MouseButton::Left, mods: pf::Modifiers::default() };
            clock.event(window, &touch);
            assert!(clock.input_at.is_some(), "{phase:?}");
        }
    }

    #[test]
    fn a_cap_takes_whole_display_frames() {
        let hz = |n: f64| Duration::from_secs_f64(1.0 / n);
        let frames = |fps: u32, display: f64| cap_wait(fps, hz(display), true).map(|w| w.as_secs_f64() / hz(display).as_secs_f64());
        let near = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() < 1e-6);
        // 60 on 240 Hz: every fourth frame (the wait ends half a frame early)
        assert!(near(frames(60, 240.0), 3.5));
        assert!(near(frames(120, 240.0), 1.5));
        // never over the cap: 120 on 144 Hz is every second frame
        assert!(near(frames(120, 144.0), 1.5));
        assert!(near(frames(30, 60.0), 1.5));
        // a cap at or over the display's rate is no cap
        assert_eq!(frames(60, 60.0), None);
        assert_eq!(frames(60, 59.94), None);
        assert_eq!(frames(240, 60.0), None);
        // no display: the cap's own period, when it is longer than the timer's
        assert_eq!(cap_wait(60, UNPACED_FRAME, false), Some(Duration::from_secs_f64(1.0 / 60.0)));
        assert_eq!(cap_wait(240, UNPACED_FRAME, false), None);
    }
}
