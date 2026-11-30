//! The 3D demo of www.renderfi.com: a product viewer.
//!
//! One shape (a torus knot, a ring or a ball) with a PBR material, a soft
//! shadow under it, and a glass panel over the canvas to pick the
//! material, the roughness, the shape, the environment and the turntable.
//! Drag (mouse or finger) turns the camera, the wheel or a pinch zooms. A
//! readout shows the frames per second and the work per frame.
//!
//! - The 3D scene is drawn by the built-in 3D pipeline
//!   (`rf_render::scene3d`) into a render target, with 4x MSAA, at the
//!   size the canvas is shown at in device pixels (`WidgetCx::pixel_size`):
//!   sharp at every display scale (devicePixelRatio).
//! - The canvas is a small native widget ([`stage`]): it shows the target
//!   and asks for display frames only while something moves. With the
//!   turntable off and no input, nothing is drawn.
//! - The rest is markup and CSS (`viewer.rfml`): the glass panel blurs the
//!   scene behind it (`backdrop-filter`), and the environment is a CSS
//!   gradient behind the 3D target, whose background is clear.
//!
//! `pipeline` is not the demo: it has the six test views of the WebGPU
//! test (`web-3d-views`, `web/tests/scene3d.mjs`).

pub mod meshes;
pub mod pipeline;
pub mod stage;

use renderfi::{Action, Input, NodeId, Ui};
use rf_render::scene3d::{Cull, DrawStyle, Material3d, Scene3d, Texture3d};
use rf_render::soft3d::{Mat4, Mesh, look_at, mat_mul, perspective, rotate_yx};
use stage::Stage;
use std::sync::Arc;
use std::time::Duration;

/// The name of the render target the canvas shows.
pub const TARGET: &str = "stage";
/// The size of the window natively.
pub const SIZE: (u32, u32) = (1280, 800);

/// A material to pick: its name, its color (linear), metallic and
/// roughness, and whether it has the hammered normal map.
pub struct Preset {
    pub name: &'static str,
    pub base: [f32; 3],
    pub metallic: f32,
    pub roughness: f32,
    pub hammered: bool,
}

pub const MATERIALS: [Preset; 7] = [
    Preset { name: "Gold", base: [1.0, 0.71, 0.29], metallic: 1.0, roughness: 0.2, hammered: false },
    Preset { name: "Silver", base: [0.97, 0.96, 0.95], metallic: 1.0, roughness: 0.12, hammered: false },
    Preset { name: "Copper", base: [0.95, 0.64, 0.54], metallic: 1.0, roughness: 0.32, hammered: false },
    Preset { name: "Hammered", base: [0.8, 0.8, 0.83], metallic: 1.0, roughness: 0.3, hammered: true },
    Preset { name: "Ceramic", base: [0.86, 0.86, 0.84], metallic: 0.0, roughness: 0.12, hammered: false },
    Preset { name: "Ruby", base: [0.6, 0.02, 0.06], metallic: 0.25, roughness: 0.22, hammered: false },
    Preset { name: "Rubber", base: [0.025, 0.025, 0.03], metallic: 0.0, roughness: 0.8, hammered: false },
];

/// An environment: the CSS class of the page (its gradient), the light
/// from all around (sRGB 0xRRGGBB), the key light's direction (in the
/// view: x right, y up, -z into the picture) and how dark the shadow is.
pub struct Environment {
    pub name: &'static str,
    pub class: &'static str,
    pub ambient: u32,
    pub light: [f32; 3],
    pub shadow: u8,
}

pub const ENVIRONMENTS: [Environment; 4] = [
    Environment { name: "Studio", class: "env-studio", ambient: 0x4A4E56, light: [-0.45, -0.6, -0.65], shadow: 230 },
    Environment { name: "Sunset", class: "env-sunset", ambient: 0x6A4048, light: [0.75, -0.3, -0.6], shadow: 200 },
    Environment { name: "Night", class: "env-night", ambient: 0x1C2A4C, light: [-0.3, -0.85, 0.45], shadow: 255 },
    Environment { name: "Day", class: "env-day", ambient: 0x9AA4B0, light: [-0.3, -0.9, -0.35], shadow: 110 },
];

pub const SHAPES: [&str; 3] = ["Knot", "Ring", "Orb"];

/// What the user picked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub material: usize,
    pub roughness: f32,
    pub shape: usize,
    pub environment: usize,
}

/// What the last picture showed: a new one is drawn when it changes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    look: Look,
    orbit: stage::Orbit,
    size: (u32, u32),
    shift: (f32, f32),
}

