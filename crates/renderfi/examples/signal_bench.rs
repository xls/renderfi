//! What a write of a signal costs, in a UI with 100,000 bindings.
//!
//!   cargo run --release -p renderfi --example signal_bench
//!   cargo run --release -p renderfi --example signal_bench -- 20000     # the number of bindings
//!
//! The UI has many text nodes. Each reads one signal: a few signals have
//! 1, 100 or 10,000 readers, the others have one reader each. The bench
//! writes one signal and flushes, many times, and prints the time of one
//! write with its flush and what the flush did (expressions that ran,
//! properties that were set). The time must follow the readers of the
//! written signal, not the number of bindings in the UI.
//!
//! It also prints: an idle flush (nothing written), an equal write, 100
//! writes of one signal before one flush, a write to a field of a row of a
//! list of 10,000 rows with a `count(...)` over it, and a read of a
//! computed signal after a write. Nothing is shown: there is no window.
//! The numbers of 2026-11-29 are in docs/perf-log.md.

use renderfi::{Row, SignalStats, Ui};
use rf_util::time::Instant;

/// The median time of `f` over `n` runs, in nanoseconds.
fn median(n: usize, mut f: impl FnMut(usize)) -> f64 {
    let mut times: Vec<f64> = (0..n)
        .map(|i| {
            let t = Instant::now();
            f(i);
            t.elapsed().as_nanos() as f64
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[n / 2]
}

fn since(ui: &Ui, before: SignalStats, runs: usize) -> String {
    let s = ui.signal_stats();
    format!("{:>6} expressions, {:>6} property sets per flush", (s.evaluations - before.evaluations) / runs as u64, (s.property_sets - before.property_sets) / runs as u64)
}

fn row(name: &str, ns: f64, note: &str) {
    let time = if ns >= 1_000_000.0 { format!("{:.2} ms", ns / 1e6) } else if ns >= 1000.0 { format!("{:.2} us", ns / 1e3) } else { format!("{ns:.0} ns") };
    println!("{name:<52} {time:>10}   {note}");
}

fn main() {
    let total: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(100_000);
    // readers per signal: 10,000 and 100 twice (a plain path and an
    // expression), 1, and one reader each for the rest
    let groups: [(&str, usize, bool); 5] = [("big.plain", 10_000, false), ("big.expr", 10_000, true), ("mid.plain", 100, false), ("mid.expr", 100, true), ("one.expr", 1, true)];
    let mut markup = String::with_capacity(total * 32);
    markup.push_str("<box style=\"flex-direction: column\">");
    let mut made = 0;
    for (path, readers, expr) in groups {
        for _ in 0..readers.min(total.saturating_sub(made)) {
            markup.push_str(&if expr { format!("<text>{{{path} + 1}}</text>") } else { format!("<text text={{{path}}}/>") });
            made += 1;
        }
    }
    let singles = total.saturating_sub(made);
    for i in 0..singles {
        markup.push_str(&format!("<text text={{s.v{i}}}/>"));
    }
    markup.push_str("</box>");

    let mut ui = Ui::with_threads(1);
    let t = Instant::now();
    let root = ui.load_markup(&markup).expect("the markup loads");
    ui.set_root(root).unwrap();
    let load = t.elapsed();
    for (path, _, _) in groups {
        ui.set_data(path, 0);
    }
    for i in 0..singles {
        ui.set_data(&format!("s.v{i}"), 0);
    }
    let t = Instant::now();
    ui.flush_signals();
    let first = t.elapsed();
    let stats = ui.signal_stats();
    println!("{} bindings, {} signals: load {:.1} ms, first flush of all {:.1} ms\n", stats.bindings, stats.signals, load.as_secs_f64() * 1e3, first.as_secs_f64() * 1e3);

    const RUNS: usize = 200;
    // an idle flush: what every frame pays when nothing was written
    row("idle flush (nothing written)", median(20_000, |_| {
        ui.flush_signals();
    }), "one check");
    // an equal write
    ui.set_data("mid.plain", 7);
    ui.flush_signals();
    row("equal write and flush", median(20_000, |_| {
        ui.set_data("mid.plain", 7);
        ui.flush_signals();
    }), "the value is the same: nothing more");
    println!();
    for (path, readers, expr) in groups {
        let before = ui.signal_stats();
        let ns = median(RUNS, |i| {
            ui.set_data(path, i as i64 + 10);
            ui.flush_signals();
        });
        row(&format!("write + flush: {readers:>6} readers ({})", if expr { "expressions" } else { "plain paths" }), ns, &since(&ui, before, RUNS));
    }
    println!();
    // many writes of one signal, one flush
    let before = ui.signal_stats();
    let ns = median(RUNS, |i| {
        for k in 0..100 {
            ui.set_data("mid.expr", (i * 100 + k) as i64);
        }
        ui.flush_signals();
    });
    row("100 writes of one signal (100 readers), one flush", ns, &since(&ui, before, RUNS));

    // a typed handle: no path lookup
    let handle = ui.signal::<i64>("one.expr", 0);
    let ns = median(20_000, |i| {
        handle.set(&mut ui, i as i64);
        ui.flush_signals();
    });
    row("typed handle: write + flush, 1 reader", ns, "no lookup of the path");

    // a computed signal: stale at the write, computed at the read
    ui.set_data("cart.price", 3);
    ui.set_data("cart.qty", 2);
    ui.set_computed("cart.total", "cart.price * cart.qty").unwrap();
    let ns = median(20_000, |i| {
        ui.set_data("cart.qty", i as i64);
        std::hint::black_box(ui.data("cart.total"));
    });
    row("write, then read a computed signal", ns, "computed once, at the read");

    // a list of 10,000 rows and a count over them: one field of one row changes
    let rows: Vec<Row> = (0..10_000).map(|i| Row::new(format!("r{i}")).with("done", i % 3 == 0).with("title", format!("row {i}"))).collect();
    ui.set_list("rows", rows);
    let label = ui.add(Some(root), "text", "").unwrap();
    ui.bind(label, "text", "count(rows, \"done\") + \" of \" + len(rows)").unwrap();
    ui.flush_signals();
    let before = ui.signal_stats();
    let ns = median(RUNS, |i| {
        ui.set_data("rows.r5.done", i % 2 == 0);
        ui.flush_signals();
    });
    row("one field of a row, count() over 10,000 rows", ns, &since(&ui, before, RUNS));
    let before = ui.signal_stats();
    let ns = median(RUNS, |i| {
        ui.set_data("rows.r5.title", format!("title {i}"));
        ui.flush_signals();
    });
    row("a field that count() does not read (the list is read)", ns, &since(&ui, before, RUNS));
}
