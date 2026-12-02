//! What a frame costs on the GPU for pages a phone app has: a feed of
//! cards with pictures, the same feed under bars of glass (backdrop
//! filters), a page of text, a settings list, and boxes with group
//! opacity. Each page scrolls; for each the test prints the draw calls,
//! the render passes, the pipeline and texture binds, the overdraw, the
//! bytes written, and the times (CPU: build and record; GPU: from its
//! timestamps). Run it by hand, before and after a change of the renderer:
//!
//! ```sh
//! cargo test --release -p rf-vulkan --test frame_costs -- --ignored --nocapture
//! ```
//!
//! `RF_COSTS=feed,glass` runs only the pages named. `RF_COSTS_COMPARE=now,whole-shadows`
//! measures variants of the renderer in turns (see `setup`), `RF_COSTS_ROUNDS=5`
//! as many times, and prints the best time of each: use it on a machine
//! that does other work. `RF_COSTS_OUT=folder` writes a picture of each page.

use renderfi::Ui;
use rf_render::gpu::RenderStats;
use rf_trace::LaneKind;
use rf_vulkan::{VulkanOptions, VulkanRenderer};

/// A phone: 390 x 844 logical pixels at three pixels per pixel.
const SIZE: (f32, f32) = (390.0, 844.0);
const SCALE: f32 = 3.0;
const CLEAR: u32 = 0xFF10_1418;
const FRAMES: usize = 240;

