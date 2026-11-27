//! Small math types: vectors, quaternions, 4x4 matrices, rays and boxes.
//!
//! The space is right-handed with y up. Angles are in radians. Matrices are
//! column-major (the same layout as glm), and a point is a column vector, so
//! `a * b` applies `b` first.

use std::ops::{Add, AddAssign, Div, Mul, MulAssign, Neg, Sub, SubAssign};

/// A 3D vector of `f32`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Vec3 = Vec3::splat(0.0);
    pub const ONE: Vec3 = Vec3::splat(1.0);
    pub const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    pub const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    pub const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    pub const fn new(x: f32, y: f32, z: f32) -> Vec3 {
        Vec3 { x, y, z }
    }

    pub const fn splat(v: f32) -> Vec3 {
        Vec3::new(v, v, v)
    }

    pub fn dot(self, o: Vec3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn cross(self, o: Vec3) -> Vec3 {
        Vec3::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    pub fn length_sq(self) -> f32 {
        self.dot(self)
    }

    pub fn length(self) -> f32 {
        self.length_sq().sqrt()
    }

    pub fn distance(self, o: Vec3) -> f32 {
        (self - o).length()
    }

    /// The unit vector with the same direction. A zero vector stays zero.
    pub fn normalize(self) -> Vec3 {
        let len = self.length();
        if len > 0.0 { self / len } else { Vec3::ZERO }
    }

    pub fn lerp(self, o: Vec3, t: f32) -> Vec3 {
        self + (o - self) * t
    }

    /// Component-wise minimum.
    pub fn min(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }

    /// Component-wise maximum.
    pub fn max(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }

    /// Component-wise product.
    pub fn mul_elements(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x * o.x, self.y * o.y, self.z * o.z)
    }

    pub const fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

impl From<[f32; 3]> for Vec3 {
    fn from(a: [f32; 3]) -> Vec3 {
        Vec3::new(a[0], a[1], a[2])
    }
}

impl From<Vec3> for [f32; 3] {
    fn from(v: Vec3) -> [f32; 3] {
        v.to_array()
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f32> for Vec3 {
    type Output = Vec3;
    fn mul(self, s: f32) -> Vec3 {
        Vec3::new(self.x * s, self.y * s, self.z * s)
    }
}

impl Mul<Vec3> for f32 {
    type Output = Vec3;
    fn mul(self, v: Vec3) -> Vec3 {
        v * self
    }
}

impl Div<f32> for Vec3 {
    type Output = Vec3;
    fn div(self, s: f32) -> Vec3 {
        self * (1.0 / s)
    }
}

impl Neg for Vec3 {
    type Output = Vec3;
    fn neg(self) -> Vec3 {
        Vec3::new(-self.x, -self.y, -self.z)
    }
}

impl AddAssign for Vec3 {
    fn add_assign(&mut self, o: Vec3) {
        *self = *self + o;
    }
}

impl SubAssign for Vec3 {
    fn sub_assign(&mut self, o: Vec3) {
        *self = *self - o;
    }
}

impl MulAssign<f32> for Vec3 {
    fn mul_assign(&mut self, s: f32) {
        *self = *self * s;
    }
}

/// A rotation as a unit quaternion `x i + y j + z k + w`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Default for Quat {
    fn default() -> Quat {
        Quat::IDENTITY
    }
}

impl Quat {
    pub const IDENTITY: Quat = Quat::new(0.0, 0.0, 0.0, 1.0);

    pub const fn new(x: f32, y: f32, z: f32, w: f32) -> Quat {
        Quat { x, y, z, w }
    }

    /// A rotation of `angle` radians around `axis` (counter-clockwise when the
    /// axis points at the viewer).
    pub fn from_axis_angle(axis: Vec3, angle: f32) -> Quat {
        let a = axis.normalize();
        let (s, c) = (angle * 0.5).sin_cos();
        Quat::new(a.x * s, a.y * s, a.z * s, c)
    }

    /// Euler angles in XYZ order: first around x, then y, then z (all around
    /// the fixed axes). This is the same as Blender's "XYZ Euler".
    pub fn from_euler_xyz(x: f32, y: f32, z: f32) -> Quat {
        Quat::from_axis_angle(Vec3::Z, z)
            * Quat::from_axis_angle(Vec3::Y, y)
            * Quat::from_axis_angle(Vec3::X, x)
    }

    /// The inverse of [`Quat::from_euler_xyz`]. The y angle is in
    /// -pi/2..=pi/2.
    pub fn to_euler_xyz(self) -> Vec3 {
        let m = self.to_rows();
        let sy = -m[2][0];
        if sy.abs() > 0.99999 {
            // Gimbal lock: x and z turn around the same axis. Put all of it
            // in x.
            let y = std::f32::consts::FRAC_PI_2.copysign(sy);
            Vec3::new((-m[1][2]).atan2(m[1][1]), y, 0.0)
        } else {
            Vec3::new(m[2][1].atan2(m[2][2]), sy.asin(), m[1][0].atan2(m[0][0]))
        }
    }

    pub fn conjugate(self) -> Quat {
        Quat::new(-self.x, -self.y, -self.z, self.w)
    }

    pub fn dot(self, o: Quat) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z + self.w * o.w
    }

    /// The unit quaternion. A zero quaternion becomes the identity.
    pub fn normalize(self) -> Quat {
        let len = self.dot(self).sqrt();
        if len > 0.0 {
            let k = 1.0 / len;
            Quat::new(self.x * k, self.y * k, self.z * k, self.w * k)
        } else {
            Quat::IDENTITY
        }
    }

    /// Rotates a vector.
    pub fn rotate(self, v: Vec3) -> Vec3 {
        let q = Vec3::new(self.x, self.y, self.z);
        let t = q.cross(v) * 2.0;
        v + t * self.w + q.cross(t)
    }

    /// Spherical interpolation along the shorter arc.
    pub fn slerp(self, o: Quat, t: f32) -> Quat {
        let mut cos = self.dot(o);
        let mut o = o;
        if cos < 0.0 {
            cos = -cos;
            o = Quat::new(-o.x, -o.y, -o.z, -o.w);
        }
        let (ka, kb) = if cos > 0.9995 {
            // Nearly the same rotation: a straight blend is stable.
            (1.0 - t, t)
        } else {
            let angle = cos.acos();
            let sin = angle.sin();
            (((1.0 - t) * angle).sin() / sin, (t * angle).sin() / sin)
        };
        Quat::new(
            self.x * ka + o.x * kb,
            self.y * ka + o.y * kb,
            self.z * ka + o.z * kb,
            self.w * ka + o.w * kb,
        )
        .normalize()
    }

    /// The 3x3 rotation matrix as rows (`m[row][col]`).
    fn to_rows(self) -> [[f32; 3]; 3] {
        let Quat { x, y, z, w } = self;
        [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - w * z),
                2.0 * (x * z + w * y),
            ],
            [
                2.0 * (x * y + w * z),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - w * x),
            ],
            [
                2.0 * (x * z - w * y),
                2.0 * (y * z + w * x),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ]
    }

    /// The rotation from the three unit axes of a rotation matrix.
    pub fn from_axes(cx: Vec3, cy: Vec3, cz: Vec3) -> Quat {
        // m[row][col], so the columns are the axes.
        let (m00, m10, m20) = (cx.x, cx.y, cx.z);
        let (m01, m11, m21) = (cy.x, cy.y, cy.z);
        let (m02, m12, m22) = (cz.x, cz.y, cz.z);
        let trace = m00 + m11 + m22;
        let q = if trace > 0.0 {
            let s = (trace + 1.0).sqrt() * 2.0;
            Quat::new((m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, s * 0.25)
        } else if m00 > m11 && m00 > m22 {
            let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
            Quat::new(s * 0.25, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s)
        } else if m11 > m22 {
            let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
            Quat::new((m01 + m10) / s, s * 0.25, (m12 + m21) / s, (m02 - m20) / s)
        } else {
            let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
            Quat::new((m02 + m20) / s, (m12 + m21) / s, s * 0.25, (m10 - m01) / s)
        };
        q.normalize()
    }

    /// The rotation as a 4x4 matrix.
    pub fn to_mat4(self) -> Mat4 {
        let m = self.to_rows();
        Mat4([
            m[0][0], m[1][0], m[2][0], 0.0, //
            m[0][1], m[1][1], m[2][1], 0.0, //
            m[0][2], m[1][2], m[2][2], 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ])
    }
}

