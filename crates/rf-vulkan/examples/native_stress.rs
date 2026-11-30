//! How much a native widget can draw per frame: a 1000 x 1000 cell sheet
//! that scrolls, a field of 100 000 small rectangles, and a node graph with
//! 2000 nodes. Prints median times per frame.
//!
//!   cargo run --release -p rf-vulkan --example native_stress
//!
//! "paint" is the widget's own paint call, "list" the whole display list
//! (the paint and the copy into the list), "gpu build" turning the list into
//! GPU instances, "gpu frame" a whole Vulkan frame drawn off screen.
//! Without a Vulkan device the GPU columns are left out.

use renderfi::native::{Event, Handled, NativeWidget, Painter, Rect, Size, WidgetCx};
use renderfi::{Input, Ui};
use rf_vulkan::{VulkanOptions, VulkanRenderer};
use rf_nodegraph::{NodeGraph, ViewInfo, ViewMode};
use renderfi::time::Instant;

const W: u32 = 1600;
const H: u32 = 1000;

/// A sheet of `rows x cols` cells with text; the wheel scrolls it. Only
/// the cells in view are painted, so the size of the sheet does not matter.
struct Sheet {
    rows: usize,
    cols: usize,
    cell: (f32, f32),
    scroll: (f32, f32),
    /// Text in the cells (the 100k rectangle field has none).
    text: bool,
}

