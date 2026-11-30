//! Bug hunt: an endless loop in the graph editor. This test is alone in
//! its file: when the bug hits, a watchdog ends the whole test process
//! (the loop also eats memory fast, so it cannot be left running).

mod common;

use common::{DARK, Harness};
use renderfi::Modifiers;
use timeline::{Mode, demo};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use renderfi::time::Instant;

const ALT: Modifiers = Modifiers { shift: false, ctrl: false, alt: true, logo: false };

/// Resident memory of this process in bytes (Linux; 0 elsewhere).
fn resident() -> u64 {
    std::fs::read_to_string("/proc/self/statm").ok().and_then(|s| s.split_whitespace().nth(1).and_then(|p| p.parse::<u64>().ok())).map_or(0, |pages| pages * 4096)
}

/// BUG: Alt+wheel over the graph zooms the value range with no limit
/// (`graph_wheel`: `new_span = span * exp(dy * 0.004)`). The grid of the
/// graph then draws its value lines with
/// `while value <= high { ...; lines.push(value); value += step; }`.
/// Once the range is smaller than the float spacing of the values
/// (about 37 decades of zoom: 75 wheel notches, or a few fast touchpad
/// swipes), `value += step` does not change `value` any more: the loop
/// never ends and `lines` grows until the memory is gone.
#[test]
#[ignore = "bug: zooming the graph values in far enough hangs the graph grid loop (and eats all memory)"]
fn graph_value_zoom_has_no_limit() {
    let step = Arc::new(AtomicU64::new(0));
    let seen = step.clone();
    // the watchdog: no step done for 3 seconds, or the memory grows a lot
    std::thread::spawn(move || {
        let start_mem = resident();
        let (mut last, mut at) = (0, Instant::now());
        loop {
            std::thread::sleep(Duration::from_millis(20));
            let now = seen.load(Ordering::Relaxed);
            if now == u64::MAX {
                return;
            }
            if now != last {
                (last, at) = (now, Instant::now());
            }
            let grown = resident().saturating_sub(start_mem);
            if at.elapsed() > Duration::from_secs(3) || grown > 600 << 20 {
                eprintln!("HANG: the graph did not come back from wheel event {last} after {:?}; the process grew by {} MiB. The test process ends now.", at.elapsed(), grown >> 20);
                std::process::exit(3);
            }
        }
    });
    let mut h = Harness::new(demo::timeline(), DARK, 1600.0, 560.0);
    h.click(h.center(h.node("tl-mode-graph")));
    assert_eq!(h.view.mode(), Mode::Graph);
    let view = h.rect(h.node("tl-view"));
    let at = (view.x + view.width / 2.0, view.y + view.height / 2.0);
    // out a little, then in, in steps of about 8 notches; then the other way
    let mut n = 0;
    for dy in [1000.0f32, -1000.0] {
        for _ in 0..3 {
            n += 1;
            step.store(n, Ordering::Relaxed);
            h.wheel(at, dy, ALT);
        }
        for _ in 0..16 {
            n += 1;
            step.store(n, Ordering::Relaxed);
            h.wheel(at, -dy, ALT);
        }
        for _ in 0..13 {
            n += 1;
            step.store(n, Ordering::Relaxed);
            h.wheel(at, dy, ALT);
        }
    }
    step.store(u64::MAX, Ordering::Relaxed);
}