impl Mul for Quat {
    type Output = Quat;
    /// `a * b` turns by `b` first, then by `a`.
    fn mul(self, b: Quat) -> Quat {
        let a = self;
        Quat::new(
            a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
            a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
            a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
            a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        )
    }
}

/// A 4x4 matrix, column-major: element (row, col) is `self.0[col * 4 + row]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [f32; 16]);

impl Default for Mat4 {
    fn default() -> Mat4 {
        Mat4::IDENTITY
    }
}

impl Mat4 {
    pub const IDENTITY: Mat4 = Mat4([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);

    pub fn translation(t: Vec3) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        m.0[12] = t.x;
        m.0[13] = t.y;
        m.0[14] = t.z;
        m
    }

    pub fn scale(s: Vec3) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        m.0[0] = s.x;
        m.0[5] = s.y;
        m.0[10] = s.z;
        m
    }

    pub fn rotation(q: Quat) -> Mat4 {
        q.to_mat4()
    }

    /// Translation * rotation * scale.
    pub fn from_trs(t: Vec3, r: Quat, s: Vec3) -> Mat4 {
        let mut m = r.to_mat4();
        for (col, k) in [s.x, s.y, s.z].into_iter().enumerate() {
            for row in 0..3 {
                m.0[col * 4 + row] *= k;
            }
        }
        m.0[12] = t.x;
        m.0[13] = t.y;
        m.0[14] = t.z;
        m
    }

    /// A right-handed perspective projection. The camera looks along -z,
    /// clip y is up, and depth goes from 0 (near) to 1 (far).
    pub fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
        let f = 1.0 / (fov_y * 0.5).tan();
        let mut m = Mat4([0.0; 16]);
        m.0[0] = f / aspect;
        m.0[5] = f;
        m.0[10] = far / (near - far);
        m.0[11] = -1.0;
        m.0[14] = near * far / (near - far);
        m
    }

    /// A right-handed orthographic projection with depth from 0 to 1.
    pub fn orthographic(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        m.0[0] = 2.0 / (right - left);
        m.0[5] = 2.0 / (top - bottom);
        m.0[10] = -1.0 / (far - near);
        m.0[12] = -(right + left) / (right - left);
        m.0[13] = -(top + bottom) / (top - bottom);
        m.0[14] = -near / (far - near);
        m
    }

    /// A right-handed view matrix for a camera at `eye` that looks at
    /// `target`.
    pub fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Mat4 {
        let f = (target - eye).normalize();
        let s = f.cross(up).normalize();
        let u = s.cross(f);
        Mat4([
            s.x,
            u.x,
            -f.x,
            0.0, //
            s.y,
            u.y,
            -f.y,
            0.0, //
            s.z,
            u.z,
            -f.z,
            0.0, //
            -s.dot(eye),
            -u.dot(eye),
            f.dot(eye),
            1.0,
        ])
    }

    /// One column as a vector (the x, y, z rows).
    pub fn column(&self, col: usize) -> Vec3 {
        Vec3::new(self.0[col * 4], self.0[col * 4 + 1], self.0[col * 4 + 2])
    }

    /// `self * o`: applies `o` first.
    pub fn mul(&self, o: &Mat4) -> Mat4 {
        let (a, b) = (&self.0, &o.0);
        let mut m = [0.0; 16];
        for col in 0..4 {
            for row in 0..4 {
                m[col * 4 + row] = a[row] * b[col * 4]
                    + a[4 + row] * b[col * 4 + 1]
                    + a[8 + row] * b[col * 4 + 2]
                    + a[12 + row] * b[col * 4 + 3];
            }
        }
        Mat4(m)
    }

    /// Transforms `(x, y, z, 1)` and returns all four components.
    pub fn transform4(&self, p: Vec3) -> [f32; 4] {
        let m = &self.0;
        [
            m[0] * p.x + m[4] * p.y + m[8] * p.z + m[12],
            m[1] * p.x + m[5] * p.y + m[9] * p.z + m[13],
            m[2] * p.x + m[6] * p.y + m[10] * p.z + m[14],
            m[3] * p.x + m[7] * p.y + m[11] * p.z + m[15],
        ]
    }

    /// Transforms a point by an affine matrix (no divide by w).
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        let v = self.transform4(p);
        Vec3::new(v[0], v[1], v[2])
    }

    /// Transforms a point and divides by w (for projection matrices).
    pub fn project_point(&self, p: Vec3) -> Vec3 {
        let v = self.transform4(p);
        Vec3::new(v[0], v[1], v[2]) / v[3]
    }

    /// Transforms a direction: the translation is not applied.
    pub fn transform_vector(&self, v: Vec3) -> Vec3 {
        let m = &self.0;
        Vec3::new(
            m[0] * v.x + m[4] * v.y + m[8] * v.z,
            m[1] * v.x + m[5] * v.y + m[9] * v.z,
            m[2] * v.x + m[6] * v.y + m[10] * v.z,
        )
    }

    pub fn transpose(&self) -> Mat4 {
        let mut m = [0.0; 16];
        for col in 0..4 {
            for row in 0..4 {
                m[col * 4 + row] = self.0[row * 4 + col];
            }
        }
        Mat4(m)
    }

    /// The inverse, or `None` when the matrix cannot be inverted.
    pub fn inverse(&self) -> Option<Mat4> {
        let m = &self.0;
        // 2x2 sub-determinants of the two row pairs.
        let s0 = m[0] * m[5] - m[4] * m[1];
        let s1 = m[0] * m[9] - m[8] * m[1];
        let s2 = m[0] * m[13] - m[12] * m[1];
        let s3 = m[4] * m[9] - m[8] * m[5];
        let s4 = m[4] * m[13] - m[12] * m[5];
        let s5 = m[8] * m[13] - m[12] * m[9];
        let c5 = m[10] * m[15] - m[14] * m[11];
        let c4 = m[6] * m[15] - m[14] * m[7];
        let c3 = m[6] * m[11] - m[10] * m[7];
        let c2 = m[2] * m[15] - m[14] * m[3];
        let c1 = m[2] * m[11] - m[10] * m[3];
        let c0 = m[2] * m[7] - m[6] * m[3];
        let det = s0 * c5 - s1 * c4 + s2 * c3 + s3 * c2 - s4 * c1 + s5 * c0;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let k = 1.0 / det;
        Some(Mat4([
            (m[5] * c5 - m[9] * c4 + m[13] * c3) * k,
            (-m[1] * c5 + m[9] * c2 - m[13] * c1) * k,
            (m[1] * c4 - m[5] * c2 + m[13] * c0) * k,
            (-m[1] * c3 + m[5] * c1 - m[9] * c0) * k,
            (-m[4] * c5 + m[8] * c4 - m[12] * c3) * k,
            (m[0] * c5 - m[8] * c2 + m[12] * c1) * k,
            (-m[0] * c4 + m[4] * c2 - m[12] * c0) * k,
            (m[0] * c3 - m[4] * c1 + m[8] * c0) * k,
            (m[7] * s5 - m[11] * s4 + m[15] * s3) * k,
            (-m[3] * s5 + m[11] * s2 - m[15] * s1) * k,
            (m[3] * s4 - m[7] * s2 + m[15] * s0) * k,
            (-m[3] * s3 + m[7] * s1 - m[11] * s0) * k,
            (-m[6] * s5 + m[10] * s4 - m[14] * s3) * k,
            (m[2] * s5 - m[10] * s2 + m[14] * s1) * k,
            (-m[2] * s4 + m[6] * s2 - m[14] * s0) * k,
            (m[2] * s3 - m[6] * s1 + m[10] * s0) * k,
        ]))
    }

    /// Splits an affine matrix into translation, rotation and scale. Shear is
    /// lost. A mirrored matrix gives a negative x scale.
    pub fn decompose(&self) -> Transform {
        let (mut cx, cy, cz) = (self.column(0), self.column(1), self.column(2));
        let mut scale = Vec3::new(cx.length(), cy.length(), cz.length());
        if cx.cross(cy).dot(cz) < 0.0 {
            scale.x = -scale.x;
            cx = -cx;
        }
        let rotation = if scale.x == 0.0 || scale.y == 0.0 || scale.z == 0.0 {
            Quat::IDENTITY
        } else {
            // Make the axes orthogonal again so shear does not skew the
            // rotation.
            let x = cx.normalize();
            let z = x.cross(cy).normalize();
            let y = z.cross(x);
            Quat::from_axes(x, y, z)
        };
        Transform {
            translation: self.column(3),
            rotation,
            scale,
        }
    }
}

