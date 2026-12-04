//! Effect layers and 3D transforms: the types a display list uses for them.
//!
//! - A **layer** ([`Layer`], `Cmd::PushLayer` to `Cmd::PopLayer`) is a group
//!   of commands that is drawn into a picture of its own first. The picture
//!   is then filtered, masked, faded and blended into what is below as one
//!   thing. Order: filter, mask, opacity, blend (as in CSS).
//! - A **filter** is a list of [`FilterOp`]s, applied in order.
//! - A **3D transform** is a [`Matrix3d`] (`Cmd::PushTransform3d`).
//!
//! How each effect is computed, pixel for pixel, is defined by
//! `crate::effect_cpu`. The CPU renderer uses those functions and the GPU
//! backends do the same steps in shaders.

use crate::{DisplayList, Rect, Transform};
use std::sync::Arc;

/// A 4 x 5 matrix on straight (not premultiplied) colour, channels 0 to 1.
/// Row `i` gives output channel `i` (r, g, b, a) from `r g b a 1`.
/// The result is cut to 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorMatrix(pub [f32; 20]);

impl ColorMatrix {
    pub const IDENTITY: ColorMatrix = ColorMatrix([
        1.0, 0.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 0.0, 1.0, 0.0,
    ]);

    /// The alpha becomes the luminance of the straight colour; the colour
    /// becomes black. For a luminance mask: draw the mask's picture in a
    /// layer with this filter and the same picture as the layer's mask, so
    /// the picture's own alpha multiplies the luminance.
    pub const LUMINANCE_TO_ALPHA: ColorMatrix = ColorMatrix([
        0.0, 0.0, 0.0, 0.0, 0.0, //
        0.0, 0.0, 0.0, 0.0, 0.0, //
        0.0, 0.0, 0.0, 0.0, 0.0, //
        0.2126, 0.7152, 0.0722, 0.0, 0.0,
    ]);

    /// The three colour rows from a 3 x 3 matrix. Alpha stays.
    fn rgb(m: [f32; 9]) -> ColorMatrix {
        let mut out = ColorMatrix::IDENTITY;
        for row in 0..3 {
            out.0[row * 5..row * 5 + 3].copy_from_slice(&m[row * 3..row * 3 + 3]);
        }
        out
    }

    /// CSS `brightness(v)`: 1 changes nothing, 0 is black.
    pub fn brightness(v: f32) -> ColorMatrix {
        let v = v.max(0.0);
        ColorMatrix::rgb([v, 0.0, 0.0, 0.0, v, 0.0, 0.0, 0.0, v])
    }

    /// CSS `contrast(v)`: 1 changes nothing, 0 is mid gray.
    pub fn contrast(v: f32) -> ColorMatrix {
        let v = v.max(0.0);
        let mut m = ColorMatrix::rgb([v, 0.0, 0.0, 0.0, v, 0.0, 0.0, 0.0, v]);
        for row in 0..3 {
            m.0[row * 5 + 4] = 0.5 - 0.5 * v;
        }
        m
    }

    /// CSS `grayscale(amount)`: 0 changes nothing, 1 is all gray.
    pub fn grayscale(amount: f32) -> ColorMatrix {
        let t = 1.0 - amount.clamp(0.0, 1.0);
        ColorMatrix::rgb([
            0.2126 + 0.7874 * t,
            0.7152 - 0.7152 * t,
            0.0722 - 0.0722 * t,
            0.2126 - 0.2126 * t,
            0.7152 + 0.2848 * t,
            0.0722 - 0.0722 * t,
            0.2126 - 0.2126 * t,
            0.7152 - 0.7152 * t,
            0.0722 + 0.9278 * t,
        ])
    }

    /// CSS `sepia(amount)`: 0 changes nothing, 1 is all sepia.
    pub fn sepia(amount: f32) -> ColorMatrix {
        let t = 1.0 - amount.clamp(0.0, 1.0);
        ColorMatrix::rgb([
            0.393 + 0.607 * t,
            0.769 - 0.769 * t,
            0.189 - 0.189 * t,
            0.349 - 0.349 * t,
            0.686 + 0.314 * t,
            0.168 - 0.168 * t,
            0.272 - 0.272 * t,
            0.534 - 0.534 * t,
            0.131 + 0.869 * t,
        ])
    }

