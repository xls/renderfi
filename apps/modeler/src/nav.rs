//! The camera of one 3D view: orbit, pan, zoom, the axis views and a fly
//! mode.
//!
//! The camera turns around a target point. `yaw` turns it around the
//! world's y axis and `pitch` lifts it; the view is built from these two
//! angles directly, so looking straight down (the top view) is no special
//! case. [`ViewCamera::camera`] gives the `rf_render` camera that the
//! picture is drawn with and that picking and the gizmo ask for rays and
//! screen points.

use renderfi::PointerButton;
use mesh::{Aabb, Mat4, Vec3};
use rf_render::camera::Camera;
use std::f32::consts::FRAC_PI_2;

/// The views of the number pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisView {
    Front,
    Back,
    Right,
    Left,
    Top,
    Bottom,
}

impl AxisView {
    /// (yaw, pitch) of the camera for this view.
    pub fn angles(self) -> (f32, f32) {
        match self {
            AxisView::Front => (0.0, 0.0),
            AxisView::Back => (std::f32::consts::PI, 0.0),
            AxisView::Right => (FRAC_PI_2, 0.0),
            AxisView::Left => (-FRAC_PI_2, 0.0),
            AxisView::Top => (0.0, FRAC_PI_2),
            AxisView::Bottom => (0.0, -FRAC_PI_2),
        }
    }

    /// The view with this name in the markup (`view="top"`).
    pub fn from_name(name: &str) -> Option<AxisView> {
        Some(match name {
            "front" => AxisView::Front,
            "back" => AxisView::Back,
            "right" => AxisView::Right,
            "left" => AxisView::Left,
            "top" => AxisView::Top,
            "bottom" => AxisView::Bottom,
            _ => return None,
        })
    }

    /// The other side: front and back, left and right, top and bottom.
    pub fn opposite(self) -> AxisView {
        match self {
            AxisView::Front => AxisView::Back,
            AxisView::Back => AxisView::Front,
            AxisView::Right => AxisView::Left,
            AxisView::Left => AxisView::Right,
            AxisView::Top => AxisView::Bottom,
            AxisView::Bottom => AxisView::Top,
        }
    }
}

/// Which mouse buttons move the camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NavPreset {
    /// Middle button: orbit; with Shift: pan; with Ctrl: zoom. Alt + left
    /// button orbits too (for mice and touchpads without a middle button).
    #[default]
    Blender,
    /// Alt + left: orbit; Alt + middle: pan; Alt + right: zoom.
    Maya,
}

/// What a drag does to the camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavAction {
    Orbit,
    Pan,
    Zoom,
}