impl Mul for Mat4 {
    type Output = Mat4;
    fn mul(self, o: Mat4) -> Mat4 {
        Mat4::mul(&self, &o)
    }
}

/// Translation, rotation and scale of an object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Transform {
        Transform::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    pub fn from_translation(translation: Vec3) -> Transform {
        Transform {
            translation,
            ..Transform::IDENTITY
        }
    }

    /// The matrix `translation * rotation * scale`.
    pub fn matrix(&self) -> Mat4 {
        Mat4::from_trs(self.translation, self.rotation, self.scale)
    }
}

/// A ray. `dir` does not have to be a unit vector: a hit distance `t` always
/// means the point `origin + dir * t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    pub dir: Vec3,
}

impl Ray {
    pub fn new(origin: Vec3, dir: Vec3) -> Ray {
        Ray { origin, dir }
    }

    pub fn at(&self, t: f32) -> Vec3 {
        self.origin + self.dir * t
    }

    /// The ray in another space. The direction is not normalized again, so
    /// a distance `t` means the same point in both spaces.
    pub fn transformed(&self, m: &Mat4) -> Ray {
        Ray {
            origin: m.transform_point(self.origin),
            dir: m.transform_vector(self.dir),
        }
    }
}

/// An axis-aligned box. The empty box has `min > max`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Default for Aabb {
    fn default() -> Aabb {
        Aabb::EMPTY
    }
}

