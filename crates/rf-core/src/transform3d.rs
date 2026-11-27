//! 4x4 matrices for CSS 3D transforms, and how two matrices are blended
//! (CSS Transforms 2: decompose both, blend the parts, compose again).
//!
//! A matrix is 16 numbers in the order of CSS `matrix3d()`: column by
//! column. A point is a column: `p' = M p`. The same layout as
//! `rf_render::Matrix3d`.

pub type Mat4 = [f32; 16];

pub const IDENTITY: Mat4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// `a` after `b` (`b` is applied to a point first).
pub fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut out = [0.0; 16];
    for col in 0..4 {
        for row in 0..4 {
            out[col * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum();
        }
    }
    out
}

pub fn translate(x: f32, y: f32, z: f32) -> Mat4 {
    let mut m = IDENTITY;
    (m[12], m[13], m[14]) = (x, y, z);
    m
}

pub fn scale(x: f32, y: f32, z: f32) -> Mat4 {
    let mut m = IDENTITY;
    (m[0], m[5], m[10]) = (x, y, z);
    m
}

/// A turn by `degrees` around the axis (x, y, z), clockwise seen along the
/// axis (CSS `rotate3d()`). An axis of length 0 turns nothing.
pub fn rotate(x: f32, y: f32, z: f32, degrees: f32) -> Mat4 {
    let len = (x * x + y * y + z * z).sqrt();
    if len < 1e-12 || !len.is_finite() {
        return IDENTITY;
    }
    let (x, y, z) = (x / len, y / len, z / len);
    let (s, c) = degrees.to_radians().sin_cos();
    let t = 1.0 - c;
    [
        t * x * x + c,
        t * x * y + s * z,
        t * x * z - s * y,
        0.0,
        t * x * y - s * z,
        t * y * y + c,
        t * y * z + s * x,
        0.0,
        t * x * z + s * y,
        t * y * z - s * x,
        t * z * z + c,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ]
}

/// CSS `perspective(d)`: the eye is `d` in front of the plane z = 0. `d`
/// of 0 or less is no perspective.
pub fn perspective(d: f32) -> Mat4 {
    let mut m = IDENTITY;
    if d > 0.0 {
        m[11] = -1.0 / d;
    }
    m
}

/// CSS `skew(ax, ay)`, angles in degrees.
pub fn skew(ax: f32, ay: f32) -> Mat4 {
    let mut m = IDENTITY;
    (m[4], m[1]) = (ax.to_radians().tan(), ay.to_radians().tan());
    m
}

/// The 2D matrix `a b c d e f` as a 4x4.
pub fn from_2d(t: &[f32; 6]) -> Mat4 {
    let mut m = IDENTITY;
    (m[0], m[1], m[4], m[5], m[12], m[13]) = (t[0], t[1], t[2], t[3], t[4], t[5]);
    m
}

/// True when the matrix moves nothing out of the plane and has no perspective.
pub fn is_2d(m: &Mat4) -> bool {
    m[2] == 0.0 && m[3] == 0.0 && m[6] == 0.0 && m[7] == 0.0 && m[8] == 0.0 && m[9] == 0.0 && m[10] == 1.0 && m[11] == 0.0 && m[14] == 0.0 && m[15] == 1.0
}

/// The 2D part `a b c d e f`: exact for a 2D matrix ([`is_2d`]).
pub fn affine_part(m: &Mat4) -> [f32; 6] {
    [m[0], m[1], m[4], m[5], m[12], m[13]]
}

/// The matrix that undoes `m`, if there is one.
pub fn invert(m: &Mat4) -> Option<Mat4> {
    let a: [f64; 16] = m.map(|v| v as f64);
    invert64(&a).map(|i| i.map(|v| v as f32))
}

