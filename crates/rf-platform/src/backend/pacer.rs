//! Frame pacing for backends whose window system has no frame callback
//! (X11, Windows): `request_redraw` leads to one `RedrawRequested` per
//! frame interval, not to a busy loop. No OS code.

// Not every OS has a backend that uses all of this.
#![cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]

use std::time::{Duration, Instant};

/// The frame interval when the screen's refresh rate is not known.
pub const DEFAULT_FRAME_INTERVAL: Duration = Duration::from_micros(16_600);

/// The frame interval of a screen with `hz` frames per second. Values
/// that cannot be right (0 and 1 mean "default" on Windows) give 60 Hz.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn frame_interval(hz: u32) -> Duration {
    if (24..=1000).contains(&hz) { Duration::from_nanos(1_000_000_000 / hz as u64) } else { DEFAULT_FRAME_INTERVAL }
}

/// What to do about a window's redraw now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// No redraw is owed.
    Idle,
    /// Send `RedrawRequested` now.
    Due,
    /// A redraw is owed, but the last frame is too recent: wait this long.
    Wait(Duration),
}

/// The redraw state of one window.
#[derive(Clone, Copy, Debug, Default)]
pub struct FramePacer {
    /// A `RedrawRequested` is owed.
    owed: bool,
    /// Time of the last present.
    presented: Option<Instant>,
}

impl FramePacer {
    /// A pacer that owes a frame: the state of a new window.
    pub fn requested() -> FramePacer {
        FramePacer { owed: true, presented: None }
    }

    /// The app asked for a frame.
    pub fn request(&mut self) {
        self.owed = true;
    }

    /// The window system wants a frame at once (the window was uncovered
    /// or resized): do not wait for the frame interval.
    pub fn request_now(&mut self) {
        self.owed = true;
        self.presented = None;
    }

    /// A frame was shown at `now`.
    pub fn presented(&mut self, now: Instant) {
        self.presented = Some(now);
    }

    /// Call before waiting for events. On [`Pace::Due`] the request is
    /// taken: send the event.
    pub fn poll(&mut self, now: Instant, interval: Duration) -> Pace {
        if !self.owed {
            return Pace::Idle;
        }
        let due = self.presented.map_or(now, |t| t + interval);
        if due <= now {
            self.owed = false;
            Pace::Due
        } else {
            Pace::Wait(due - now)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals() {
        assert_eq!(frame_interval(60), Duration::from_nanos(16_666_666));
        assert_eq!(frame_interval(144), Duration::from_nanos(6_944_444));
        assert_eq!(frame_interval(0), DEFAULT_FRAME_INTERVAL);
        assert_eq!(frame_interval(1), DEFAULT_FRAME_INTERVAL);
        assert_eq!(frame_interval(100_000), DEFAULT_FRAME_INTERVAL);
    }

    #[test]
    fn one_redraw_per_interval() {
        let t0 = Instant::now();
        let step = Duration::from_millis(10);
        let mut p = FramePacer::default();
        assert_eq!(p.poll(t0, step), Pace::Idle);
        // never presented: due at once, and only once
        p.request();
        p.request();
        assert_eq!(p.poll(t0, step), Pace::Due);
        assert_eq!(p.poll(t0, step), Pace::Idle);
        // right after a present: wait for the rest of the interval
        p.presented(t0);
        p.request();
        assert_eq!(p.poll(t0 + Duration::from_millis(4), step), Pace::Wait(Duration::from_millis(6)));
        assert_eq!(p.poll(t0 + step, step), Pace::Due);
        assert_eq!(p.poll(t0 + step, step), Pace::Idle);
        // the system wants a frame: no waiting
        p.presented(t0 + step);
        p.request_now();
        assert_eq!(p.poll(t0 + step, step), Pace::Due);
        // a new window owes its first frame
        assert_eq!(FramePacer::requested().poll(t0, step), Pace::Due);
    }
}
