//! The four 3D views: a lit cube on a grid, in the `<image>` of each view.
//!
//! Each view is described once as a `Scene3d`. With a GPU renderer the
//! scene goes to a render target: the GPU draws it with 4x MSAA at device
//! resolution and the UI shows the texture (no pixels are copied). Without
//! one, the CPU draws the same scene (rf_render::soft3d) into image pixels.
//!
//! A view is drawn again only when its size, the frame (the cube turns
//! with the timeline) or its camera changed. Top, Front and Right are
//! orthographic; drag in the perspective view to orbit.

use renderfi::Ui;
use rf_render::gpu::RenderTargets;
use rf_render::scene3d::Scene3d;
use rf_render::soft3d::{IDENTITY4, Mat4, Mesh, Soft3d, look_at, mat_mul, orthographic, perspective, rotate_yx};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
enum Camera {
    /// Looking along an axis: (eye direction, up).
    Ortho([f32; 3], [f32; 3]),
    /// Orbit around the middle: yaw, pitch (radians).
    Orbit(f32, f32),
}

struct View {
    /// The `id` and `src` of the view's `<image>`.
    name: &'static str,
    camera: Camera,
    /// The CPU renderer (made when there is no GPU renderer).
    soft: Option<Soft3d>,
    /// What the last picture was made for: size, frame, camera.
    drawn: Option<((u32, u32), f64, Camera)>,
}

pub struct Views {
    views: Vec<View>,
    cube: Arc<Mesh>,
    grid: Arc<Mesh>,
    axes: [(Arc<Mesh>, u32); 2],
    frame: f64,
}

const CLEAR: u32 = 0xFF2A_2D33;
const CUBE: u32 = 0xFFB0_B6C0;
const GRID: u32 = 0xFF3A_3E46;

impl Views {
    pub fn new() -> Views {
        let view = |name, camera| View { name, camera, soft: None, drawn: None };
        Views {
            views: vec![
                view("view-top-3d", Camera::Ortho([0.0, 1.0, 0.0], [0.0, 0.0, -1.0])),
                view("view-front-3d", Camera::Ortho([0.0, 0.0, 1.0], [0.0, 1.0, 0.0])),
                view("view-right-3d", Camera::Ortho([1.0, 0.0, 0.0], [0.0, 1.0, 0.0])),
                view("view-persp-3d", Camera::Orbit(0.7, 0.45)),
            ],
            cube: Arc::new(Mesh::cube(1.0)),
            grid: Arc::new(Mesh::grid(6.0, 1.0, 0.03)),
            axes: [
                (Arc::new(Mesh::line([-6.0, 0.001, 0.0], [6.0, 0.001, 0.0], [0.0, 0.0, 1.0], 0.06)), 0xFFB0_4048),
                (Arc::new(Mesh::line([0.0, 0.001, -6.0], [0.0, 0.001, 6.0], [1.0, 0.0, 0.0], 0.06)), 0xFF60_A040),
            ],
            frame: 1.0,
        }
    }

    /// The timeline frame: the cube turns with it.
    pub fn set_frame(&mut self, frame: f64) {
        self.frame = frame;
    }

    /// Orbit the perspective camera by a drag of (dx, dy) pixels.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        for v in &mut self.views {
            if let Camera::Orbit(yaw, pitch) = &mut v.camera {
                *yaw -= dx * 0.01;
                *pitch = (*pitch + dy * 0.01).clamp(-1.5, 1.5);
            }
        }
    }

    /// What one view shows: the grid, the axes and the cube.
    fn scene(&self, camera: Camera, aspect: f32) -> Scene3d {
        let (view, projection) = matrices(camera, aspect);
        let mut scene = Scene3d::new(CLEAR, view, projection);
        scene.light = [-0.4, -1.0, -0.7];
        // the grid faces the camera of an ortho view (the ground in perspective)
        let plane = grid_plane(camera);
        scene.unlit(&self.grid, plane, GRID);
        for (mesh, color) in &self.axes {
            scene.unlit(mesh, plane, *color);
        }
        // the cube turns once over 250 frames and tips a little; it sits a
        // hair above the grid, so its bottom face and the grid do not fight
        let turn = rotate_yx(((self.frame - 1.0) / 250.0 * std::f64::consts::TAU) as f32, 0.15);
        scene.lit(&self.cube, mat_mul(&translate(0.0, 1.01, 0.0), &turn), CUBE);
        scene
    }

    /// Draw the views that changed. With `gpu`, each view is a render target
    /// the GPU fills; without, the CPU draws it and the UI gets the pixels.
    /// `scale`: device pixels per logical pixel (sharp on HiDPI).
    /// Returns true when a view changed (a new frame is needed).
    pub fn update<R: RenderTargets>(&mut self, ui: &mut Ui, scale: f32, mut gpu: Option<&mut R>) -> bool {
        let mut changed = false;
        for i in 0..self.views.len() {
            let v = &self.views[i];
            let Some(node) = ui.find(v.name) else { continue };
            let Some(rect) = ui.layout(node).map(|l| l.rect) else { continue };
            let size = (((rect.width * scale).round() as u32).max(1), ((rect.height * scale).round() as u32).max(1));
            let key = (size, self.frame, v.camera);
            if v.drawn == Some(key) {
                continue;
            }
            let scene = self.scene(v.camera, size.0 as f32 / size.1 as f32);
            let v = &mut self.views[i];
            v.drawn = Some(key);
            changed = true;
            match gpu.as_deref_mut() {
                Some(gpu) => {
                    // the image shows the target; the GPU makes its texture
                    ui.create_target(v.name, size.0, size.1);
                    gpu.set_target_scene(v.name, scene);
                }
                None => {
                    let soft = v.soft.get_or_insert_with(|| {
                        let mut soft = Soft3d::new(1, 1);
                        soft.set_msaa(4); // smooth edges
                        soft
                    });
                    soft.resize(size.0, size.1);
                    soft.render(&scene);
                    ui.set_image(v.name, size.0, size.1, soft.pixels());
                }
            }
        }
        changed
    }
}

/// View and projection matrix of a camera.
fn matrices(c: Camera, aspect: f32) -> (Mat4, Mat4) {
    let target = [0.0, 0.6, 0.0];
    match c {
        Camera::Ortho(dir, up) => {
            let eye = [target[0] + dir[0] * 20.0, target[1] + dir[1] * 20.0, target[2] + dir[2] * 20.0];
            (look_at(eye, target, up), orthographic(3.2, aspect, 0.1, 100.0))
        }
        Camera::Orbit(yaw, pitch) => {
            let d = 8.0;
            let eye = [target[0] + d * pitch.cos() * yaw.sin(), target[1] + d * pitch.sin(), target[2] + d * pitch.cos() * yaw.cos()];
            (look_at(eye, target, [0.0, 1.0, 0.0]), perspective(0.75, aspect, 0.1, 100.0))
        }
    }
}

/// Turns the ground grid (y = 0) to face an ortho camera.
fn grid_plane(c: Camera) -> Mat4 {
    use std::f32::consts::FRAC_PI_2;
    match c {
        Camera::Ortho(dir, _) if dir[2] != 0.0 => rotate_yx(0.0, FRAC_PI_2),
        Camera::Ortho(dir, _) if dir[0] != 0.0 => rotate_yx(FRAC_PI_2, FRAC_PI_2),
        _ => IDENTITY4,
    }
}

fn translate(x: f32, y: f32, z: f32) -> Mat4 {
    let mut m = IDENTITY4;
    m[12] = x;
    m[13] = y;
    m[14] = z;
    m
}
