//! `<stage-3d>`: the canvas of the viewer. A native widget that shows the
//! render target and keeps the camera.
//!
//! It only does what markup cannot: it paints the target's image over its
//! whole box, takes the wheel (zoom), and asks for display frames while
//! something moves (the turntable, a fling, a zoom that eases in). Drags
//! and pinches are the core's gestures (`on-pan`, `on-pinch` on the same
//! node): mouse, pen and touch come in as the same pointer events, and the
//! app hands each gesture to [`Stage::pan`] and [`Stage::pinch`].
//!
//! When nothing moves it asks for nothing: an idle viewer draws no frames.

use renderfi::native::{Event, Handled, NativeWidget, Painter, Rect, WidgetCx};
use renderfi::Ui;

/// Radians per pixel of a drag.
const TURN_PER_PIXEL: f32 = 0.008;
/// Radians per second of the turntable.
const SPIN_SPEED: f32 = 0.45;
/// How fast a fling slows down (1/s) and the speed at which it stops.
const FLING_DECAY: f32 = 3.0;
const FLING_STOP: f32 = 0.02;
/// How fast the camera follows a wheel zoom (1/s).
const ZOOM_EASE: f32 = 14.0;
/// The nearest and the farthest camera.
pub const NEAR: f32 = 3.0;
pub const FAR: f32 = 11.0;
/// The camera's angle above the ground, at most and at least.
const PITCH: (f32, f32) = (-0.35, 1.25);

/// Where the camera is: it looks at the shape from `distance`, turned by
/// `yaw` around it and `pitch` above it. `turn` is the turntable's angle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub turn: f32,
}

impl Default for Orbit {
    fn default() -> Orbit {
        Orbit { yaw: 0.5, pitch: 0.28, distance: 6.4, turn: 0.0 }
    }
}

impl Orbit {
    /// The camera's place: on a ball around the point it looks at.
    pub fn eye(&self, target: [f32; 3]) -> [f32; 3] {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        [target[0] + self.distance * cp * sy, target[1] + self.distance * sp, target[2] + self.distance * cp * cy]
    }
}

pub struct Stage {
    /// The render target the widget shows.
    name: String,
    orbit: Orbit,
    /// Where a wheel zoom goes; the camera eases there.
    zoom_to: f32,
    spin: bool,
    /// The speed of a fling (radians per second of yaw).
    fling: f32,
    /// A finger or the mouse turns the camera now.
    dragging: bool,
    /// The offset of the last pan event, and the distance at the start of a pinch.
    pan_at: (f32, f32),
    pinch_from: f32,
    /// The time of the last frame while something moves.
    last: Option<f64>,
}

impl Stage {
    /// Register `<stage-3d>`; each node shows the render target `name`.
    pub fn register(ui: &mut Ui, name: &'static str) {
        let defaults = [("role", renderfi::Value::from("image")), ("label", renderfi::Value::from("3D view: drag to turn, scroll or pinch to zoom"))];
        ui.register_native("stage-3d", "box", Vec::new(), &defaults, move |_| {
            Box::new(Stage { name: name.to_string(), orbit: Orbit::default(), zoom_to: Orbit::default().distance, spin: true, fling: 0.0, dragging: false, pan_at: (0.0, 0.0), pinch_from: 0.0, last: None })
        })
        .expect("stage-3d");
    }

    pub fn orbit(&self) -> Orbit {
        self.orbit
    }

    pub fn spinning(&self) -> bool {
        self.spin
    }

    /// Turn the turntable on or off.
    pub fn set_spin(&mut self, cx: &mut WidgetCx, on: bool) {
        self.spin = on;
        self.wake(cx);
    }

    /// A pan of the gesture recognizer (`on-pan`): `dx`, `dy` is the
    /// offset since the press, `vx` the speed when it was let go.
    pub fn pan(&mut self, cx: &mut WidgetCx, event: &str, dx: f32, dy: f32, vx: f32) {
        match event {
            "pan-start" => {
                (self.dragging, self.fling, self.pan_at) = (true, 0.0, (0.0, 0.0));
                self.turn_by(dx, dy);
            }
            "pan" => self.turn_by(dx, dy),
            "pan-end" => {
                self.dragging = false;
                // a fast release goes on turning and slows down
                self.fling = if vx.abs() > 50.0 { -vx * TURN_PER_PIXEL } else { 0.0 };
                self.wake(cx);
            }
            _ => {
                self.dragging = false;
                self.wake(cx);
            }
        }
    }

    fn turn_by(&mut self, dx: f32, dy: f32) {
        let (mx, my) = (dx - self.pan_at.0, dy - self.pan_at.1);
        self.pan_at = (dx, dy);
        self.orbit.yaw -= mx * TURN_PER_PIXEL;
        self.orbit.pitch = (self.orbit.pitch + my * TURN_PER_PIXEL).clamp(PITCH.0, PITCH.1);
    }

    /// A pinch (`on-pinch`): `scale` since its start. The camera follows
    /// the fingers at once.
    pub fn pinch(&mut self, event: &str, scale: f32) {
        if event == "pinch-start" {
            self.pinch_from = self.zoom_to;
        }
        if scale > 0.0 {
            self.zoom_to = (self.pinch_from / scale).clamp(NEAR, FAR);
            self.orbit.distance = self.zoom_to;
        }
    }

    /// Something will move (the turntable, a fling, a zoom): ask for
    /// display frames.
    pub fn wake(&mut self, cx: &mut WidgetCx) {
        if self.moving() {
            cx.request_tick();
        }
    }

    fn moving(&self) -> bool {
        (self.spin && !self.dragging) || self.fling != 0.0 || self.orbit.distance != self.zoom_to
    }

    /// One display frame at `time` (seconds): move what moves.
    fn step(&mut self, time: f64) {
        let dt = self.last.map_or(0.0, |last| (time - last).clamp(0.0, 0.1)) as f32;
        self.last = Some(time);
        if self.spin && !self.dragging {
            self.orbit.turn = (self.orbit.turn + SPIN_SPEED * dt) % std::f32::consts::TAU;
        }
        if self.fling != 0.0 {
            self.orbit.yaw += self.fling * dt;
            self.fling *= (-FLING_DECAY * dt).exp();
            if self.fling.abs() < FLING_STOP {
                self.fling = 0.0;
            }
        }
        let to_go = self.zoom_to - self.orbit.distance;
        self.orbit.distance = if to_go.abs() < 0.002 { self.zoom_to } else { self.orbit.distance + to_go * (1.0 - (-ZOOM_EASE * dt).exp()) };
    }
}

impl NativeWidget for Stage {
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        // the target is made at the box's size in device pixels: shown 1:1
        let s = cx.size();
        p.image(&self.name, Rect::new(0.0, 0.0, s.width, s.height));
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match *event {
            Event::Wheel { dy, .. } => {
                // a wheel notch (about 40 to 100 pixels) zooms by about 10 %
                self.zoom_to = (self.zoom_to * (dy * 0.0025).exp()).clamp(NEAR, FAR);
                self.wake(cx);
            }
            Event::Frame { time } => {
                self.step(time);
                if self.moving() {
                    cx.request_tick();
                } else {
                    self.last = None; // the next move starts with no jump
                }
            }
            // presses, moves and releases go to the gestures of the node
            _ => return Handled::No,
        }
        Handled::Yes
    }
}
