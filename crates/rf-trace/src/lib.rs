//! rf-trace: scoped timers, counters and frame marks for profiling.
//!
//! ```
//! fn layout() {
//!     rf_trace::zone!("layout"); // times the rest of this scope
//!     rf_trace::counter!("nodes", 120);
//! }
//! rf_trace::set_enabled(true);
//! let mut collector = rf_trace::Collector::new(10.0); // keep the last 10 s
//! layout();
//! rf_trace::frame_mark();
//! collector.collect();
//! let json = collector.capture().to_chrome_json(); // opens in Perfetto
//! rf_trace::set_enabled(false);
//! ```
//!
//! # Cost
//!
//! - **Off** (the default): a zone is one relaxed atomic load and a branch,
//!   well under a nanosecond. Counters and events do not even compute their
//!   value.
//! - **On**: a zone reads the clock twice and writes one 24 byte record
//!   into the thread's ring buffer: about 15 to 25 ns with the TSC clock.
//!   Nothing is locked or allocated.
//! - The cargo feature `disable` compiles every macro to nothing.
//!
//! `cargo run --release -p rf-trace --example overhead` measures all three.
//!
//! # How it works
//!
//! - [`zone!`] makes a static [`Site`] per call site (the name and its id)
//!   and a [`Zone`] guard. When the guard is dropped, a record (start, end,
//!   name id, depth) goes into a fixed ring buffer that belongs to the
//!   thread. A full ring overwrites its oldest records.
//! - A [`Collector`] reads the new records of every thread, turns clock
//!   ticks into nanoseconds, and keeps the last N seconds as a [`Capture`]:
//!   zones per thread and depth, frames, counter tracks and events.
//!   Collectors only read, so there can be several.
//! - [`Lane`] is a lane that is not a thread. The GPU backend adds zones
//!   with GPU timestamps mapped to the CPU clock ([`now_ns`]). The profiler
//!   viewer sends its own zones to a lane of kind [`LaneKind::Tool`], so
//!   they do not count as the app's.
//! - [`stream`] sends the records to a viewer in another process: a
//!   [`stream::Sender`] writes compact packets, and a collector made with
//!   [`Collector::remote`] takes them ([`Collector::feed`]).
//! - A [`Capture`] is plain data: [`Capture::to_chrome_json`] writes the
//!   Chrome trace event format (Perfetto, `chrome://tracing`), and
//!   [`Capture::save`] / [`Capture::load`] a compact binary file.
//!
//! # Frames
//!
//! [`frame_mark`] ends a frame. A frame is the time from one mark to the
//! next, on the thread that makes the marks. `rf-app`'s renderer makes one
//! after each presented frame.
//!
//! Work for a frame that runs later on another lane (the GPU draws a frame
//! while the CPU builds the next one) is tied to its frame: take
//! [`frame_number`] when the work is made and add its zone with
//! [`Lane::frame_zone`]. The capture keeps these ties as [`FrameWork`].

mod binary;
mod buffer;
mod chrome;
pub mod clock;
pub mod startup;
pub mod stream;
mod collect;
#[cfg(feature = "alloc")]
pub mod alloc;

pub use buffer::{Lane, LaneKind, LaneScope, RING_RECORDS, Site, Zone, begin, counter_at, counter_id, end, event_at, frame_mark, frame_number, intern, set_thread_name};
pub use clock::now_ns;
pub use collect::{Capture, Collector, Event, Frame, FrameWork, Thread, Track, ZoneAlloc, ZoneRec};

/// The whole heap as the counting allocator sees it: `None` without the
/// feature `alloc`, or when `alloc::CountingAlloc` is not the
/// global allocator.
pub fn heap() -> Option<rf_util::mem::Heap> {
    #[cfg(feature = "alloc")]
    return alloc::stats();
    #[cfg(not(feature = "alloc"))]
    None
}

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);

/// What [`set_enabled`] asked for last, and how many [`Hold`]s live. The
/// records are made while either wants them ([`ENABLED`] is the two
/// together, for the fast path).
static WANTED: Mutex<(bool, usize)> = Mutex::new((false, 0));

fn want(change: impl FnOnce(&mut (bool, usize))) {
    let mut wanted = WANTED.lock().unwrap_or_else(|e| e.into_inner());
    change(&mut wanted);
    let on = wanted.0 || wanted.1 > 0;
    if on {
        clock::init();
    }
    ENABLED.store(on, Ordering::Relaxed);
}

/// True while zones, counters and events are recorded.
#[inline(always)]
pub fn enabled() -> bool {
    !cfg!(feature = "disable") && ENABLED.load(Ordering::Relaxed)
}

/// Turn recording on or off for the whole process. The first `true` picks
/// the clock (about 5 ms once, to measure the CPU's tick rate). Recording
/// stays on while a [`Hold`] lives, whatever this says.
pub fn set_enabled(on: bool) {
    want(|w| w.0 = on);
}

/// Keeps recording on while it lives ([`hold`]).
#[derive(Debug)]
pub struct Hold(());

/// Keep recording on until the guard is dropped, whatever [`set_enabled`]
/// says meanwhile. For a second user of the trace beside the app's own
/// switch (a viewer in another process that listens for a while): the two
/// do not turn each other off. When the last guard goes, recording is
/// what [`set_enabled`] asked for last.
pub fn hold() -> Hold {
    want(|w| w.1 += 1);
    Hold(())
}

impl Drop for Hold {
    fn drop(&mut self) {
        want(|w| w.1 = w.1.saturating_sub(1));
    }
}

/// Time the rest of the enclosing scope as a zone called `name` (a string
/// literal).
///
/// - `zone!("layout")`: until the end of the scope.
/// - `zone!(z = "style")`: the same, with the guard named `z`.
/// - `zone!(z => "layout")`: end the zone `z` here and start the next one
///   under the same name. For phases of one long function.
#[cfg(not(feature = "disable"))]
#[macro_export]
macro_rules! zone {
    ($name:literal) => {
        let _rf_trace_zone = $crate::Zone::enter($crate::site!($name));
    };
    ($guard:ident = $name:literal) => {
        let $guard = $crate::Zone::enter($crate::site!($name));
    };
    ($guard:ident => $name:literal) => {
        drop($guard);
        let $guard = $crate::Zone::enter($crate::site!($name));
    };
}

#[cfg(feature = "disable")]
#[macro_export]
macro_rules! zone {
    ($name:literal) => {};
    ($guard:ident = $name:literal) => {
        let $guard = ();
    };
    ($guard:ident => $name:literal) => {
        let _ = $guard;
        let $guard = ();
    };
}

/// The static [`Site`] of a name at this call site.
#[macro_export]
macro_rules! site {
    ($name:literal) => {{
        static SITE: $crate::Site = $crate::Site::new($name);
        &SITE
    }};
}

/// Record a number under `name`: `counter!("nodes", n)`. The value is only
/// computed while tracing is on.
#[macro_export]
macro_rules! counter {
    ($name:literal, $value:expr) => {
        if $crate::enabled() {
            $crate::counter_at($crate::site!($name), ($value) as f64);
        }
    };
}

/// Record an instant event: a short static message and a number,
/// `event!("atlas reset", pages)`.
#[macro_export]
macro_rules! event {
    ($name:literal) => {
        $crate::event!($name, 0)
    };
    ($name:literal, $value:expr) => {
        if $crate::enabled() {
            $crate::event_at($crate::site!($name), ($value) as f64);
        }
    };
}