fn invert64(m: &[f64; 16]) -> Option<[f64; 16]> {
    // Gauss-Jordan with row pivots on [m | 1]; `m[col * 4 + row]`
    let mut a = [[0.0f64; 8]; 4];
    for (row, line) in a.iter_mut().enumerate() {
        for col in 0..4 {
            line[col] = m[col * 4 + row];
        }
        line[4 + row] = 1.0;
    }
    for i in 0..4 {
        let pivot = (i..4).max_by(|x, y| a[*x][i].abs().total_cmp(&a[*y][i].abs()))?;
        if a[pivot][i].abs() < 1e-12 || !a[pivot][i].is_finite() {
            return None;
        }
        a.swap(i, pivot);
        let d = a[i][i];
        for v in &mut a[i] {
            *v /= d;
        }
        for row in 0..4 {
            if row != i {
                let k = a[row][i];
                if k != 0.0 {
                    let pivot_row = a[i];
                    for (v, p) in a[row].iter_mut().zip(pivot_row) {
                        *v -= k * p;
                    }
                }
            }
        }
    }
    let mut out = [0.0; 16];
    for row in 0..4 {
        for col in 0..4 {
            out[col * 4 + row] = a[row][4 + col];
        }
    }
    Some(out)
}

/// The parts of a matrix: `M = perspective * translate * rotate * skew * scale`.
#[derive(Clone, Copy, Debug)]
struct Parts {
    /// The bottom row of the perspective part.
    perspective: [f64; 4],
    translate: [f64; 3],
    scale: [f64; 3],
    /// xy, xz, yz.
    skew: [f64; 3],
    /// x y z w.
    quaternion: [f64; 4],
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// `None` for a matrix that squashes space flat: it has no parts.
fn decompose(m: &Mat4) -> Option<Parts> {
    let mut a: [f64; 16] = m.map(|v| v as f64);
    let w = a[15];
    if w.abs() < 1e-12 || !a.iter().all(|v| v.is_finite()) {
        return None;
    }
    for v in &mut a {
        *v /= w;
    }
    // the perspective: bottom row = p * A, where A is the matrix without it
    let bottom = [a[3], a[7], a[11], a[15]];
    (a[3], a[7], a[11], a[15]) = (0.0, 0.0, 0.0, 1.0);
    let inverse = invert64(&a)?;
    let mut perspective = [0.0; 4];
    for (col, p) in perspective.iter_mut().enumerate() {
        *p = (0..4).map(|k| bottom[k] * inverse[col * 4 + k]).sum();
    }
    let translate = [a[12], a[13], a[14]];
    let mut c = [[a[0], a[1], a[2]], [a[4], a[5], a[6]], [a[8], a[9], a[10]]];
    let length = |v: [f64; 3]| dot(v, v).sqrt();
    let mut scale = [0.0; 3];
    let mut skew = [0.0; 3];
    scale[0] = length(c[0]);
    c[0] = c[0].map(|v| v / scale[0]);
    skew[0] = dot(c[0], c[1]);
    c[1] = [0, 1, 2].map(|i| c[1][i] - skew[0] * c[0][i]);
    scale[1] = length(c[1]);
    c[1] = c[1].map(|v| v / scale[1]);
    skew[0] /= scale[1];
    skew[1] = dot(c[0], c[2]);
    c[2] = [0, 1, 2].map(|i| c[2][i] - skew[1] * c[0][i]);
    skew[2] = dot(c[1], c[2]);
    c[2] = [0, 1, 2].map(|i| c[2][i] - skew[2] * c[1][i]);
    scale[2] = length(c[2]);
    c[2] = c[2].map(|v| v / scale[2]);
    skew[1] /= scale[2];
    skew[2] /= scale[2];
    if scale.iter().any(|s| *s < 1e-12 || !s.is_finite()) {
        return None;
    }
    // a mirror: put it into the scale, so the rest is a pure turn
    if dot(c[0], cross(c[1], c[2])) < 0.0 {
        scale = scale.map(|s| -s);
        c = c.map(|v| v.map(|x| -x));
    }
    // the turn (columns c0 c1 c2) as a quaternion with w >= 0. `r(row, col)`.
    // (From the largest part: safe also for a half turn, where w is 0.)
    let r = |row: usize, col: usize| c[col][row];
    let trace = r(0, 0) + r(1, 1) + r(2, 2);
    let mut q = if trace > 0.0 {
        let k = 0.5 / (trace + 1.0).sqrt();
        [(r(2, 1) - r(1, 2)) * k, (r(0, 2) - r(2, 0)) * k, (r(1, 0) - r(0, 1)) * k, 0.25 / k]
    } else if r(0, 0) > r(1, 1) && r(0, 0) > r(2, 2) {
        let k = 2.0 * (1.0 + r(0, 0) - r(1, 1) - r(2, 2)).max(0.0).sqrt();
        [0.25 * k, (r(0, 1) + r(1, 0)) / k, (r(0, 2) + r(2, 0)) / k, (r(2, 1) - r(1, 2)) / k]
    } else if r(1, 1) > r(2, 2) {
        let k = 2.0 * (1.0 + r(1, 1) - r(0, 0) - r(2, 2)).max(0.0).sqrt();
        [(r(0, 1) + r(1, 0)) / k, 0.25 * k, (r(1, 2) + r(2, 1)) / k, (r(0, 2) - r(2, 0)) / k]
    } else {
        let k = 2.0 * (1.0 + r(2, 2) - r(0, 0) - r(1, 1)).max(0.0).sqrt();
        [(r(0, 2) + r(2, 0)) / k, (r(1, 2) + r(2, 1)) / k, 0.25 * k, (r(1, 0) - r(0, 1)) / k]
    };
    if q[3] < 0.0 {
        q = q.map(|v| -v);
    }
    Some(Parts { perspective, translate, scale, skew, quaternion: q })
}

fn compose(p: &Parts) -> Mat4 {
    let [x, y, z, w] = p.quaternion;
    // columns of the turn
    let r = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w)],
        [2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w)],
        [2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y)],
    ];
    let [kxy, kxz, kyz] = p.skew;
    // turn * skew * scale, column by column
    let c0 = r[0].map(|v| v * p.scale[0]);
    let c1 = [0, 1, 2].map(|i| (kxy * r[0][i] + r[1][i]) * p.scale[1]);
    let c2 = [0, 1, 2].map(|i| (kxz * r[0][i] + kyz * r[1][i] + r[2][i]) * p.scale[2]);
    let mut a = [0.0f64; 16];
    (a[0], a[1], a[2]) = (c0[0], c0[1], c0[2]);
    (a[4], a[5], a[6]) = (c1[0], c1[1], c1[2]);
    (a[8], a[9], a[10]) = (c2[0], c2[1], c2[2]);
    (a[12], a[13], a[14], a[15]) = (p.translate[0], p.translate[1], p.translate[2], 1.0);
    // the perspective part in front: only the bottom row changes
    let bottom: [f64; 4] = [0, 1, 2, 3].map(|col| (0..4).map(|k| p.perspective[k] * a[col * 4 + k]).sum());
    (a[3], a[7], a[11], a[15]) = (bottom[0], bottom[1], bottom[2], bottom[3]);
    a.map(|v| v as f32)
}

