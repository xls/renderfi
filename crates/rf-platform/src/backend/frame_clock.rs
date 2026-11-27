//! The frame clock of one window: when the app may draw its next frame,
//! and when that frame will be on the screen. No OS code: every backend
//! feeds it what its window system tells (a frame callback, a vertical
//! blank count, a waitable object, or a plain timer), and tests feed it a
//! virtual time.
//!
//! The rules:
//!
//! - The app asks for a frame ([`DisplayClock::request`]). While no frame
//!   of the window is on its way to the screen, the answer comes at once:
//!   the first frame after a pause never waits.
//! - After the app showed a frame ([`DisplayClock::presented`]), the next
//!   request waits for the display ([`DisplayClock::display_frame`]): one
//!   frame per display frame.
//! - Nothing is asked: nothing happens. An idle window has no timer.
//! - A display that was late (or an app that was slow) gives one frame
//!   event, for the next display frame. Lost frames are never made up for
//!   with a burst.
//! - The time of the frame ([`FrameTime::present`]) is the display frame
//!   the picture will be in, not "now". Animations that read it move by
//!   the same amount in every frame, at any refresh rate.

use std::time::{Duration, Instant};

use crate::{FrameSource, FrameTime};

/// The frame interval when the display's refresh rate is not known.
pub const DEFAULT_FRAME_INTERVAL: Duration = Duration::from_micros(16_667);

/// A display that says nothing for this long after a frame (a hidden
/// window gets no frame callbacks) still gives a frame event: animations
/// of a hidden window go on slowly, and a window system that never
/// answers cannot stop the app.
pub const STALLED: Duration = Duration::from_millis(250);

/// The frame interval of a screen with `hz` frames per second. Values
/// that cannot be right (0 and 1 mean "default" on Windows) give 60 Hz.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn frame_interval(hz: u32) -> Duration {
    if (24..=1000).contains(&hz) { Duration::from_nanos(1_000_000_000 / hz as u64) } else { DEFAULT_FRAME_INTERVAL }
}

/// The clock of one window. See the module text.
#[derive(Clone, Copy, Debug)]
pub struct DisplayClock {
    interval: Duration,
    source: FrameSource,
    /// A display frame we know: its time and its number. Later display
    /// frames are whole intervals after it.
    phase: Option<(Instant, u64)>,
    /// The display has no fixed interval (variable refresh): a frame is
    /// shown `lead` after it was started.
    variable: bool,
    /// From the start of a frame to the screen, on a variable display.
    lead: Duration,
    /// The app waits for a frame event.
    requested: bool,
    /// A frame was shown at this time, and the display has not started a
    /// new frame since.
    in_flight: Option<Instant>,
    /// The number of the last frame time handed out.
    seq: u64,
}

impl DisplayClock {
    /// A clock that the display drives (`FrameSource::Display`), a timer
    /// (`FrameSource::Timer`) or a test (`FrameSource::Virtual`).
    pub fn new(interval: Duration, source: FrameSource) -> DisplayClock {
        DisplayClock { interval: sane(interval), source, phase: None, variable: false, lead: sane(interval) / 2, requested: false, in_flight: None, seq: 0 }
    }

    pub fn interval(&self) -> Duration {
        self.interval
    }

    pub fn source(&self) -> FrameSource {
        self.source
    }

    /// The display's refresh rate changed (the window moved to another
    /// screen), or what drives the clock did.
    pub fn set_source(&mut self, interval: Duration, source: FrameSource) {
        if sane(interval) != self.interval {
            self.interval = sane(interval);
            self.phase = None;
        }
        self.source = source;
    }

    /// True while the app waits for a frame event.
    #[cfg(test)]
    pub fn is_requested(&self) -> bool {
        self.requested
    }

