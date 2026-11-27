//! The transform gizmo: handles to move, rotate and scale in a 3D view.
//!
//! This module is written to be reused: it knows nothing about the
//! modeler. It needs a camera (`rf_render::camera::Camera`), a place and
//! three axes ([`Frame`]) and a painter. A widget with a 3D view hosts it
//! with three calls:
//!
//! - [`Gizmo::hit`]: which handle is under the pointer (hover, press);
//! - [`Drag`]: turns pointer positions into a [`Delta`] (a move, a turn or
//!   a scale) with snapping and typed numbers, for a handle or for the
//!   keyboard tools (G, R, S with X, Y, Z);
//! - [`Gizmo::paint`]: draws the handles with the widget's `Painter`, in
//!   screen space, so they keep their size when the camera zooms.
//!
//! All the work is in screen space or on rays from the camera. Nothing
//! here touches the UI tree: a drag paints the widget again and runs no
//! layout.

use mesh::{Mat4, Quat, Ray, Vec3};
use renderfi::native::Painter;
use renderfi::PathVerb;
use rf_render::camera::Camera;

/// What the gizmo does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Move,
    Rotate,
    Scale,
}

/// A part of the gizmo, or a constraint of a keyboard tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// Along one axis of the frame (0, 1, 2), or around it.
    Axis(usize),
    /// In the plane that the axis is the normal of (Shift + X, Y, Z).
    Plane(usize),
    /// Free: move in the view plane, turn like a trackball, scale all axes.
    Center,
    /// Turn around the direction of view (the outer ring).
    View,
}

/// Where the gizmo is and how it is turned: global, local or view axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub pivot: Vec3,
    /// Unit vectors at right angles.
    pub axes: [Vec3; 3],
}

impl Frame {
    pub fn global(pivot: Vec3) -> Frame {
        Frame { pivot, axes: [Vec3::X, Vec3::Y, Vec3::Z] }
    }
}

/// Snapping. Holding Ctrl flips `on` for the time it is held.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    pub on: bool,
    /// Grid step of a move, in world units.
    pub step: f32,
    /// Step of a turn, in radians.
    pub angle: f32,
    /// Step of a scale factor.
    pub scale: f32,
}

impl Default for Snap {
    fn default() -> Snap {
        Snap { on: false, step: 0.25, angle: 15f32.to_radians(), scale: 0.1 }
    }
}

/// What a drag asks for, relative to where the drag began.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Delta {
    Move(Vec3),
    /// Turn by `angle` radians around `axis` through the pivot.
    Rotate { axis: Vec3, angle: f32 },
    /// Factors along the three axes of the frame, around the pivot.
    Scale(Vec3),
}

impl Delta {
    /// The change as a matrix in world space: `new = matrix * old`.
    /// `pivot` may differ from the frame's (each object around its own
    /// origin).
    pub fn matrix(&self, frame: &Frame, pivot: Vec3) -> Mat4 {
        let about = |m: Mat4| Mat4::translation(pivot) * m * Mat4::translation(-pivot);
        match *self {
            Delta::Move(v) => Mat4::translation(v),
            Delta::Rotate { axis, angle } => about(Mat4::rotation(Quat::from_axis_angle(axis, angle))),
            Delta::Scale(s) => {
                let [x, y, z] = frame.axes;
                let basis = Mat4([x.x, x.y, x.z, 0.0, y.x, y.y, y.z, 0.0, z.x, z.y, z.z, 0.0, 0.0, 0.0, 0.0, 1.0]);
                about(basis * Mat4::scale(s) * basis.transpose())
            }
        }
    }

    /// For the status bar: "X 1.25", "45.0°", "× 1.50".
    pub fn describe(&self, frame: &Frame) -> String {
        match *self {
            Delta::Move(v) => {
                let c = frame.axes.map(|a| a.dot(v));
                format!("Δ {:.3}  {:.3}  {:.3}  ({:.3})", c[0], c[1], c[2], v.length())
            }
            Delta::Rotate { angle, .. } => format!("{:.1}°", angle.to_degrees()),
            Delta::Scale(s) => format!("× {:.3}  {:.3}  {:.3}", s.x, s.y, s.z),
        }
    }
}

fn ray(cam: &Camera, x: f32, y: f32) -> Option<Ray> {
    cam.ray(x, y).map(|(o, d)| Ray::new(o.into(), d.into()))
}

fn screen(cam: &Camera, p: Vec3) -> Option<(f32, f32)> {
    cam.project(p.to_array()).map(|s| (s[0], s[1]))
}

