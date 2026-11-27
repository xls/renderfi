//! Basic shapes. All are centred on the origin, have UVs, and have faces
//! that are counter-clockwise seen from outside (from above for the flat
//! ones). UV (0, 0) is the top left of the image.

use crate::math::Vec3;
use crate::polymesh::PolyMesh;
use std::f32::consts::{PI, TAU};

/// A cube with edge length `size`: 8 vertices, 6 quads.
pub fn cube(size: f32) -> PolyMesh {
    let h = size * 0.5;
    let mut mesh = PolyMesh::with_uvs();
    for i in 0..8u32 {
        let pick = |bit: u32| if i & bit == 0 { -h } else { h };
        mesh.add_vertex(Vec3::new(pick(1), pick(2), pick(4)));
    }
    // Per face: top left, bottom left, bottom right, top right, seen from
    // outside. Order: +z, -z, +x, -x, +y, -y.
    const FACES: [[u32; 4]; 6] = [
        [6, 4, 5, 7],
        [3, 1, 0, 2],
        [7, 5, 1, 3],
        [2, 0, 4, 6],
        [2, 6, 7, 3],
        [4, 0, 1, 5],
    ];
    for face in FACES {
        mesh.push_face(&face, &QUAD_UVS);
    }
    mesh
}

const QUAD_UVS: [[f32; 2]; 4] = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];

/// A square in the xz plane that faces up (+y): one quad.
pub fn plane(size: f32) -> PolyMesh {
    grid(size, size, 1, 1)
}

/// A rectangle in the xz plane that faces up, made of `nx` by `nz` quads.
pub fn grid(size_x: f32, size_z: f32, nx: u32, nz: u32) -> PolyMesh {
    let (nx, nz) = (nx.max(1), nz.max(1));
    let mut mesh = PolyMesh::with_uvs();
    let uv = |i: u32, j: u32| [i as f32 / nx as f32, j as f32 / nz as f32];
    for j in 0..=nz {
        for i in 0..=nx {
            let [u, v] = uv(i, j);
            mesh.add_vertex(Vec3::new((u - 0.5) * size_x, 0.0, (v - 0.5) * size_z));
        }
    }
    let at = |i: u32, j: u32| i + j * (nx + 1);
    for j in 0..nz {
        for i in 0..nx {
            mesh.push_face(
                &[at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)],
                &[uv(i, j), uv(i, j + 1), uv(i + 1, j + 1), uv(i + 1, j)],
            );
        }
    }
    mesh
}

/// A sphere of latitude rings and longitude segments. The poles are on the
/// y axis; the caps are triangles, the rest quads.
pub fn uv_sphere(radius: f32, segments: u32, rings: u32) -> PolyMesh {
    let (segments, rings) = (segments.max(3), rings.max(2));
    let mut mesh = PolyMesh::with_uvs();
    let top = mesh.add_vertex(Vec3::new(0.0, radius, 0.0));
    for i in 1..rings {
        let (sin_t, cos_t) = (PI * i as f32 / rings as f32).sin_cos();
        for j in 0..segments {
            let (sin_p, cos_p) = (TAU * j as f32 / segments as f32).sin_cos();
            mesh.add_vertex(Vec3::new(sin_t * cos_p, cos_t, sin_t * sin_p) * radius);
        }
    }
    let bottom = mesh.add_vertex(Vec3::new(0.0, -radius, 0.0));
    let at = |ring: u32, seg: u32| 1 + (ring - 1) * segments + seg % segments;
    // u falls with the angle so the image is not mirrored seen from outside.
    let u = |seg: f32| 1.0 - seg / segments as f32;
    let v = |ring: u32| ring as f32 / rings as f32;
    for j in 0..segments {
        let (j0, j1) = (j as f32, (j + 1) as f32);
        mesh.push_face(
            &[top, at(1, j + 1), at(1, j)],
            &[[u(j0 + 0.5), 0.0], [u(j1), v(1)], [u(j0), v(1)]],
        );
        for i in 1..rings - 1 {
            mesh.push_face(
                &[at(i, j + 1), at(i + 1, j + 1), at(i + 1, j), at(i, j)],
                &[
                    [u(j1), v(i)],
                    [u(j1), v(i + 1)],
                    [u(j0), v(i + 1)],
                    [u(j0), v(i)],
                ],
            );
        }
        let last = rings - 1;
        mesh.push_face(
            &[at(last, j + 1), bottom, at(last, j)],
            &[[u(j1), v(last)], [u(j0 + 0.5), 1.0], [u(j0), v(last)]],
        );
    }
    mesh
}

