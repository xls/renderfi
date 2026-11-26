//! What a zone costs: with tracing off, with tracing on, and for the
//! collector to read the records.
//!
//!   cargo run --release -p rf-trace --example overhead
//!
//! Add `--features disable` to see the macros compiled out.

use std::hint::black_box;
use std::time::Instant;

#[inline(never)]
fn plain(i: u64) -> u64 {
    black_box(i)
}

#[inline(never)]
fn traced(i: u64) -> u64 {
    rf_trace::zone!("bench zone");
    black_box(i)
}

#[inline(never)]
fn counted(i: u64) -> u64 {
    rf_trace::counter!("bench counter", i);
    black_box(i)
}

/// The best of a few runs, in ns per call.
fn measure(n: u64, f: fn(u64) -> u64) -> f64 {
    (0..7)
        .map(|_| {
            let t = Instant::now();
            let mut sum = 0u64;
            for i in 0..n {
                sum = sum.wrapping_add(f(i));
            }
            black_box(sum);
            t.elapsed().as_nanos() as f64 / n as f64
        })
        .fold(f64::MAX, f64::min)
}

fn main() {
    let base = measure(20_000_000, plain);
    println!("empty call:                     {base:6.2} ns");
    let off = measure(20_000_000, traced);
    println!("zone, tracing off:              {off:6.2} ns  (+{:.2} ns)", off - base);
    let off = measure(20_000_000, counted);
    println!("counter, tracing off:           {off:6.2} ns  (+{:.2} ns)", off - base);

    rf_trace::set_enabled(true);
    println!("clock: {}", if rf_trace::clock::uses_tsc() { "TSC" } else { "Instant" });
    let mut collector = rf_trace::Collector::new(1.0);
    // fewer calls than the ring holds, so the collector sees them all
    let n = rf_trace::RING_RECORDS as u64 / 2;
    let on = measure(n, traced);
    println!("zone, tracing on:               {on:6.2} ns  (+{:.2} ns)", on - base);
    let on = measure(n, counted);
    println!("counter, tracing on:            {on:6.2} ns  (+{:.2} ns)", on - base);
    collector.collect();
    for _ in 0..n {
        traced(0);
    }
    let t = Instant::now();
    let records = collector.collect();
    println!("collect:                        {:6.2} ns per record ({records} records)", t.elapsed().as_nanos() as f64 / records.max(1) as f64);
    rf_trace::set_enabled(false);
}