fn slerp(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    let product: f64 = (0..4).map(|i| a[i] * b[i]).sum::<f64>().clamp(-1.0, 1.0);
    if product.abs() > 1.0 - 1e-9 {
        return a;
    }
    let theta = product.acos();
    let w = (t * theta).sin() / (1.0 - product * product).sqrt();
    let (ka, kb) = ((t * theta).cos() - product * w, w);
    [0, 1, 2, 3].map(|i| a[i] * ka + b[i] * kb)
}

/// The matrix between `a` (at `t` = 0) and `b` (at 1), as CSS blends
/// matrices. Two 2D matrices are blended as 2D ones (move, scale, angle,
/// skew), others as 3D ones (perspective, move, scale, skew, and the turn
/// along the shortest arc). `None` when one of them squashes space flat:
/// the caller switches from one to the other half way.
pub fn interpolate(a: &Mat4, b: &Mat4, t: f32) -> Option<Mat4> {
    if is_2d(a) && is_2d(b) {
        return interpolate_2d(&affine_part(a), &affine_part(b), t).map(|m| from_2d(&m));
    }
    let (pa, pb) = (decompose(a)?, decompose(b)?);
    let t = t as f64;
    let l = |x: f64, y: f64| x + (y - x) * t;
    let parts = Parts {
        perspective: [0, 1, 2, 3].map(|i| l(pa.perspective[i], pb.perspective[i])),
        translate: [0, 1, 2].map(|i| l(pa.translate[i], pb.translate[i])),
        scale: [0, 1, 2].map(|i| l(pa.scale[i], pb.scale[i])),
        skew: [0, 1, 2].map(|i| l(pa.skew[i], pb.skew[i])),
        quaternion: slerp(pa.quaternion, pb.quaternion, t),
    };
    Some(compose(&parts))
}