/// The frame rate readout: frames with a new 3D picture, and the work of
/// the window's frame for them (update, layout, recording, the GPU calls).
#[derive(Default)]
struct Stats {
    frames: u32,
    work: Duration,
    since: Option<f64>,
    last: f64,
    idle: bool,
}

/// How often the readout changes, and how long after the last frame it says "idle".
const READOUT_EVERY: f64 = 0.5;
const IDLE_AFTER: f64 = 0.6;

/// The viewer: the UI, the meshes and what the user picked. It is the UI
/// of the window ([`rf_app::WindowUi`]): it takes the actions itself.
pub struct Viewer {
    pub ui: Ui,
    stage: NodeId,
    pub look: Look,
    shapes: [Arc<Mesh>; 3],
    triangles: [usize; 3],
    ground: Arc<Mesh>,
    shadow: Arc<Texture3d>,
    hammered: Arc<Texture3d>,
    /// The material of `look` (made again when it changes).
    material: (Look, Arc<Material3d>),
    drawn: Option<Drawn>,
    stats: Stats,
}

/// The markup and CSS of the page.
pub fn markup() -> String {
    let chip = |i: usize, p: &Preset| {
        let srgb = |c: f32| (rf_render::scene3d::linear_to_srgb(c.clamp(0.0, 1.0)) * 255.0).round() as u32;
        let color = format!("#{:02x}{:02x}{:02x}", srgb(p.base[0]), srgb(p.base[1]), srgb(p.base[2]));
        let kind = if p.metallic > 0.5 { "metal" } else { "plain" };
        format!(r#"<box id="material-{i}" class="chip" on-click="material.{i}"><box class="dot {kind}" style="background-color: {color}"/><text>{}</text></box>"#, p.name)
    };
    let chips: String = MATERIALS.iter().enumerate().map(|(i, p)| chip(i, p)).collect();
    let shapes: String = SHAPES.iter().enumerate().map(|(i, s)| format!(r#"<box id="shape-{i}" class="segment" on-click="shape.{i}"><text>{s}</text></box>"#)).collect();
    let envs: String = ENVIRONMENTS.iter().enumerate().map(|(i, e)| format!(r#"<box id="env-{i}" class="env {}" on-click="env.{i}"><text>{}</text></box>"#, e.class, e.name)).collect();
    include_str!("viewer.rfml").replace("{chips}", &chips).replace("{shapes}", &shapes).replace("{envs}", &envs)
}

impl Viewer {
    pub fn new() -> Viewer {
        let mut ui = Ui::new();
        Stage::register(&mut ui, TARGET);
        let root = ui.load_markup(&markup()).unwrap_or_else(|e| panic!("viewer.rfml: {e:#?}"));
        ui.set_root(root).expect("root");
        let stage = ui.find("stage").expect("the stage");
        let shapes = [meshes::knot(), meshes::ring(), meshes::orb()];
        let triangles = [meshes::triangles(&shapes[0]), meshes::triangles(&shapes[1]), meshes::triangles(&shapes[2])];
        let look = Look { material: 0, roughness: MATERIALS[0].roughness, shape: 0, environment: 0 };
        let hammered = meshes::hammered(256, 8);
        let mut viewer = Viewer {
            ui,
            stage,
            look,
            shapes: shapes.map(Arc::new),
            triangles,
            ground: Arc::new(meshes::ground()),
            shadow: meshes::shadow(),
            material: (look, material(&look, &hammered)),
            hammered,
            drawn: None,
            stats: Stats::default(),
        };
        viewer.show_look();
        viewer
    }

    /// The node of the canvas.
    pub fn stage(&self) -> NodeId {
        self.stage
    }

    /// Handle one action of the UI.
    pub fn action(&mut self, a: &Action) {
        let (what, index) = a.name.split_once('.').unwrap_or((&a.name, ""));
        let index: usize = index.parse().unwrap_or(0);
        match what {
            "stage" if a.name.ends_with("pan") => {
                self.ui.with_native::<Stage, _>(a.node, |s, cx| s.pan(cx, a.event, a.dx, a.dy, a.vx));
            }
            "stage" => {
                let scale = a.payload.as_f32().unwrap_or(1.0);
                self.ui.with_native::<Stage, _>(a.node, |s, _| s.pinch(a.event, scale));
            }
            "material" if index < MATERIALS.len() => {
                self.look.material = index;
                self.look.roughness = MATERIALS[index].roughness;
            }
            "shape" if index < SHAPES.len() => self.look.shape = index,
            "env" if index < ENVIRONMENTS.len() => self.look.environment = index,
            "rough" if matches!(a.event, "press" | "drag-start" | "drag") => {
                if let Some(track) = self.ui.layout(a.node).map(|l| l.rect) {
                    self.look.roughness = ((a.x - track.x) / track.width.max(1.0)).clamp(0.0, 1.0);
                }
            }
            "spin" => {
                let stage = self.stage;
                self.ui.with_native::<Stage, _>(stage, |s, cx| {
                    let on = !s.spinning();
                    s.set_spin(cx, on);
                });
            }
            _ => return,
        }
        self.show_look();
    }

    /// The panel shows what is picked.
    fn show_look(&mut self) {
        let ui = &mut self.ui;
        let pick = |ui: &mut Ui, prefix: &str, count: usize, on: usize| {
            for i in 0..count {
                if let Some(n) = ui.find(&format!("{prefix}-{i}")) {
                    let _ = ui.set_class(n, "on", i == on);
                }
            }
        };
        pick(ui, "material", MATERIALS.len(), self.look.material);
        pick(ui, "shape", SHAPES.len(), self.look.shape);
        pick(ui, "env", ENVIRONMENTS.len(), self.look.environment);
        if let Some(root) = ui.find("root") {
            for (i, e) in ENVIRONMENTS.iter().enumerate() {
                let _ = ui.set_class(root, e.class, i == self.look.environment);
            }
        }
        let percent = self.look.roughness * 100.0;
        for (id, style) in [("rough-fill", format!("width: {percent:.1}%")), ("rough-knob", format!("left: {percent:.1}%"))] {
            if let Some(n) = ui.find(id) {
                let _ = ui.set_style(n, &style);
            }
        }
        if let Some(n) = ui.find("rough-value") {
            let _ = ui.set(n, "text", format!("{:.2}", self.look.roughness));
        }
        let spinning = ui.with_native::<Stage, _>(self.stage, |s, _| s.spinning()).unwrap_or(true);
        if let Some(n) = ui.find("spin") {
            let _ = ui.set_class(n, "on", spinning);
        }
    }

    /// The picture to draw when the last one is out of date: the size of
    /// the target in device pixels (the target is made that size here)
    /// and the scene. `scale`: device pixels
    /// per logical pixel. `None`: nothing changed (or the canvas has no
    /// layout yet).
    pub fn take_scene(&mut self, scale: f32) -> Option<(u32, u32, Scene3d)> {
        let rect = self.ui.layout(self.stage)?.rect;
        // the target has the size the frame shows the canvas at: 1:1, sharp
        let (orbit, size) = self.ui.with_native::<Stage, _>(self.stage, |s, cx| (s.orbit(), cx.pixel_size(scale)))?;
        let shift = self.lens_shift(rect.width, rect.height);
        let key = Drawn { look: self.look, orbit, size, shift };
        if self.drawn == Some(key) {
            return None;
        }
        if self.drawn.is_none_or(|d| d.size != size) {
            // the canvas shows the target at this size: one texel per device
            // pixel. It paints again, with the image of the new size.
            self.ui.create_target(TARGET, size.0, size.1);
            // (and the first picture starts the turntable)
            self.ui.with_native::<Stage, _>(self.stage, |s, cx| {
                cx.request_repaint();
                s.wake(cx);
            });
        }
        self.drawn = Some(key);
        Some((size.0, size.1, self.scene(&key)))
    }

    /// Move the picture's center away from the panel, as a part of the
    /// view (x, y in clip space): the shape sits in the middle of the room
    /// the panel leaves. The panel is on the right, or at the bottom on a
    /// narrow screen.
    fn lens_shift(&self, width: f32, height: f32) -> (f32, f32) {
        let Some(panel) = self.ui.find("panel").and_then(|n| self.ui.layout(n)).map(|l| l.rect) else { return (0.0, 0.0) };
        if panel.x > width * 0.5 {
            ((width - panel.x) / width.max(1.0), 0.0)
        } else if panel.y > height * 0.4 {
            (0.0, -(height - panel.y) / height.max(1.0))
        } else {
            (0.0, 0.0)
        }
    }

    fn scene(&mut self, key: &Drawn) -> Scene3d {
        let env = &ENVIRONMENTS[key.look.environment];
        let target = [0.0, -0.1, 0.0];
        let view = look_at(key.orbit.eye(target), target, [0.0, 1.0, 0.0]);
        // the shape fits the room the panel leaves: a narrow room (a phone)
        // sees it through a wider lens
        // (the free height, and the free width, both in heights of the picture)
        let aspect = key.size.0 as f32 / key.size.1.max(1) as f32;
        let fit = (1.0 - key.shift.1.abs()).min((1.0 - key.shift.0.abs()) * aspect).clamp(0.2, 1.0);
        let fov = 2.0 * (0.31f32.tan() / fit).atan();
        let mut projection = perspective(fov, aspect, 0.1, 50.0);
        // (x_ndc gets -m[8], y_ndc -m[9]: a shift of the lens)
        projection[8] = key.shift.0;
        projection[9] = key.shift.1;
        // a clear background: the page's gradient shows behind the shape
        let mut scene = Scene3d::new(0x0000_0000, view, projection);
        scene.light = env.light;
        scene.light_in_view = true;
        scene.ambient = env.ambient;
        if self.material.0 != key.look {
            self.material = (key.look, material(&key.look, &self.hammered));
        }
        // the shadow first: it is see-through and writes no depth
        let shadow = DrawStyle { cull: Cull::None, depth_write: false, ..DrawStyle::flat() };
        scene.draw_textured(&self.ground, mat_mul(&translate(0.0, -1.35, 0.0), &scale(1.35)), (env.shadow as u32) << 24 | 0xFF_FFFF, shadow, &self.shadow);
        let model = mat_mul(&translate(0.0, 0.05, 0.0), &rotate_yx(key.orbit.turn, 0.0));
        scene.draw_material(&self.shapes[key.look.shape], model, DrawStyle::default(), &self.material.1);
        scene
    }

    /// A frame with a new 3D picture was drawn; it took `work`.
    pub fn note_frame(&mut self, work: Duration) {
        let now = self.ui.now();
        let s = &mut self.stats;
        s.frames += 1;
        s.work += work;
        s.last = now;
        let since = *s.since.get_or_insert(now);
        if now - since >= READOUT_EVERY {
            let fps = (s.frames - 1).max(1) as f64 / (now - since);
            let ms = s.work.as_secs_f64() * 1000.0 / s.frames as f64;
            (s.frames, s.work, s.since, s.idle) = (1, Duration::ZERO, Some(now), false);
            let ms = if ms < 1.0 { format!("{ms:.2}") } else { format!("{ms:.1}") };
            self.show_readout(&format!("{fps:.0} fps · {ms} ms of work per frame"));
        } else if s.idle {
            s.idle = false;
            self.show_readout("…");
        }
    }

    fn show_readout(&mut self, fps: &str) {
        let info = match &self.drawn {
            Some(d) => format!("{} × {} px · 4× MSAA · {}k triangles", d.size.0, d.size.1, self.triangles[d.look.shape].div_ceil(1000)),
            None => String::new(),
        };
        for (id, text) in [("fps", fps), ("info", info.as_str())] {
            if let Some(n) = self.ui.find(id) {
                let _ = self.ui.set(n, "text", text);
            }
        }
    }

    /// No new picture for a while: say so (the window draws nothing more).
    fn note_idle(&mut self) {
        let s = &mut self.stats;
        if !s.idle && s.since.is_some() && self.ui.now() - s.last >= IDLE_AFTER {
            (s.idle, s.frames, s.work, s.since) = (true, 0, Duration::ZERO, None);
            self.show_readout("idle · 0 fps: nothing moves, nothing is drawn");
        }
    }
}

impl Default for Viewer {
    fn default() -> Viewer {
        Viewer::new()
    }
}

impl rf_app::WindowUi for Viewer {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, input: Input) -> Vec<Action> {
        for a in self.ui.input(input) {
            self.action(&a);
        }
        Vec::new()
    }
    fn after_update(&mut self) -> bool {
        self.note_idle();
        false
    }
    fn timeout(&self) -> Option<Duration> {
        let s = &self.stats;
        // the readout says "idle" a little after the last frame
        (!s.idle && s.since.is_some()).then(|| Duration::from_secs_f64((s.last + IDLE_AFTER - self.ui.now()).max(0.0)))
    }
}

/// The material of a look.
fn material(look: &Look, hammered: &Arc<Texture3d>) -> Arc<Material3d> {
    let p = &MATERIALS[look.material];
    Arc::new(Material3d {
        base_color: [p.base[0], p.base[1], p.base[2], 1.0],
        metallic: p.metallic,
        roughness: look.roughness,
        normal_map: p.hammered.then(|| hammered.clone()),
        normal_scale: 0.8,
        ..Material3d::default()
    })
}

fn translate(x: f32, y: f32, z: f32) -> Mat4 {
    let mut m = rf_render::soft3d::IDENTITY4;
    (m[12], m[13], m[14]) = (x, y, z);
    m
}

fn scale(s: f32) -> Mat4 {
    let mut m = rf_render::soft3d::IDENTITY4;
    (m[0], m[5], m[10]) = (s, s, s);
    m
}

#[cfg(test)]
mod tests;
