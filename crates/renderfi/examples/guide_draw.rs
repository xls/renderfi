//! Cookbook recipes: drawing, images and a 3D view (docs/guide/cookbook.md, drawing.md).
//!
//!   cargo run --release -p renderfi --example guide_draw   # -> out/guide/*.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::canvas::Drawing;
use renderfi::rf_image::{self, DecodeOptions, DecoderProvider, ImageBuf, Source};
use renderfi::{Action, NodeId, Surface, Ui};
use rf_vulkan::{TargetPass, VulkanRenderer};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use rf_render::gpu::RenderTargets;
use rf_render::scene3d::Scene3d;
use rf_render::soft3d::{IDENTITY4, Mesh, Soft3d, look_at, perspective, rotate_yx};
use rf_widgets::select;
use std::collections::VecDeque;

pub fn main() {
    live_chart();
    image_viewer();
    image_async_and_decoder();
    targets();
    view_3d();
}

// region: chart
const CHART: &str = r##"
<box class="app">
  <style> .chart { height: 140; border-radius: 6; background-color: var(--rf-field) } </style>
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

/// A small PNG file, so this recipe needs no fixture. A real app has its own files.
pub fn write_test_png(path: &Path) {
    let (w, h) = (160u32, 90u32);
    let mut surface = Surface::new(w, h);
    let (pixels, stride) = surface.pixels_mut();
    for y in 0..h {
        for x in 0..w {
            let checker = if (x / 8 + y / 8) % 2 == 0 { 0 } else { 24 };
            let (r, g) = ((x * 255 / w).saturating_sub(checker), (y * 255 / h).saturating_sub(checker));
            pixels[(y * stride + x) as usize] = 0xFF00_0000 | (r << 16) | (g << 8) | 160;
        }
    }
    surface.save(path).unwrap();
}

/// Decode a file and show it in `<image src="photo"/>`. PNG, JPEG, GIF, WebP, TIFF, BMP, ICO,
/// TGA, QOI, PSD, HDR and DDS work; animated files play. On an error the image stays as it
/// was, and you get the reason.
pub fn show_picture(ui: &mut Ui, path: &Path) -> Result<(), rf_image::Error> {
    ui.load_image_file("photo", path) // from memory: ui.load_image("photo", &bytes)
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
    let path = std::env::temp_dir().join(format!("renderfi-guide-{}.png", std::process::id()));
    write_test_png(&path);
    show_picture(&mut ui, &path).unwrap(); // images first: an <image> without pixels is a warning
    std::fs::remove_file(&path).ok();
    let mut h = Harness::new(ui, VIEWER, (520.0, 330.0));
    h.frame();
    let fit = h.ui.find("fit").unwrap();
    select::set_value(&mut h.ui, fit, "cover").unwrap();
    viewer_action(&mut h.ui, &Action { name: "fit".into(), node: fit, ..Default::default() });
    h.frame();
    h.png("image-viewer");
}

// region: image-async
/// Big files decode on worker threads, so the window does not stall. The image
/// shows at the first `update` after its decode ends. Put a placeholder first.
pub fn load_in_background(ui: &mut Ui, path: PathBuf, wake: impl Fn() + Send + Sync + 'static) {
    ui.set_image("photo", 1, 1, vec![0xFF20_2226]);
    ui.set_image_loaded_callback(wake); // runs on a worker: wake the event loop (rf_platform::Waker)
    ui.load_image_file_async("photo", path); // or load_image_async(name, bytes)
    // ui.images_loading() is the number of loads not shown yet. A later load or set_image of the same name wins.
}
// endregion

// region: image-decoder
/// A new file format is a `DecoderProvider`. This one reads "RFPX": the four letters, width and height
/// as u16 (little endian), then RGB bytes.
pub struct RfpxDecoder;

impl DecoderProvider for RfpxDecoder {
    fn id(&self) -> &'static str {
        "rfpx"
    }
    fn name(&self) -> &'static str {
        "RFPX image"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["rfpx"]
    }
    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(b"RFPX") // formats without a signature return false and match by extension
    }
    fn decode(&self, source: &Source<'_>, _options: &DecodeOptions) -> rf_image::Result<ImageBuf> {
        let b = source.bytes();
        let (w, h) = (u16::from_le_bytes([b[4], b[5]]) as u32, u16::from_le_bytes([b[6], b[7]]) as u32);
        let pixels = b[8..].chunks(3).filter(|c| c.len() == 3).map(|c| 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect();
        ImageBuf::new(w, h, pixels) // premultiplied 0xAARRGGBB, rows from the top, upright
    }
}