/// The unit vector from `p` towards the viewer.
fn towards_viewer(cam: &Camera, p: Vec3) -> Vec3 {
    // the camera's back axis is the third row of the view matrix
    let back = Vec3::new(cam.view[2], cam.view[6], cam.view[10]);
    if cam.is_orthographic() {
        return back;
    }
    // the eye is the origin of camera space
    match Mat4(cam.view).inverse() {
        Some(inverse) => (inverse.transform_point(Vec3::ZERO) - p).normalize(),
        None => back,
    }
}

/// Where the ray comes nearest to the line through `p` along `a` (a unit
/// vector): the distance along the line. `None`: they are parallel.
fn along_axis(r: &Ray, p: Vec3, a: Vec3) -> Option<f32> {
    let d = r.dir.normalize();
    let (w, b) = (p - r.origin, a.dot(d));
    let denom = 1.0 - b * b;
    (denom > 1e-5).then(|| (b * d.dot(w) - a.dot(w)) / denom)
}

/// Where the ray meets the plane through `p` with normal `n`.
fn on_plane(r: &Ray, p: Vec3, n: Vec3) -> Option<Vec3> {
    let k = r.dir.dot(n);
    (k.abs() > 1e-6).then(|| r.at((p - r.origin).dot(n) / k))
}

fn round_to(v: f32, step: f32) -> f32 {
    if step > 0.0 { (v / step).round() * step } else { v }
}

/// A running drag of a handle, or a keyboard tool (G, R, S).
#[derive(Clone, Debug)]
pub struct Drag {
    pub kind: Kind,
    pub handle: Handle,
    pub frame: Frame,
    /// Where the pointer was when the drag began.
    start: (f32, f32),
    /// The last pointer position (a new constraint starts from it).
    last: (f32, f32),
    /// The turn so far, counted across the jump of atan2.
    angle: f32,
    last_angle: Option<f32>,
    /// The number typed while dragging ("2.5", "-90"); empty: the pointer
    /// decides.
    pub typed: String,
}

impl Drag {
    pub fn begin(kind: Kind, handle: Handle, frame: Frame, x: f32, y: f32) -> Drag {
        Drag { kind, handle, frame, start: (x, y), last: (x, y), angle: 0.0, last_angle: None, typed: String::new() }
    }

    /// Change the constraint while dragging (the X, Y, Z keys). The same
    /// key again gives the free handle back.
    pub fn constrain(&mut self, handle: Handle) {
        self.handle = if self.handle == handle { Handle::Center } else { handle };
        (self.angle, self.last_angle) = (0.0, None);
    }

    /// A key typed while dragging: digits, `.`, `-` and Backspace build a
    /// number that replaces the pointer's amount. True when the key was
    /// used.
    pub fn type_key(&mut self, c: char) -> bool {
        match c {
            '0'..='9' | '.' => self.typed.push(c),
            '-' => {
                if self.typed.starts_with('-') {
                    self.typed.remove(0);
                } else {
                    self.typed.insert(0, '-');
                }
            }
            '\u{8}' => {
                self.typed.pop();
            }
            _ => return false,
        }
        true
    }

    fn typed_value(&self) -> Option<f32> {
        match self.typed.as_str() {
            "" => None,
            "-" | "." | "-." => Some(0.0),
            t => t.parse().ok(),
        }
    }

    // region: drag-update
    /// The change for the pointer at `(x, y)`. `flip_snap`: Ctrl is held.
    pub fn update(&mut self, cam: &Camera, x: f32, y: f32, snap: &Snap, flip_snap: bool) -> Delta {
        self.last = (x, y);
        let snapping = snap.on != flip_snap;
        match self.kind {
            Kind::Move => self.moved(cam, x, y, if snapping { snap.step } else { 0.0 }),
            Kind::Rotate => self.turned(cam, x, y, if snapping { snap.angle } else { 0.0 }),
            Kind::Scale => self.scaled(cam, x, y, if snapping { snap.scale } else { 0.0 }),
        }
    }
    // endregion