impl Aabb {
    pub const EMPTY: Aabb = Aabb {
        min: Vec3::splat(f32::INFINITY),
        max: Vec3::splat(f32::NEG_INFINITY),
    };

    pub fn from_points(points: &[Vec3]) -> Aabb {
        let mut b = Aabb::EMPTY;
        for &p in points {
            b.grow(p);
        }
        b
    }

    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x
    }

    /// Makes the box large enough to hold `p`.
    pub fn grow(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    pub fn union(&self, o: &Aabb) -> Aabb {
        Aabb {
            min: self.min.min(o.min),
            max: self.max.max(o.max),
        }
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    pub fn size(&self) -> Vec3 {
        if self.is_empty() {
            Vec3::ZERO
        } else {
            self.max - self.min
        }
    }

    pub fn contains(&self, p: Vec3) -> bool {
        p.x >= self.min.x
            && p.y >= self.min.y
            && p.z >= self.min.z
            && p.x <= self.max.x
            && p.y <= self.max.y
            && p.z <= self.max.z
    }

    /// The box around the eight transformed corners.
    pub fn transformed(&self, m: &Mat4) -> Aabb {
        let mut b = Aabb::EMPTY;
        if self.is_empty() {
            return b;
        }
        for i in 0..8 {
            let pick = |bit: u32, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
            b.grow(m.transform_point(Vec3::new(
                pick(1, self.min.x, self.max.x),
                pick(2, self.min.y, self.max.y),
                pick(4, self.min.z, self.max.z),
            )));
        }
        b
    }

    /// Where a ray enters the box: the entry distance (0 when the origin is
    /// inside), or `None` when the ray misses the box in `0..=max_t`.
    pub fn ray_hit(&self, ray: &Ray, max_t: f32) -> Option<f32> {
        let inv = Vec3::new(1.0 / ray.dir.x, 1.0 / ray.dir.y, 1.0 / ray.dir.z);
        slab_test(self.min, self.max, ray.origin, inv, max_t)
    }
}

/// The slab test shared by [`Aabb::ray_hit`] and the BVH. `inv_dir` is
/// `1 / dir` per component (infinite for a zero component).
#[inline]
pub(crate) fn slab_test(
    min: Vec3,
    max: Vec3,
    origin: Vec3,
    inv_dir: Vec3,
    max_t: f32,
) -> Option<f32> {
    let mut t0 = 0.0f32;
    let mut t1 = max_t;
    for (lo, hi, o, inv) in [
        (min.x, max.x, origin.x, inv_dir.x),
        (min.y, max.y, origin.y, inv_dir.y),
        (min.z, max.z, origin.z, inv_dir.z),
    ] {
        let a = (lo - o) * inv;
        let b = (hi - o) * inv;
        // A NaN (0 * inf) means the origin is on a side of the slab and the
        // ray runs along it: that counts as inside for all distances.
        let (near, far) = if a <= b {
            (a, b)
        } else if b < a {
            (b, a)
        } else {
            (f32::NEG_INFINITY, f32::INFINITY)
        };
        t0 = t0.max(near);
        t1 = t1.min(far);
    }
    if t0 <= t1 { Some(t0) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-4
    }

    #[test]
    fn vec_ops() {
        let a = Vec3::new(1.0, 2.0, 3.0);
        let b = Vec3::new(4.0, 5.0, 6.0);
        assert_eq!(a + b, Vec3::new(5.0, 7.0, 9.0));
        assert_eq!(a.dot(b), 32.0);
        assert_eq!(Vec3::X.cross(Vec3::Y), Vec3::Z);
        assert_eq!(a.lerp(b, 0.5), Vec3::new(2.5, 3.5, 4.5));
        assert_eq!(Vec3::ZERO.normalize(), Vec3::ZERO);
        assert!((Vec3::new(3.0, 4.0, 0.0).normalize().length() - 1.0).abs() < 1e-6);
        assert_eq!(a.min(b), a);
        assert_eq!(a.max(b), b);
    }

    #[test]
    fn quat_rotates_right_handed() {
        let q = Quat::from_axis_angle(Vec3::Y, FRAC_PI_2);
        assert!(close(q.rotate(Vec3::Z), Vec3::X));
        assert!(close(q.to_mat4().transform_vector(Vec3::Z), Vec3::X));
        let q2 = q * q;
        assert!(close(q2.rotate(Vec3::Z), -Vec3::Z));
    }

    #[test]
    fn euler_round_trip() {
        for e in [
            Vec3::new(0.3, -0.7, 1.9),
            Vec3::new(-2.0, 0.4, -3.0),
            Vec3::new(0.5, FRAC_PI_2, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
        ] {
            let q = Quat::from_euler_xyz(e.x, e.y, e.z);
            let back = q.to_euler_xyz();
            let q2 = Quat::from_euler_xyz(back.x, back.y, back.z);
            assert!(q.dot(q2).abs() > 0.9999, "{e:?} -> {back:?}");
        }
        let e = Quat::from_euler_xyz(0.3, -0.7, 1.9).to_euler_xyz();
        assert!(close(e, Vec3::new(0.3, -0.7, 1.9)));
        // x first, then y: the x axis turned around y ends up at -z.
        let q = Quat::from_euler_xyz(FRAC_PI_2, FRAC_PI_2, 0.0);
        assert!(close(q.rotate(Vec3::Y), Vec3::X));
    }

    #[test]
    fn slerp_halfway() {
        let a = Quat::IDENTITY;
        let b = Quat::from_axis_angle(Vec3::Z, PI * 0.5);
        let h = a.slerp(b, 0.5);
        assert!(close(
            h.rotate(Vec3::X),
            Vec3::new(0.5f32.sqrt(), 0.5f32.sqrt(), 0.0)
        ));
        assert!(close(a.slerp(b, 1.0).rotate(Vec3::X), Vec3::Y));
    }

    #[test]
    fn matrix_inverse_and_trs() {
        let t = Vec3::new(1.0, -2.0, 3.0);
        let r = Quat::from_euler_xyz(0.4, 1.1, -0.6);
        let s = Vec3::new(2.0, 0.5, 3.0);
        let m = Mat4::from_trs(t, r, s);
        let same = Mat4::translation(t) * Mat4::rotation(r) * Mat4::scale(s);
        for i in 0..16 {
            assert!((m.0[i] - same.0[i]).abs() < 1e-5);
        }
        let inv = m.inverse().unwrap();
        let p = Vec3::new(0.3, 0.7, -1.2);
        assert!(close(inv.transform_point(m.transform_point(p)), p));
        let d = m.decompose();
        assert!(close(d.translation, t) && close(d.scale, s));
        assert!(d.rotation.dot(r).abs() > 0.9999);
        assert!(Mat4([0.0; 16]).inverse().is_none());
        assert_eq!(m.transpose().transpose(), m);
        assert_eq!(
            Transform {
                translation: t,
                rotation: r,
                scale: s
            }
            .matrix(),
            m
        );
    }

    #[test]
    fn decompose_mirror() {
        let m = Mat4::scale(Vec3::new(-1.0, 2.0, 1.0));
        let d = m.decompose();
        let back = d.matrix();
        for i in 0..16 {
            assert!((m.0[i] - back.0[i]).abs() < 1e-5);
        }
    }

    #[test]
    fn projection_conventions() {
        let view = Mat4::look_at(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::Y);
        let vp = Mat4::perspective(1.0, 1.0, 0.1, 100.0) * view;
        // A point above the centre has a positive clip y.
        assert!(vp.project_point(Vec3::new(0.0, 1.0, 0.0)).y > 0.0);
        assert!(vp.project_point(Vec3::new(1.0, 0.0, 0.0)).x > 0.0);
        let near = vp.project_point(Vec3::new(0.0, 0.0, 4.9));
        let far = vp.project_point(Vec3::new(0.0, 0.0, -95.0));
        assert!(near.z.abs() < 1e-4 && (far.z - 1.0).abs() < 1e-4);
        let o = Mat4::orthographic(-2.0, 2.0, -1.0, 1.0, 0.0, 10.0);
        assert!(close(
            o.project_point(Vec3::new(2.0, 1.0, -10.0)),
            Vec3::ONE
        ));
    }

    #[test]
    fn aabb_and_ray() {
        let b = Aabb::from_points(&[Vec3::new(-1.0, -1.0, -1.0), Vec3::ONE]);
        assert_eq!(b.center(), Vec3::ZERO);
        assert_eq!(b.size(), Vec3::splat(2.0));
        let ray = Ray::new(Vec3::new(0.0, 0.0, 5.0), -Vec3::Z);
        assert_eq!(b.ray_hit(&ray, f32::INFINITY), Some(4.0));
        assert_eq!(b.ray_hit(&ray, 3.0), None);
        let miss = Ray::new(Vec3::new(3.0, 0.0, 5.0), -Vec3::Z);
        assert_eq!(b.ray_hit(&miss, f32::INFINITY), None);
        // A ray that runs along a side of the box touches it.
        let along = Ray::new(Vec3::new(1.0, 0.0, 5.0), -Vec3::Z);
        assert_eq!(b.ray_hit(&along, f32::INFINITY), Some(4.0));
        assert!(Aabb::EMPTY.is_empty());
        let moved = b.transformed(&Mat4::translation(Vec3::X));
        assert_eq!(moved.min.x, 0.0);
    }
}