/// Decoders are tried in order: put yours before the built-in ones to replace a format.
pub fn add_rfpx(ui: &mut Ui) {
    ui.image_codecs_mut().add_decoder_first(Arc::new(RfpxDecoder));
}
// endregion

// region: targets
/// A render target is a named texture that the renderer fills. `<image src="thumb"/>` shows it
/// like any image (fit, clip, radius). Sizes are in device pixels.
pub fn thumbnail(ui: &mut Ui, panel: NodeId) {
    ui.create_target("thumb", 160, 100); // before the first update that shows it
    // UI to texture: draw a node and its subtree (a thumbnail, a cached panel).
    // The CPU renderer does it in render_into; a GPU app gives ui.take_target_jobs() to its backend.
    ui.render_node_to_target("thumb", panel, 1.0, 0xFF00_0000).unwrap();
}

/// A 3D view described once as a `Scene3d`. With a GPU renderer the scene goes to a target (4x MSAA, no
/// pixels copied). Without one, the CPU draws the same scene into image pixels.
pub fn show_scene<R: RenderTargets>(ui: &mut Ui, name: &str, scene: &Scene3d, size: (u32, u32), gpu: Option<&mut R>, soft: &mut Soft3d) {
    match gpu {
        Some(gpu) => {
            ui.create_target(name, size.0, size.1);
            gpu.set_target_scene(name, scene.clone());
        }
        None => {
            soft.resize(size.0, size.1);
            soft.render(scene);
            ui.set_image(name, size.0, size.1, soft.pixels());
        }
    }
}

/// Bring your own engine: the callback gets the native Vulkan handles (device, the frame's command
/// buffer, the target's image and view, size, frame index) in each frame that shows the target
/// while it is dirty. Rust only for now: the C API has no GPU backend yet.
pub fn custom_renderer(gpu: &mut VulkanRenderer) {
    gpu.set_target_renderer("engine", Some(Box::new(|pass: &TargetPass| {
        let _ = (pass.command_buffer, pass.image, pass.view, pass.width, pass.height, pass.frame_index);
        // record your commands into pass.command_buffer
    })));
    gpu.mark_target_dirty("engine"); // draw again in the next frame
}
// endregion

// region: view3d
const VIEW: &str = r##"
<box class="app">
  <style> .frame { border-radius: 6; overflow: hidden; border-width: 1; border-color: var(--rf-line) } </style>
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

fn image_async_and_decoder() {
    let path = std::env::temp_dir().join(format!("renderfi-guide-async-{}.png", std::process::id()));
    write_test_png(&path);
    let mut ui = base_ui();
    let woken = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let w = woken.clone();
    load_in_background(&mut ui, path.clone(), move || {
        w.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    while ui.images_loading() > 0 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        ui.update(100.0, 100.0); // the loaded image is shown here
    }
    assert_eq!(woken.load(std::sync::atomic::Ordering::Relaxed), 1);
    std::fs::remove_file(&path).ok();

    add_rfpx(&mut ui);
    let mut bytes = b"RFPX".to_vec();
    bytes.extend([2, 0, 1, 0, 255, 0, 0, 0, 255, 0]); // 2 x 1: red, green
    ui.load_image("raw", &bytes).unwrap();
    assert!(ui.load_image("bad", b"not an image").is_err());
    ui.take_warnings();
}

fn targets() {
    let markup = r##"<box class="app" style="flex-direction: row">
        <box id="panel" class="card" style="width: 160; height: 100"><text class="title">Panel</text><text class="muted">drawn into a target</text></box>
        <image src="thumb" style="width: 160; height: 100; border-radius: 8"/>
        <image src="scene" style="width: 160; height: 100; border-radius: 8"/>
      </box>"##;
    let mut ui = base_ui();
    ui.create_target("thumb", 160, 100);
    ui.set_image("scene", 1, 1, vec![0]);
    let mut h = Harness::new(ui, markup, (520.0, 140.0));
    let panel = h.ui.find("panel").unwrap();
    thumbnail(&mut h.ui, panel);
    let mut soft = Soft3d::new(1, 1);
    let mut scene = Scene3d::new(0xFF2A_2D33, look_at([3.0, 2.5, 4.0], [0.0; 3], [0.0, 1.0, 0.0]), perspective(0.8, 1.6, 0.1, 50.0));
    scene.light = [-0.4, -1.0, -0.7];
    scene.lit(&Arc::new(Mesh::cube(1.0)), rotate_yx(0.5, 0.2), 0xFFCC_8844);
    show_scene(&mut h.ui, "scene", &scene, (160, 100), None::<&mut VulkanRenderer>, &mut soft);
    h.png("targets");
}