    fn moved(&self, cam: &Camera, x: f32, y: f32, step: f32) -> Delta {
        let Frame { pivot, axes } = self.frame;
        let typed = self.typed_value();
        let (Some(r0), Some(r1)) = (ray(cam, self.start.0, self.start.1), ray(cam, x, y)) else { return Delta::Move(Vec3::ZERO) };
        Delta::Move(match self.handle {
            Handle::Axis(i) => {
                let a = axes[i];
                let d = match (typed, along_axis(&r0, pivot, a), along_axis(&r1, pivot, a)) {
                    (Some(v), ..) => v,
                    (None, Some(t0), Some(t1)) => round_to(t1 - t0, step),
                    _ => 0.0,
                };
                a * d
            }
            handle => {
                // a plane of the frame, or the plane that faces the viewer
                let n = match handle {
                    Handle::Plane(i) => axes[i],
                    _ => towards_viewer(cam, pivot),
                };
                let free: Vec<Vec3> = match handle {
                    Handle::Plane(i) => (0..3).filter(|&k| k != i).map(|k| axes[k]).collect(),
                    _ => axes.to_vec(),
                };
                if let Some(v) = typed {
                    return Delta::Move(free[0] * v);
                }
                let (Some(p0), Some(p1)) = (on_plane(&r0, pivot, n), on_plane(&r1, pivot, n)) else { return Delta::Move(Vec3::ZERO) };
                let d = p1 - p0;
                if step > 0.0 { free.iter().fold(Vec3::ZERO, |sum, &a| sum + a * round_to(a.dot(d), step)) } else { d }
            }
        })
    }

    fn turned(&mut self, cam: &Camera, x: f32, y: f32, step: f32) -> Delta {
        let Frame { pivot, axes } = self.frame;
        let viewer = towards_viewer(cam, pivot);
        let typed = self.typed_value().map(f32::to_radians);
        if self.handle == Handle::Center && typed.is_none() {
            // a trackball: the drag direction picks the axis
            let (dx, dy) = (x - self.start.0, y - self.start.1);
            let (right, up) = (Vec3::new(cam.view[0], cam.view[4], cam.view[8]), Vec3::new(cam.view[1], cam.view[5], cam.view[9]));
            let axis = right * dy + up * dx;
            let len = axis.length();
            if len < 1e-3 {
                return Delta::Rotate { axis: viewer, angle: 0.0 };
            }
            return Delta::Rotate { axis: axis / len, angle: round_to(len * 0.01, step) };
        }
        let axis = match self.handle {
            Handle::Axis(i) | Handle::Plane(i) => axes[i],
            _ => viewer,
        };
        if let Some(v) = typed {
            return Delta::Rotate { axis, angle: v };
        }
        // the angle of the pointer around the pivot on screen
        let Some((cx, cy)) = screen(cam, pivot) else { return Delta::Rotate { axis, angle: 0.0 } };
        let at = |px: f32, py: f32| (py - cy).atan2(px - cx);
        let now = at(x, y);
        let last = self.last_angle.unwrap_or_else(|| at(self.start.0, self.start.1));
        let mut step_angle = now - last;
        // the short way around
        if step_angle > std::f32::consts::PI {
            step_angle -= std::f32::consts::TAU;
        } else if step_angle < -std::f32::consts::PI {
            step_angle += std::f32::consts::TAU;
        }
        self.angle += step_angle;
        self.last_angle = Some(now);
        // screen y points down: a growing screen angle is clockwise, which
        // is a negative turn around an axis that points at the viewer
        let sign = if axis.dot(viewer) >= 0.0 { -1.0 } else { 1.0 };
        Delta::Rotate { axis, angle: round_to(self.angle * sign, step) }
    }

    fn scaled(&self, cam: &Camera, x: f32, y: f32, step: f32) -> Delta {
        let factor = match self.typed_value() {
            Some(v) => v,
            None => {
                let Some((cx, cy)) = screen(cam, self.frame.pivot) else { return Delta::Scale(Vec3::ONE) };
                let (a, b) = ((self.start.0 - cx, self.start.1 - cy), (x - cx, y - cy));
                let (la, lb) = (a.0.hypot(a.1).max(1.0), b.0.hypot(b.1));
                // the pointer on the other side of the pivot mirrors
                let sign = if a.0 * b.0 + a.1 * b.1 < 0.0 { -1.0 } else { 1.0 };
                round_to(sign * lb / la, step)
            }
        };
        Delta::Scale(match self.handle {
            Handle::Axis(i) => {
                let mut s = Vec3::ONE.to_array();
                s[i] = factor;
                s.into()
            }
            Handle::Plane(i) => {
                let mut s = [factor; 3];
                s[i] = 1.0;
                s.into()
            }
            _ => Vec3::splat(factor),
        })
    }
}

/// Colors of the x, y and z handles (straight alpha 0xAARRGGBB).
pub const AXIS_COLORS: [u32; 3] = [0xFFE8_4B5C, 0xFF7F_C63C, 0xFF3F_8CF0];
const HOVER: u32 = 0xFFFF_E066;
const NEUTRAL: u32 = 0xFFE6_E6E6;

