//! The clock. Every renderfi crate takes `Instant` from here and not from
//! `std::time`, because the standard clock does not exist in a browser
//! (`std::time::Instant::now()` panics on `wasm32-unknown-unknown`).
//!
//! [`Instant`] is one type on every target: the time since the program
//! started. It has the methods of the standard type that renderfi uses.
//! - Native: the time comes from `std::time::Instant`.
//! - Web: the time comes from the page's `performance.now()`, which the
//!   loader (`renderfi.js`) gives as the import `env.rf_now`.
//!
//! Because it is one type, the native build finds a use of a method that
//! the web does not have. The workspace `clippy.toml` forbids
//! `std::time::Instant::now` and `std::time::SystemTime::now` everywhere
//! else, so that no code that runs in a browser calls them.
//!
//! [`unix_time`] is the wall clock (`SystemTime::now()`, or `Date.now()`).
//! A test fixes it for its own thread with [`set_test_unix_time`], so a
//! date on the screen ("today", "3 min ago") is the same in every run.
//! Unlike the standard type, `Instant - Duration` stops at the start and
//! does not panic.

use std::ops::{Add, AddAssign, Sub, SubAssign};
use std::time::Duration;

thread_local! {
    /// The wall clock of this thread while a test fixes it.
    static TEST_UNIX_TIME: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

/// Tests: [`unix_time`] gives `at` on this thread from now on (`None`: the
/// system's clock again). Only the calling thread sees it, so tests that
/// run at the same time keep their own dates. Work that a test runs on its
/// own thread (`crate::background`) sees it too. rf-app's test driver sets
/// it from its clock.
pub fn set_test_unix_time(at: Option<Duration>) {
    TEST_UNIX_TIME.with(|t| t.set(at));
}

/// The time since 1970-01-01 00:00 UTC. Zero when the clock is before it.
/// A test can fix it for its thread: [`set_test_unix_time`].
pub fn unix_time() -> Duration {
    if let Some(at) = TEST_UNIX_TIME.with(|t| t.get()) {
        return at;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // The one allowed use of the standard wall clock.
        #[allow(clippy::disallowed_methods)]
        let now = std::time::SystemTime::now();
        now.duration_since(std::time::UNIX_EPOCH).unwrap_or_default()
    }
    #[cfg(target_arch = "wasm32")]
    {
        web::millis(unsafe { web::rf_unix_ms() })
    }
}

/// The time since the program started, from the platform clock.
fn since_start() -> Duration {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::OnceLock;
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        // The one allowed use of the standard monotonic clock.
        #[allow(clippy::disallowed_methods)]
        let now = std::time::Instant::now();
        now.saturating_duration_since(*START.get_or_init(|| now))
    }
    #[cfg(target_arch = "wasm32")]
    {
        web::millis(unsafe { web::rf_now() })
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::time::Duration;

    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        /// `performance.now()`: milliseconds since the page started.
        pub(super) fn rf_now() -> f64;
        /// `Date.now()`: milliseconds since 1970.
        pub(super) fn rf_unix_ms() -> f64;
    }

    pub(super) fn millis(ms: f64) -> Duration {
        Duration::from_secs_f64(ms.max(0.0) / 1000.0)
    }
}

/// A point in time: the time since the program started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instant(Duration);

impl Instant {
    pub fn now() -> Instant {
        // One second is added so that `now - a short time` never goes
        // below zero right after the program started.
        Instant(since_start() + Duration::from_secs(1))
    }
    pub fn elapsed(&self) -> Duration {
        Instant::now().saturating_duration_since(*self)
    }
    pub fn duration_since(&self, earlier: Instant) -> Duration {
        self.saturating_duration_since(earlier)
    }
    pub fn saturating_duration_since(&self, earlier: Instant) -> Duration {
        self.0.saturating_sub(earlier.0)
    }
    pub fn checked_duration_since(&self, earlier: Instant) -> Option<Duration> {
        self.0.checked_sub(earlier.0)
    }
    pub fn checked_add(&self, d: Duration) -> Option<Instant> {
        self.0.checked_add(d).map(Instant)
    }
    pub fn checked_sub(&self, d: Duration) -> Option<Instant> {
        self.0.checked_sub(d).map(Instant)
    }
}

impl Add<Duration> for Instant {
    type Output = Instant;
    fn add(self, d: Duration) -> Instant {
        Instant(self.0 + d)
    }
}
impl AddAssign<Duration> for Instant {
    fn add_assign(&mut self, d: Duration) {
        self.0 += d;
    }
}
impl Sub<Duration> for Instant {
    type Output = Instant;
    fn sub(self, d: Duration) -> Instant {
        Instant(self.0.saturating_sub(d))
    }
}
impl SubAssign<Duration> for Instant {
    fn sub_assign(&mut self, d: Duration) {
        self.0 = self.0.saturating_sub(d);
    }
}
impl Sub<Instant> for Instant {
    type Output = Duration;
    fn sub(self, earlier: Instant) -> Duration {
        self.saturating_duration_since(earlier)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_goes_forward() {
        let a = Instant::now();
        let b = Instant::now();
        assert!(b >= a);
        assert_eq!(a - Duration::from_secs(3600), Instant(Duration::ZERO));
        assert_eq!((a + Duration::from_millis(5)) - a, Duration::from_millis(5));
        assert!(unix_time() > Duration::from_secs(1_700_000_000));
    }

    #[test]
    fn a_test_fixes_the_wall_clock_of_its_thread() {
        let date = Duration::from_secs(1_767_225_600); // 2026-01-01 00:00 UTC
        set_test_unix_time(Some(date));
        assert_eq!(unix_time(), date);
        // another thread keeps the system's clock
        let other = std::thread::spawn(unix_time).join().unwrap();
        assert!(other > Duration::from_secs(1_700_000_000) && other != date);
        set_test_unix_time(None);
        assert_ne!(unix_time(), date);
    }
}