    /// CSS `saturate(s)`: 1 changes nothing, 0 is gray.
    pub fn saturate(s: f32) -> ColorMatrix {
        let s = s.max(0.0);
        ColorMatrix::rgb([
            0.213 + 0.787 * s,
            0.715 - 0.715 * s,
            0.072 - 0.072 * s,
            0.213 - 0.213 * s,
            0.715 + 0.285 * s,
            0.072 - 0.072 * s,
            0.213 - 0.213 * s,
            0.715 - 0.715 * s,
            0.072 + 0.928 * s,
        ])
    }

    /// CSS `hue-rotate(angle)`, the angle in degrees.
    pub fn hue_rotate(degrees: f32) -> ColorMatrix {
        let (s, c) = degrees.to_radians().sin_cos();
        ColorMatrix::rgb([
            0.213 + c * 0.787 - s * 0.213,
            0.715 - c * 0.715 - s * 0.715,
            0.072 - c * 0.072 + s * 0.928,
            0.213 - c * 0.213 + s * 0.143,
            0.715 + c * 0.285 + s * 0.140,
            0.072 - c * 0.072 - s * 0.283,
            0.213 - c * 0.213 - s * 0.787,
            0.715 - c * 0.715 + s * 0.715,
            0.072 + c * 0.928 + s * 0.072,
        ])
    }

    /// CSS `invert(amount)`: 0 changes nothing, 1 turns every colour around.
    pub fn invert(amount: f32) -> ColorMatrix {
        let a = amount.clamp(0.0, 1.0);
        let v = 1.0 - 2.0 * a;
        let mut m = ColorMatrix::rgb([v, 0.0, 0.0, 0.0, v, 0.0, 0.0, 0.0, v]);
        for row in 0..3 {
            m.0[row * 5 + 4] = a;
        }
        m
    }

    /// CSS `opacity(amount)` as a filter.
    pub fn opacity(amount: f32) -> ColorMatrix {
        let mut m = ColorMatrix::IDENTITY;
        m.0[18] = amount.clamp(0.0, 1.0);
        m
    }

    /// The matrix that does `self` first and `next` after it.
    pub fn then(&self, next: &ColorMatrix) -> ColorMatrix {
        let (a, b) = (&self.0, &next.0);
        let mut out = [0.0; 20];
        for row in 0..4 {
            for col in 0..5 {
                let mut v = if col == 4 { b[row * 5 + 4] } else { 0.0 };
                for k in 0..4 {
                    v += b[row * 5 + k] * a[k * 5 + col];
                }
                out[row * 5 + col] = v;
            }
        }
        ColorMatrix(out)
    }

    /// The matrix on one straight colour `[r, g, b, a]`, cut to 0..1.
    pub fn apply(&self, c: [f32; 4]) -> [f32; 4] {
        let m = &self.0;
        std::array::from_fn(|row| (m[row * 5] * c[0] + m[row * 5 + 1] * c[1] + m[row * 5 + 2] * c[2] + m[row * 5 + 3] * c[3] + m[row * 5 + 4]).clamp(0.0, 1.0))
    }
}

/// One step of a filter (CSS `filter`, `backdrop-filter`).
#[derive(Clone, Debug, PartialEq)]
pub enum FilterOp {
    /// A Gaussian blur. The value is the standard deviation in logical
    /// pixels: CSS `blur(4px)` is `Blur(4.0)`.
    Blur(f32),
    /// `brightness()` to `invert()` and `opacity()`.
    Color(ColorMatrix),
    /// CSS `drop-shadow()`: the picture's alpha in `color` (straight alpha
    /// 0xAARRGGBB), blurred by `blur` (a standard deviation), moved by
    /// (`dx`, `dy`) and drawn under the picture.
    DropShadow { dx: f32, dy: f32, blur: f32, color: u32 },
    /// An SVG filter graph (CSS `filter: url(#id)`): see
    /// `crate::filter_graph`.
    Graph(Arc<crate::filter_graph::GraphOp>),
}

/// A filter: its steps in order.
pub type Filter = Arc<[FilterOp]>;

/// Make a filter from steps. Colour steps next to each other become one
/// matrix, so a chain like `saturate() brightness()` is one pass.
pub fn filter(ops: impl IntoIterator<Item = FilterOp>) -> Filter {
    let mut out: Vec<FilterOp> = Vec::new();
    for op in ops {
        match (out.last_mut(), &op) {
            (Some(FilterOp::Color(a)), FilterOp::Color(b)) => *a = a.then(b),
            _ => out.push(op),
        }
    }
    out.into()
}

