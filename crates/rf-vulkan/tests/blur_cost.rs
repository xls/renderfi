//! What a blur costs on the GPU: the GPU time of a frame with a blur
//! (`filter: blur()` on a layer, `backdrop-filter: blur()`) minus the time of
//! the same frame without it, from the GPU's timestamps. Run it by hand:
//!
//! ```sh
//! cargo test --release -p rf-vulkan --test blur_cost -- --ignored --nocapture
//! ```

use rf_render::effect::{FilterOp, Layer, filter};
use rf_render::{DisplayList, Fill, Radii, Rect};
use rf_text::FontCollection;
use rf_trace::LaneKind;
use rf_vulkan::{VulkanOptions, VulkanRenderer};

const SIZE: (u32, u32) = (1600, 1000);
/// The blurred area.
const AREA: Rect = Rect { x: 100.0, y: 100.0, width: 1400.0, height: 800.0 };

/// Hard edges, thin lines and colours under the blur.
fn content(dl: &mut DisplayList) {
    dl.rect(Rect::new(0.0, 0.0, SIZE.0 as f32, SIZE.1 as f32), 0.0, Fill::Solid(0xFF20_2428));
    for i in 0..80 {
        let x = (i % 10) as f32 * 160.0;
        let y = (i / 10) as f32 * 125.0;
        dl.rect(Rect::new(x + 10.0, y + 10.0, 100.0, 60.0), 8.0, Fill::Solid(0xFF00_0000 | (i * 0x0A_1F37) & 0xFF_FFFF));
        dl.rect(Rect::new(x, y + 90.0, 150.0, 1.0), 0.0, Fill::Solid(0xFFF0_F0F0));
    }
}

/// The GPU time (microseconds) of the frames of `list`: the tenth of the
/// fastest frames (the GPU clock changes with the load).
fn gpu_time(gpu: &mut VulkanRenderer, list: &DisplayList) -> f64 {
    let fonts = FontCollection::new();
    for _ in 0..20 {
        gpu.draw_offscreen(list, &fonts, SIZE.0, SIZE.1, 1.0, 0xFF00_0000, false).unwrap();
    }
    rf_trace::set_enabled(true);
    let mut collector = rf_trace::Collector::new(60.0);
    rf_trace::frame_mark();
    for _ in 0..120 {
        gpu.draw_offscreen(list, &fonts, SIZE.0, SIZE.1, 1.0, 0xFF00_0000, false).unwrap();
        rf_trace::frame_mark();
    }
    gpu.collect_gpu_timing();
    collector.collect();
    rf_trace::set_enabled(false);
    let c = collector.capture();
    let lane = c.threads.iter().find(|t| t.kind == LaneKind::Gpu && !t.is_empty()).expect("a GPU lane");
    let mut times: Vec<f64> = lane.rows[0].iter().filter(|z| c.name(z.name) == "gpu.frame").map(|z| z.duration() as f64 / 1e3).collect();
    times.sort_by(f64::total_cmp);
    times[times.len() / 10]
}

#[test]
#[ignore]
fn blur_cost() {
    let Ok(mut gpu) = VulkanRenderer::new(&VulkanOptions::default()) else {
        eprintln!("SKIPPED: no Vulkan device");
        return;
    };
    if gpu.gpu_timing().is_none() {
        eprintln!("SKIPPED: no timestamp queries");
        return;
    }
    let mut plain = DisplayList::new();
    content(&mut plain);
    // warm the GPU up
    let mut heavy = DisplayList::new();
    content(&mut heavy);
    heavy.backdrop(AREA, Radii::uniform(0.0), filter([FilterOp::Blur(4.0)]), None);
    let start = renderfi::time::Instant::now();
    while start.elapsed().as_secs_f64() < 2.0 {
        gpu_time(&mut gpu, &heavy);
    }
    let base = gpu_time(&mut gpu, &plain);
    println!("{}: the frame without a blur takes {base:.1} us", gpu.device_name());
    println!("sigma | layer blur us | backdrop blur us");
    for sigma in [1.0, 2.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0, 64.0] {
        let mut layer = DisplayList::new();
        layer.rect(Rect::new(0.0, 0.0, SIZE.0 as f32, SIZE.1 as f32), 0.0, Fill::Solid(0xFF20_2428));
        layer.push_layer(Layer { filter: Some(filter([FilterOp::Blur(sigma)])), ..Layer::new(AREA) });
        content(&mut layer);
        layer.pop_layer();
        let mut backdrop = DisplayList::new();
        content(&mut backdrop);
        backdrop.backdrop(AREA, Radii::uniform(0.0), filter([FilterOp::Blur(sigma)]), None);
        let (a, b) = (gpu_time(&mut gpu, &layer) - base, gpu_time(&mut gpu, &backdrop) - base);
        println!("{sigma:>5} | {a:>13.1} | {b:>16.1}");
    }
}
