//! What it costs to open the viewer after the app recorded in the
//! background for a while, without a window.
//!
//!   cargo run --release -p rf-profiler --example open_bench
//!
//! A small app with `RF_ZONES` zones of its own per frame (default 300)
//! and a wait of `RF_WAIT_MS` per frame (default 3: about 240 frames a
//! second) runs for `RF_SECONDS` seconds (default 10) with the profiler recording in the background
//! (`Options::background`), the viewer closed. Then the viewer opens, and
//! the bench prints the time of the turn of the loop that opens it and of
//! the next turns, in steps: `frame` (`Profiler::frame`: gather, refresh,
//! style and layout of the viewer), `list` (the viewer's display list: its
//! widgets paint) and `gpu` (the app and the viewer drawn offscreen on the
//! GPU, when there is one).

use renderfi::{Input, Ui};
use rf_profiler::{Options, Profiler};
use rf_trace::zone;
use rf_vulkan::{VulkanOptions, VulkanRenderer};
use renderfi::time::Instant;
use std::time::Duration;

const W: f32 = 1280.0;
const H: f32 = 800.0;

const APP: &str = r##"
<box id="app" style="flex-direction: column; padding: 20; gap: 8; background-color: #1d1f23; color: #d8dbe0">
  <text id="title" style="font-size: 24">Recording</text>
  <box id="grid" style="flex-direction: row; flex-wrap: wrap; gap: 6"/>
</box>"##;

/// `RF_ZONES`: the app's own zones per frame (default 300).
fn zones_per_frame() -> u32 {
    std::env::var("RF_ZONES").ok().and_then(|s| s.parse().ok()).unwrap_or(300)
}

/// `RF_WAIT_MS`: the wait of a frame (default 3: about 240 frames a second).
fn wait_ms() -> u64 {
    std::env::var("RF_WAIT_MS").ok().and_then(|s| s.parse().ok()).unwrap_or(3)
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// One turn of the app's loop: its work, the viewer, a draw, the frame
/// mark. Returns the times of the viewer's steps.
fn turn(ui: &mut Ui, profiler: &mut Profiler, gpu: &mut Option<VulkanRenderer>, frame: u64) -> [f64; 3] {
    {
        zone!("app.update");
        // the app's own work: many small zones, as a real app has
        for i in 0..zones_per_frame() {
            zone!("app.item");
            if i % 4 == 0 {
                zone!("app.item.part");
                std::hint::black_box(i);
            }
        }
        let title = ui.find("title").unwrap();
        ui.set(title, renderfi::atoms::TEXT, format!("frame {frame}")).unwrap();
        ui.input(Input::PointerMove { x: (frame % 1000) as f32, y: 100.0 });
    }
    let t = Instant::now();
    profiler.frame(ui);
    let frame_ms = ms(t.elapsed());
    let (list, fonts) = ui.prepare_frame(W, H);
    let (mut list_ms, mut gpu_ms) = (0.0, 0.0);
    match (gpu.as_mut(), profiler.overlay()) {
        (Some(gpu), Some(rf_profiler::OverlayFrame { ui: viewer, mut lane })) => {
            let t = Instant::now();
            let over = {
                let _lane = lane.enter();
                viewer.prepare_frame(W, H).0
            };
            list_ms = ms(t.elapsed());
            let t = Instant::now();
            let over = rf_vulkan::Overlay { list: over, lane: &mut lane };
            gpu.draw_offscreen_with_overlay(list, Some(over), fonts, W as u32, H as u32, 1.0, 0xFF00_0000, false).expect("gpu frame");
            gpu_ms = ms(t.elapsed());
        }
        (Some(gpu), None) => gpu.draw_offscreen(list, fonts, W as u32, H as u32, 1.0, 0xFF00_0000, false).expect("gpu frame"),
        (None, Some(rf_profiler::OverlayFrame { ui: viewer, mut lane })) => {
            let t = Instant::now();
            let _lane = lane.enter();
            viewer.prepare_frame(W, H);
            list_ms = ms(t.elapsed());
        }
        (None, None) => {}
    }
    rf_trace::frame_mark();
    [frame_ms, list_ms, gpu_ms]
}

fn main() {
    let seconds: f64 = std::env::var("RF_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let mut ui = Ui::new();
    let root = ui.load_markup(APP).unwrap();
    ui.set_root(root).unwrap();
    let grid = ui.find("grid").unwrap();
    for i in 0..200 {
        let cell = ui.load_markup(&format!(r#"<box style="width: 50; height: 20; background-color: #383b42"><text>{i}</text></box>"#)).unwrap();
        ui.append_child(grid, cell).unwrap();
    }
    let options = Options { background: true, open_at_start: false, modal: false, ..Options::default() };
    let mut profiler = Profiler::with_options(&mut ui, options).unwrap();
    let mut gpu = VulkanRenderer::new(&VulkanOptions::default()).ok();
    println!("gpu: {}", if gpu.is_some() { "yes" } else { "no (the display lists only)" });
    rf_trace::set_thread_name("main");
    let start = Instant::now();
    let mut frame = 0u64;
    // the app records with the viewer closed
    while start.elapsed().as_secs_f64() < seconds {
        {
            zone!("loop.wait");
            std::thread::sleep(Duration::from_millis(wait_ms()));
        }
        ui.set_time(start.elapsed().as_secs_f64());
        turn(&mut ui, &mut profiler, &mut gpu, frame);
        frame += 1;
    }
    let capture = profiler.capture();
    println!("recorded {frame} frames in {seconds} s: {} zones in the trace, {} frames in the history", capture.zone_count(), profiler.frame_history().len());
    let t = Instant::now();
    profiler.open(&mut ui).unwrap();
    println!("open (build the nodes): {:.2} ms", ms(t.elapsed()));
    for i in 0..6 {
        ui.set_time(start.elapsed().as_secs_f64());
        let [f, l, g] = turn(&mut ui, &mut profiler, &mut gpu, frame);
        frame += 1;
        println!("turn {i}: frame {f:.2} ms, list {l:.2} ms, gpu {g:.2} ms, all {:.2} ms", f + l + g);
        std::thread::sleep(Duration::from_millis(12));
    }
}