    /// The app wants to draw. `Some`: draw now, for this time. `None`: a
    /// frame is on its way to the screen; the frame event comes with the
    /// display's next frame ([`DisplayClock::display_frame`],
    /// [`DisplayClock::poll`]).
    pub fn request(&mut self, now: Instant) -> Option<FrameTime> {
        if let Some(shown) = self.in_flight
            && self.is_timed()
            && now >= self.frame_after(shown)
        {
            self.in_flight = None; // the timer's frame has passed
        }
        if self.in_flight.is_none() {
            self.requested = false;
            return Some(self.predict(now));
        }
        self.requested = true;
        None
    }

    /// The app showed a frame at `now`.
    pub fn presented(&mut self, now: Instant) {
        self.in_flight = Some(now);
    }

    /// The window must show a new frame as soon as it can (it has a new
    /// size, or it was uncovered): the next request does not wait.
    pub fn reset(&mut self) {
        self.in_flight = None;
    }

    /// The display started a new frame: the app may draw again. Gives the
    /// frame event when the app waits for one.
    pub fn display_frame(&mut self, now: Instant) -> Option<FrameTime> {
        self.in_flight = None;
        if !self.requested {
            return None;
        }
        self.requested = false;
        Some(self.predict(now))
    }

    /// What the display said about a frame: when it was (or will be) on
    /// the screen, the display's interval (`None` or zero: not fixed) and
    /// the display's frame number, when it counts.
    pub fn feedback(&mut self, shown: Instant, interval: Option<Duration>, seq: Option<u64>) {
        match interval.filter(|i| !i.is_zero()) {
            Some(i) => (self.interval, self.variable) = (sane(i), false),
            None => self.variable = true,
        }
        let seq = seq.unwrap_or_else(|| match self.phase {
            Some((t0, s0)) => s0 + intervals(shown.saturating_duration_since(t0), self.interval).max(1),
            None => self.seq.max(1),
        });
        self.phase = Some((shown, seq));
    }

    /// A frame that was started at `started` was shown at `shown`: how
    /// long a frame takes to reach the screen, for variable refresh.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn measured_lead(&mut self, started: Instant, shown: Instant) {
        let lead = shown.saturating_duration_since(started).min(self.interval * 4);
        // a moving average: follows the display, not one late frame
        self.lead = (self.lead * 3 + lead) / 4;
    }

    /// When to call [`DisplayClock::poll`]: the app waits for a frame, and
    /// a timer drives the clock (or stands in for a display that says
    /// nothing). `None`: no timer is needed.
    pub fn deadline(&self) -> Option<Instant> {
        let shown = self.in_flight.filter(|_| self.requested)?;
        Some(if self.is_timed() { self.frame_after(shown) } else { shown + STALLED.max(self.interval * 2) })
    }

    /// Call when [`DisplayClock::deadline`] has passed (calling it earlier
    /// does nothing): gives the frame event that is due.
    pub fn poll(&mut self, now: Instant) -> Option<FrameTime> {
        if self.deadline().is_some_and(|d| now >= d) { self.display_frame(now) } else { None }
    }

    /// A timer (or a test's virtual time) drives the clock.
    fn is_timed(&self) -> bool {
        !matches!(self.source, FrameSource::Display)
    }

    /// The first display frame after `t`.
    fn frame_after(&self, t: Instant) -> Instant {
        match self.phase {
            Some((t0, _)) if !self.variable && t >= t0 => t0 + self.interval * (intervals_floor(t - t0, self.interval) + 1) as u32,
            _ => t + self.interval,
        }
    }

    /// The time of a frame that is started at `now`.
    fn predict(&mut self, now: Instant) -> FrameTime {
        let i = self.interval;
        let (present, seq) = match self.phase {
            // A fixed display: the next frame of the display that a frame
            // started now can still be in. A frame started just before a
            // display frame is too late for it.
            Some((t0, s0)) if !self.variable && now >= t0 => {
                let n = intervals_floor(now + i / 8 - t0, i) + 1;
                (t0 + i * n.min(u32::MAX as u64) as u32, s0 + n)
            }
            Some((t0, s0)) if !self.variable => (t0, s0),
            // no known display frame: one interval from now is the best guess
            _ if !self.variable => (now + i, self.seq + 1),
            _ => (now + self.lead, self.seq + 1),
        };
        self.seq = seq;
        let source = match self.source {
            // the caller fills in the virtual time (it knows the start)
            FrameSource::Virtual(_) => FrameSource::Virtual(Duration::ZERO),
            s => s,
        };
        FrameTime { present, interval: i, seq, source }
    }
}

