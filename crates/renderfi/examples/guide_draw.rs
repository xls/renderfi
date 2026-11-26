//! Cookbook recipes: drawing, images and a 3D view (docs/guide/cookbook.md, drawing.md).
//!
//!   cargo run --release -p renderfi --example guide_draw   # -> out/guide/*.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::canvas::Drawing;
use renderfi::{Action, Ui};
use rf_render::soft3d::{IDENTITY4, Mesh, Soft3d, look_at, perspective, rotate_yx};
use rf_widgets::select;
use std::collections::VecDeque;

pub fn main() {
    live_chart();
    image_viewer();
    view_3d();
}

// region: chart
const CHART: &str = r##"
<box class="app">
  <style> .chart { height: 140; border-radius: 6; background-color: var(--field) } </style>
  <box class="row"><text class="title">CPU load</text><box class="grow"/><text class="muted" text={cpu.now}/></box>
  <canvas id="chart" src="cpu" class="chart"/>
</box>"##;

/// The last samples, 0.0 to 1.0.
pub struct Series {
    pub samples: VecDeque<f32>,
    pub max: usize,
}

/// Make the drawing for a canvas `w` by `h` pixels. A drawing is plain data:
/// path commands, then `fill` or `stroke`. Coordinates start at the top left
/// of the canvas.
pub fn chart_drawing(s: &Series, w: f32, h: f32) -> Drawing {
    let mut d = Drawing::new();
    for i in 1..4 {
        let y = h * i as f32 / 4.0;
        d.move_to(0.0, y).line_to(w, y).stroke(0xFF3A_3D44, 1.0);
    }
    let step = w / (s.max - 1) as f32;
    let x0 = w - (s.samples.len() - 1) as f32 * step; // newest sample at the right edge
    let points: Vec<(f32, f32)> = s.samples.iter().enumerate().map(|(i, v)| (x0 + i as f32 * step, h - v * h)).collect();
    // the area under the line, then the line itself
    d.move_to(x0, h);
    for &(x, y) in &points {
        d.line_to(x, y);
    }
    d.line_to(w, h).close().fill(0x334A_8CFF);
    d.polyline(&points).stroke(0xFF4A_8CFF, 2.0);
    d
}

/// Add a sample and draw again. `set_drawing` repaints only: no layout.
pub fn push_sample(ui: &mut Ui, s: &mut Series, value: f32) {
    s.samples.push_back(value);
    if s.samples.len() > s.max {
        s.samples.pop_front();
    }
    let chart = ui.find("chart").expect("a canvas with id chart");
    let size = ui.layout(chart).map(|l| l.content).expect("update the UI once before drawing");
    ui.set_drawing("cpu", &chart_drawing(s, size.width, size.height));
    ui.set_data("cpu.now", format!("{:.0}%", value * 100.0));
}
// endregion

fn live_chart() {
    let mut h = Harness::new(base_ui(), CHART, (520.0, 230.0));
    let mut series = Series { samples: VecDeque::new(), max: 60 };
    for i in 0..90 {
        let t = i as f32 * 0.15;
        push_sample(&mut h.ui, &mut series, 0.5 + 0.3 * t.sin() + 0.1 * (t * 3.7).sin());
        h.frame();
    }
    h.png("chart");
}

// region: image
const VIEWER: &str = r##"
<box class="app">
  <box class="row">
    <text class="muted">Fit</text>
    <select id="fit" style="width: 110" value="contain" on-change="fit">
      <option value="contain">contain</option>
      <option value="cover">cover</option>
      <option value="fill">fill</option>
      <option value="none">none</option>
    </select>
  </box>
  <box class="card grow" style="padding: 0; overflow: hidden">
    <image id="photo" src="photo" fit="contain" class="grow"/>
  </box>
</box>"##;

/// Pixels are premultiplied 0xAARRGGBB, `width * height` of them, rows from
/// the top. Decode a file into this form with the decoder you like.
pub fn test_picture(w: u32, h: u32) -> Vec<u32> {
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let (r, g, b) = (x * 255 / w, y * 255 / h, 160);
            let checker = if (x / 8 + y / 8) % 2 == 0 { 0 } else { 24 };
            0xFF00_0000 | ((r.saturating_sub(checker)) << 16) | ((g.saturating_sub(checker)) << 8) | b
        })
        .collect()
}

pub fn show_picture(ui: &mut Ui) {
    // The same name again with the same size is only a repaint.
    ui.set_image("photo", 160, 90, test_picture(160, 90));
}