/// The handles on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gizmo {
    pub kind: Kind,
    pub frame: Frame,
    /// Length of an axis handle in pixels.
    pub size: f32,
}

/// How near the pointer must be to a handle, in pixels.
const GRAB: f32 = 7.0;
/// Points of a rotate ring.
const RING: usize = 64;

impl Gizmo {
    pub fn new(kind: Kind, frame: Frame) -> Gizmo {
        Gizmo { kind, frame, size: 84.0 }
    }

    /// Length of an axis handle in world units, so it is `size` pixels on
    /// screen. `None`: the pivot is behind the camera.
    fn length(&self, cam: &Camera) -> Option<f32> {
        cam.world_per_pixel(self.frame.pivot.to_array()).map(|k| k * self.size)
    }

    /// The corners of the square handle of the plane with normal `i`.
    fn plane_quad(&self, i: usize, l: f32) -> [Vec3; 4] {
        let (a, b) = (self.frame.axes[(i + 1) % 3], self.frame.axes[(i + 2) % 3]);
        let p = self.frame.pivot;
        [(0.3, 0.3), (0.5, 0.3), (0.5, 0.5), (0.3, 0.5)].map(|(u, v)| p + a * (u * l) + b * (v * l))
    }

    /// The ring around axis `i`: its points on screen, with `None` where
    /// the ring is on the far side.
    fn ring(&self, cam: &Camera, i: usize, l: f32) -> Vec<Option<(f32, f32)>> {
        let (a, b) = (self.frame.axes[(i + 1) % 3], self.frame.axes[(i + 2) % 3]);
        let viewer = towards_viewer(cam, self.frame.pivot);
        (0..=RING)
            .map(|k| {
                let (s, c) = (k as f32 / RING as f32 * std::f32::consts::TAU).sin_cos();
                let d = a * c + b * s;
                if d.dot(viewer) < -0.02 { None } else { screen(cam, self.frame.pivot + d * l) }
            })
            .collect()
    }