const BASE: &str = "
.page { position: relative; width: 390; height: 844; background-color: #101418 }
.scroll { position: absolute; left: 0; top: 0; width: 390; height: 844; overflow-y: scroll; flex-direction: column }
.strip { flex-direction: column; flex-shrink: 0; gap: 12; padding: 12 }
.card { position: relative; flex-shrink: 0; flex-direction: column; border-radius: 14; overflow: hidden; background-color: #1c232b; box-shadow: 0 2px 8px #00000080 }
.card image { width: 366; height: 206; object-fit: cover }
.body { flex-direction: column; padding: 10; gap: 4 }
.title { font-size: 17; font-weight: bold; color: #ffffff }
.sub { font-size: 14; color: #9aa7b4 }
.bar { position: absolute; left: 0; width: 390; height: 88; background-color: #20283080; backdrop-filter: blur(20px); flex-direction: row; align-items: center; padding: 16 }
.top { top: 0 } .bottom { bottom: 0 }
.see .card { background-color: #1c232bb0 }
.sheet { position: absolute; left: 0; top: 0; width: 390; height: 844; background-color: #10141860; backdrop-filter: blur(3px) }
.bar text { font-size: 20; font-weight: bold; color: #ffffff }
.para { font-size: 16; color: #d8dee6; line-height: 1.4 }
.group { flex-direction: column; flex-shrink: 0; border-radius: 12; background-color: #1c232b; overflow: hidden }
.row { flex-direction: row; align-items: center; height: 48; padding: 0 14; gap: 12; border-bottom: 1px solid #2c3640 }
.icon { width: 28; height: 28; border-radius: 7 }
.label { flex-grow: 1; font-size: 16; color: #ffffff }
.value { font-size: 15; color: #8996a3 }
.switch { width: 46; height: 28; border-radius: 14; background-color: #34c759 }
.knob { margin: 2 2 2 20; width: 24; height: 24; border-radius: 12; background-color: #ffffff; box-shadow: 0 1px 3px #00000060 }
.grid { flex-direction: row; flex-wrap: wrap; flex-shrink: 0; gap: 10; padding: 12 }
.tile { width: 114; height: 114; border-radius: 12; background-color: #2a5a8a; flex-direction: column; justify-content: center; align-items: center; opacity: 0.6 }
.tile .dot { width: 60; height: 60; border-radius: 30; background-color: #e0a030 }
.tile text { font-size: 13; color: #ffffff; margin: -30 0 0 0 }
.one { width: 114; height: 60; border-radius: 12; background-color: #2a5a8a; opacity: 0.6 }
.face { width: 114; height: 114 }
";

struct Scene {
    name: &'static str,
    what: &'static str,
    markup: String,
    pictures: usize,
}

fn cards(count: usize) -> String {
    let mut s = String::new();
    for i in 0..count {
        s += &format!(
            r#"<box class="card"><image src="p{i}"/><box class="body"><text class="title">Story {i}: what happened today</text><text class="sub">Seven minutes to read. By the desk for news of the city</text></box></box>"#
        );
    }
    s
}

fn page(inner: &str, bars: bool) -> String {
    let bars = if bars { r#"<box class="bar top"><text>Today</text></box><box class="bar bottom"><text>Home    Search    Saved</text></box>"# } else { "" };
    format!(r#"<box class="page"><box id="scroll" class="scroll"><box class="strip">{inner}</box></box>{bars}</box>"#)
}

fn scenes() -> Vec<Scene> {
    let text: String = (0..120)
        .map(|i| format!(r#"<text class="para">Paragraph {i}. The quick brown fox jumps over the lazy dog, and then it reads the news of the day with a cup of tea, line after line, until the page ends.</text>"#))
        .collect();
    let mut settings = String::new();
    for g in 0..12 {
        settings += r#"<box class="group">"#;
        for r in 0..6 {
            let color = (0x30_60_90 + (g * 6 + r) * 0x0A_11_07) & 0xFF_FFFF;
            let end = if r % 2 == 0 { r#"<box class="switch"><box class="knob"/></box>"#.to_string() } else { format!(r#"<text class="value">Value {r}</text>"#) };
            settings += &format!(r#"<box class="row"><box class="icon" style="background-color: #{color:06x}"/><text class="label">Setting {g}.{r}</text>{end}</box>"#);
        }
        settings += "</box>";
    }
    let tiles: String = (0..90).map(|i| format!(r#"<box class="tile"><box class="dot"/><text>Tile {i}</text></box>"#)).collect();
    let ones: String = (0..150).map(|_| r#"<box class="one"/>"#.to_string()).collect();
    // a face as a web app draws it: each eye is a clip path around the
    // pupil and a white under a mask with a hole (small layers in layers)
    let eye = |n: u32, x: f32| {
        format!(
            r##"<clipPath id="a{n}"><circle cx="{x}" cy="40" r="16"/></clipPath><mask id="m{n}" maskUnits="userSpaceOnUse" x="-10" y="-10" width="120" height="120"><rect x="-10" y="-10" width="120" height="120" fill="#fff"/><circle cx="{p}" cy="43" r="7" fill="#000"/></mask><g clip-path="url(#a{n})"><circle cx="{p}" cy="43" r="7" fill="#124"/></g><g clip-path="url(#a{n})" mask="url(#m{n})"><ellipse cx="{x}" cy="40" rx="16" ry="13" fill="#fff"/></g>"##,
            p = x + 3.0
        )
    };
    let face = format!(r##"<svg viewBox="0 0 100 100"><path d="M5 5H95V60L45 95V70H5Z" fill="#e8a020"/>{}{}</svg>"##, eye(0, 32.0), eye(1, 68.0));
    let faces: String = (0..90).map(|_| format!(r#"<svg class="face" src='{face}'/>"#)).collect();
    vec![
        Scene { name: "feed", what: "60 cards: a picture, two lines of text, a shadow, round corners", markup: page(&cards(60), false), pictures: 60 },
        Scene { name: "glass", what: "the feed under two bars with backdrop-filter: blur(20px)", markup: page(&cards(60), true), pictures: 60 },
        Scene { name: "seethrough", what: "the feed with cards one can see through (the shadow is cut out under the card)", markup: page(&cards(60), false).replacen("class=\"page\"", "class=\"page see\"", 1), pictures: 60 },
        Scene { name: "frost", what: "the feed under a sheet over all of it with backdrop-filter: blur(3px)", markup: page(&cards(60), false).replacen("</box></box></box>", "</box></box><box class=\"sheet\"/></box>", 1), pictures: 60 },
        Scene { name: "text", what: "120 paragraphs of text", markup: page(&text, false), pictures: 0 },
        Scene { name: "settings", what: "12 groups of 6 rows: an icon, a label, a switch or a value, a line", markup: page(&settings, false), pictures: 0 },
        Scene { name: "opacity", what: "90 tiles with opacity: 0.6 and two things in each (a layer each)", markup: format!(r#"<box class="page"><box id="scroll" class="scroll"><box class="grid">{tiles}</box></box></box>"#), pictures: 0 },
        Scene { name: "opacity1", what: "150 plain boxes with opacity: 0.6 and nothing in them", markup: format!(r#"<box class="page"><box id="scroll" class="scroll"><box class="grid">{ones}</box></box></box>"#), pictures: 0 },
        Scene { name: "faces", what: "90 faces of an SVG with two eyes each: a clip path and a mask with a hole (small layers that are not kept)", markup: format!(r#"<box class="page"><box id="scroll" class="scroll"><box class="grid">{faces}</box></box></box>"#), pictures: 0 },
    ]
}

fn ui_of(scene: &Scene) -> (Ui, renderfi::NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_pixel_scale(SCALE);
    ui.load_default_fonts();
    ui.set_stylesheet("costs", BASE).unwrap();
    for i in 0..scene.pictures {
        // a picture with some detail: stripes
        let (w, h) = (732u32, 412u32);
        let n = i as u32 + 1;
        let pixels = (0..w * h).map(|p| 0xFF00_0000 | ((p % w) / 8 * n * 37 % 256) << 16 | (n * 91 % 256) << 8 | (p / w / 4 % 256)).collect();
        ui.set_image(&format!("p{i}"), w, h, pixels);
    }
    let root = ui.load_markup(&scene.markup).unwrap();
    ui.set_root(root).unwrap();
    let scroll = ui.find("scroll").unwrap();
    (ui, scroll)
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// The numbers of one page.
#[derive(Default)]
struct Costs {
    stats: RenderStats,
    batches: usize,
    overdraw: f64,
    pass_pixels: f64,
    build: f64,
    record: f64,
    wall: f64,
    gpu: f64,
    layer_mb: f64,
}

fn frame(ui: &mut Ui, scroll: renderfi::NodeId, gpu: &mut VulkanRenderer, at: f32) {
    ui.set_scroll_offset(scroll, 0.0, at);
    ui.update(SIZE.0, SIZE.1);
    let (list, fonts) = ui.prepare_frame(SIZE.0, SIZE.1);
    let (w, h) = ((SIZE.0 * SCALE) as u32, (SIZE.1 * SCALE) as u32);
    gpu.draw_offscreen(list, fonts, w, h, SCALE, CLEAR, false).unwrap();
}

/// Scroll the page for `FRAMES` frames (7.3 logical pixels a frame, down
/// and back) and measure. `full`: every frame is built and drawn in full
/// (nothing is kept from the frame before).
fn measure(scene: &Scene, full: bool, variant: &str) -> Option<Costs> {
    let mut gpu = match VulkanRenderer::new(&options(variant)) {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("SKIPPED: no Vulkan device ({e})");
            return None;
        }
    };
    if full {
        gpu.set_keep(false);
    }
    setup(variant, &mut gpu);
    let (mut ui, scroll) = ui_of(scene);
    let at = |n: usize| {
        let n = n % 160;
        (if n < 80 { n } else { 160 - n }) as f32 * 7.3
    };
    // the pictures and glyphs come into the atlas
    for n in 0..160 {
        frame(&mut ui, scroll, &mut gpu, at(n));
    }
    // `RF_COSTS_OUT=<folder>`: the picture of each page, to look at
    if let Some(folder) = rf_util::env::text("RF_COSTS_OUT").filter(|_| !full) {
        ui.set_scroll_offset(scroll, 0.0, at(40));
        ui.update(SIZE.0, SIZE.1);
        let (list, fonts) = ui.prepare_frame(SIZE.0, SIZE.1);
        let surface = gpu.render_to_surface(list, fonts, (SIZE.0 * SCALE) as u32, (SIZE.1 * SCALE) as u32, SCALE, CLEAR).unwrap();
        surface.save(&std::path::Path::new(&folder).join(format!("{}.png", scene.name))).unwrap();
    }
    let mut c = Costs::default();
    let (mut build, mut record, mut wall) = (Vec::new(), Vec::new(), Vec::new());
    let mut sums = [0usize; 8];
    let (mut overdraw, mut pass_pixels) = (0.0, 0.0);
    for n in 0..FRAMES {
        let t0 = rf_util::time::Instant::now();
        frame(&mut ui, scroll, &mut gpu, at(n));
        wall.push(t0.elapsed().as_secs_f64() * 1e6);
        let s = gpu.stats();
        build.push(s.build.micros as f64);
        record.push(s.record_micros as f64);
        let r = gpu.render_stats();
        for (sum, v) in sums.iter_mut().zip([r.draw_calls, r.render_passes, r.pipeline_switches, r.texture_binds, r.layer_copies, r.instances, r.buffer_bytes, s.build.batches]) {
            *sum += v;
        }
        let cov = gpu.coverage();
        overdraw += cov.overdraw();
        pass_pixels += cov.pass_pixels as f64 / cov.target_pixels.max(1) as f64;
        c.layer_mb = c.layer_mb.max(r.layer_bytes as f64 / 1048576.0);
    }
    let avg = |v: usize| v.div_ceil(FRAMES);
    c.stats.draw_calls = avg(sums[0]);
    c.stats.render_passes = avg(sums[1]);
    c.stats.pipeline_switches = avg(sums[2]);
    c.stats.texture_binds = avg(sums[3]);
    c.stats.layer_copies = avg(sums[4]);
    c.stats.instances = avg(sums[5]);
    c.stats.buffer_bytes = avg(sums[6]);
    c.batches = avg(sums[7]);
    (c.overdraw, c.pass_pixels) = (overdraw / FRAMES as f64, pass_pixels / FRAMES as f64);
    (c.build, c.record, c.wall) = (median(&mut build), median(&mut record), median(&mut wall));

    // the GPU's own time, from its timestamps
    rf_trace::set_enabled(true);
    let mut collector = rf_trace::Collector::new(60.0);
    rf_trace::frame_mark();
    for n in 0..FRAMES {
        frame(&mut ui, scroll, &mut gpu, at(n));
        rf_trace::frame_mark();
    }
    gpu.collect_gpu_timing();
    collector.collect();
    rf_trace::set_enabled(false);
    let capture = collector.capture();
    if let Some(lane) = capture.threads.iter().find(|t| t.kind == LaneKind::Gpu && !t.is_empty()) {
        let mut times: Vec<f64> = lane.rows[0].iter().filter(|z| capture.name(z.name) == "gpu.frame").map(|z| z.duration() as f64 / 1e3).collect();
        if !times.is_empty() {
            // the fastest tenth: other work on the machine makes frames slower, never faster
            times.sort_by(f64::total_cmp);
            c.gpu = times[times.len() / 10];
        }
    }
    Some(c)
}

#[test]
#[ignore = "a measurement"]
fn frame_costs() {
    let only = rf_util::env::text("RF_COSTS");
    let compare = rf_util::env::text("RF_COSTS_COMPARE").unwrap_or_else(|| "now".to_string());
    let variants: Vec<&str> = compare.split(',').collect();
    let rounds: usize = rf_util::env::number("RF_COSTS_ROUNDS").unwrap_or(1);
    println!("\nFrame costs, {} x {} px ({} px per pixel)", SIZE.0 * SCALE, SIZE.1 * SCALE, SCALE);
    println!("each page scrolls 7.3 px a frame; numbers are per frame, times in µs (counts: mean; build, record, frame: median; GPU: its own time from its timestamps, the fastest tenth)\n");
    for scene in scenes() {
        if only.as_ref().is_some_and(|o| !o.split(',').any(|n| n == scene.name)) {
            continue;
        }
        println!("{}: {}", scene.name, scene.what);
        for (label, full) in [("scroll", false), ("in full", true)] {
            // The variants take turns, `rounds` times, and the best time of
            // each counts: other work on the machine comes and goes.
            let mut best: Vec<Option<Costs>> = variants.iter().map(|_| None).collect();
            for _ in 0..rounds {
                for (variant, best) in variants.iter().zip(&mut best) {
                    let Some(c) = measure(&scene, full, variant) else { return };
                    *best = Some(match best.take() {
                        Some(b) => Costs { build: b.build.min(c.build), record: b.record.min(c.record), wall: b.wall.min(c.wall), gpu: b.gpu.min(c.gpu), ..c },
                        None => c,
                    });
                }
            }
            for (variant, c) in variants.iter().zip(best) {
                let c = c.expect("measured");
                let s = &c.stats;
                println!(
                    "  {label:>8} {variant:>14}: draws {:>3}  passes {:>3}  pipelines {:>3}  textures {:>3}  copies {:>2}  batches {:>3}  instances {:>5}  written {:>7} B  overdraw {:.2}  pool passes {:.2} screens  layers {:.0} MB | build {:>5.0}  record {:>4.0}  frame {:>5.0}  GPU {:>5.0}",
                    s.draw_calls, s.render_passes, s.pipeline_switches, s.texture_binds, s.layer_copies, c.batches, s.instances, s.buffer_bytes, c.overdraw, c.pass_pixels, c.layer_mb, c.build, c.record, c.wall, c.gpu
                );
            }
        }
    }
}

/// The renderer options of a variant (`RF_COSTS_COMPARE`).
fn options(variant: &str) -> VulkanOptions {
    use rf_render::gpu::DeviceProfile;
    let mut options = VulkanOptions::default();
    // the three device profiles (the same on every machine: not the one of this machine)
    options.builder.profile = Some(match variant {
        "low" => DeviceProfile::Low,
        "high" => DeviceProfile::High,
        _ => DeviceProfile::Normal,
    });
    match variant {
        // large pictures at two pixels per pixel, stretched (`ProfileSettings::picture_density`)
        "soft-pictures" => options.builder.picture_density = Some(2.0),
        // blurs from a picture halved once more (`ProfileSettings::blur_sigma`)
        "small-blur" => options.builder.blur_sigma = Some(2.0),
        _ => {}
    }
    options
}

/// What a variant sets on the renderer. `now` is the renderer as it is.
fn setup(variant: &str, gpu: &mut VulkanRenderer) {
    match variant {
        "now" | "low" | "high" | "soft-pictures" | "small-blur" => {}
        // the renderer before the three changes below, all at once
        "before" => {
            gpu.set_shadow_holes(false);
            gpu.set_background_clears(false);
            gpu.set_merge_passes(false);
        }
        // a shadow under its box as one quad (as before the strips)
        "whole-shadows" => gpu.set_shadow_holes(false),
        // a pass for each cut of the page under backdrop filters (as before)
        "more-passes" => gpu.set_merge_passes(false),
        // a texture and a pass for each small layer that is not kept (as before the sheets)
        "layer-textures" => gpu.set_layer_sheets(false),
        // the background of the page as a rectangle over the cleared target (as before)
        "background-quad" => gpu.set_background_clears(false),
        other => panic!("RF_COSTS_COMPARE: no variant named {other}"),
    }
}
