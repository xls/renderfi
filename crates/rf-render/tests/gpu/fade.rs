//! The compositing win of effect layers, measured: a panel with 1,000
//! painted children fades. Its picture is kept as a layer (renderfi
//! `layers.rs`), so a frame of the fade records no display list for the
//! panel and the GPU draws one quad from the kept texture.
//!
//! Also: an animated blur only runs the blur passes again, and a layer
//! that is clipped out of view costs no step.
//!
//! For numbers run: `cargo test --release -p rf-vulkan --test fade -- --nocapture`
//! (lines marked "after-only" do not build on a checkout from before layers;
//! delete them there to measure the "before" side).
//!
//! Shared by the GPU backends: each backend's `tests/fade.rs` includes this
//! file. `crate::backend` names the renderer under test.

mod common;

use common::renderer;
use rf_util::time::Instant;

const SIZE: (f32, f32) = (1600.0, 1000.0);
const CHILDREN: usize = 1000;

/// A window with a panel of 1,000 children: each a rounded box with a
/// background and a short text. `css` styles `.panel`.
fn panel_ui(css: &str) -> renderfi::Ui {
    let mut ui = renderfi::Ui::with_threads(0);
    let sheet = format!(
        ".page {{ width: 1600; height: 1000; background-color: #20242c; padding: 20 }}
         .panel {{ width: 1500; height: 900; flex-direction: row; flex-wrap: wrap; align-content: flex-start; gap: 4; padding: 10; background-color: #303848; border-radius: 12 }}
         .cell {{ width: 42; height: 24; background-color: #4a6fa5; border-radius: 4; align-items: center; justify-content: center }}
         .cell.odd {{ background-color: #a5704a }}
         {css}"
    );
    ui.set_stylesheet("fade", &sheet).unwrap();
    let page = ui.add(None, "box", "").unwrap();
    ui.set(page, "class", "page").unwrap();
    let panel = ui.add(Some(page), "box", "").unwrap();
    ui.set(panel, "class", "panel").unwrap();
    ui.set(panel, "id", "panel").unwrap();
    for i in 0..CHILDREN {
        let cell = ui.add(Some(panel), "box", "").unwrap();
        ui.set(cell, "class", if i % 2 == 0 { "cell" } else { "cell odd" }).unwrap();
        let text = ui.add(Some(cell), "text", "font-size: 11; color: #ffffff").unwrap();
        ui.set(text, "text", format!("{}", i % 100)).unwrap();
    }
    ui.set_root(page).unwrap();
    ui.set_time(0.0);
    ui.update(SIZE.0, SIZE.1);
    ui
}

fn median(mut v: Vec<u128>) -> u128 {
    v.sort_unstable();
    v[v.len() / 2]
}

/// The medians of one animation, in microseconds.
struct Timings {
    /// Styles and layout of the frame (`Ui::update`).
    update: u128,
    /// Recording the display list.
    paint: u128,
    /// The GPU builder (instances, batches, steps).
    build: u128,
    /// Uploads and recording the draw calls.
    record: u128,
    /// Submit and the GPU until the frame is done.
    gpu: u128,
    /// All of it.
    frame: u128,
    /// Of the last frame.
    instances: usize,
    commands: usize,
}

/// Run `frames` frames of an animation that is already started, 16 ms apart.
fn animate(ui: &mut renderfi::Ui, gpu: &mut crate::backend::Gpu, start: f64, frames: usize, mut each: impl FnMut(&rf_render::gpu::FrameStats, usize)) -> Timings {
    let (width, height) = (SIZE.0 as u32, SIZE.1 as u32);
    let (mut update, mut paint, mut build, mut record, mut submit, mut total) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut instances, mut commands) = (0, 0);
    for i in 0..frames {
        ui.set_time(start + i as f64 * 0.016);
        let t0 = Instant::now();
        let (list, fonts) = ui.prepare_frame(SIZE.0, SIZE.1);
        let t_ui = t0.elapsed().as_micros();
        commands = list.total_len();
        gpu.draw_offscreen(list, fonts, width, height, 1.0, 0xFF00_0000, false).unwrap();
        total.push(t0.elapsed().as_micros());
        // (styles and layout: what the UI did besides recording the list)
        update.push(t_ui.saturating_sub(ui.stats().display_list_micros));
        paint.push(ui.stats().display_list_micros);
        let s = gpu.stats();
        instances = s.build.instances;
        build.push(s.build.micros);
        record.push(s.record_micros);
        submit.push(s.gpu_micros);
        each(&s, i);
    }
    Timings { update: median(update), paint: median(paint), build: median(build), record: median(record), gpu: median(submit), frame: median(total), instances, commands }
}

fn report(name: &str, t: &Timings) {
    eprintln!(
        "{name}: {} commands -> {} instances | ui update {} us | display list {} us | GPU build {} us | upload + record {} us | submit + GPU until done {} us | whole frame {} us",
        t.commands, t.instances, t.update, t.paint, t.build, t.record, t.gpu, t.frame
    );
}

#[test]
fn a_fading_panel_with_1000_children() {
    let Some(mut gpu) = renderer() else { return };
    eprintln!("GPU: {} (validation layer: {})", gpu.device_name(), if gpu.validation_enabled() { "on" } else { "off" });
    let mut ui = panel_ui(".panel { opacity: 1; transition: opacity 4s linear } .panel.dim { opacity: 0.1 }");
    let panel = ui.find("panel").unwrap();
    // warm up: sprites, pipelines, buffers
    for _ in 0..3 {
        let (list, fonts) = ui.prepare_frame(SIZE.0, SIZE.1);
        gpu.draw_offscreen(list, fonts, SIZE.0 as u32, SIZE.1 as u32, 1.0, 0xFF00_0000, false).unwrap();
    }
    ui.toggle_class(panel, "dim").unwrap();
    // the first frames of the fade: the layer's picture is made
    animate(&mut ui, &mut gpu, 0.0, 3, |_, _| {});
    let t = animate(&mut ui, &mut gpu, 0.05, 150, |s, i| {
        assert_eq!((s.atlas_bytes, s.build.sprites_drawn), (0, 0), "frame {i}: nothing new for the atlas");
        assert_eq!(s.build.steps, 1, "frame {i}: only the window's pass, the layer's texture is kept"); // after-only
        assert!(s.build.instances < 16, "frame {i}: {} instances, the children are not drawn again", s.build.instances); // after-only
    });
    assert!(ui.is_animating(), "the fade is still running");
    report("fade, 1000 children, 1600x1000", &t);
}

#[test]
fn an_animated_blur_runs_only_the_blur_passes() {
    let Some(mut gpu) = renderer() else { return };
    let mut ui = panel_ui(".panel { filter: blur(0px); transition: filter 4s linear } .panel.soft { filter: blur(24px) }");
    let panel = ui.find("panel").unwrap();
    ui.toggle_class(panel, "soft").unwrap();
    animate(&mut ui, &mut gpu, 0.0, 3, |_, _| {});
    let mut steps = Vec::new();
    let t = animate(&mut ui, &mut gpu, 0.05, 100, |s, _| {
        steps.push(s.build.steps);
        // the content (1,000 cells and texts) is not drawn again: only
        // the blur quads and the composite
        assert!(s.build.instances < 32, "{} instances", s.build.instances);
        assert_eq!(s.build.sprites_drawn, 0);
    });
    let (least, most) = (steps.iter().min().unwrap(), steps.iter().max().unwrap());
    assert!(*most <= 12, "{most} steps: halving, two blur passes, composite");
    report(&format!("animated blur, 1000 children ({least} to {most} steps per frame)"), &t);

    // the blur rests: its result is kept too, a frame is one step
    ui.set_time(10.0);
    animate(&mut ui, &mut gpu, 10.0, 2, |_, _| {});
    let rest = animate(&mut ui, &mut gpu, 10.1, 20, |s, i| assert_eq!(s.build.steps, 1, "frame {i}: the blurred picture is kept"));
    report("blur at rest (kept)", &rest);
}

#[test]
fn a_layer_out_of_view_costs_no_step() {
    let Some(mut gpu) = renderer() else { return };
    // the panel sits in a scroll box, scrolled away from it
    let mut ui = renderfi::Ui::with_threads(0);
    ui.set_stylesheet("t", ".view { width: 400; height: 300; overflow: scroll } .gap { height: 2000; flex-shrink: 0 } .soft { width: 300; height: 200; flex-shrink: 0; background-color: #ff0000; filter: blur(6px) }").unwrap();
    let view = ui.add(None, "box", "").unwrap();
    ui.set(view, "class", "view").unwrap();
    for class in ["soft", "gap"] {
        let n = ui.add(Some(view), "box", "").unwrap();
        ui.set(n, "class", class).unwrap();
    }
    ui.set_root(view).unwrap();
    let steps = |ui: &mut renderfi::Ui, gpu: &mut crate::backend::Gpu| {
        let (list, fonts) = ui.prepare_frame(400.0, 300.0);
        gpu.draw_offscreen(list, fonts, 400, 300, 1.0, 0xFF00_0000, false).unwrap();
        gpu.stats().build.steps
    };
    let shown = steps(&mut ui, &mut gpu);
    assert!(shown > 1, "in view: the layer and its blur are drawn ({shown} steps)");
    ui.set_scroll_offset(view, 0.0, 1000.0);
    assert_eq!(steps(&mut ui, &mut gpu), 1, "out of view: only the window's pass");
}