impl NavPreset {
    /// What a press of `button` with these keys starts. `None`: the
    /// press is not for the camera. A button that is not the primary or
    /// the secondary one counts as the middle one.
    pub fn action(self, button: PointerButton, shift: bool, ctrl: bool, alt: bool) -> Option<NavAction> {
        use PointerButton::{Primary, Secondary};
        let middle = !matches!(button, Primary | Secondary);
        match (self, button, alt) {
            (NavPreset::Blender, _, _) if middle && shift => Some(NavAction::Pan),
            (NavPreset::Blender, _, _) if middle && ctrl => Some(NavAction::Zoom),
            (NavPreset::Blender, _, _) if middle => Some(NavAction::Orbit),
            (NavPreset::Blender, Primary, true) if shift => Some(NavAction::Pan),
            (NavPreset::Blender, Primary, true) if ctrl => Some(NavAction::Zoom),
            (NavPreset::Blender, Primary, true) => Some(NavAction::Orbit),
            (NavPreset::Maya, Primary, true) => Some(NavAction::Orbit),
            (NavPreset::Maya, _, true) if middle => Some(NavAction::Pan),
            (NavPreset::Maya, Secondary, true) => Some(NavAction::Zoom),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewCamera {
    /// The point the camera turns around.
    pub target: Vec3,
    /// From the target to the eye (also the zoom of an orthographic view).
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub ortho: bool,
    /// Vertical field of view of the perspective, in radians.
    pub fov: f32,
}

impl ViewCamera {
    /// The perspective view an app starts with.
    pub fn perspective() -> ViewCamera {
        ViewCamera { target: Vec3::new(0.0, 0.6, 0.0), distance: 8.0, yaw: 0.7, pitch: 0.45, ortho: false, fov: 0.75 }
    }

    /// An orthographic view along an axis.
    pub fn axis(view: AxisView) -> ViewCamera {
        let (yaw, pitch) = view.angles();
        ViewCamera { yaw, pitch, ortho: true, ..ViewCamera::perspective() }
    }

    /// The camera's axes in the world: right, up, and back (from the
    /// target towards the eye).
    pub fn axes(&self) -> [Vec3; 3] {
        let ((sy, cy), (sp, cp)) = (self.yaw.sin_cos(), self.pitch.sin_cos());
        let back = Vec3::new(cp * sy, sp, cp * cy);
        let right = Vec3::new(cy, 0.0, -sy);
        [right, back.cross(right), back]
    }

    /// How far the eye of an orthographic view stands back, so that
    /// nothing near the target is cut off.
    const ORTHO_BACK: f32 = 500.0;

    pub fn eye(&self) -> Vec3 {
        let back = self.axes()[2];
        self.target + back * if self.ortho { self.distance + Self::ORTHO_BACK } else { self.distance }
    }

    /// World units per pixel at the target, for a view `height` pixels high.
    pub fn world_per_pixel(&self, height: f32) -> f32 {
        2.0 * self.distance * (self.fov * 0.5).tan() / height.max(1.0)
    }

    /// The view and projection matrices for a view of this aspect ratio.
    pub fn matrices(&self, aspect: f32) -> (Mat4, Mat4) {
        let [r, u, b] = self.axes();
        let e = self.eye();
        let view = Mat4([r.x, u.x, b.x, 0.0, r.y, u.y, b.y, 0.0, r.z, u.z, b.z, 0.0, -r.dot(e), -u.dot(e), -b.dot(e), 1.0]);
        let projection = if self.ortho {
            let h = self.distance * (self.fov * 0.5).tan();
            Mat4::orthographic(-h * aspect, h * aspect, -h, h, 0.1, 2.0 * (self.distance + Self::ORTHO_BACK))
        } else {
            Mat4::perspective(self.fov, aspect, (self.distance * 0.02).clamp(0.005, 1.0), self.distance * 50.0 + 200.0)
        };
        (view, projection)
    }

    /// The camera of a view `width x height` pixels large.
    pub fn camera(&self, width: f32, height: f32) -> Camera {
        let (view, projection) = self.matrices(width.max(1.0) / height.max(1.0));
        Camera::new(view.0, projection.0, width, height)
    }

    /// Turn around the target by a drag of (dx, dy) pixels.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.01;
        self.pitch = (self.pitch + dy * 0.01).clamp(-FRAC_PI_2, FRAC_PI_2);
    }

    /// Move the target so the picture follows a drag of (dx, dy) pixels.
    pub fn pan(&mut self, dx: f32, dy: f32, height: f32) {
        let [r, u, _] = self.axes();
        let k = self.world_per_pixel(height);
        self.target = self.target - r * (dx * k) + u * (dy * k);
    }

    /// Zoom by `steps` (positive: nearer). One wheel notch is one step.
    pub fn zoom(&mut self, steps: f32) {
        self.distance = (self.distance * 0.9f32.powf(steps)).clamp(0.01, 10_000.0);
    }

    /// Look along an axis, orthographic (the number pad views).
    pub fn set_axis(&mut self, view: AxisView) {
        (self.yaw, self.pitch) = view.angles();
        self.ortho = true;
    }

    /// Show all of `bounds`, keeping the direction of view.
    pub fn focus(&mut self, bounds: &Aabb) {
        if bounds.is_empty() {
            return;
        }
        let radius = (bounds.size().length() * 0.5).max(0.05);
        self.target = bounds.center();
        self.distance = radius / (self.fov * 0.5).tan() * 1.15;
    }

    /// Show all of `bounds` in a view of this `aspect` (width over
    /// height) with a small margin, keeping the direction of view. A
    /// perspective view fits the bounding sphere in both fields of view,
    /// an orthographic view fits the box in the width and the height.
    pub fn fit(&mut self, bounds: &Aabb, aspect: f32) {
        if bounds.is_empty() {
            return;
        }
        const MARGIN: f32 = 1.08;
        let aspect = aspect.max(0.01);
        let half = (self.fov * 0.5).tan();
        self.target = bounds.center();
        let distance = if self.ortho {
            let [r, u, _] = self.axes();
            let e = bounds.size() * 0.5;
            // the half size of the box along an axis of the screen
            let along = |a: Vec3| e.x * a.x.abs() + e.y * a.y.abs() + e.z * a.z.abs();
            let h = along(u).max(along(r) / aspect).max(0.05);
            h * MARGIN / half
        } else {
            let radius = (bounds.size().length() * 0.5).max(0.05);
            let vertical = (self.fov * 0.5).sin();
            let horizontal = (half * aspect).atan().sin();
            radius * MARGIN / vertical.min(horizontal)
        };
        self.distance = distance.clamp(0.01, 10_000.0);
    }

    /// Fly mode: look around by (dx, dy) pixels of mouse motion. The eye
    /// stays where it is and the target moves.
    pub fn look(&mut self, dx: f32, dy: f32) {
        let eye = self.eye();
        self.yaw -= dx * 0.003;
        self.pitch = (self.pitch + dy * 0.003).clamp(-FRAC_PI_2, FRAC_PI_2);
        let back = self.axes()[2];
        self.target = eye - back * self.distance;
    }

    /// Fly mode: move by `right`, `up` and `forward` world units along the
    /// camera's own axes.
    pub fn fly(&mut self, right: f32, up: f32, forward: f32) {
        let [r, u, b] = self.axes();
        self.target = self.target + r * right + u * up - b * forward;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_target_is_in_the_middle_and_up_is_up() {
        for cam in [ViewCamera::perspective(), ViewCamera::axis(AxisView::Top), ViewCamera::axis(AxisView::Front), ViewCamera::axis(AxisView::Right)] {
            let c = cam.camera(400.0, 300.0);
            let mid = c.project(cam.target.to_array()).unwrap();
            assert!((mid[0] - 200.0).abs() < 0.01 && (mid[1] - 150.0).abs() < 0.01, "{mid:?}");
            let up = cam.axes()[1];
            let above = c.project((cam.target + up).to_array()).unwrap();
            assert!(above[1] < 150.0 && (above[0] - 200.0).abs() < 0.01);
        }
        // the top view has -z up on screen and x to the right, like a map
        let [r, u, _] = ViewCamera::axis(AxisView::Top).axes();
        assert!((r - Vec3::X).length() < 1e-5 && (u + Vec3::Z).length() < 1e-5);
    }

    #[test]
    fn pan_follows_the_pointer_and_focus_fits() {
        let mut cam = ViewCamera::perspective();
        let before = cam.camera(400.0, 300.0).project(Vec3::new(0.0, 0.6, 0.0).to_array()).unwrap();
        cam.pan(30.0, -20.0, 300.0);
        let after = cam.camera(400.0, 300.0).project(Vec3::new(0.0, 0.6, 0.0).to_array()).unwrap();
        assert!((after[0] - before[0] - 30.0).abs() < 0.5 && (after[1] - before[1] + 20.0).abs() < 0.5, "{before:?} {after:?}");
        // a box far away fills the view after focus
        let b = Aabb::from_points(&[Vec3::new(10.0, 10.0, 10.0), Vec3::new(12.0, 12.0, 12.0)]);
        cam.focus(&b);
        let c = cam.camera(400.0, 300.0);
        for p in [b.min, b.max] {
            let s = c.project(p.to_array()).unwrap();
            assert!(s[0] > 0.0 && s[0] < 400.0 && s[1] > 0.0 && s[1] < 300.0, "{s:?}");
        }
    }

    #[test]
    fn fit_puts_the_box_inside_every_view() {
        let b = Aabb::from_points(&[Vec3::new(-40.0, 3.0, -2.0), Vec3::new(60.0, 9.0, 30.0)]);
        for (w, h) in [(400.0, 300.0), (200.0, 600.0), (900.0, 100.0)] {
            for mut cam in [ViewCamera::perspective(), ViewCamera::axis(AxisView::Top), ViewCamera::axis(AxisView::Front), ViewCamera::axis(AxisView::Right)] {
                cam.fit(&b, w / h);
                let c = cam.camera(w, h);
                for i in 0..8 {
                    let p = Vec3::new(if i & 1 == 0 { b.min.x } else { b.max.x }, if i & 2 == 0 { b.min.y } else { b.max.y }, if i & 4 == 0 { b.min.z } else { b.max.z });
                    let s = c.project(p.to_array()).unwrap();
                    assert!(s[0] >= 0.0 && s[0] <= w && s[1] >= 0.0 && s[1] <= h, "{s:?} in {w}x{h}, ortho {}", cam.ortho);
                }
            }
        }
        // an empty box leaves the camera alone
        let mut cam = ViewCamera::perspective();
        cam.fit(&Aabb::EMPTY, 1.0);
        assert_eq!(cam, ViewCamera::perspective());
    }

    #[test]
    fn looking_around_keeps_the_eye() {
        let mut cam = ViewCamera::perspective();
        let eye = cam.eye();
        cam.look(120.0, -40.0);
        assert!((cam.eye() - eye).length() < 1e-4);
        cam.fly(0.0, 0.0, 2.0);
        assert!(((cam.eye() - eye).length() - 2.0).abs() < 1e-4);
    }

    #[test]
    fn presets() {
        assert_eq!(NavPreset::Blender.action(PointerButton::Middle, false, false, false), Some(NavAction::Orbit));
        assert_eq!(NavPreset::Blender.action(PointerButton::Middle, true, false, false), Some(NavAction::Pan));
        assert_eq!(NavPreset::Blender.action(PointerButton::Primary, false, false, false), None);
        assert_eq!(NavPreset::Maya.action(PointerButton::Primary, false, false, true), Some(NavAction::Orbit));
        assert_eq!(NavPreset::Maya.action(PointerButton::Secondary, false, false, true), Some(NavAction::Zoom));
        assert_eq!(NavPreset::Maya.action(PointerButton::Middle, false, false, false), None);
    }
}