/// CSS `mix-blend-mode`: the separable modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    // the non-separable modes: they mix hue, saturation and luminosity
    Hue,
    Saturation,
    Color,
    Luminosity,
    // Porter-Duff operators (CSS `mask-composite` and `plus-lighter`)
    /// The sum of the two, cut to 1.
    PlusLighter,
    /// The picture only where something is below; nothing else stays.
    SourceIn,
    /// The picture only where nothing is below; nothing else stays.
    SourceOut,
    /// The picture where nothing is below, and what is below where the
    /// picture is not.
    Xor,
}

impl BlendMode {
    /// The modes that are operators (no blend function): they also change
    /// what is below outside the picture.
    pub fn is_operator(self) -> bool {
        matches!(self, BlendMode::PlusLighter | BlendMode::SourceIn | BlendMode::SourceOut | BlendMode::Xor)
    }
}

/// A group of commands drawn as one picture (see the module text).
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    /// Logical pixels, in the coordinates at the push: everything the
    /// content can touch. What is outside may be cut off. A blur or a drop
    /// shadow can reach outside it. The renderers add that room.
    pub bounds: Rect,
    /// 0 to 1.
    pub opacity: f32,
    pub filter: Option<Filter>,
    pub blend: BlendMode,
    /// A drawing in the same coordinates as the content. Its alpha
    /// multiplies the layer (CSS `mask-image`, `clip-path` shapes).
    pub mask: Option<Arc<DisplayList>>,
    /// `(key, version)`. The same pair as in the frame before says: the
    /// content between push and pop did not change. A GPU backend then
    /// keeps the layer's texture and does not draw the content again.
    pub cache: Option<(u64, u64)>,
}

impl Layer {
    /// A layer that changes nothing yet: set the fields you need.
    pub fn new(bounds: Rect) -> Layer {
        Layer { bounds, opacity: 1.0, filter: None, blend: BlendMode::Normal, mask: None, cache: None }
    }
}

/// A 4 x 4 matrix in the order of CSS `matrix3d()` (column after column).
/// A point (x, y, z, 1) becomes:
/// `x' = m[0] x + m[4] y + m[8] z + m[12]`, `y'` from `m[1]..`, `z'` from
/// `m[2]..`, `w'` from `m[3]..`. The point on screen is `(x'/w', y'/w')`.
pub type Matrix3d = [f32; 16];

pub const IDENTITY3D: Matrix3d = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// Multiply: `m` after `n` (n is applied first).
pub fn mul3d(m: &Matrix3d, n: &Matrix3d) -> Matrix3d {
    let mut out = [0.0; 16];
    for col in 0..4 {
        for row in 0..4 {
            out[col * 4 + row] = (0..4).map(|k| m[k * 4 + row] * n[col * 4 + k]).sum();
        }
    }
    out
}

/// A 2D transform as a 4 x 4 matrix.
pub fn from_2d(t: &Transform) -> Matrix3d {
    [t[0], t[1], 0.0, 0.0, t[2], t[3], 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, t[4], t[5], 0.0, 1.0]
}

/// True when `m` is a plain 2D transform: nothing of z, no perspective.
pub fn is_2d(m: &Matrix3d) -> bool {
    m[2] == 0.0 && m[3] == 0.0 && m[6] == 0.0 && m[7] == 0.0 && m[8] == 0.0 && m[9] == 0.0 && m[10] == 1.0 && m[11] == 0.0 && m[14] == 0.0 && m[15] == 1.0
}

/// `m` as a 2D transform, if it is one ([`is_2d`]).
pub fn to_2d(m: &Matrix3d) -> Option<Transform> {
    is_2d(m).then(|| [m[0], m[1], m[4], m[5], m[12], m[13]])
}

/// CSS `translate3d(x, y, z)`.
pub fn translate3d(x: f32, y: f32, z: f32) -> Matrix3d {
    let mut m = IDENTITY3D;
    (m[12], m[13], m[14]) = (x, y, z);
    m
}

/// CSS `scale3d(x, y, z)`.
pub fn scale3d(x: f32, y: f32, z: f32) -> Matrix3d {
    let mut m = IDENTITY3D;
    (m[0], m[5], m[10]) = (x, y, z);
    m
}

