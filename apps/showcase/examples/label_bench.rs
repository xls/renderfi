//! What a frame costs in which only the frame rate label of the showcase
//! changes, in a small window (the tagline next to it is cut with "…").
//!
//!   cargo run --release -p showcase --example label_bench
//!
//! The showcase is loaded with no window. Each frame sets a new text for
//! the label (`perf.line`), updates and makes the display list. It prints
//! the median times of the update and of the display list, for a small
//! and a large window. Nothing is shown.

use rf_widgets::skin::Scheme;
use renderfi::time::Instant;

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    for (w, h) in [(700.0f32, 450.0f32), (1600.0, 1000.0)] {
        let mut ui = showcase::new_ui(Some(1));
        ui.set_time(0.0);
        let mut app = showcase::load_named(&mut ui, "default", Scheme::Dark);
        for _ in 0..6 {
            app.frame(&mut ui);
            ui.update(w, h);
            ui.prepare_frame(w, h);
        }
        let (mut update, mut list) = (Vec::new(), Vec::new());
        for k in 0..600 {
            ui.set_data("perf.line", format!("{:>3} fps {:>5.1} ms  1 copy  {:>5} nodes", 200 + k % 40, 1.0 + (k % 17) as f32 * 0.1, 500 + k % 3));
            let t = Instant::now();
            app.frame(&mut ui);
            ui.update(w, h);
            // (the first frames fill the caches)
            if k >= 100 {
                update.push(t.elapsed().as_nanos() as f64 / 1000.0);
            }
            let t = Instant::now();
            ui.prepare_frame(w, h);
            if k >= 100 {
                list.push(t.elapsed().as_nanos() as f64 / 1000.0);
            }
        }
        println!("showcase {w} x {h}, {} nodes: the frame rate label changes: update {:.1} us, display list {:.1} us", ui.context().tree().iter().count(), median(&mut update), median(&mut list));
    }
}
