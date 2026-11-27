//! Where the time from the start of the program to its first frame goes.
//!
//! `RF_STARTUP_TRACE=1` in the environment turns it on. The parts of the
//! start (fonts, markup, stylesheets, the first layout, the window, the
//! GPU device and its pipelines, the first frame) are timed with [`span`],
//! and [`report`] prints them once, when the first frame was shown:
//!
//! ```text
//! startup: 31.2 ms to the first frame
//!     0.0    1.9  window
//!     1.9   14.8  renderer
//!     2.4    9.1    vulkan device
//! ```
//!
//! The columns are: start (ms after the first span), duration (ms), name;
//! a span inside another is indented. Off, a span costs one atomic load.
//!
//! The clock starts at the first span, which should be the first line of
//! `main`. What the system does before `main` (loading the program and its
//! libraries) is not in it: the last line gives the wall clock time of the
//! first frame, so a script that noted the time before it started the
//! program can measure the whole.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// 0: not looked at yet, 1: off, 2: on, 3: reported (off again).
static STATE: AtomicU8 = AtomicU8::new(0);
static START: OnceLock<Instant> = OnceLock::new();
/// (name, depth, start, end) in nanoseconds after `START`.
static SPANS: Mutex<Vec<(&'static str, u32, u64, u64)>> = Mutex::new(Vec::new());
static DEPTH: AtomicU8 = AtomicU8::new(0);

/// True while the start is being timed.
#[inline]
pub fn on() -> bool {
    match STATE.load(Ordering::Relaxed) {
        0 => init(),
        s => s == 2,
    }
}

#[cold]
fn init() -> bool {
    let on = std::env::var_os("RF_STARTUP_TRACE").is_some_and(|v| v != "0" && !v.is_empty());
    if on {
        START.get_or_init(Instant::now);
    }
    // (another thread may have reported already: keep that)
    let _ = STATE.compare_exchange(0, if on { 2 } else { 1 }, Ordering::Relaxed, Ordering::Relaxed);
    STATE.load(Ordering::Relaxed) == 2
}

fn now() -> u64 {
    START.get().map_or(0, |s| s.elapsed().as_nanos() as u64)
}

/// Times a part of the start: from `span` to the drop of the guard.
pub struct Span {
    /// The index in `SPANS`, plus one (0: not timed).
    at: usize,
}

/// Time the part of the start called `name` until the guard is dropped.
#[inline]
pub fn span(name: &'static str) -> Span {
    if !on() {
        return Span { at: 0 };
    }
    begin(name)
}

#[cold]
fn begin(name: &'static str) -> Span {
    let depth = DEPTH.fetch_add(1, Ordering::Relaxed) as u32;
    let mut spans = SPANS.lock().unwrap_or_else(|e| e.into_inner());
    let t = now();
    spans.push((name, depth, t, t));
    Span { at: spans.len() }
}

impl Drop for Span {
    #[inline]
    fn drop(&mut self) {
        if self.at != 0 {
            DEPTH.fetch_sub(1, Ordering::Relaxed);
            let t = now();
            if let Some(s) = SPANS.lock().unwrap_or_else(|e| e.into_inner()).get_mut(self.at - 1) {
                s.3 = t;
            }
        }
    }
}

/// A part of the start that was timed elsewhere: it began `ago`
/// nanoseconds before now and took `nanos`.
pub fn add(name: &'static str, ago: u64, nanos: u64) {
    if on() {
        let start = now().saturating_sub(ago);
        let depth = DEPTH.load(Ordering::Relaxed) as u32;
        SPANS.lock().unwrap_or_else(|e| e.into_inner()).push((name, depth, start, start + nanos));
    }
}

/// The first frame was shown: print the parts (once) and stop timing.
pub fn report() {
    if STATE.load(Ordering::Relaxed) != 2 {
        return;
    }
    if STATE.swap(3, Ordering::Relaxed) != 2 {
        return;
    }
    eprint!("{}", text());
}

/// The report as text (see the module's docs).
pub fn text() -> String {
    use std::fmt::Write;
    let total = now();
    let mut spans = std::mem::take(&mut *SPANS.lock().unwrap_or_else(|e| e.into_inner()));
    spans.sort_by_key(|s| (s.2, s.1));
    let ms = |ns: u64| ns as f64 / 1e6;
    let mut out = format!("startup: {:.1} ms to the first frame\n", ms(total));
    for (name, depth, start, end) in spans {
        let _ = writeln!(out, "{:8.1} {:7.2}  {}{name}", ms(start), ms(end.saturating_sub(start)), "  ".repeat(depth as usize));
    }
    let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros());
    let _ = writeln!(out, "startup: first frame at {}.{:03} ms (wall clock, since 1970)", wall / 1000, wall % 1000);
    out
}
