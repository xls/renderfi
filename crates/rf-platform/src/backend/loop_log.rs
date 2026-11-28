//! `RF_PLATFORM_LOG=1`: one line a second about the event loop, on every
//! backend.
//!
//! The loop is `wait_events`, then the app's turn (it handles the events
//! and maybe draws), then `wait_events` again. The line tells how the
//! second was spent: how many turns, how long the app worked in them (in
//! all and in the longest turn), how long `wait_events` took (the wait and
//! the system's own event handlers), and how many turns came back with no
//! wait at all. A loop that stutters shows here what takes the time: a
//! long turn of the app, a long wait, or thousands of turns with no wait.

use rf_util::time::Instant;
use std::time::Duration;

#[derive(Default)]
pub(crate) struct LoopLog {
    since: Option<Instant>,
    /// When the last `wait_events` returned: the app's turn starts there.
    returned: Option<Instant>,
    turns: u32,
    events: u32,
    /// Calls of `wait_events` that took less than [`NO_WAIT`].
    no_wait: u32,
    in_app: Duration,
    longest_app: Duration,
    in_wait: Duration,
    longest_wait: Duration,
}

/// A `wait_events` call that is shorter than this did not wait.
const NO_WAIT: Duration = Duration::from_micros(20);

impl LoopLog {
    /// A `wait_events` call that began at `called` returns `events` events
    /// at `now`. Once a second: the line for the log.
    pub fn turn(&mut self, called: Instant, now: Instant, events: usize) -> Option<String> {
        let since = *self.since.get_or_insert(called);
        if let Some(returned) = self.returned {
            let app = called.saturating_duration_since(returned);
            self.in_app += app;
            self.longest_app = self.longest_app.max(app);
        }
        let wait = now.saturating_duration_since(called);
        self.in_wait += wait;
        self.longest_wait = self.longest_wait.max(wait);
        self.no_wait += (wait < NO_WAIT) as u32;
        self.turns += 1;
        self.events += events as u32;
        self.returned = Some(now);
        let secs = now.saturating_duration_since(since).as_secs_f64();
        if secs < 1.0 {
            return None;
        }
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        let line = format!(
            "loop: {:.0} turns/s with {:.0} events/s; the app's turns took {:.1} ms/s (the longest {:.2} ms); wait_events took {:.1} ms/s (the longest {:.2} ms), {:.0} calls/s did not wait",
            self.turns as f64 / secs,
            self.events as f64 / secs,
            ms(self.in_app) / secs,
            ms(self.longest_app),
            ms(self.in_wait) / secs,
            ms(self.longest_wait),
            self.no_wait as f64 / secs
        );
        *self = LoopLog { returned: self.returned, ..LoopLog::default() };
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_a_second_with_the_time_of_the_app_and_of_the_wait() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut log = LoopLog::default();
        // a wait of 4 ms, the app works 2 ms, a call that does not wait, the app works 30 ms
        assert_eq!(log.turn(t0, t0 + ms(4), 1), None);
        assert_eq!(log.turn(t0 + ms(6), t0 + ms(6), 3), None);
        assert_eq!(log.turn(t0 + ms(36), t0 + ms(500), 0), None);
        let line = log.turn(t0 + ms(501), t0 + ms(1000), 2).unwrap();
        assert!(line.contains("4 turns/s with 6 events/s"), "{line}");
        assert!(line.contains("the app's turns took 33.0 ms/s (the longest 30.00 ms)"), "{line}");
        assert!(line.contains("wait_events took 967.0 ms/s (the longest 499.00 ms)"), "{line}");
        assert!(line.contains("1 calls/s did not wait"), "{line}");
        // the next second starts empty, and the app's turn after the line still counts
        assert_eq!(log.turn(t0 + ms(1010), t0 + ms(1500), 0), None);
        let line = log.turn(t0 + ms(1500), t0 + ms(2010), 0).unwrap();
        assert!(line.contains("the app's turns took 10.0 ms/s"), "{line}");
    }
}
