//! The clock of the trace: a tick counter that is cheap to read.
//!
//! - x86-64 with an invariant TSC: `rdtsc`, measured once against
//!   [`Instant`] (about 5 ms, when tracing is first turned on).
//! - Everywhere else: nanoseconds from [`Instant`].
//!
//! Records hold ticks. The collector turns them into nanoseconds since the
//! trace epoch (the first use of the clock). `RF_TRACE_CLOCK=instant` forces
//! the `Instant` clock.

use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Once, OnceLock};
use rf_util::time::Instant;

const INSTANT: u8 = 0;
const TSC: u8 = 1;

static MODE: AtomicU8 = AtomicU8::new(INSTANT);
/// The TSC value at the epoch.
static TSC0: AtomicU64 = AtomicU64::new(0);
/// Nanoseconds per tick, times 2^32.
static MULT: AtomicU64 = AtomicU64::new(1 << 32);
static EPOCH: OnceLock<Instant> = OnceLock::new();

fn instant_ns() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// Pick the clock. Called before the first record is made.
pub(crate) fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        instant_ns(); // sets the epoch
        #[cfg(target_arch = "x86_64")]
        if std::env::var("RF_TRACE_CLOCK").as_deref() != Ok("instant")
            && let Some((tsc0, mult)) = tsc::calibrate()
        {
            TSC0.store(tsc0, Relaxed);
            MULT.store(mult, Relaxed);
            MODE.store(TSC, Relaxed);
        }
    });
}

/// The clock now, in ticks.
#[inline(always)]
pub fn ticks() -> u64 {
    #[cfg(target_arch = "x86_64")]
    if MODE.load(Relaxed) == TSC {
        return tsc::read();
    }
    instant_ns()
}

/// Ticks to nanoseconds since the trace epoch.
#[inline]
pub fn ticks_to_ns(ticks: u64) -> u64 {
    if MODE.load(Relaxed) == TSC {
        ((ticks.saturating_sub(TSC0.load(Relaxed)) as u128 * MULT.load(Relaxed) as u128) >> 32) as u64
    } else {
        ticks
    }
}

/// Nanoseconds since the trace epoch to ticks.
pub fn ns_to_ticks(ns: u64) -> u64 {
    if MODE.load(Relaxed) == TSC {
        TSC0.load(Relaxed) + (((ns as u128) << 32) / MULT.load(Relaxed) as u128) as u64
    } else {
        ns
    }
}

/// Nanoseconds since the trace epoch, on the clock the zones use. Other
/// clocks (a GPU's) are mapped onto this one.
///
/// It does not pick the clock: that takes 5 ms (the CPU's tick rate is
/// measured) and is done when tracing is turned on (`set_enabled`). Until
/// then this reads the system's monotonic clock; both count from the same
/// epoch, so times from before and after agree.
pub fn now_ns() -> u64 {
    ticks_to_ns(ticks())
}

/// True when the CPU's tick counter is the clock.
pub fn uses_tsc() -> bool {
    MODE.load(Relaxed) == TSC
}

#[cfg(target_arch = "x86_64")]
mod tsc {
    use std::arch::x86_64::{__cpuid, _rdtsc};

    #[inline(always)]
    #[allow(unused_unsafe)]
    pub fn read() -> u64 {
        // SAFETY: every x86-64 CPU has `rdtsc`.
        unsafe { _rdtsc() }
    }

    /// The TSC and the `Instant` clock at (nearly) the same moment: the
    /// tightest of a few tries.
    fn pair() -> (u64, u64) {
        let mut best = (u64::MAX, 0, 0);
        for _ in 0..8 {
            let a = read();
            let ns = super::instant_ns();
            let b = read();
            if b.wrapping_sub(a) < best.0 {
                best = (b.wrapping_sub(a), a + b.wrapping_sub(a) / 2, ns);
            }
        }
        (best.1, best.2)
    }

    /// `(TSC at the epoch, ns per tick * 2^32)`, or `None` when the TSC is
    /// not safe to use: it must tick at a constant rate on every core and in
    /// every power state ("invariant TSC").
    #[allow(unused_unsafe)]
    pub fn calibrate() -> Option<(u64, u64)> {
        // SAFETY: `cpuid` exists on every x86-64 CPU.
        let invariant = unsafe { __cpuid(0x8000_0000).eax >= 0x8000_0007 && __cpuid(0x8000_0007).edx & (1 << 8) != 0 };
        if !invariant {
            return None;
        }
        let (t0, n0) = pair();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let (t1, n1) = pair();
        if t1 <= t0 || n1 <= n0 {
            return None;
        }
        let mult = (((n1 - n0) as u128) << 32) / (t1 - t0) as u128;
        // sane rates only: 100 MHz to 100 GHz
        if !((1u128 << 32) / 100..=(1u128 << 32) * 10).contains(&mult) {
            return None;
        }
        let since_epoch = (((n0 as u128) << 32) / mult) as u64;
        Some((t0.checked_sub(since_epoch)?, mult as u64))
    }
}