/// CSS `rotate3d(x, y, z, angle)`: a turn around the axis (x, y, z), the
/// angle in degrees. An axis of length 0 gives the identity.
pub fn rotate3d(x: f32, y: f32, z: f32, degrees: f32) -> Matrix3d {
    let len = (x * x + y * y + z * z).sqrt();
    if len < 1e-12 || !len.is_finite() {
        return IDENTITY3D;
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

/// CSS `perspective(d)`: the eye is `d` in front of the plane z = 0.
/// `d` of 0 or less gives the identity.
pub fn perspective3d(d: f32) -> Matrix3d {
    let mut m = IDENTITY3D;
    if d > 0.0 {
        m[11] = -1.0 / d;
    }
    m
}

/// `m` with everything of z removed: what is drawn through it lies flat in
/// the plane z = 0 afterwards (CSS `transform-style: flat`).
pub fn flatten3d(m: &Matrix3d) -> Matrix3d {
    let mut f = *m;
    (f[2], f[6], f[8], f[9], f[10], f[11], f[14]) = (0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0);
    f
}

/// The matrix that undoes `m`, or `None` when `m` squashes space flat.
pub fn invert3d(m: &Matrix3d) -> Option<Matrix3d> {
    // Gauss-Jordan on rows of [m | 1], in f64 to keep precision
    let mut a = [[0.0f64; 8]; 4];
    for (row, r) in a.iter_mut().enumerate() {
        for col in 0..4 {
            r[col] = m[col * 4 + row] as f64;
        }
        r[4 + row] = 1.0;
    }
    for col in 0..4 {
        let pivot = (col..4).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[pivot][col].abs() < 1e-12 || !a[pivot][col].is_finite() {
            return None;
        }
        a.swap(col, pivot);
        let p = a[col][col];
        a[col].iter_mut().for_each(|v| *v /= p);
        for row in 0..4 {
            if row != col {
                let k = a[row][col];
                let from = a[col];
                a[row].iter_mut().zip(from).for_each(|(v, f)| *v -= k * f);
            }
        }
    }
    let mut out = [0.0; 16];
    for row in 0..4 {
        for col in 0..4 {
            out[col * 4 + row] = a[row][4 + col] as f32;
        }
    }
    out.iter().all(|v| v.is_finite()).then_some(out)
}

/// How the plane z = 0 gets to the screen: a 3 x 3 matrix, column after
/// column: `[a, b, g, c, d, h, e, f, i]`.
/// `x' = a x + c y + e`, `y' = b x + d y + f`, `w = g x + h y + i`, and the
/// point on screen is `(x'/w, y'/w)`. With `g = h = 0` and `i = 1` it is the
/// 2D transform `a b c d e f`.
pub type Homography = [f32; 9];

/// The homography of the plane z = 0 under `m`.
pub fn homography(m: &Matrix3d) -> Homography {
    [m[0], m[1], m[3], m[4], m[5], m[7], m[12], m[13], m[15]]
}

/// The 2D transform `h` is, when it has no perspective.
pub fn homography_to_2d(h: &Homography) -> Option<Transform> {
    (h[2] == 0.0 && h[5] == 0.0 && h[8] != 0.0).then(|| [h[0] / h[8], h[1] / h[8], h[3] / h[8], h[4] / h[8], h[6] / h[8], h[7] / h[8]])
}

/// The determinant of `h`.
pub fn homography_det(h: &Homography) -> f32 {
    h[0] * (h[4] * h[8] - h[7] * h[5]) - h[3] * (h[1] * h[8] - h[7] * h[2]) + h[6] * (h[1] * h[5] - h[4] * h[2])
}

/// The homography that undoes `h` (screen back to the plane), or `None`
/// when `h` squashes the plane into a line.
pub fn invert_homography(h: &Homography) -> Option<Homography> {
    let det = homography_det(h);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let c = |a: usize, b: usize, c: usize, d: usize| (h[a] * h[b] - h[c] * h[d]) / det;
    // the adjugate, column after column
    let inv = [c(4, 8, 7, 5), c(7, 2, 1, 8), c(1, 5, 4, 2), c(6, 5, 3, 8), c(0, 8, 6, 2), c(3, 2, 0, 5), c(3, 7, 6, 4), c(6, 1, 0, 7), c(0, 4, 3, 1)];
    inv.iter().all(|v| v.is_finite()).then_some(inv)
}

/// The point (x, y) through `h`: `(x', y', w)` before the division. The
/// point is in front of the eye when `w > 0`.
pub fn homography_point(h: &Homography, x: f32, y: f32) -> (f32, f32, f32) {
    (h[0] * x + h[3] * y + h[6], h[1] * x + h[4] * y + h[7], h[2] * x + h[5] * y + h[8])
}

/// The point (x, y) on screen, or `None` when it is behind the eye.
pub fn map_point3d(h: &Homography, x: f32, y: f32) -> Option<(f32, f32)> {
    let (px, py, w) = homography_point(h, x, y);
    (w > 1e-6).then(|| (px / w, py / w))
}

/// True when the plane shows its back through `h` (CSS
/// `backface-visibility`): the picture is mirrored where it is in front of
/// the eye.
pub fn faces_away(h: &Homography) -> bool {
    // the sign of the determinant, for the scale where w > 0 at the origin
    homography_det(h) * if h[8] < 0.0 { -1.0 } else { 1.0 } < 0.0
}

/// Multiply two homographies: `m` after `n` (n is applied first).
pub fn mul_homography(m: &Homography, n: &Homography) -> Homography {
    let mut out = [0.0; 9];
    for col in 0..3 {
        for row in 0..3 {
            out[col * 3 + row] = (0..3).map(|k| m[k * 3 + row] * n[col * 3 + k]).sum();
        }
    }
    out
}

/// The most lines a [`Cut`] has.
pub const MAX_CUT: usize = 4;

/// A line of a [`Cut`] that cuts nothing.
pub const NO_CUT: [f32; 3] = [0.0, 0.0, 1.0];

/// A part of a plane (`Cmd::PushTransform3d`): lines `[a, b, c]` in the
/// coordinates inside the push. A pixel is drawn only where
/// `a x + b y + c >= 0` holds for every line, for the point (x, y) of the
/// push's own plane that the pixel shows. A line that is not used is
/// [`NO_CUT`].
///
/// The edge is hard: the middle of a pixel is in or out, with no soft
/// step. So two parts with the same matrix and the lines `[a, b, c]` and
/// `[-a, -b, -c]` meet with no gap and no pixel drawn twice. The cut holds
/// for everything inside the push, also for a plane nested in it.
pub type Cut = [[f32; 3]; MAX_CUT];

/// The line `line` of the coordinates that `h` maps to, as a line of the
/// coordinates that `h` maps from: the same side is the kept one where the
/// points are in front of the eye. Give the inverse of `h` for the other
/// way. The numbers of the two lines `l` and `-l` come out exactly
/// opposite.
pub fn pull_line(h: &Homography, line: &[f32; 3]) -> [f32; 3] {
    let l = [line[0] as f64, line[1] as f64, line[2] as f64];
    let col = |i: usize| (l[0] * h[i] as f64 + l[1] * h[i + 1] as f64 + l[2] * h[i + 2] as f64) as f32;
    [col(0), col(3), col(6)]
}

/// The lines of `cut` (logical pixels inside a push whose plane goes to
/// device pixels by `h`) as lines of device pixels, added to `lines`
/// (`count` of them are in use). Lines past [`MAX_CUT`] are left out.
/// Nothing is added when `h` has no inverse.
pub fn device_cut(h: &Homography, cut: &Cut, lines: &mut Cut, count: &mut usize) {
    let Some(back) = invert_homography(h) else { return };
    for line in cut.iter().filter(|l| **l != NO_CUT) {
        if *count == MAX_CUT {
            return;
        }
        let d = pull_line(&back, line);
        // a normal one long: the numbers stay in a range that is safe to
        // multiply with pixel positions
        let len = d[0].hypot(d[1]);
        lines[*count] = if len.is_finite() && len > 1e-20 { [d[0] / len, d[1] / len, d[2] / len] } else { d };
        *count += 1;
    }
}

/// A 2D transform as a homography.
pub fn homography_from_2d(t: &Transform) -> Homography {
    [t[0], t[1], 0.0, t[2], t[3], 0.0, t[4], t[5], 1.0]
}

/// The 4 x 4 matrix that maps the plane z = 0 like `h` and keeps z as it
/// is: a plane that was made flat ([`flatten3d`]).
pub fn homography_matrix(h: &Homography) -> Matrix3d {
    [h[0], h[1], 0.0, h[2], h[3], h[4], 0.0, h[5], 0.0, 0.0, 1.0, 0.0, h[6], h[7], 0.0, h[8]]
}
