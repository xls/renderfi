//! A small 3D scene description: a camera and a list of draw calls.
//!
//! The same [`Scene3d`] is drawn by the CPU ([`Soft3d::render`](crate::soft3d::Soft3d::render))
//! and by GPU backends (`RenderTargets::set_target_scene`), so an app writes
//! its view code once.

use crate::soft3d::{IDENTITY4, Mat4, Mesh};
use std::sync::Arc;

/// Part of the light that reaches faces turned away from it.
pub const AMBIENT: f32 = 0.25;

/// One mesh to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Draw3d {
    /// Shared: GPU backends upload a mesh once and find it again by pointer.
    pub mesh: Arc<Mesh>,
    /// Model to world. Any matrix: lighting uses the normal matrix, so a
    /// model stretched along one axis is lit right.
    pub model: Mat4,
    /// Straight alpha 0xAARRGGBB.
    pub color: u32,
    /// Lit: shaded by the scene's light, back faces culled.
    /// Unlit: one flat color, both sides (grids, axes, lines).
    pub lit: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene3d {
    /// Background, straight alpha 0xAARRGGBB.
    pub clear: u32,
    /// World to camera.
    pub view: Mat4,
    /// Camera to clip space: y up, depth 0..1 (`perspective`, `orthographic`).
    pub projection: Mat4,
    /// Direction of the light, from the light into the scene.
    pub light: [f32; 3],
    /// Drawn in this order, with a depth test.
    pub draws: Vec<Draw3d>,
}

impl Default for Scene3d {
    fn default() -> Self {
        Scene3d { clear: 0xFF00_0000, view: IDENTITY4, projection: IDENTITY4, light: [0.0, -1.0, 0.0], draws: Vec::new() }
    }
}

impl Scene3d {
    pub fn new(clear: u32, view: Mat4, projection: Mat4) -> Scene3d {
        Scene3d { clear, view, projection, ..Scene3d::default() }
    }

    /// Add a lit mesh.
    pub fn lit(&mut self, mesh: &Arc<Mesh>, model: Mat4, color: u32) {
        self.draws.push(Draw3d { mesh: mesh.clone(), model, color, lit: true });
    }

    /// Add a mesh in one flat color.
    pub fn unlit(&mut self, mesh: &Arc<Mesh>, model: Mat4, color: u32) {
        self.draws.push(Draw3d { mesh: mesh.clone(), model, color, lit: false });
    }
}
