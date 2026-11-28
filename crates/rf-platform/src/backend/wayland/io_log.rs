//! `RF_PLATFORM_LOG=1`: one line a second about the Wayland socket.
//!
//! A client that does not read its socket for a while makes the
//! compositor wait: the compositor's queue of events for the client fills
//! up, frame callbacks and pings get no answer, and the compositor may
//! call the app "not responding". The line shows how often the socket was
//! read, the longest time without a read, how many events went to the app
//! (and the most in one turn), and how often the socket was too full to
//! take our requests. A healthy app reads every few milliseconds while it
//! has input, and at least once per frame.

use rf_util::time::Instant;
use std::time::Duration;

#[derive(Default)]
pub(super) struct IoLog {
    since: Option<Instant>,
    last_read: Option<Instant>,
    reads: u32,
    longest_gap: Duration,
    events: u32,
    turns: u32,
    biggest_turn: usize,
    full: u32,
}

impl IoLog {
    /// The socket was read at `now`.
    pub fn read(&mut self, now: Instant) {
        if let Some(last) = self.last_read {
            self.longest_gap = self.longest_gap.max(now.saturating_duration_since(last));
        }
        self.last_read = Some(now);
        self.reads += 1;
    }

    /// The socket could not take all our requests: we wait until it can,
    /// and read meanwhile.
    pub fn full(&mut self) {
        self.full += 1;
    }

    /// `wait_events` gives `events` events to the app at `now`. Once a
    /// second: the line for the log.
    pub fn turn(&mut self, events: usize, now: Instant) -> Option<String> {
        let since = *self.since.get_or_insert(now);
        self.turns += 1;
        self.events += events as u32;
        self.biggest_turn = self.biggest_turn.max(events);
        let secs = now.saturating_duration_since(since).as_secs_f64();
        if secs < 1.0 {
            return None;
        }
        let line = format!(
            "wayland: {:.0} socket reads/s (the longest time without one {:.1} ms), {:.0} events/s to the app in {:.0} turns/s (at most {} in one turn), {} waits for a full socket",
            self.reads as f64 / secs,
            self.longest_gap.as_secs_f64() * 1e3,
            self.events as f64 / secs,
            self.turns as f64 / secs,
            self.biggest_turn,
            self.full
        );
        *self = IoLog { last_read: self.last_read, ..IoLog::default() };
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_a_second() {
        let t0 = Instant::now();
        let mut log = IoLog::default();
        log.read(t0);
        log.read(t0 + Duration::from_millis(30));
        log.full();
        assert_eq!(log.turn(5, t0), None);
        assert_eq!(log.turn(2, t0 + Duration::from_millis(500)), None);
        let line = log.turn(1, t0 + Duration::from_millis(1000)).unwrap();
        assert!(line.contains("2 socket reads/s"), "{line}");
        assert!(line.contains("30.0 ms"), "{line}");
        assert!(line.contains("8 events/s"), "{line}");
        assert!(line.contains("at most 5 in one turn"), "{line}");
        assert!(line.contains("1 waits for a full socket"), "{line}");
        // the next second starts empty
        assert_eq!(log.turn(0, t0 + Duration::from_millis(1500)), None);
    }
}
