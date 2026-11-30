//! The meshes and textures of the product viewer, all made in code: no
//! model files, so the web build needs nothing that is not in this repo.

use rf_render::scene3d::{Texture3d, Wrap};
use rf_render::soft3d::Mesh;
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: [f32; 3]) -> [f32; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt().max(1e-12);
    [a[0] / l, a[1] / l, a[2] / l]
}

/// A tube of radius `tube` around the closed curve `curve(t)`, t in 0..1:
/// `rings` rings along it, `sides` vertices around each. The frame of each
/// ring comes from the curve at t and a little after it (as in three.js),
/// so it is the same at t = 0 and t = 1 and the tube has no seam. The
/// texture coordinates go `repeat[0]` times along the tube and
/// `repeat[1]` times around it (the hammered map repeats).
fn tube(curve: impl Fn(f32) -> [f32; 3], tube: f32, rings: u32, sides: u32, repeat: [f32; 2]) -> Mesh {
    let mut m = Mesh::default();
    for i in 0..=rings {
        let t = i as f32 / rings as f32;
        let (p1, p2) = (curve(t), curve(t + 0.5 / rings as f32));
        let tangent = sub(p2, p1);
        let mut normal = add(p2, p1);
        let binormal = unit(cross(tangent, normal));
        normal = unit(cross(binormal, tangent));
        for j in 0..=sides {
            let (s, c) = (TAU * j as f32 / sides as f32).sin_cos();
            let n = [c * normal[0] + s * binormal[0], c * normal[1] + s * binormal[1], c * normal[2] + s * binormal[2]];
            m.positions.push([p1[0] + tube * n[0], p1[1] + tube * n[1], p1[2] + tube * n[2]]);
            m.normals.push(n);
            m.uvs.push([t * repeat[0], j as f32 / sides as f32 * repeat[1]]);
        }
    }
    for i in 0..rings {
        for j in 0..sides {
            let (a, b) = (i * (sides + 1) + j, (i + 1) * (sides + 1) + j);
            // counter-clockwise seen from outside
            m.indices.extend([a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    m
}

/// A (2, 3) torus knot that fits in a ball of radius 1.3: the sculpture.
pub fn knot() -> Mesh {
    let (p, q) = (2.0, 3.0);
    let curve = move |t: f32| {
        let u = t * TAU * p;
        let r = 0.35 * (2.0 + (q / p * u).cos());
        // in the x y plane: the knot stands up and shows its loops to the camera
        [r * u.cos(), r * u.sin(), 0.5 * (q / p * u).sin()]
    };
    tube(curve, 0.17, 512, 48, [12.0, 1.0])
}

/// A torus that stands up: a ring.
pub fn ring() -> Mesh {
    let curve = |t: f32| {
        let (s, c) = (t * TAU).sin_cos();
        [c * 0.95, s * 0.95, 0.0]
    };
    tube(curve, 0.3, 192, 64, [8.0, 2.0])
}

/// A smooth ball. Its texture coordinates go 4 times around and twice
/// from pole to pole, so the hammered map repeats in small dents.
pub fn orb() -> Mesh {
    let mut m = Mesh::sphere(0.95, 96);
    for uv in &mut m.uvs {
        (uv[0], uv[1]) = (uv[0] * 4.0, uv[1] * 2.0);
    }
    m
}

/// A flat square on the ground (y = 0) from -1 to 1, facing up, with the
/// texture coordinates 0..1: the soft shadow under the shape.
pub fn ground() -> Mesh {
    Mesh {
        positions: vec![[-1.0, 0.0, -1.0], [-1.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 0.0, -1.0]],
        normals: vec![[0.0, 1.0, 0.0]; 4],
        uvs: vec![[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Mesh::default()
    }
}

/// A soft round shadow: black, dark in the middle, clear at the edge.
pub fn shadow() -> Arc<Texture3d> {
    let size = 64u32;
    let pixels = (0..size * size)
        .map(|i| {
            let (x, y) = ((i % size) as f32 + 0.5, (i / size) as f32 + 0.5);
            let d = (((x / size as f32) * 2.0 - 1.0).powi(2) + ((y / size as f32) * 2.0 - 1.0).powi(2)).sqrt();
            let a = (1.0 - d).clamp(0.0, 1.0);
            let alpha = (a * a * (3.0 - 2.0 * a) * 0.6 * 255.0).round() as u32;
            alpha << 24
        })
        .collect();
    Arc::new(Texture3d { wrap: [Wrap::Clamp; 2], ..Texture3d::new(size, size, pixels) })
}

/// A normal map of round dents on a grid that is moved a little at
/// random: hammered metal. `cells` dents across each way; it repeats.
pub fn hammered(size: u32, cells: u32) -> Arc<Texture3d> {
    // a small hash for the place of each dent (the same every run)
    let hash = |x: u32, y: u32| {
        let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
        h ^= h >> 15;
        h = h.wrapping_mul(0xC2B2_AE3D);
        h ^= h >> 13;
        (h & 0xFFFF) as f32 / 65535.0
    };
    let cell = size as f32 / cells as f32;
    let pixels = (0..size * size)
        .map(|i| {
            let (px, py) = ((i % size) as f32 + 0.5, (i / size) as f32 + 0.5);
            let (cx, cy) = ((px / cell).floor() as i32, (py / cell).floor() as i32);
            // the nearest dent of the 3 x 3 cells around
            let mut best = (f32::MAX, 0.0, 0.0);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (gx, gy) = (cx + dx, cy + dy);
                    let (wx, wy) = (gx.rem_euclid(cells as i32) as u32, gy.rem_euclid(cells as i32) as u32);
                    let (ox, oy) = ((gx as f32 + 0.2 + 0.6 * hash(wx, wy)) * cell, (gy as f32 + 0.2 + 0.6 * hash(wy + 7, wx + 3)) * cell);
                    let d = (px - ox).hypot(py - oy);
                    if d < best.0 {
                        best = (d, (px - ox) / cell, (py - oy) / cell);
                    }
                }
            }
            // a dent: the slope grows to the dent's rim and is flat in its middle
            let r = (best.0 / cell).min(0.75) / 0.75;
            let slope = (r * PI).sin() * 0.55;
            let len = best.1.hypot(best.2).max(1e-6);
            let (nx, ny) = (-best.1 / len * slope, best.2 / len * slope);
            let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
            let byte = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u32;
            0xFF00_0000 | byte(nx) << 16 | byte(ny) << 8 | byte(nz)
        })
        .collect();
    Arc::new(Texture3d { wrap: [Wrap::Repeat; 2], ..Texture3d::new(size, size, pixels) })
}

/// The number of triangles of a mesh.
pub fn triangles(m: &Mesh) -> usize {
    m.indices.len() / 3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tubes_are_closed_and_their_normals_are_unit() {
        for m in [knot(), ring(), orb()] {
            assert!(m.indices.iter().all(|&i| (i as usize) < m.positions.len()));
            assert_eq!((m.normals.len(), m.uvs.len()), (m.positions.len(), m.positions.len()));
            for n in &m.normals {
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                assert!((l - 1.0).abs() < 1e-3, "{l}");
            }
            // it fits in the camera's ball
            assert!(m.positions.iter().all(|p| p.iter().all(|v| v.abs() < 1.4)));
        }
        // the first and the last ring of the knot meet: no seam
        let k = knot();
        let sides = 49;
        for j in 0..sides {
            let (a, b) = (k.positions[j], k.positions[k.positions.len() - sides + j]);
            assert!(sub(a, b).iter().all(|v| v.abs() < 1e-3), "{a:?} {b:?}");
        }
    }
}