impl NativeWidget for Sheet {
    fn measure(&mut self, _cx: &mut WidgetCx, available: Size) -> Option<Size> {
        Some(available)
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let size = cx.size();
        let (cw, ch) = self.cell;
        let (first_col, first_row) = ((self.scroll.0 / cw) as usize, (self.scroll.1 / ch) as usize);
        let cols = ((size.width / cw).ceil() as usize + 1).min(self.cols - first_col);
        let rows = ((size.height / ch).ceil() as usize + 1).min(self.rows - first_row);
        let mut style = cx.text_style();
        style.font_size = 11.0;
        let mut label = String::new();
        for r in first_row..first_row + rows {
            let y = r as f32 * ch - self.scroll.1;
            for c in first_col..first_col + cols {
                let x = c as f32 * cw - self.scroll.0;
                let shade = ((r * 31 + c * 17) % 64) as u32;
                let color = if self.text { if r % 2 == 0 { 0xFF1E_2126 } else { 0xFF23_272D } } else { 0xFF20_3040 + shade * 0x0001_0203 };
                p.rect(Rect::new(x, y, cw - 1.0, ch - 1.0), color);
                if self.text {
                    use std::fmt::Write;
                    label.clear();
                    let _ = write!(label, "{}", (r * 1000 + c) % 9973);
                    p.text(&label, &style, x + 4.0, y + 3.0);
                }
            }
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, e: &Event) -> Handled {
        if let Event::Wheel { dx, dy, .. } = *e {
            let s = cx.size();
            let max = ((self.cols as f32 * self.cell.0 - s.width).max(0.0), (self.rows as f32 * self.cell.1 - s.height).max(0.0));
            self.scroll = ((self.scroll.0 + dx).clamp(0.0, max.0), (self.scroll.1 + dy).clamp(0.0, max.1));
            cx.request_repaint();
            return Handled::Yes;
        }
        Handled::No
    }
}

fn median(mut v: Vec<u128>) -> u128 {
    v.sort_unstable();
    v[v.len() / 2]
}

struct Times {
    list: Vec<u128>,
    build: Vec<u128>,
    frame: Vec<u128>,
    commands: usize,
}

/// Run `step` (some input that makes the widget paint again) `n` times and
/// time what follows each step.
fn run(ui: &mut Ui, gpu: &mut Option<VulkanRenderer>, node: renderfi::NodeId, n: usize, mut step: impl FnMut(&mut Ui, usize)) -> Times {
    let mut t = Times { list: Vec::new(), build: Vec::new(), frame: Vec::new(), commands: 0 };
    for i in 0..n {
        step(ui, i);
        let t0 = Instant::now();
        ui.update(W as f32, H as f32);
        let (list, fonts) = ui.prepare_frame(W as f32, H as f32);
        t.list.push(t0.elapsed().as_micros());
        if let Some(gpu) = gpu.as_mut() {
            let t1 = Instant::now();
            gpu.draw_offscreen(list, fonts, W, H, 1.0, 0xFF00_0000, false).unwrap();
            t.frame.push(t1.elapsed().as_micros() + *t.list.last().unwrap());
            t.build.push(gpu.stats().build.micros);
        }
        t.commands = ui.native_stats(node).unwrap().commands;
    }
    t
}

fn report(name: &str, t: &Times, paint_only: u128) {
    print!("{name:<44} {:>7} commands | paint {:>6} us | list {:>6} us", t.commands, paint_only, median(t.list.clone()));
    if !t.frame.is_empty() {
        print!(" | gpu build {:>6} us | gpu frame {:>6} us", median(t.build.clone()), median(t.frame.clone()));
    }
    println!();
}

/// The time of the widget's paint alone: paint again without any change
/// in the list, many times.
fn paint_alone<T: NativeWidget>(ui: &mut Ui, node: renderfi::NodeId) -> u128 {
    let mut v = Vec::new();
    for _ in 0..20 {
        ui.with_native::<T, _>(node, |_, cx| cx.request_repaint());
        ui.update(W as f32, H as f32);
        let t0 = Instant::now();
        ui.display_list();
        v.push(t0.elapsed().as_micros());
    }
    // the same list again with the widget's commands from the cache
    let mut cached = Vec::new();
    for i in 0..20 {
        ui.set_pixel_scale(1.0);
        let other = ui.find("other").unwrap();
        ui.set(other, "background-color", if i % 2 == 0 { "#101010" } else { "#111111" }).unwrap();
        ui.update(W as f32, H as f32);
        let t0 = Instant::now();
        ui.display_list();
        cached.push(t0.elapsed().as_micros());
    }
    let (fresh, cached) = (median(v), median(cached));
    // paint = fresh list - cached list (the copy is in both)
    println!("    list with a new paint {fresh} us, list from the cache {cached} us");
    fresh.saturating_sub(cached)
}

fn sheet_ui(text: bool, cell: (f32, f32)) -> (Ui, renderfi::NodeId) {
    let mut ui = Ui::new();
    ui.register_native("sheet", "box", Vec::new(), &[], move |_| Box::new(Sheet { rows: 1000, cols: 1000, cell, scroll: (0.0, 0.0), text })).unwrap();
    let root = ui.load_markup(r#"<box style="flex-direction: column"><box id="other" style="height: 0"/><sheet id="w" style="flex-grow: 1"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W as f32, H as f32);
    let node = ui.find("w").unwrap();
    (ui, node)
}

fn main() {
    let mut gpu = match VulkanRenderer::new(&VulkanOptions::default()) {
        Ok(g) => {
            println!("Vulkan on {}", g.device_name());
            Some(g)
        }
        Err(e) => {
            println!("no Vulkan device ({e}): CPU side only");
            None
        }
    };
    println!("{W} x {H}, medians of 60 frames\n");

    // 1. the sheet: a million cells, about 950 in view, each with text
    let (mut ui, node) = sheet_ui(true, (80.0, 22.0));
    ui.input(Input::PointerMove { x: 800.0, y: 500.0 });
    let t = run(&mut ui, &mut gpu, node, 60, |ui, _| {
        ui.input(Input::Wheel { dx: 7.0, dy: 37.0 });
    });
    let paint = paint_alone::<Sheet>(&mut ui, node);
    report("sheet 1000 x 1000, scrolling", &t, paint);

    // 2. 100 000 rectangles in view (4 x 4 pixel cells)
    let (mut ui, node) = sheet_ui(false, (4.0, 4.0));
    ui.input(Input::PointerMove { x: 800.0, y: 500.0 });
    let t = run(&mut ui, &mut gpu, node, 60, |ui, _| {
        ui.input(Input::Wheel { dx: 3.0, dy: 5.0 });
    });
    let paint = paint_alone::<Sheet>(&mut ui, node);
    report("100k rectangles, scrolling", &t, paint);

    // 3. the node graph (rf-nodegraph): 2000 nodes of real UI, the graph draws the wires
    let mut ui = Ui::new();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    rf_nodegraph::install(&mut ui).unwrap();
    let markup = format!(r#"<box style="flex-direction: column"><box id="other" style="height: 0"/>{}</box>"#, rf_nodegraph::sample_markup(2000, "style=\"flex-grow: 1\""));
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W as f32, H as f32);
    let node = ui.find("graph").unwrap();
    // at zoom 1: pan by whole pixels (about 40 nodes in view)
    ui.input(Input::PointerMove { x: 800.0, y: 500.0 });
    ui.input(Input::PointerDown { x: 800.0, y: 500.0, button: renderfi::PointerButton::Middle, mods: Default::default() });
    let t = run(&mut ui, &mut gpu, node, 60, |ui, i| {
        ui.input(Input::PointerMove { x: 800.0 - i as f32 * 6.0, y: 500.0 - i as f32 * 4.0 });
    });
    ui.input(Input::PointerUp { x: 440.0, y: 260.0, button: renderfi::PointerButton::Middle });
    let paint = paint_alone::<NodeGraph>(&mut ui, node);
    report("graph, 2000 nodes, zoom 1, panning", &t, paint);
    // all 2000 in view: pan
    rf_nodegraph::set_view(&mut ui, node, &ViewInfo { mode: ViewMode::Fit, padding: 20.0, ..ViewInfo::default() });
    ui.input(Input::PointerDown { x: 800.0, y: 500.0, button: renderfi::PointerButton::Middle, mods: Default::default() });
    let t = run(&mut ui, &mut gpu, node, 60, |ui, i| {
        ui.input(Input::PointerMove { x: 800.0 + (i % 20) as f32 * 3.0, y: 500.0 + (i % 20) as f32 * 2.0 });
    });
    ui.input(Input::PointerUp { x: 800.0, y: 500.0, button: renderfi::PointerButton::Middle });
    let paint = paint_alone::<NodeGraph>(&mut ui, node);
    report("graph, all 2000 nodes in view, panning", &t, paint);
    // all in view: zoom with the wheel (every wire gets a new shape on screen)
    let t = run(&mut ui, &mut gpu, node, 30, |ui, i| {
        ui.input(Input::Wheel { dx: 0.0, dy: if i % 2 == 0 { 8.0 } else { -8.0 } });
    });
    report("graph, all 2000 nodes in view, zooming", &t, paint);
    // idle: nothing changes
    let t0 = Instant::now();
    for _ in 0..1000 {
        assert!(!ui.needs_render(W as f32, H as f32));
    }
    println!("\nidle frame (needs_render says no): {} ns", t0.elapsed().as_nanos() / 1000);
}