/// An interval a display can have: 1 ms to 1 s.
fn sane(interval: Duration) -> Duration {
    if (Duration::from_millis(1)..=Duration::from_secs(1)).contains(&interval) { interval } else { DEFAULT_FRAME_INTERVAL }
}

/// How many whole intervals fit in `d`.
fn intervals_floor(d: Duration, interval: Duration) -> u64 {
    (d.as_nanos() / interval.as_nanos().max(1)) as u64
}

/// `d` in intervals, rounded.
fn intervals(d: Duration, interval: Duration) -> u64 {
    let i = interval.as_nanos().max(1);
    ((d.as_nanos() + i / 2) / i) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    const I: Duration = Duration::from_millis(10);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn intervals_of_refresh_rates() {
        assert_eq!(frame_interval(60), Duration::from_nanos(16_666_666));
        assert_eq!(frame_interval(144), Duration::from_nanos(6_944_444));
        assert_eq!(frame_interval(240), Duration::from_nanos(4_166_666));
        assert_eq!(frame_interval(0), DEFAULT_FRAME_INTERVAL);
        assert_eq!(frame_interval(1), DEFAULT_FRAME_INTERVAL);
        assert_eq!(frame_interval(100_000), DEFAULT_FRAME_INTERVAL);
    }

    #[test]
    fn the_first_frame_never_waits_and_later_ones_wait_for_the_display() {
        let t0 = Instant::now();
        let mut c = DisplayClock::new(I, FrameSource::Display);
        // idle: no timer, nothing asked
        assert_eq!(c.deadline(), None);
        assert!(c.display_frame(t0).is_none(), "nothing was asked: no frame event");
        // the first request is answered at once; so is a second one when no frame was shown
        let first = c.request(t0).expect("at once");
        assert_eq!((first.present, first.interval), (t0 + I, I));
        assert!(c.request(t0 + ms(1)).is_some());
        // a frame was shown: the next request waits for the display
        c.presented(t0 + ms(2));
        assert!(c.request(t0 + ms(3)).is_none());
        assert!(c.is_requested());
        let next = c.display_frame(t0 + ms(10)).expect("the display's frame");
        assert_eq!(next.present, t0 + ms(20));
        // one event per request
        assert!(c.display_frame(t0 + ms(20)).is_none());
        // the display's frame came before the request: no waiting
        c.presented(t0 + ms(21));
        assert!(c.display_frame(t0 + ms(30)).is_none());
        assert!(c.request(t0 + ms(31)).is_some());
        // a window with a new size draws at once
        c.presented(t0 + ms(32));
        c.reset();
        assert!(c.request(t0 + ms(33)).is_some());
    }

    #[test]
    fn frame_times_are_display_frames() {
        let t0 = Instant::now();
        let mut c = DisplayClock::new(I, FrameSource::Display);
        c.feedback(t0, Some(I), Some(100));
        // any start inside a display frame gives the next display frame
        for start in [0, 1, 5, 8] {
            let f = c.request(t0 + ms(start)).unwrap();
            assert_eq!((f.present, f.seq), (t0 + ms(10), 101), "started at {start} ms");
        }
        // too late for the next one (less than an eighth of the interval left)
        let f = c.request(t0 + Duration::from_micros(9_500)).unwrap();
        assert_eq!((f.present, f.seq), (t0 + ms(20), 102));
        // the display's own interval and count are used
        c.feedback(t0 + ms(40), Some(ms(5)), Some(104));
        let f = c.request(t0 + ms(41)).unwrap();
        assert_eq!((f.present, f.interval, f.seq), (t0 + ms(45), ms(5), 105));
    }

    #[test]
    fn a_late_display_gives_one_frame_not_a_burst() {
        let t0 = Instant::now();
        let mut c = DisplayClock::new(I, FrameSource::Display);
        c.feedback(t0, Some(I), Some(0));
        c.presented(t0 + ms(1));
        assert!(c.request(t0 + ms(2)).is_none());
        // five display frames pass before the app runs again
        let f = c.display_frame(t0 + ms(52)).expect("one frame");
        assert_eq!((f.present, f.seq), (t0 + ms(60), 6), "the next display frame, five were lost");
        assert!(c.display_frame(t0 + ms(53)).is_none(), "no second frame for the lost ones");
        assert!(!c.is_requested());
    }

    #[test]
    fn a_timer_stands_in_for_the_display() {
        let t0 = Instant::now();
        let mut c = DisplayClock::new(I, FrameSource::Timer);
        assert!(c.request(t0).is_some());
        c.presented(t0);
        assert_eq!(c.deadline(), None, "nothing asked: no timer");
        assert!(c.request(t0 + ms(4)).is_none());
        assert_eq!(c.deadline(), Some(t0 + I));
        assert!(c.poll(t0 + ms(9)).is_none());
        let f = c.poll(t0 + ms(10)).expect("the timer's frame");
        assert_eq!((f.source, f.present), (FrameSource::Timer, t0 + ms(20)));
        assert_eq!(c.deadline(), None);
        // an app that asks late does not wait a second time
        c.presented(t0 + ms(11));
        assert!(c.request(t0 + ms(25)).is_some());
        // with a known display frame, the timer is in step with the display
        c.feedback(t0 + ms(3), Some(I), None);
        c.presented(t0 + ms(26));
        assert!(c.request(t0 + ms(27)).is_none());
        assert_eq!(c.deadline(), Some(t0 + ms(33)));
    }

    #[test]
    fn a_silent_display_still_gives_slow_frames() {
        let t0 = Instant::now();
        let mut c = DisplayClock::new(I, FrameSource::Display);
        c.presented(t0);
        assert!(c.request(t0).is_none());
        // a hidden window: no frame from the display
        assert_eq!(c.deadline(), Some(t0 + STALLED));
        assert!(c.poll(t0 + ms(100)).is_none());
        assert!(c.poll(t0 + STALLED).is_some());
    }

    #[test]
    fn variable_refresh_uses_the_measured_lead() {
        let t0 = Instant::now();
        let mut c = DisplayClock::new(I, FrameSource::Display);
        c.feedback(t0, None, None);
        for _ in 0..16 {
            c.measured_lead(t0, t0 + ms(3));
        }
        let f = c.request(t0 + ms(100)).unwrap();
        let lead = f.present - (t0 + ms(100));
        assert!(lead >= ms(3) && lead < Duration::from_micros(3_100), "{lead:?}");
        // a fixed interval again: display frames again
        c.feedback(t0 + ms(200), Some(I), None);
        assert_eq!(c.request(t0 + ms(201)).unwrap().present, t0 + ms(210));
    }

    #[test]
    fn odd_intervals_fall_back_to_60_hz() {
        assert_eq!(DisplayClock::new(Duration::ZERO, FrameSource::Timer).interval(), DEFAULT_FRAME_INTERVAL);
        assert_eq!(DisplayClock::new(Duration::from_secs(5), FrameSource::Timer).interval(), DEFAULT_FRAME_INTERVAL);
        let mut c = DisplayClock::new(I, FrameSource::Timer);
        c.set_source(ms(4), FrameSource::Display);
        assert_eq!((c.interval(), c.source()), (ms(4), FrameSource::Display));
    }
}
