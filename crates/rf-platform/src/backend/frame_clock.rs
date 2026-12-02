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
//! - Which display frame that is, is learned: a window system that
//!   reports when frames were shown ([`DisplayClock::measured_lead`])
//!   tells how long a frame takes from its start to the screen (the app's
//!   work, then the compositor's). The prediction is the first display
//!   frame that far ahead.
//! - **A frame starts as late as it can.** A frame that is started the
//!   moment the display takes its last one often waits most of a display
//!   frame in the compositor, with input that is that much older. Where
//!   the window system reports shown frames, the clock learns how late a
//!   frame may be handed over and still be in the same display frame
//!   ([`DisplayClock::shown`]), and gives the frame event that late
//!   ([`DisplayClock::display_frame`] then says "not yet", and
//!   [`DisplayClock::poll`] gives it at [`DisplayClock::deadline`]). The
//!   frame's time stays the same; the input in it is newer. It finds the
//!   limit by going a little later each frame; the one frame that then
//!   comes too late tells where the limit is, and the clock stays on the
//!   safe side of it. `RF_FRAME_CLOCK=early` turns this off.
//! - **The request comes first.** While frame events come one per display
//!   frame (a run: an animation), a frame that the app shows is also its
//!   request for the next display frame ([`DisplayClock::commit`]). So
//!   the next display frame always finds a request, even when the app
//!   asks a little late (after that display frame) or not at all. A run
//!   ends at the first display frame after a frame event that the app did
//!   not answer with a frame (nothing animates any more): it gets that one
//!   frame event, draws nothing, and is idle.
//! - **A short grace.** A display frame that finds no request during a
//!   run does not make the window idle at once. For [`grace`] after the
//!   last frame event the source that drives the clock keeps running
//!   ([`DisplayClock::holds`]: a display link is not paused), and a
//!   request that comes then is answered at once, for the display frame
//!   that just started (it is counted: `FrameCounts::late_requests`).
//! - **A late display does not stop the app.** The app waits for a frame
//!   event only while the display owes it one. When the display does not
//!   tell its frame in time (a frame callback that does not come), the
//!   clock gives the frame event by itself ([`DisplayClock::deadline`]):
//!   after [`late_wait`] the first time, so one lost frame event costs a
//!   few display frames and not more. Each further frame event that the
//!   clock has to give by itself waits twice as long, up to [`STALLED`]
//!   (a hidden window gets no frame callbacks: it goes on slowly, and costs
//!   little). The first frame the display tells again starts over.

// The web backend uses a part of the clock: a browser tells no refresh rate.
#![cfg_attr(any(target_arch = "wasm32", target_os = "ios", target_os = "android"), allow(dead_code))]

use rf_util::time::Instant;

use std::time::Duration;

use crate::{FrameSource, FrameTime};

/// The frame interval when the display's refresh rate is not known.
pub const DEFAULT_FRAME_INTERVAL: Duration = Duration::from_micros(16_667);

/// The longest wait for a display that says nothing after a frame (a
/// hidden window gets no frame callbacks): it still gives a frame event
/// after this time, so animations of a hidden window go on slowly, and a
/// window system that never answers cannot stop the app. See
/// [`late_wait`] for the first such wait.
pub const STALLED: Duration = Duration::from_millis(250);

/// How long the clock waits for the display to tell a frame that it owes,
/// the first time (see the module text): three display frames, and at
/// least 20 ms. Then the clock gives the frame event by itself.
pub fn late_wait(interval: Duration) -> Duration {
    (interval * 3).max(Duration::from_millis(20))
}

/// The frame interval of a screen with `hz` frames per second. Values
/// that cannot be right (0 and 1 mean "default" on Windows) give 60 Hz.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn frame_interval(hz: u32) -> Duration {
    if (24..=1000).contains(&hz) { Duration::from_nanos(1_000_000_000 / hz as u64) } else { DEFAULT_FRAME_INTERVAL }
}

/// How long a run of frame events goes on without a request (see the
/// module text): three display frames, and at least 50 ms.
pub fn grace(interval: Duration) -> Duration {
    (interval * 3).max(Duration::from_millis(50))
}