    /// The handle under the pointer.
    pub fn hit(&self, cam: &Camera, x: f32, y: f32) -> Option<Handle> {
        let l = self.length(cam)?;
        let p = self.frame.pivot;
        let (cx, cy) = screen(cam, p)?;
        let from_center = (x - cx).hypot(y - cy);
        if self.kind == Kind::Rotate {
            let mut best: Option<(f32, Handle)> = None;
            for i in 0..3 {
                let ring = self.ring(cam, i, l);
                for w in ring.windows(2) {
                    if let [Some(a), Some(b)] = w {
                        let d = segment_distance((x, y), *a, *b);
                        if d < GRAB && best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, Handle::Axis(i)));
                        }
                    }
                }
            }
            if let Some((_, h)) = best {
                return Some(h);
            }
            if (from_center - self.size * 1.2).abs() < GRAB {
                return Some(Handle::View);
            }
            return (from_center < self.size).then_some(Handle::Center);
        }
        if from_center < GRAB + 2.0 {
            return Some(Handle::Center);
        }
        for i in 0..3 {
            let q = self.plane_quad(i, l).map(|c| screen(cam, c));
            if let [Some(a), Some(b), Some(c), Some(d)] = q
                && in_polygon((x, y), &[a, b, c, d])
            {
                return Some(Handle::Plane(i));
            }
        }
        let mut best: Option<(f32, Handle)> = None;
        for (i, &a) in self.frame.axes.iter().enumerate() {
            let (Some(s0), Some(s1)) = (screen(cam, p + a * (0.12 * l)), screen(cam, p + a * l)) else { continue };
            let d = segment_distance((x, y), s0, s1);
            if d < GRAB && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, Handle::Axis(i)));
            }
        }
        best.map(|(_, h)| h)
    }

    /// Every handle and the box around it on screen, where [`Gizmo::hit`]
    /// finds it (the grab distance is in the box). For tools. The handle
    /// that `hit` tries first comes last.
    pub fn handles(&self, cam: &Camera) -> Vec<(Handle, renderfi::Rect)> {
        let Some(l) = self.length(cam) else { return Vec::new() };
        let p = self.frame.pivot;
        let Some((cx, cy)) = screen(cam, p) else { return Vec::new() };
        let around = |points: &mut dyn Iterator<Item = (f32, f32)>, pad: f32| {
            let first = points.next()?;
            let (mut x0, mut y0, mut x1, mut y1) = (first.0, first.1, first.0, first.1);
            for (x, y) in points {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
            Some(renderfi::Rect::new(x0 - pad, y0 - pad, x1 - x0 + pad * 2.0, y1 - y0 + pad * 2.0))
        };
        let disc = |r: f32| renderfi::Rect::new(cx - r, cy - r, r * 2.0, r * 2.0);
        let mut out = Vec::with_capacity(7);
        if self.kind == Kind::Rotate {
            out.push((Handle::Center, disc(self.size)));
            out.push((Handle::View, disc(self.size * 1.2 + GRAB)));
            for i in 0..3 {
                if let Some(r) = around(&mut self.ring(cam, i, l).into_iter().flatten(), GRAB) {
                    out.push((Handle::Axis(i), r));
                }
            }
            return out;
        }
        for (i, &a) in self.frame.axes.iter().enumerate() {
            if let (Some(s0), Some(s1)) = (screen(cam, p + a * (0.12 * l)), screen(cam, p + a * l)) {
                out.extend(around(&mut [s0, s1].into_iter(), GRAB).map(|r| (Handle::Axis(i), r)));
            }
        }
        for i in 0..3 {
            if let [Some(a), Some(b), Some(c), Some(d)] = self.plane_quad(i, l).map(|c| screen(cam, c)) {
                out.extend(around(&mut [a, b, c, d].into_iter(), 0.0).map(|r| (Handle::Plane(i), r)));
            }
        }
        out.push((Handle::Center, disc(GRAB + 2.0)));
        out
    }

    /// Draw the handles. `hot` is the handle under the pointer or the one
    /// being dragged: it is drawn bright.
    pub fn paint(&self, p: &mut Painter, cam: &Camera, hot: Option<Handle>) {
        let Some(l) = self.length(cam) else { return };
        let pivot = self.frame.pivot;
        let Some((cx, cy)) = screen(cam, pivot) else { return };
        let color = |h: Handle, base: u32| if hot == Some(h) { HOVER } else { base };
        match self.kind {
            Kind::Rotate => {
                p.stroke(circle(cx, cy, self.size * 1.2), color(Handle::View, NEUTRAL), 1.5);
                if hot == Some(Handle::Center) {
                    p.fill(circle(cx, cy, self.size), 0x22FF_FFFF);
                }
                for (i, &base) in AXIS_COLORS.iter().enumerate() {
                    let mut verbs = Vec::new();
                    let mut pen_down = false;
                    for pt in self.ring(cam, i, l) {
                        match pt {
                            Some((x, y)) if pen_down => verbs.push(PathVerb::LineTo(x, y)),
                            Some((x, y)) => verbs.push(PathVerb::MoveTo(x, y)),
                            None => {}
                        }
                        pen_down = pt.is_some();
                    }
                    if verbs.len() > 1 {
                        p.stroke(verbs, color(Handle::Axis(i), base), if hot == Some(Handle::Axis(i)) { 3.0 } else { 2.0 });
                    }
                }
            }
            Kind::Move | Kind::Scale => {
                for (i, &base) in AXIS_COLORS.iter().enumerate() {
                    if let [Some(a), Some(b), Some(c), Some(d)] = self.plane_quad(i, l).map(|c| screen(cam, c)) {
                        let quad = vec![PathVerb::MoveTo(a.0, a.1), PathVerb::LineTo(b.0, b.1), PathVerb::LineTo(c.0, c.1), PathVerb::LineTo(d.0, d.1), PathVerb::Close];
                        let c = color(Handle::Plane(i), base);
                        p.fill(quad, (c & 0x00FF_FFFF) | if hot == Some(Handle::Plane(i)) { 0xCC00_0000 } else { 0x7700_0000 });
                    }
                }
                // far axes first, so the near ones are drawn over them
                let viewer = towards_viewer(cam, pivot);
                let mut order = [0, 1, 2];
                order.sort_by(|&a, &b| self.frame.axes[a].dot(viewer).total_cmp(&self.frame.axes[b].dot(viewer)));
                for i in order {
                    let a = self.frame.axes[i];
                    let Some((ex, ey)) = screen(cam, pivot + a * l) else { continue };
                    let c = color(Handle::Axis(i), AXIS_COLORS[i]);
                    let (dx, dy) = (ex - cx, ey - cy);
                    let len = dx.hypot(dy);
                    if len < 4.0 {
                        // the axis points at the viewer: a dot
                        p.fill(circle(ex, ey, 4.0), c);
                        continue;
                    }
                    let (ux, uy) = (dx / len, dy / len);
                    let head = 12.0f32.min(len);
                    p.line(cx + ux * 10.0f32.min(len), cy + uy * 10.0f32.min(len), ex - ux * head, ey - uy * head, c, if hot == Some(Handle::Axis(i)) { 3.0 } else { 2.0 });
                    let (nx, ny) = (-uy, ux);
                    let tip = if self.kind == Kind::Move {
                        // an arrow head
                        vec![PathVerb::MoveTo(ex, ey), PathVerb::LineTo(ex - ux * head + nx * 5.0, ey - uy * head + ny * 5.0), PathVerb::LineTo(ex - ux * head - nx * 5.0, ey - uy * head - ny * 5.0), PathVerb::Close]
                    } else {
                        // a box
                        let (bx, by) = (ex - ux * 5.0, ey - uy * 5.0);
                        let corner = |s: f32, t: f32| (bx + ux * 5.0 * s + nx * 5.0 * t, by + uy * 5.0 * s + ny * 5.0 * t);
                        let (q0, q1, q2, q3) = (corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0));
                        vec![PathVerb::MoveTo(q0.0, q0.1), PathVerb::LineTo(q1.0, q1.1), PathVerb::LineTo(q2.0, q2.1), PathVerb::LineTo(q3.0, q3.1), PathVerb::Close]
                    };
                    p.fill(tip, c);
                }
                let c = color(Handle::Center, NEUTRAL);
                if self.kind == Kind::Move {
                    p.stroke(circle(cx, cy, 6.0), c, 1.5);
                } else {
                    p.rect(renderfi::Rect::new(cx - 5.0, cy - 5.0, 10.0, 10.0), c);
                }
            }
        }
    }
}