/// The parts of a 2D matrix (CSS Transforms 1, "Decomposing a 2D matrix").
#[derive(Clone, Copy)]
struct Parts2d {
    translate: [f64; 2],
    scale: [f64; 2],
    /// Degrees.
    angle: f64,
    /// What is left when move, turn and scale are taken out.
    rest: [f64; 4],
}

fn decompose_2d(m: &[f32; 6]) -> Option<Parts2d> {
    let [a, b, c, d, e, f] = m.map(|v| v as f64);
    let det = a * d - b * c;
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let (mut sx, mut sy) = (a.hypot(b), c.hypot(d));
    if det < 0.0 {
        if a < d {
            sx = -sx;
        } else {
            sy = -sy;
        }
    }
    let (r0, r1) = ([a / sx, b / sx], [c / sy, d / sy]);
    let angle = r0[1].atan2(r0[0]);
    // turn both back by the angle
    let (sn, cs) = (-r0[1], r0[0]);
    let rest = [cs * r0[0] - sn * r0[1], sn * r0[0] + cs * r0[1], cs * r1[0] - sn * r1[1], sn * r1[0] + cs * r1[1]];
    Some(Parts2d { translate: [e, f], scale: [sx, sy], angle: angle.to_degrees(), rest })
}

fn interpolate_2d(a: &[f32; 6], b: &[f32; 6], t: f32) -> Option<[f32; 6]> {
    let (mut pa, mut pb) = (decompose_2d(a)?, decompose_2d(b)?);
    // a flip on one axis here and on the other there is a half turn
    if (pa.scale[0] < 0.0 && pb.scale[1] < 0.0) || (pa.scale[1] < 0.0 && pb.scale[0] < 0.0) {
        pa.scale = [-pa.scale[0], -pa.scale[1]];
        pa.angle += if pa.angle < 0.0 { 180.0 } else { -180.0 };
    }
    // the short way around
    if (pa.angle - pb.angle).abs() > 180.0 {
        if pa.angle > pb.angle {
            pa.angle -= 360.0;
        } else {
            pb.angle -= 360.0;
        }
    }
    let t = t as f64;
    let l = |x: f64, y: f64| x + (y - x) * t;
    let (sx, sy) = (l(pa.scale[0], pb.scale[0]), l(pa.scale[1], pb.scale[1]));
    let (sin, cos) = l(pa.angle, pb.angle).to_radians().sin_cos();
    let rest = [0, 1, 2, 3].map(|i| l(pa.rest[i], pb.rest[i]));
    // turn * rest * scale
    let out = [
        (cos * rest[0] - sin * rest[1]) * sx,
        (sin * rest[0] + cos * rest[1]) * sx,
        (cos * rest[2] - sin * rest[3]) * sy,
        (sin * rest[2] + cos * rest[3]) * sy,
        l(pa.translate[0], pb.translate[0]),
        l(pa.translate[1], pb.translate[1]),
    ];
    Some(out.map(|v| v as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: &Mat4, b: &Mat4) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
    }

    #[test]
    fn a_matrix_is_its_parts_put_together() {
        let m = mul(&perspective(500.0), &mul(&translate(10.0, -20.0, 30.0), &mul(&rotate(1.0, 2.0, 3.0, 50.0), &mul(&skew(10.0, 0.0), &scale(2.0, 0.5, 1.5)))));
        // (the parts are those of the matrix scaled so that its last number
        // is 1: the same transform)
        let back = compose(&decompose(&m).unwrap());
        assert!(near(&m.map(|v| v / m[15]), &back), "{m:?}\n{back:?}");
        // a mirror
        let m = mul(&rotate(0.0, 1.0, 0.0, 30.0), &scale(-1.0, 1.0, 1.0));
        assert!(near(&m, &compose(&decompose(&m).unwrap())));
        assert!(decompose(&scale(1.0, 0.0, 1.0)).is_none());
        assert!(near(&mul(&m, &invert(&m).unwrap()), &IDENTITY));
    }

    #[test]
    fn turns_blend_along_the_arc() {
        // half way from no turn to a half turn around y is a quarter turn
        // (one way or the other: both are as short)
        let half = interpolate(&IDENTITY, &rotate(0.0, 1.0, 0.0, 180.0), 0.5).unwrap();
        assert!(near(&half, &rotate(0.0, 1.0, 0.0, 90.0)) || near(&half, &rotate(0.0, 1.0, 0.0, -90.0)), "{half:?}");
        let third = interpolate(&rotate(1.0, 0.0, 0.0, 0.0), &rotate(1.0, 0.0, 0.0, 90.0), 1.0 / 3.0).unwrap();
        assert!(near(&third, &rotate(1.0, 0.0, 0.0, 30.0)));
        // the ends are the matrices themselves
        let (a, b) = (mul(&translate(5.0, 0.0, 9.0), &rotate(1.0, 1.0, 0.0, 40.0)), mul(&perspective(300.0), &scale(2.0, 3.0, 1.0)));
        assert!(near(&interpolate(&a, &b, 0.0).unwrap(), &a) && near(&interpolate(&a, &b, 1.0).unwrap(), &b));
        // the perspective blends by 1 / d
        let p = interpolate(&perspective(100.0), &perspective(300.0), 0.5).unwrap();
        assert!((p[11] + (0.01 + 1.0 / 300.0) / 2.0).abs() < 1e-5);
        assert!(interpolate(&scale(0.0, 1.0, 1.0), &rotate(1.0, 0.0, 0.0, 10.0), 0.5).is_none());
    }

    #[test]
    fn matrices_in_the_plane_blend_as_move_scale_angle_and_skew() {
        // a quarter turn to a scale of 3: half way is 45 degrees at scale 2
        let quarter = affine_part(&rotate(0.0, 0.0, 1.0, 90.0));
        let m = interpolate_2d(&quarter, &[3.0, 0.0, 0.0, 3.0, 10.0, 0.0], 0.5).unwrap();
        let s = 2.0 * std::f32::consts::FRAC_1_SQRT_2;
        assert!([s, s, -s, s, 5.0, 0.0].iter().zip(&m).all(|(x, y)| (x - y).abs() < 1e-4), "{m:?}");
        // 170 to -170 degrees goes through 180, the short way
        let (a, b) = (affine_part(&rotate(0.0, 0.0, 1.0, 170.0)), affine_part(&rotate(0.0, 0.0, 1.0, -170.0)));
        let m = interpolate_2d(&a, &b, 0.5).unwrap();
        assert!((m[0] + 1.0).abs() < 1e-4 && m[1].abs() < 1e-4);
        // a skew stays a skew
        let k = affine_part(&skew(30.0, 0.0));
        let m = interpolate_2d(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0], &k, 1.0).unwrap();
        assert!(k.iter().zip(&m).all(|(x, y)| (x - y).abs() < 1e-4));
        assert!(interpolate_2d(&[0.0; 6], &k, 0.5).is_none());
    }
}
