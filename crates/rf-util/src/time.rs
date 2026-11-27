//! The clock. Every renderfi crate takes `Instant` from here and not from
//! `std::time`, because the standard clock does not exist in a browser
//! (`std::time::Instant::now()` panics on `wasm32-unknown-unknown`).
//!
//! - Native: [`Instant`] is `std::time::Instant` itself, so nothing changes.
//! - Web: [`Instant`] is the page's `performance.now()`, which the loader
//!   (`renderfi.js`) gives as the import `env.rf_now`. It has the methods
//!   of the standard type that renderfi uses.
//!
//! [`unix_time`] is the wall clock (`SystemTime::now()`, or `Date.now()`).

use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::Instant;
#[cfg(target_arch = "wasm32")]
pub use web::Instant;

/// The time since 1970-01-01 00:00 UTC. Zero when the clock is before it.
pub fn unix_time() -> Duration {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default()
    }
    #[cfg(target_arch = "wasm32")]
    {
        web::millis(unsafe { web::rf_unix_ms() })
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::ops::{Add, AddAssign, Sub, SubAssign};
    use std::time::Duration;

    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        /// `performance.now()`: milliseconds since the page started.
        fn rf_now() -> f64;
        /// `Date.now()`: milliseconds since 1970.
        pub(super) fn rf_unix_ms() -> f64;
    }

    pub(super) fn millis(ms: f64) -> Duration {
        Duration::from_secs_f64(ms.max(0.0) / 1000.0)
    }

    /// A point in time: the time since the page started.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct Instant(Duration);

    impl Instant {
        pub fn now() -> Instant {
            // One second is added so that `now - a short time` never goes
            // below zero right after the page started.
            Instant(millis(unsafe { rf_now() }) + Duration::from_secs(1))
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
}
