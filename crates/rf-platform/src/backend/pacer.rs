//! Pacing of `request_redraw` for backends whose window system has no
//! frame callback (X11, Windows): it leads to one `RedrawRequested` per
//! frame interval, not to a busy loop. No OS code. (Frames that the app
//! draws by itself are paced by the frame clock: `frame_clock.rs`.)

// Only the Windows backend uses this so far. X11 has the same rule in
// its own code and should move here.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use rf_util::time::Instant;

use std::time::Duration;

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

/// The parts of an event pump whose display frames do not come as
/// messages: the backend must look at an object to learn that the display
/// takes a new frame (Windows: the waitable object of each swapchain).
pub trait Pump {
    /// Hand every waiting message to its handler (they queue events).
    fn dispatch(&self);
    /// True when `wait_events` has a reason to return now: events are
    /// queued, another thread woke the loop, or the time is over.
    fn ready(&self) -> bool;
    /// Look at the display's frame objects without waiting, and queue the
    /// frame events that are due.
    fn look_at_frames(&self);
    /// Sleep until a message comes, a display frame comes (its frame
    /// event is queued) or the time is over.
    fn wait(&self);
}

/// One call of `wait_events`: runs the pump until there is something to
/// return.
///
/// The rule this function is for: **every call looks at the display's
/// frames once**, also a call that never waits. A call does not wait when
/// messages are in the queue (a mouse that reports 1000 or 8000 times a
/// second has a new one for nearly every call while the app's turn takes
/// a while) or when the app's timeout is zero. Without the look, such
/// calls return again and again and nobody ever sees that the display
/// took a frame: the app draws no frame until the input stops (or the
/// slow timer for a silent display fires, a quarter of a second later).
/// With it, the frame event is in the same list as the input, after it,
/// so the frame is made with the newest input.
pub fn pump_until_ready(pump: &impl Pump) {
    let mut looked = false;
    loop {
        pump.dispatch();
        if pump.ready() {
            if !looked {
                pump.look_at_frames();
            }
            return;
        }
        // (a wait looks at the frames too: it ends when one comes)
        pump.wait();
        looked = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A pretend loop: a display that takes a frame every `interval`
    /// microseconds, an app that asks for the next frame after each one
    /// (an animation), and a mouse with a message every `mouse`
    /// microseconds (0: no mouse). Each call of `wait_events` and the
    /// app's turn after it take `turn` microseconds.
    struct Loop {
        now: Cell<u64>,
        interval: u64,
        mouse: u64,
        /// The time of the last message that was dispatched.
        dispatched: Cell<u64>,
        /// The time of the last display frame the pump has seen.
        seen_frame: Cell<u64>,
        events: Cell<u32>,
        frames: Cell<u32>,
        /// `App::timeout` is zero: the time is always over.
        no_wait: bool,
    }

    impl Loop {
        fn message_due(&self) -> bool {
            self.mouse != 0 && self.now.get() / self.mouse > self.dispatched.get() / self.mouse
        }
        fn frame_due(&self) -> bool {
            self.now.get() / self.interval > self.seen_frame.get() / self.interval
        }
        fn take_frame(&self) {
            self.seen_frame.set(self.now.get());
            self.frames.set(self.frames.get() + 1);
            self.events.set(self.events.get() + 1);
        }
        /// Runs for a second and returns the frames the app got.
        fn run(self, turn: u64) -> u32 {
            while self.now.get() < 1_000_000 {
                self.events.set(0);
                pump_until_ready(&self);
                self.now.set(self.now.get() + turn);
            }
            self.frames.get()
        }
    }

    impl Pump for Loop {
        fn dispatch(&self) {
            if self.message_due() {
                self.dispatched.set(self.now.get());
                self.events.set(self.events.get() + 1);
            }
        }
        fn ready(&self) -> bool {
            self.events.get() > 0 || self.no_wait
        }
        fn look_at_frames(&self) {
            if self.frame_due() {
                self.take_frame();
            }
        }
        fn wait(&self) {
            // to the next message or the next display frame, whichever is first
            let next = |every: u64| if every == 0 { u64::MAX } else { (self.now.get() / every + 1) * every };
            self.now.set(next(self.mouse).min(next(self.interval)));
            if self.frame_due() {
                self.take_frame();
            }
        }
    }

    fn pretend(mouse: u64, no_wait: bool) -> Loop {
        Loop { now: Cell::new(0), interval: 4167, mouse, dispatched: Cell::new(0), seen_frame: Cell::new(0), events: Cell::new(0), frames: Cell::new(0), no_wait }
    }

    #[test]
    fn input_takes_no_display_frame_away() {
        // no input: a frame for every display frame (240 a second)
        let quiet = pretend(0, false).run(50);
        assert!((238..=240).contains(&quiet), "{quiet}");
        // a 1000 Hz mouse, and a turn that takes longer than the time
        // between two messages: every call finds a message and never waits
        let busy = pretend(1000, false).run(1100);
        assert!(busy >= 238, "a mouse takes frames away: {busy} of {quiet}");
        // an 8000 Hz mouse and a short turn
        let fast = pretend(125, false).run(130);
        assert!(fast >= 238, "a fast mouse takes frames away: {fast} of {quiet}");
        // the app asks for no wait at all (a timer of its own is due)
        let spinning = pretend(0, true).run(50);
        assert!(spinning >= 238, "a zero timeout takes frames away: {spinning} of {quiet}");
    }

    #[test]
    fn a_call_that_waited_does_not_look_twice() {
        struct Counts {
            ready: Cell<bool>,
            looks: Cell<u32>,
            waits: Cell<u32>,
        }
        impl Pump for Counts {
            fn dispatch(&self) {}
            fn ready(&self) -> bool {
                self.ready.get()
            }
            fn look_at_frames(&self) {
                self.looks.set(self.looks.get() + 1);
            }
            fn wait(&self) {
                self.waits.set(self.waits.get() + 1);
                self.ready.set(true);
            }
        }
        let c = Counts { ready: Cell::new(false), looks: Cell::new(0), waits: Cell::new(0) };
        pump_until_ready(&c);
        assert_eq!((c.waits.get(), c.looks.get()), (1, 0));
        // ready at once: one look, no wait
        pump_until_ready(&c);
        assert_eq!((c.waits.get(), c.looks.get()), (1, 1));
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
