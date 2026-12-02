//! What a GPU frame of each demo of the showcase is made of: draw calls,
//! render passes, pipeline and texture binds, instances, overdraw. No GPU
//! is needed: `rf_render::gpu::FrameCounter` builds the frames and counts.
//! Each demo is counted twice, as the renderer builds it now and with the
//! three changes of the mobile GPU pass turned off (docs/perf-log.md), so
//! the list shows which pages they reach. Run it by hand:
//!
//! ```sh
//! cargo test --release -p showcase --test gpu_counts -- --ignored --nocapture
//! ```

use rf_render::gpu::{BuilderOptions, FrameCounter, RenderStats};
use rf_widgets::skin::Scheme;
use showcase::demos::DEMOS;

#[test]
#[ignore = "a measurement"]
fn gpu_counts_of_every_demo() {
    let (w, h) = showcase::SIZE;
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    let mut show = showcase::load_named(&mut ui, "default", Scheme::Dark);
    let counter = |old: bool| {
        let mut c = FrameCounter::new(BuilderOptions::default(), true);
        // every frame in full: the numbers of a whole page
        c.set_keep(false);
        if old {
            let b = c.builder_mut();
            b.set_shadow_holes(false);
            b.set_background_clears(false);
            b.set_merge_passes(false);
        }
        c
    };
    let (mut before, mut now) = (counter(true), counter(false));
    let mut time = 0.0;
    let mut sums = [(0usize, 0usize, 0.0f64); 2];
    let mut reached = [0usize; 3];
    println!("\n{} demos at {w} x {h} px; each line: before -> now", DEMOS.len());
    println!("{:<34} {:>11} {:>9} {:>11} {:>11} {:>13}", "demo", "draws", "passes", "pipelines", "instances", "overdraw");
    for (i, demo) in DEMOS.iter().enumerate() {
        show.open(&mut ui, i);
        if show.is_gated() {
            continue;
        }
        // let the page settle: a few frames of its animations
        for _ in 0..6 {
            time += 1.0 / 60.0;
            ui.set_time(time);
            ui.update(w, h);
            // (a demo may ask for another update in every frame: a few are enough)
            for _ in 0..4 {
                if !show.frame(&mut ui) {
                    break;
                }
                ui.update(w, h);
            }
        }
        let (list, fonts) = ui.prepare_frame(w, h);
        let a: RenderStats = before.frame(list, fonts, w as u32, h as u32, 1.0, 0xFF00_0000);
        let b: RenderStats = now.frame(list, fonts, w as u32, h as u32, 1.0, 0xFF00_0000);
        let (oa, ob) = (before.coverage().overdraw(), now.coverage().overdraw());
        // (the background rectangle stays in the list: take it out of the overdraw when it is not drawn)
        let cleared = now.builder().frame().background.is_some();
        let ob = if cleared { ob - 1.0 } else { ob };
        println!(
            "{:<34} {:>4} -> {:<4} {:>3} -> {:<3} {:>4} -> {:<4} {:>4} -> {:<4} {:>5.2} -> {:<5.2}",
            demo.id, a.draw_calls, b.draw_calls, a.render_passes, b.render_passes, a.pipeline_switches, b.pipeline_switches, a.instances, b.instances, oa, ob
        );
        for (sum, (s, o)) in sums.iter_mut().zip([(a, oa), (b, ob)]) {
            *sum = (sum.0 + s.draw_calls, sum.1 + s.render_passes, sum.2 + o);
        }
        reached[0] += cleared as usize;
        reached[1] += (b.instances > a.instances) as usize;
        reached[2] += (b.render_passes < a.render_passes) as usize;
    }
    let n = DEMOS.len() as f64;
    println!("\nmean of a demo, before -> now: draws {:.1} -> {:.1}, passes {:.1} -> {:.1}, overdraw {:.2} -> {:.2}", sums[0].0 as f64 / n, sums[1].0 as f64 / n, sums[0].1 as f64 / n, sums[1].1 as f64 / n, sums[0].2 / n, sums[1].2 / n);
    println!("demos with a background taken as the clear color: {}; with a shadow drawn around its box: {}; with fewer passes: {}", reached[0], reached[1], reached[2]);
}
