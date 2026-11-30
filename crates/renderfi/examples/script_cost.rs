//! What the logic of a handler costs in Rust: the numbers to compare with
//! the script hosts (`rf_qjs_host --bench`, `rf_as_host --bench`).
//!
//!   cargo run --release -p renderfi --example script_cost
//!
//! It times the same work as the hosts do:
//! - a handler that writes 1 000 signals by path (`bench.v0` ... `bench.v999`);
//! - the same with 1 000 typed handles (`Signal<i64>`);
//! - 1 000 texts that read the signals: the writes, then the update;
//! - a loop of plain arithmetic with 10 000 000 steps.
//!
//! docs/guide/typescript.md has the numbers of one machine.

use renderfi::{SignalOp, Ui, Value};
use std::hint::black_box;
use rf_util::time::Instant;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn time(runs: usize, mut f: impl FnMut()) -> f64 {
    let mut ms = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t = Instant::now();
        f();
        ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    median(ms)
}

fn compute(n: i64) -> i64 {
    let mut s: i64 = 0;
    for i in 0..n {
        s = (s + i * i) % 1_000_003;
    }
    s
}

fn main() {
    let mut ui = Ui::with_threads(1);
    let paths: Vec<String> = (0..1000).map(|i| format!("bench.v{i}")).collect();
    let by_path = time(50, || {
        for (i, p) in paths.iter().enumerate() {
            ui.write_signals(vec![SignalOp::Set(p.clone(), Value::Int(i as i64))]).unwrap();
        }
    });
    let handles: Vec<_> = (0..1000).map(|i| ui.signal(&format!("bench.h{i}"), 0i64)).collect();
    let by_handle = time(50, || {
        for (i, h) in handles.iter().enumerate() {
            h.set(&mut ui, i as i64);
        }
    });
    // the native part: 1 000 texts read the signals; a handler changes all
    // of them, then the update restyles and lays out what changed
    let mut markup = String::from(r#"<box style="flex-direction: column">"#);
    for i in 0..1000 {
        markup.push_str(&format!("<text>{{bench.v{i}}}</text>"));
    }
    markup.push_str("</box>");
    let root = ui.load_markup(&markup).expect("the markup loads");
    ui.set_root(root).unwrap();
    ui.update(1024.0, 768.0);
    let (mut handler, mut updates) = (Vec::new(), Vec::new());
    for run in 1..=20i64 {
        let t = Instant::now();
        for (i, p) in paths.iter().enumerate() {
            ui.write_signals(vec![SignalOp::Set(p.clone(), Value::Int(i as i64 + run * 1000))]).unwrap();
        }
        let t1 = Instant::now();
        ui.update(1024.0, 768.0);
        handler.push((t1 - t).as_secs_f64() * 1000.0);
        updates.push(t1.elapsed().as_secs_f64() * 1000.0);
    }
    let loop_ms = time(5, || {
        black_box(compute(black_box(10_000_000)));
    });
    println!("rust (renderfi::Ui)");
    println!("handler: 1000 x write_signals(Set(path, i)):   {by_path:8.3} ms");
    println!("handler: 1000 x Signal<i64>::set:              {by_handle:8.3} ms");
    println!("1000 texts read them: the handler, then update: {:6.3} ms + {:.3} ms", median(handler), median(updates));
    println!("plain loop, 10 000 000 steps:                  {loop_ms:8.1} ms");
}