pub fn viewer_action(ui: &mut Ui, a: &Action) {
    if &*a.name == "fit" {
        let photo = ui.find("photo").unwrap();
        ui.set(photo, "fit", select::value(ui, a.node)).unwrap();
    }
}
// endregion

fn image_viewer() {
    let mut ui = base_ui();
    show_picture(&mut ui); // images first: an <image> without pixels is a warning
    let mut h = Harness::new(ui, VIEWER, (520.0, 330.0));
    h.frame();
    let fit = h.ui.find("fit").unwrap();
    select::set_value(&mut h.ui, fit, "cover").unwrap();
    viewer_action(&mut h.ui, &Action { name: "fit".into(), node: fit, ..Default::default() });
    h.frame();
    h.png("image-viewer");
}

// region: view3d
const VIEW: &str = r##"
<box class="app">
  <style> .frame { border-radius: 6; overflow: hidden; border-width: 1; border-color: var(--line) } </style>
  <box class="row"><text class="title">Perspective</text><box class="grow"/><text class="muted">drag to orbit</text></box>
  <box class="frame grow">
    <image id="view" src="view" fit="fill" class="grow" on-drag="view.drag"/>
  </box>
</box>"##;

/// A 3D view is an `image` that the app fills. Soft3d draws on the CPU;
/// a GPU renderer can fill the same node later.
pub struct View3d {
    r3d: Soft3d,
    mesh: Mesh,
    pub yaw: f32,
    pub pitch: f32,
    /// Where the last drag step ended: drag actions give the offset from the start.
    last: (f32, f32),
}

impl View3d {
    /// Call it before the first `Ui::update`: an `image` needs pixels from the start.
    pub fn new(ui: &mut Ui) -> View3d {
        ui.set_image("view", 1, 1, vec![0xFF2C_2F36]);
        View3d { r3d: Soft3d::new(1, 1), mesh: Mesh::cube(1.0), yaw: 0.6, pitch: 0.4, last: (0.0, 0.0) }
    }

    /// Draw the scene at the size of the node, in device pixels (`scale` is 2.0 on a HiDPI screen).
    pub fn render(&mut self, ui: &mut Ui, scale: f32) {
        let Some(node) = ui.find("view") else { return };
        let Some(rect) = ui.layout(node).map(|l| l.rect) else { return };
        let (w, h) = ((rect.width * scale).round().max(1.0) as u32, (rect.height * scale).round().max(1.0) as u32);
        self.r3d.resize(w, h); // no work when the size is the same
        let eye = [4.0 * self.yaw.cos(), 2.2 + self.pitch, 4.0 * self.yaw.sin()];
        self.r3d.begin(0xFF2C_2F36, &look_at(eye, [0.0, 0.8, 0.0], [0.0, 1.0, 0.0]), &perspective(0.8, w as f32 / h as f32, 0.1, 50.0));
        self.r3d.draw_unlit(&Mesh::grid(3.0, 1.0, 0.02), &IDENTITY4, 0xFF4A_4F5A);
        let mut model = rotate_yx(0.3, 0.0);
        model[13] = 1.0; // move the cube up: it stands on the grid
        self.r3d.draw(&self.mesh, &model, 0xFFCC_8844, [-0.4, -1.0, -0.7]);
        ui.set_image("view", w, h, self.r3d.pixels());
    }

    /// Orbit while the user drags the view.
    pub fn action(&mut self, a: &Action) -> bool {
        if &*a.name != "view.drag" {
            return false;
        }
        if a.event == "drag-start" {
            self.last = (0.0, 0.0);
        }
        self.yaw -= (a.dx - self.last.0) * 0.01;
        self.pitch = (self.pitch + (a.dy - self.last.1) * 0.01).clamp(-1.0, 1.5);
        self.last = (a.dx, a.dy);
        true
    }
}

// endregion

fn view_3d() {
    let mut ui = base_ui();
    let mut view = View3d::new(&mut ui);
    let mut h = Harness::new(ui, VIEW, (520.0, 360.0));
    view.render(&mut h.ui, 1.0);
    h.frame();
    let from = h.center("view");
    let before = view.yaw;
    for a in h.drag(from, (from.0 + 60.0, from.1 + 10.0)) {
        if view.action(&a) {
            view.render(&mut h.ui, 1.0);
        }
    }
    assert!(view.yaw < before);
    h.png("view3d");
}