/// A circle as a path (four cubic curves).
pub fn circle(cx: f32, cy: f32, r: f32) -> Vec<PathVerb> {
    let k = r * 0.552_284_8;
    vec![
        PathVerb::MoveTo(cx + r, cy),
        PathVerb::CubicTo(cx + r, cy + k, cx + k, cy + r, cx, cy + r),
        PathVerb::CubicTo(cx - k, cy + r, cx - r, cy + k, cx - r, cy),
        PathVerb::CubicTo(cx - r, cy - k, cx - k, cy - r, cx, cy - r),
        PathVerb::CubicTo(cx + k, cy - r, cx + r, cy - k, cx + r, cy),
        PathVerb::Close,
    ]
}

/// Distance from `p` to the segment from `a` to `b`, in pixels.
pub fn segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t)
}

/// True when `p` is inside the polygon (even-odd rule).
pub fn in_polygon(p: (f32, f32), poly: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut j = poly.len().wrapping_sub(1);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::{AxisView, ViewCamera};

    fn cams() -> Vec<Camera> {
        vec![ViewCamera::perspective().camera(800.0, 600.0), ViewCamera::axis(AxisView::Front).camera(800.0, 600.0)]
    }

    fn at(cam: &Camera, p: Vec3) -> (f32, f32) {
        screen(cam, p).unwrap()
    }

    fn close(a: Vec3, b: Vec3, eps: f32) -> bool {
        (a - b).length() <= eps
    }

    #[test]
    fn an_axis_drag_follows_the_pointer() {
        for cam in cams() {
            let frame = Frame::global(Vec3::new(0.5, 0.6, -0.2));
            // press on the x axis one unit out, drag to where 2.3 units out is
            let (s, e) = (at(&cam, frame.pivot + Vec3::X), at(&cam, frame.pivot + Vec3::X * 3.3));
            let mut drag = Drag::begin(Kind::Move, Handle::Axis(0), frame, s.0, s.1);
            let Delta::Move(v) = drag.update(&cam, e.0, e.1, &Snap::default(), false) else { panic!() };
            assert!(close(v, Vec3::X * 2.3, 0.01), "{v:?}");
            // moving the pointer across the axis changes nothing along it
            let Delta::Move(v2) = drag.update(&cam, e.0, e.1, &Snap::default(), false) else { panic!() };
            assert_eq!(v, v2);
            // Ctrl snaps to the grid step
            let Delta::Move(v) = drag.update(&cam, e.0, e.1, &Snap::default(), true) else { panic!() };
            assert!(close(v, Vec3::X * 2.25, 1e-4), "{v:?}");
            // snapping switched on: Ctrl switches it off
            let on = Snap { on: true, step: 1.0, ..Snap::default() };
            let Delta::Move(v) = drag.update(&cam, e.0, e.1, &on, false) else { panic!() };
            assert!(close(v, Vec3::X * 2.0, 1e-4), "{v:?}");
            let Delta::Move(v) = drag.update(&cam, e.0, e.1, &on, true) else { panic!() };
            assert!(close(v, Vec3::X * 2.3, 0.01), "{v:?}");
        }
    }

    #[test]
    fn a_plane_drag_stays_in_the_plane_and_a_free_drag_faces_the_viewer() {
        let cam = ViewCamera::perspective().camera(800.0, 600.0);
        let frame = Frame::global(Vec3::new(0.0, 0.5, 0.0));
        let target = frame.pivot + Vec3::new(1.2, 0.0, -0.7);
        let (s, e) = (at(&cam, frame.pivot), at(&cam, target));
        let mut drag = Drag::begin(Kind::Move, Handle::Plane(1), frame, s.0, s.1);
        let Delta::Move(v) = drag.update(&cam, e.0, e.1, &Snap::default(), false) else { panic!() };
        assert!(close(v, target - frame.pivot, 0.01), "{v:?}");
        let Delta::Move(v) = drag.update(&cam, e.0, e.1, &Snap { on: true, step: 0.5, ..Snap::default() }, false) else { panic!() };
        assert!(close(v, Vec3::new(1.0, 0.0, -0.5), 1e-4), "{v:?}");
        // free: the point under the pointer follows it, at the pivot's depth
        let mut drag = Drag::begin(Kind::Move, Handle::Center, frame, s.0, s.1);
        let Delta::Move(v) = drag.update(&cam, s.0 + 60.0, s.1 - 25.0, &Snap::default(), false) else { panic!() };
        let moved = at(&cam, frame.pivot + v);
        assert!((moved.0 - s.0 - 60.0).abs() < 0.2 && (moved.1 - s.1 + 25.0).abs() < 0.2, "{moved:?}");
    }

    #[test]
    fn a_ring_drag_turns_with_the_pointer() {
        for cam in cams() {
            let frame = Frame::global(Vec3::new(0.0, 0.6, 0.0));
            // a point on the ring around z, and the same point turned by 40 degrees
            let turn = |deg: f32| frame.pivot + Quat::from_axis_angle(Vec3::Z, deg.to_radians()).rotate(Vec3::X);
            let (s, e) = (at(&cam, turn(0.0)), at(&cam, turn(40.0)));
            let mut drag = Drag::begin(Kind::Rotate, Handle::Axis(2), frame, s.0, s.1);
            let Delta::Rotate { axis, angle } = drag.update(&cam, e.0, e.1, &Snap::default(), false) else { panic!() };
            assert_eq!(axis, Vec3::Z);
            // exact when the ring faces the viewer, near it in perspective
            let tol = if cam.is_orthographic() { 0.5 } else { 20.0 };
            assert!((angle.to_degrees() - 40.0).abs() < tol, "{}", angle.to_degrees());
            // Ctrl: steps of 15 degrees
            let Delta::Rotate { angle, .. } = drag.update(&cam, e.0, e.1, &Snap::default(), true) else { panic!() };
            assert!((angle.to_degrees() / 15.0 - (angle.to_degrees() / 15.0).round()).abs() < 1e-3);
            // more than half a turn keeps counting
            let mut drag = Drag::begin(Kind::Rotate, Handle::Axis(2), frame, s.0, s.1);
            let mut total = 0.0;
            for deg in (10..=300).step_by(10) {
                let p = at(&cam, turn(deg as f32));
                let Delta::Rotate { angle, .. } = drag.update(&cam, p.0, p.1, &Snap::default(), false) else { panic!() };
                total = angle.to_degrees();
            }
            assert!((total - 300.0).abs() < tol, "{total}");
        }
    }

    #[test]
    fn typed_numbers_win_over_the_pointer() {
        let cam = ViewCamera::perspective().camera(800.0, 600.0);
        let frame = Frame::global(Vec3::ZERO);
        let mut drag = Drag::begin(Kind::Move, Handle::Center, frame, 400.0, 300.0);
        drag.constrain(Handle::Axis(1));
        for c in "2.5".chars() {
            assert!(drag.type_key(c));
        }
        assert_eq!(drag.update(&cam, 10.0, 10.0, &Snap::default(), false), Delta::Move(Vec3::Y * 2.5));
        drag.type_key('-');
        assert_eq!(drag.update(&cam, 10.0, 10.0, &Snap::default(), false), Delta::Move(Vec3::Y * -2.5));
        drag.type_key('\u{8}');
        assert_eq!(drag.typed, "-2.");
        assert!(!drag.type_key('q'));
        // degrees for a turn, a factor for a scale
        let mut drag = Drag::begin(Kind::Rotate, Handle::Axis(0), frame, 400.0, 300.0);
        "90".chars().for_each(|c| _ = drag.type_key(c));
        let Delta::Rotate { axis, angle } = drag.update(&cam, 0.0, 0.0, &Snap::default(), false) else { panic!() };
        assert!(axis == Vec3::X && (angle.to_degrees() - 90.0).abs() < 1e-3);
        let mut drag = Drag::begin(Kind::Scale, Handle::Center, frame, 400.0, 300.0);
        drag.constrain(Handle::Plane(2)); // Shift+Z: x and y
        drag.type_key('2');
        assert_eq!(drag.update(&cam, 0.0, 0.0, &Snap::default(), false), Delta::Scale(Vec3::new(2.0, 2.0, 1.0)));
    }

    #[test]
    fn scale_is_the_ratio_of_distances_and_the_matrix_keeps_the_pivot() {
        let cam = ViewCamera::axis(AxisView::Front).camera(800.0, 600.0);
        let frame = Frame::global(Vec3::new(1.0, 1.0, 0.0));
        let c = at(&cam, frame.pivot);
        let mut drag = Drag::begin(Kind::Scale, Handle::Center, frame, c.0 + 50.0, c.1);
        let d = drag.update(&cam, c.0 + 125.0, c.1, &Snap::default(), false);
        let Delta::Scale(f) = d else { panic!() };
        assert!(close(f, Vec3::splat(2.5), 1e-4), "{f:?}");
        let m = d.matrix(&frame, frame.pivot);
        assert!(close(m.transform_point(frame.pivot), frame.pivot, 1e-5));
        assert!(close(m.transform_point(Vec3::new(2.0, 1.0, 0.0)), Vec3::new(3.5, 1.0, 0.0), 1e-5));
        // a turn around the pivot
        let m = Delta::Rotate { axis: Vec3::Z, angle: std::f32::consts::FRAC_PI_2 }.matrix(&frame, frame.pivot);
        assert!(close(m.transform_point(Vec3::new(2.0, 1.0, 0.0)), Vec3::new(1.0, 2.0, 0.0), 1e-5));
        // a scale along the axes of a turned frame
        let quarter = Quat::from_axis_angle(Vec3::Z, std::f32::consts::FRAC_PI_4);
        let turned = Frame { pivot: Vec3::ZERO, axes: [Vec3::X, Vec3::Y, Vec3::Z].map(|a| quarter.rotate(a)) };
        let m = Delta::Scale(Vec3::new(2.0, 1.0, 1.0)).matrix(&turned, Vec3::ZERO);
        let along = turned.axes[0];
        assert!(close(m.transform_point(along), along * 2.0, 1e-5));
        assert!(close(m.transform_point(turned.axes[1]), turned.axes[1], 1e-5));
    }

    #[test]
    fn handles_are_found_where_they_are_drawn() {
        for cam in cams() {
            let frame = Frame::global(Vec3::new(0.0, 0.6, 0.0));
            let g = Gizmo::new(Kind::Move, frame);
            let l = g.length(&cam).unwrap();
            // the same size on screen in both cameras
            let (c, tip) = (at(&cam, frame.pivot), at(&cam, frame.pivot + Vec3::Y * l));
            if cam.is_orthographic() {
                assert!(((tip.0 - c.0).hypot(tip.1 - c.1) - g.size).abs() < 0.5);
            }
            assert_eq!(g.hit(&cam, c.0, c.1), Some(Handle::Center));
            let mid = at(&cam, frame.pivot + Vec3::Y * (l * 0.7));
            assert_eq!(g.hit(&cam, mid.0, mid.1), Some(Handle::Axis(1)));
            assert_eq!(g.hit(&cam, c.0 + 300.0, c.1 + 200.0), None);
            // the ring of a turn
            let r = Gizmo::new(Kind::Rotate, frame);
            assert_eq!(r.hit(&cam, c.0, c.1 - g.size * 1.2), Some(Handle::View));
            assert_eq!(r.hit(&cam, c.0 + 300.0, c.1), None);
        }
        // the plane handle (perspective: all three are visible)
        let cam = ViewCamera::perspective().camera(800.0, 600.0);
        let g = Gizmo::new(Kind::Move, Frame::global(Vec3::ZERO));
        let l = g.length(&cam).unwrap();
        let q = at(&cam, Vec3::new(0.4 * l, 0.0, 0.4 * l));
        assert_eq!(g.hit(&cam, q.0, q.1), Some(Handle::Plane(1)));
    }
}
