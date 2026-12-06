//! The budget of a hover frame: what one pointer move from row to row may
//! cost, from the input to the frame the GPU gets. The test fails when a
//! change makes a hover frame cost more.
//!
//! The limits are counts, so they hold on any machine: nodes styled,
//! instances made again by the GPU builder, bytes of instance data that
//! change, pixels of the window that are drawn again. The time of a frame
//! is printed; its limit is checked by an ignored test, on a quiet
//! machine (other work on a test machine makes any time limit fail now
//! and then):
//!
//!   cargo test --release -p renderfi --test hover_budget -- --nocapture
//!   cargo test --release -p renderfi --test hover_budget -- --ignored --nocapture
//!
//! No window and no GPU: the frame is built by `rf_render::gpu::Builder`,
//! the part of the GPU renderers that is the same for every GPU API.

use renderfi::{Input, Ui};
use rf_util::time::Instant;

const W: f32 = 1280.0;
const H: f32 = 800.0;

/// Nodes styled in a hover frame: the row that lost the pointer and the
/// row that got it (and at most their text).
const STYLED: usize = 4;
/// Instances the GPU builder makes again in a hover frame. The rows on
/// screen are small pieces of the display list that are walked again
/// (about 40 rows of 12 instances); the panels with many instances are
/// not.
const NEW_INSTANCES: usize = 700;
/// Bytes of instance and clip data that differ from the frame before: two
/// rows.
const CHANGED_BYTES: usize = 6 * 1024;
/// The share of the window's pixels that are drawn again: two rows.
const DAMAGE: f64 = 0.03;
/// Microseconds for input, update, display list and GPU builder together
/// (median, release build; the ignored test). A hover frame takes about
/// 25 here.
const MICROS: f64 = 400.0;

const STYLE: &str = r#"
.app { flex-direction: row; width: 100%; height: 100%; background: #16181d; color: #d8dbe2; font-size: 13 }
.side { width: 300; flex-shrink: 0; flex-direction: column; overflow: scroll; background: #1a1c22 }
.row { flex-direction: row; height: 20; padding: 0 8; align-items: center; gap: 6; flex-shrink: 0 }
.row:hover { background: #2a2f3a }
.dot { width: 9; height: 9; border-radius: 5; background: #4a90d9 }
.cells { flex-grow: 1; flex-basis: 0; min-width: 0; flex-direction: row; flex-wrap: wrap; align-content: flex-start; gap: 4; padding: 8; overflow: hidden }
.cell { width: 44; height: 28; border-radius: 5; background: #2c3140; border: 1 solid #454c60; align-items: center; justify-content: center; font-size: 10 }
"#;

fn markup() -> String {
    let mut s = String::from("<box class=\"app\"><box class=\"side\">");
    for i in 0..400 {
        s.push_str(&format!("<box class=\"row\"><box class=\"dot\"/><text>Row number {i}</text></box>"));
    }
    s.push_str("</box><box class=\"cells\">");
    for i in 0..1200 {
        s.push_str(&format!("<box class=\"cell\"><text>{i}</text></box>"));
    }
    s.push_str("</box></box>");
    s
}

#[test]
fn a_hover_frame_stays_inside_its_budget() {
    hover_frames();
}

/// The time budget, on a quiet machine.
#[test]
#[ignore = "a time limit: run it on a quiet machine with --ignored"]
fn a_hover_frame_is_fast() {
    let median = hover_frames();
    if !cfg!(debug_assertions) {
        assert!(median <= MICROS, "a hover frame takes {median:.1} us (median of 300), the budget is {MICROS} us");
    }
}

/// 300 hover frames, each checked against the count budgets. Returns the
/// median time of a frame in microseconds.
fn hover_frames() -> f64 {
    let mut ui = Ui::with_threads(0);
    ui.set_time(0.0);
    ui.set_stylesheet("app", STYLE).unwrap();
    let root = ui.load_markup(&markup()).unwrap_or_else(|e| panic!("markup: {e:#?}"));
    ui.set_root(root).unwrap();
    let mut gpu = rf_render::gpu::Builder::new(Default::default());
    gpu.set_keep(true);
    let mut frame = |ui: &mut Ui, event: Option<Input>| {
        let t = Instant::now();
        if let Some(e) = event {
            ui.input(e);
        }
        let styled = ui.update(W, H).styled;
        let (list, fonts) = ui.prepare_frame(W, H);
        let all = gpu.build(list, fonts, W as u32, H as u32, 1.0).instances.len();
        let micros = t.elapsed().as_nanos() as f64 / 1000.0;
        gpu.uploads_done();
        let changed = gpu.changed();
        let bytes = changed.instances.1.saturating_sub(changed.instances.0) as usize * 48 + changed.clips.1.saturating_sub(changed.clips.0) as usize * 128;
        let damage = gpu.damage().map_or(1.0, |rects| rects.iter().map(|r| r.area()).sum::<u64>() as f64 / (W * H) as f64);
        (styled, all, all - gpu.stats().kept_instances, bytes, damage, micros)
    };
    // the first frames make the pieces of the display list
    for _ in 0..4 {
        frame(&mut ui, None);
    }
    // (a part of the display list is kept from the second list on that has
    // it unchanged, and the builder keeps its instances from then on: the
    // first moves of the pointer make these)
    for row in 0..6 {
        frame(&mut ui, Some(Input::PointerMove { x: 100.0, y: 10.0 + 20.0 * row as f32 }));
    }
    let mut times = Vec::new();
    let mut worst = (0, 0, 0, 0.0f64);
    for i in 0..300 {
        let k = i % 60;
        let row = if k < 30 { k } else { 60 - k };
        let (styled, all, new, bytes, damage, micros) = frame(&mut ui, Some(Input::PointerMove { x: 100.0, y: 10.0 + 20.0 * row as f32 }));
        assert!(all > 2000, "the frame has {all} instances: the test's window should be full");
        // (the pointer stays on a row at the ends of its way: nothing changes there)
        assert!(styled <= STYLED, "frame {i}: {styled} nodes were styled, the budget is {STYLED}");
        assert!(new <= NEW_INSTANCES, "frame {i}: the GPU builder made {new} of {all} instances again, the budget is {NEW_INSTANCES}");
        assert!(bytes <= CHANGED_BYTES, "frame {i}: {bytes} bytes of instance and clip data changed, the budget is {CHANGED_BYTES}");
        assert!(damage <= DAMAGE, "frame {i}: {:.1}% of the window is drawn again, the budget is {:.1}%", damage * 100.0, DAMAGE * 100.0);
        worst = (worst.0.max(styled), worst.1.max(new), worst.2.max(bytes), worst.3.max(damage));
        times.push(micros);
    }
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!(
        "hover frame: median {median:.1} us (budget {MICROS}); worst: {} nodes styled (budget {STYLED}), {} instances made again (budget {NEW_INSTANCES}), {} bytes changed (budget {CHANGED_BYTES}), {:.2}% of the window drawn again (budget {:.1}%)",
        worst.0,
        worst.1,
        worst.2,
        worst.3 * 100.0,
        DAMAGE * 100.0
    );
    assert!(worst.0 > 0 && worst.2 > 0 && worst.3 > 0.0, "the hover changed nothing: the test tests nothing");
    median
}