/// A cylinder along the y axis. The side is quads; each cap is one n-gon.
pub fn cylinder(radius: f32, height: f32, segments: u32) -> PolyMesh {
    let n = segments.max(3);
    let h = height * 0.5;
    let mut mesh = PolyMesh::with_uvs();
    let circle: Vec<(f32, f32)> = (0..n)
        .map(|j| (TAU * j as f32 / n as f32).sin_cos())
        .map(|(s, c)| (c, s))
        .collect();
    for y in [h, -h] {
        for &(c, s) in &circle {
            mesh.add_vertex(Vec3::new(c * radius, y, s * radius));
        }
    }
    let (top, bottom) = (|j: u32| j % n, |j: u32| n + j % n);
    let u = |seg: u32| 1.0 - seg as f32 / n as f32;
    for j in 0..n {
        mesh.push_face(
            &[top(j + 1), bottom(j + 1), bottom(j), top(j)],
            &[[u(j + 1), 0.0], [u(j + 1), 1.0], [u(j), 1.0], [u(j), 0.0]],
        );
    }
    let cap_uv = |j: u32, flip: f32| {
        let (c, s) = circle[j as usize];
        [0.5 + 0.5 * c, 0.5 + 0.5 * s * flip]
    };
    let top_order: Vec<u32> = (0..n).rev().collect();
    let top_uvs: Vec<[f32; 2]> = top_order.iter().map(|&j| cap_uv(j, 1.0)).collect();
    mesh.push_face(&top_order, &top_uvs);
    let bottom_order: Vec<u32> = (0..n).map(bottom).collect();
    let bottom_uvs: Vec<[f32; 2]> = (0..n).map(|j| cap_uv(j, -1.0)).collect();
    mesh.push_face(&bottom_order, &bottom_uvs);
    mesh
}

/// A torus around the y axis. `major_radius` is the distance from the
/// centre to the middle of the tube, `minor_radius` the tube radius.
pub fn torus(
    major_radius: f32,
    minor_radius: f32,
    major_segments: u32,
    minor_segments: u32,
) -> PolyMesh {
    let (na, nb) = (major_segments.max(3), minor_segments.max(3));
    let mut mesh = PolyMesh::with_uvs();
    for i in 0..na {
        let (sin_p, cos_p) = (TAU * i as f32 / na as f32).sin_cos();
        for j in 0..nb {
            let (sin_t, cos_t) = (TAU * j as f32 / nb as f32).sin_cos();
            let r = major_radius + minor_radius * cos_t;
            mesh.add_vertex(Vec3::new(r * cos_p, minor_radius * sin_t, r * sin_p));
        }
    }
    let at = |i: u32, j: u32| (i % na) * nb + j % nb;
    let uv = |i: u32, j: u32| [1.0 - i as f32 / na as f32, 1.0 - j as f32 / nb as f32];
    for i in 0..na {
        for j in 0..nb {
            mesh.push_face(
                &[at(i + 1, j + 1), at(i + 1, j), at(i, j), at(i, j + 1)],
                &[uv(i + 1, j + 1), uv(i + 1, j), uv(i, j), uv(i, j + 1)],
            );
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::assert_closed;

    #[test]
    fn cube_is_closed_and_outward() {
        let m = cube(2.0);
        assert_closed(&m, 2);
        assert_eq!(
            (m.vertex_count(), m.edge_count(), m.face_count()),
            (8, 12, 6)
        );
        assert!((m.signed_volume() - 8.0).abs() < 1e-4);
        for f in 0..6 {
            assert!(m.face_normal(f).dot(m.face_center(f)) > 0.9);
        }
        assert_eq!(m.face_normal(4), Vec3::Y);
    }

    #[test]
    fn grid_and_plane() {
        let p = plane(2.0);
        assert_eq!((p.vertex_count(), p.face_count()), (4, 1));
        assert_eq!(p.face_normal(0), Vec3::Y);
        let g = grid(4.0, 2.0, 4, 3);
        assert_eq!(
            (g.vertex_count(), g.edge_count(), g.face_count()),
            (20, 31, 12)
        );
        let r = g.validate().unwrap();
        assert!(r.is_manifold());
        assert_eq!(r.boundary_edges, 14);
        assert!((0..12).all(|f| g.face_normal(f) == Vec3::Y));
        assert_eq!(g.bounds().size(), Vec3::new(4.0, 0.0, 2.0));
        assert_eq!(g.uvs().unwrap()[0], [0.0, 0.0]);
    }

    #[test]
    fn sphere_is_closed_and_outward() {
        let m = uv_sphere(1.0, 16, 8);
        assert_closed(&m, 2);
        assert_eq!(m.vertex_count(), 2 + 16 * 7);
        assert_eq!(m.face_count(), 16 * 8);
        let vol = m.signed_volume();
        assert!(vol > 3.5 && vol < 4.2, "{vol}");
        for f in 0..m.face_count() as u32 {
            assert!(m.face_normal(f).dot(m.face_center(f)) > 0.0);
        }
        assert_closed(&uv_sphere(1.0, 3, 2), 2);
    }

    #[test]
    fn cylinder_is_closed_and_outward() {
        let m = cylinder(1.0, 2.0, 12);
        assert_closed(&m, 2);
        assert_eq!((m.vertex_count(), m.face_count()), (24, 14));
        assert_eq!(m.face(12).len(), 12);
        assert!(m.face_normal(12).y > 0.999);
        assert!(m.face_normal(13).y < -0.999);
        assert!(m.signed_volume() > 5.5);
    }

    #[test]
    fn torus_is_closed_and_outward() {
        let m = torus(2.0, 0.5, 16, 8);
        assert_closed(&m, 0);
        assert_eq!((m.vertex_count(), m.face_count()), (128, 128));
        let vol = m.signed_volume();
        // 2 pi^2 R r^2 = 9.87 for the smooth shape.
        assert!(vol > 8.0 && vol < 10.0, "{vol}");
    }
}