/// Counts of the clock for the logs (`RF_PLATFORM_LOG`), since the last
/// [`DisplayClock::take_counts`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub struct FrameCounts {
    /// Display frames the clock was told about ([`DisplayClock::display_frame`]).
    pub display_frames: u32,
    /// Frame events given for a display frame.
    pub served: u32,
    /// Requests that came after the display frame they were meant for
    /// (during a run): answered at once.
    pub late_requests: u32,
}

/// What the clock knows about one frame of the app: kept by the backend
/// from the hand-over ([`DisplayClock::commit`]) until the window system
/// reports the frame ([`DisplayClock::shown`]).
#[derive(Clone, Copy, Debug)]
pub struct FrameRecord {
    /// When the display took its frame (or the app asked and got a frame
    /// at once): the frame's time was predicted from here.
    tick: Instant,
    /// When the frame event was given: later than `tick` for a late start.
    start: Instant,
    /// The predicted time on the screen.
    target: Instant,
    /// The frame was started late on purpose.
    delayed: bool,
    /// When the frame was handed to the window system. A backend that
    /// learns the true time later (a GPU present) sets it.
    pub committed: Instant,
}

/// `RF_FRAME_CLOCK=early`: frames start the moment the display takes its
/// last one, never later.
fn late_frames_allowed() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| rf_util::env::choice("RF_FRAME_CLOCK") != Some("early"))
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
    /// From the start of a frame to the screen, as measured (a moving
    /// average); a guess before the first report.
    lead: Duration,
    /// The frame that the app works on (or worked on last).
    frame: Option<FrameRecord>,
    /// A frame event that waits for its late start: when, and the event.
    pending: Option<(Instant, FrameTime)>,
    /// The window system reported a shown frame: late starts can be tried.
    reports: bool,
    /// How long after the display's frame the last frame was started.
    delay: Duration,
    /// The longest time from a hand-over to the wanted display frame that
    /// did not work (the frame came one display frame late).
    too_late: Option<Duration>,
    /// A hand-over that came late once. One late frame can be the
    /// compositor's hiccup; a second one at about the same place is the
    /// limit.
    suspect: Option<Duration>,
    /// The app's work per frame, from its start to the hand-over: the
    /// largest of the last frames (it goes down slowly).
    work: Duration,
    /// Frames in time since `too_late` was moved.
    in_time: u32,
    /// Frames may start late (`late_frames_allowed`).
    late: bool,
    /// The app waits for a frame event.
    requested: bool,
    /// A frame was shown at this time, and the display has not started a
    /// new frame since.
    in_flight: Option<Instant>,
    /// The number of the last frame time handed out.
    seq: u64,
    /// When the last frame event of a run was given (see the module
    /// text): a run goes on until [`grace`] after it.
    served_at: Option<Instant>,
    /// A display frame of the run found no request.
    missed: bool,
    /// Frame events in a row that the clock gave by itself, because the
    /// display did not tell its frame in time (see the module text).
    silent: u32,
    counts: FrameCounts,
}

impl DisplayClock {
    /// A clock that the display drives (`FrameSource::Display`), a timer
    /// (`FrameSource::Timer`) or a test (`FrameSource::Virtual`).
    pub fn new(interval: Duration, source: FrameSource) -> DisplayClock {
        DisplayClock { interval: sane(interval), source, phase: None, variable: false, lead: sane(interval) / 2, frame: None, pending: None, reports: false, delay: Duration::ZERO, too_late: None, suspect: None, work: Duration::ZERO, in_time: 0, late: late_frames_allowed(), requested: false, in_flight: None, seq: 0, served_at: None, missed: false, silent: 0, counts: FrameCounts::default() }
    }

    pub fn interval(&self) -> Duration {
        self.interval
    }

    pub fn source(&self) -> FrameSource {
        self.source
    }

    /// True when the display told one of its frames (`feedback`): its own
    /// interval is known, more exactly than from a refresh rate.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn has_phase(&self) -> bool {
        self.phase.is_some()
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
    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    pub fn is_requested(&self) -> bool {
        self.requested
    }

    /// True while frame events come one per display frame: the last one
    /// was given less than [`grace`] ago.
    fn in_run(&self, now: Instant) -> bool {
        self.served_at.is_some_and(|t| now.saturating_duration_since(t) <= grace(self.interval))
    }

    /// True while what drives the clock must keep running: the app waits
    /// for a frame event, or a run goes on (see the module text). A
    /// display link is paused only when this is false.
    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    pub fn holds(&self, now: Instant) -> bool {
        self.requested || self.pending.is_some() || self.in_run(now)
    }

    /// The counts since the last call (for the logs).
    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    pub fn take_counts(&mut self) -> FrameCounts {
        std::mem::take(&mut self.counts)
    }

    /// A frame event is given now.
    fn serve(&mut self, now: Instant) {
        self.served_at = Some(now);
        self.missed = false;
        self.counts.served = self.counts.served.saturating_add(1);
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
            // (also when a late start waits: the app asked again, so it
            // has a reason to draw at once)
            self.requested = false;
            self.pending = None;
            if self.in_run(now) {
                // a display frame passed without a request: the grace
                // covers this one, and the run goes on
                if std::mem::take(&mut self.missed) {
                    self.counts.late_requests = self.counts.late_requests.saturating_add(1);
                }
                self.served_at = Some(now);
            }
            return Some(self.start(now, now, false));
        }
        self.requested = true;
        None
    }

    /// The app showed a frame at `now` (or hands one over now).
    pub fn presented(&mut self, now: Instant) {
        self.commit(now);
    }

    /// [`DisplayClock::presented`] for a backend whose window system
    /// reports shown frames: the frame's record, for
    /// [`DisplayClock::shown`].
    pub fn commit(&mut self, now: Instant) -> FrameRecord {
        self.in_flight = Some(now);
        // During a run, a frame is also the request for the next display
        // frame: the request comes first (see the module text).
        if self.in_run(now) {
            self.requested = true;
        }
        // (a frame that the app drew without asking starts and ends now)
        let recent = self.frame.filter(|f| now.saturating_duration_since(f.tick) < self.interval * 4);
        let mut record = recent.unwrap_or(FrameRecord { tick: now, start: now, target: now + self.interval, delayed: false, committed: now });
        record.committed = now;
        record
    }

    /// The window must show a new frame as soon as it can (it has a new
    /// size, or it was uncovered): the next request does not wait.
    pub fn reset(&mut self) {
        self.in_flight = None;
        self.pending = None;
    }

    /// The display started a new frame: the app may draw again. Gives the
    /// frame event when the app waits for one, or keeps it for a late
    /// start: then [`DisplayClock::deadline`] says when to call
    /// [`DisplayClock::poll`] for it.
    pub fn display_frame(&mut self, now: Instant) -> Option<FrameTime> {
        // the display tells its frames again
        self.silent = 0;
        self.next_frame(now)
    }

    /// A new display frame started (told by the display, or given by
    /// the clock in its place): see [`DisplayClock::display_frame`].
    fn next_frame(&mut self, now: Instant) -> Option<FrameTime> {
        self.in_flight = None;
        self.counts.display_frames = self.counts.display_frames.saturating_add(1);
        if !self.requested {
            // nobody waits: during a run, the grace starts
            self.missed |= self.in_run(now);
            return None;
        }
        if self.pending.is_some() {
            return None;
        }
        let time = self.predict(now);
        let late = self.late_start(now, time.present);
        self.delay = late.map_or(Duration::ZERO, |start| start - now);
        if let Some(start) = late {
            self.pending = Some((start, time));
            self.frame = Some(FrameRecord { tick: now, start, target: time.present, delayed: true, committed: start });
            return None;
        }
        self.serve(now);
        self.requested = false;
        self.frame = Some(FrameRecord { tick: now, start: now, target: time.present, delayed: false, committed: now });
        Some(time)
    }

    /// Hand out a frame time now, for a frame whose display frame was
    /// taken at `tick`.
    fn start(&mut self, tick: Instant, now: Instant, delayed: bool) -> FrameTime {
        let time = self.predict(tick);
        self.frame = Some(FrameRecord { tick, start: now, target: time.present, delayed, committed: now });
        time
    }

    /// When a frame for the display frame at `target` should start, if
    /// that is later than `now` (the display's frame). `None`: start now
    /// (the window system reports nothing, or it would gain nothing).
    ///
    /// While the limit is not known, each frame starts a little later
    /// than the one before. When it is (a frame came late), a frame
    /// starts as late as its hand-over stays clear of the limit: by a
    /// margin, and by the app's work with a quarter more.
    fn late_start(&self, now: Instant, target: Instant) -> Option<Instant> {
        if !self.late || !self.reports || self.variable || self.source != FrameSource::Display {
            return None;
        }
        let margin = (self.interval / 8).max(Duration::from_millis(1));
        let work = self.work * 5 / 4 + Duration::from_micros(500);
        let start = match self.too_late {
            Some(bad) => target.checked_sub(bad + margin + work)?,
            None => (now + self.delay + (self.interval / 64).max(Duration::from_micros(200))).min(target.checked_sub(margin + work)?),
        };
        (start > now + Duration::from_micros(100)).then_some(start)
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

    /// The window system says that the frame of `record` was on the
    /// screen at `shown`. The clock learns from it: how long a frame takes
    /// to the screen (for the predicted times), how much work a frame is,
    /// and how late a frame can be handed over.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn shown(&mut self, record: FrameRecord, shown: Instant) {
        let i = self.interval;
        // From the display's frame to the screen, for a frame that starts
        // at once. A moving average: it follows the display, not one late
        // frame. (A late start does not change it: it counts from `tick`.)
        let lead = shown.saturating_duration_since(record.tick).min(i * 4);
        self.lead = (self.lead * 3 + lead) / 4;
        // the app's work: up at once, down slowly
        let work = record.committed.saturating_duration_since(record.start).min(i * 4);
        self.work = work.max(self.work - self.work / 32);
        self.reports = true;
        if shown > record.target + i / 2 {
            self.came_late(record);
            return;
        }
        // After a very long time without a late frame, try the limit
        // again: the compositor may have become faster.
        self.in_time += 1;
        if self.in_time >= 1 << 15 {
            self.in_time = 0;
            self.too_late = self.too_late.map(|bad| bad.saturating_sub(i / 64));
        }
    }

    /// A frame missed its display frame. When it was started late on
    /// purpose, its hand-over was too late: the second time that happens
    /// at about the same place, the clock stays clear of it from then on.
    /// (A frame that was not started late says nothing about the limit:
    /// the compositor or the app was slow.)
    fn came_late(&mut self, record: FrameRecord) {
        if !record.delayed {
            return;
        }
        let i = self.interval;
        let tried = record.target.saturating_duration_since(record.committed);
        let known = self.too_late.is_some();
        match self.suspect.take() {
            Some(first) if known || first.abs_diff(tried) < i / 8 => {
                self.too_late = Some(self.too_late.unwrap_or_default().max(tried).max(first.min(tried + i / 8)));
                self.in_time = 0;
            }
            _ => {
                self.suspect = Some(tried);
                // go back a little and come here again
                self.delay = self.delay.saturating_sub(i / 16);
            }
        }
    }

    /// When to call [`DisplayClock::poll`]: the app waits for a frame, and
    /// a timer drives the clock (or stands in for a display that says
    /// nothing). `None`: no timer is needed.
    pub fn deadline(&self) -> Option<Instant> {
        if let Some((start, _)) = self.pending {
            return Some(start);
        }
        let shown = self.in_flight.filter(|_| self.requested)?;
        Some(if self.is_timed() { self.frame_after(shown) } else { shown + self.silent_wait() })
    }

    /// How long a display that owes a frame event may say nothing (see
    /// the module text): [`late_wait`], twice as long for each frame event
    /// in a row that the clock gave by itself, at most [`STALLED`].
    fn silent_wait(&self) -> Duration {
        let longest = STALLED.max(self.interval * 2);
        late_wait(self.interval).saturating_mul(1 << self.silent.min(8)).min(longest)
    }

    /// Call when [`DisplayClock::deadline`] has passed (calling it earlier
    /// does nothing): gives the frame event that is due.
    pub fn poll(&mut self, now: Instant) -> Option<FrameTime> {
        if let Some((start, time)) = self.pending {
            // the late start of a frame that the display took a while ago
            if now < start {
                return None;
            }
            self.pending = None;
            self.requested = false;
            if let Some(f) = &mut self.frame {
                f.start = now;
            }
            self.serve(now);
            return Some(time);
        }
        if !self.deadline().is_some_and(|d| now >= d) {
            return None;
        }
        if !self.is_timed() {
            // the display did not tell this frame: the clock stands in
            self.silent = self.silent.saturating_add(1);
        }
        self.next_frame(now)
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
            // A fixed display: the first frame of the display that a frame
            // started now can be in. It takes the frame `lead` to get to
            // the screen (three quarters of it, so that a display frame
            // that is usually just reached still counts); a frame started
            // just before a display frame is always too late for it.
            Some((t0, s0)) if !self.variable => {
                let target = now + (self.lead * 3 / 4).max(i / 8);
                if target >= t0 {
                    let n = intervals_floor(target - t0, i) + 1;
                    (t0 + i * n.min(u32::MAX as u64) as u32, s0 + n)
                } else {
                    // the known display frame is still ahead (compositors
                    // report a frame a little before it is on the screen):
                    // count back from it
                    let back = intervals_floor(t0 - target - Duration::from_nanos(1), i);
                    (t0 - i * back.min(u32::MAX as u64) as u32, s0.saturating_sub(back))
                }
            }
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
        // a frame shown during the run is the request for the next
        // display frame: the request comes first
        c.presented(t0 + ms(21));
        assert!(c.is_requested());
        assert!(c.display_frame(t0 + ms(30)).is_some());
        // the app shows nothing for that one: the run ends after the grace
        assert!(c.display_frame(t0 + ms(40)).is_none());
        assert!(c.holds(t0 + ms(40)), "the grace");
        assert!(!c.holds(t0 + ms(30) + grace(I) + ms(1)), "idle");
        // after the run, the display's frame came before the request: no waiting
        c.presented(t0 + ms(121));
        assert!(!c.is_requested());
        assert!(c.display_frame(t0 + ms(130)).is_none());
        assert!(c.request(t0 + ms(131)).is_some());
        // a window with a new size draws at once
        c.presented(t0 + ms(132));
        c.reset();
        assert!(c.request(t0 + ms(133)).is_some());
    }

    /// The bug "half the display rate": an animating app whose request for
    /// the next frame comes a little after the display frame. Without the
    /// rule "the request comes first" that display frame finds nobody, the
    /// app gets no frame event for it and waits for the one after: one
    /// frame per two display frames.
    #[test]
    fn a_run_serves_every_display_frame_even_when_the_request_is_late() {
        let t0 = Instant::now();
        let mut c = DisplayClock::new(I, FrameSource::Display);
        c.feedback(t0, Some(I), Some(0));
        // a run starts: the app asks while a frame is on its way
        assert!(c.request(t0 + ms(1)).is_some());
        c.presented(t0 + ms(2));
        assert!(c.request(t0 + ms(3)).is_none());
        let mut served = 0;
        for n in 1..=60u32 {
            let tick = t0 + I * n;
            // the frame event of this display frame
            if c.display_frame(tick).is_some() {
                served += 1;
            }
            // the app draws for 1 ms and shows its frame ...
            c.presented(tick + ms(1));
            // ... and asks for the next one only after the next display frame
            // (here: it never asks; its frame is its request)
        }
        assert_eq!(served, 60, "one frame event per display frame");
        let counts = c.take_counts();
        assert_eq!((counts.display_frames, counts.served, counts.late_requests), (60, 60, 0));
        // the frame of the last display frame asked for the next one
        assert!(c.display_frame(t0 + I * 61).is_some());
        // the app is slow with this one: nothing is shown before the next
        // display frame, and the request comes just after it. The grace
        // covers it: it is answered at once, for the display frame that
        // just started.
        let tick = t0 + I * 62;
        assert!(c.display_frame(tick).is_none());
        assert!(c.holds(tick + ms(1)), "the source keeps running");
        assert!(c.request(tick + ms(1)).is_some(), "at once");
        c.presented(tick + ms(2));
        assert!(c.display_frame(t0 + I * 63).is_some(), "the run goes on");
        let counts = c.take_counts();
        assert_eq!((counts.display_frames, counts.served, counts.late_requests), (3, 2, 1));
        // nothing animates any more: no frame, no request. The grace,
        // then idle: no frame events, and the source may stop.
        for n in 64..84u32 {
            assert!(c.display_frame(t0 + I * n).is_none());
            assert_eq!(c.holds(t0 + I * n), I * (n - 63) <= grace(I), "display frame {n}");
        }
        assert_eq!(c.take_counts().served, 0);
    }

    #[test]
    fn frame_times_are_display_frames() {
        let t0 = Instant::now();
        let mut c = DisplayClock::new(I, FrameSource::Display);
        c.feedback(t0, Some(I), Some(100));
        // a start early in a display frame gives the next display frame
        for start in [0, 1, 5, 6] {
            let f = c.request(t0 + ms(start)).unwrap();
            assert_eq!((f.present, f.seq), (t0 + ms(10), 101), "started at {start} ms");
        }
        // too late for the next one (a frame needs some time to the screen)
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
        // a hidden window: no frame from the display. The first frame
        // event comes after three display frames (a lost frame callback
        // costs no more), each next one waits twice as long, up to STALLED.
        let mut at = t0;
        let mut waits = Vec::new();
        for _ in 0..6 {
            let due = c.deadline().expect("a frame is owed");
            assert!(c.poll(due - Duration::from_micros(1)).is_none(), "not before its time");
            assert!(c.poll(due).is_some(), "the clock gives the frame by itself");
            waits.push(due - at);
            // the app draws at once and asks for the next frame
            at = due;
            c.presented(at);
            assert!(c.request(at).is_none());
        }
        assert_eq!(waits, [ms(30), ms(60), ms(120), ms(240), STALLED, STALLED]);
        // the display tells a frame again: a later silence starts over
        assert!(c.display_frame(at + ms(5)).is_some());
        c.presented(at + ms(6));
        assert!(c.request(at + ms(6)).is_none());
        assert_eq!(c.deadline(), Some(at + ms(36)));
        // a fast display: at least 20 ms
        let mut fast = DisplayClock::new(Duration::from_micros(4167), FrameSource::Display);
        fast.presented(t0);
        assert!(fast.request(t0).is_none());
        assert_eq!(fast.deadline(), Some(t0 + ms(20)));
    }

    #[test]
    fn the_time_to_the_screen_is_learned() {
        let t0 = Instant::now();
        let mut c = DisplayClock::new(I, FrameSource::Display);
        c.feedback(t0, Some(I), Some(0));
        // frames started 1 ms after a display frame show two frames later
        // (the compositor needs a frame of its own): 19 ms to the screen
        assert_eq!(c.request(t0 + ms(1)).unwrap().present, t0 + ms(10), "before anything is known");
        let frame = |tick: u64, shown: u64| FrameRecord { tick: t0 + ms(tick), start: t0 + ms(tick), target: t0 + ms(shown), delayed: false, committed: t0 + ms(tick) };
        for _ in 0..16 {
            c.shown(frame(1, 20), t0 + ms(20));
        }
        assert_eq!(c.request(t0 + ms(101)).unwrap().present, t0 + ms(120));
        // a fast path again: the next display frame again
        for _ in 0..16 {
            c.shown(frame(1, 10), t0 + ms(10));
        }
        assert_eq!(c.request(t0 + ms(201)).unwrap().present, t0 + ms(210));
        // a display frame that is reported before it happens: the grid goes back too
        c.feedback(t0 + ms(310), Some(I), Some(31));
        let f = c.request(t0 + ms(301)).unwrap();
        assert_eq!((f.present, f.seq), (t0 + ms(310), 31));
        let f = c.request(t0 + ms(287)).unwrap();
        assert_eq!((f.present, f.seq), (t0 + ms(300), 30));
        // the record of a frame starts where its frame time was handed out
        let r = c.commit(t0 + ms(289));
        assert_eq!((r.tick, r.committed, r.delayed), (t0 + ms(287), t0 + ms(289), false));
        // ... and a frame that the app drew without asking starts at its hand-over
        let r = c.commit(t0 + ms(900));
        assert_eq!((r.tick, r.committed), (t0 + ms(900), t0 + ms(900)));
    }

    /// A display like a compositor that takes what was handed over before
    /// a display frame and shows it one display frame later. It runs the
    /// clock for `frames` frames of an app that needs `work` per frame,
    /// and returns (frames after the first eight that came later than
    /// predicted, the mean time from the frame's start to the screen in the
    /// last 50 frames).
    fn animate(c: &mut DisplayClock, t0: Instant, frames: u64, work: Duration) -> (u64, Duration) {
        let vblank = |n: u64| t0 + I * n as u32;
        // the display frame a hand-over at `t` is shown in
        let shown_for = |t: Instant| vblank(((t - t0).as_nanos() / I.as_nanos()) as u64 + 2);
        let (mut late, mut age, mut counted) = (0, Duration::ZERO, 0u32);
        // (after a pause: nothing is on its way)
        c.reset();
        c.requested = false;
        // the app shows a first frame and asks for the next
        c.feedback(vblank(0), Some(I), Some(0));
        let first = c.request(vblank(0) + ms(1)).unwrap();
        let _ = first;
        let mut record = c.commit(vblank(0) + ms(1) + work);
        assert!(c.request(vblank(0) + ms(2)).is_none());
        for n in 1..=frames {
            // the display's frame: the last frame's report, then the frame event
            let now = vblank(n) + Duration::from_micros(100);
            let shown = shown_for(record.committed);
            if shown <= now + I {
                c.feedback(shown, Some(I), Some(0));
                c.shown(record, shown);
            }
            let (time, start) = match c.display_frame(now) {
                Some(time) => (time, now),
                None => {
                    let start = c.deadline().expect("a late start has a time");
                    assert!(start > now && start < vblank(n + 1), "a late start is inside the display frame");
                    (c.poll(start).expect("the frame event at its late start"), start)
                }
            };
            record = c.commit(start + work);
            let shown = shown_for(record.committed);
            // (the first frames: the clock still learns how long a frame takes to the screen)
            late += (n > 8 && shown > time.present) as u64;
            if n > frames - 50 {
                age += shown - start;
                counted += 1;
            }
            assert!(c.request(start + work).is_none());
        }
        (late, age / counted.max(1))
    }

    #[test]
    fn frames_start_late_and_stay_in_their_display_frame() {
        let t0 = Instant::now();
        let work = ms(1);
        // without late starts: a frame is two display frames old when it shows
        let mut early = DisplayClock::new(I, FrameSource::Display);
        early.late = false;
        let (late, age) = animate(&mut early, t0, 600, work);
        assert_eq!(late, 0);
        assert!(age > ms(19), "started at the display's frame: {age:?}");
        // with them: the input in a frame is much newer, and after the
        // limit is found (a few frames come late then) no frame is late
        let mut c = DisplayClock::new(I, FrameSource::Display);
        c.late = true;
        let (finding, age) = animate(&mut c, t0, 600, work);
        assert!(finding <= 4, "finding the limit cost {finding} late frames");
        assert!(age < ms(14), "started late: {age:?}");
        let (late, age) = animate(&mut c, t0 + I * 1000, 600, work);
        assert_eq!(late, 0, "the limit is known: no late frames");
        assert!(age < ms(14), "{age:?}");
        // an app that gets slower is given more room at once
        let (late, _) = animate(&mut c, t0 + I * 2000, 600, ms(4));
        assert!(late <= 3, "{late} late frames when the work grew");
    }

    #[test]
    fn late_starts_need_a_display_that_reports() {
        let t0 = Instant::now();
        let mut c = DisplayClock::new(I, FrameSource::Display);
        c.late = true;
        c.feedback(t0, Some(I), Some(0));
        c.presented(t0 + ms(1));
        assert!(c.request(t0 + ms(2)).is_none());
        // nothing was ever reported: the frame event comes with the display's frame
        assert!(c.display_frame(t0 + ms(10)).is_some());
        // a timer never waits twice
        let mut timer = DisplayClock::new(I, FrameSource::Timer);
        timer.late = true;
        timer.reports = true;
        timer.presented(t0);
        assert!(timer.request(t0 + ms(1)).is_none());
        assert!(timer.poll(t0 + ms(10)).is_some());
    }

    #[test]
    fn variable_refresh_uses_the_measured_lead() {
        let t0 = Instant::now();
        let mut c = DisplayClock::new(I, FrameSource::Display);
        c.feedback(t0, None, None);
        for _ in 0..16 {
            c.shown(FrameRecord { tick: t0, start: t0, target: t0 + ms(3), delayed: false, committed: t0 }, t0 + ms(3));
        }
        let f = c.request(t0 + ms(100)).unwrap();
        let lead = f.present - (t0 + ms(100));
        assert!(lead >= ms(3) && lead < Duration::from_micros(3_100), "{lead:?}");
        // a fixed interval again: display frames again
        c.feedback(t0 + ms(200), Some(I), None);
        assert_eq!(c.request(t0 + ms(201)).unwrap().present, t0 + ms(210));
        // (the lead of 3 ms: a frame started 9 ms into a display frame is in the one after the next)
        assert_eq!(c.request(t0 + ms(209)).unwrap().present, t0 + ms(220));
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
