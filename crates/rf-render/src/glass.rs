//! The glass material ([`Cmd::Glass`](crate::Cmd::Glass)): a sheet of thick
//! glass over what is drawn so far, computed from the shape itself.
//!
//! This file is the definition, in plain Rust. The CPU renderer calls
//! [`render`], and the GPU shader (`glass` in `shaders/ui.frag`) does the
//! same steps for each pixel, so the two pictures can be compared.
//!
//! # The shape
//!
//! A glass is one or more rounded boxes ([`GlassShape`]). Each has a signed
//! distance to its edge (negative inside) and the direction that leads away
//! from it ([`box_field`]). The shapes of one glass are joined by a smooth
//! union ([`smooth_union`]): closer than [`Glass::merge`] they flow into
//! each other like drops of liquid. With `merge` 0 the union is plain.
//! Where two shapes flow together the union's number grows slower than a
//! distance; it is divided by its slope ([`field`]), so the edge is as
//! sharp there as anywhere.
//!
//! # A pixel
//!
//! `d` is the distance to the edge, `n` the direction away from the shape,
//! `u = 1 - clamp(-d / edge, 0, 1)`: 1 on the edge, 0 from `edge` pixels
//! inside on. `bend = u * u` ([`bend`]).
//!
//! 1. **Refraction**: the backdrop is read `refraction * edge * bend`
//!    pixels further inside (against `n`). The middle is clear, the rim
//!    shows what is under the glass next to it, pressed together.
//! 2. **Dispersion**: red is read `1 + dispersion` times as far inside,
//!    blue `1 - dispersion` times.
//! 3. The backdrop that is read is the blurred one (the filter of the
//!    glass). A colour matrix at the end of the filter is applied now.
//! 4. **Tint**: the colour moves towards the tint by `tint alpha + adapt *
//!    |luminance - luminance of the tint|`. So a light tint is stronger
//!    over a dark backdrop: text on the glass keeps its contrast. The
//!    luminance is the one of the blurred backdrop at the pixel.
//! 5. **Shade**: the rim gets darker by `shade * bend * (0.6 - 0.4 *
//!    facing)`, `facing` being how much `n` points to the light. The side
//!    away from the light is the darkest: the glass looks thick.
//! 6. **Highlight**: a thin bright line on the edge ([`RIM`] logical
//!    pixels), strong where the edge faces the light, weaker on the far
//!    side, and a soft glow on the lit side of the rim.
//! 7. The pixel is the result where the shape covers it, what was there
//!    elsewhere.

use crate::Rect;
use crate::effect::{ColorMatrix, Filter};
use crate::effect_cpu::{Edge, Pixels, bilinear, pack, unpack};

/// Most shapes in one glass. More are not drawn.
pub const MAX_SHAPES: usize = 16;
/// The width of the highlight line in logical pixels.
pub const RIM: f32 = 1.5;

/// One rounded box of a glass, in logical pixels. The radii are the ones
/// of the top left, top right, bottom right and bottom left corner
/// (circles: an elliptic corner counts with its smaller radius).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassShape {
    pub rect: Rect,
    pub radii: [f32; 4],
}

/// A glass: see the module text. Lengths are logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Glass {
    /// The boxes. At most [`MAX_SHAPES`] are drawn.
    pub shapes: Vec<GlassShape>,
    /// Shapes closer than this flow together. 0: a plain union.
    pub merge: f32,
    /// The filter on the backdrop under the glass (a blur, a saturation).
    /// May be empty.
    pub filter: Filter,
    /// How far the rim bends the backdrop, as a part of `edge` (0 to 1).
    pub refraction: f32,
    /// The width of the rim that bends.
    pub edge: f32,
    /// How far red and blue part at the rim (0: not at all).
    pub dispersion: f32,
    /// The strength of the highlight (0: none).
    pub highlight: f32,
    /// Where the light comes from, in degrees: 0 from the top, 90 from the
    /// right (the angles of a CSS gradient line).
    pub light: f32,
    /// The tint: straight alpha 0xAARRGGBB. The alpha is its strength.
    pub tint: u32,
    /// How much stronger the tint is where the backdrop's luminance is
    /// far from the tint's.
    pub adapt: f32,
    /// How dark the rim gets (thickness).
    pub shade: f32,
    /// As for [`Cmd::Backdrop`](crate::Cmd::Backdrop): a name under which
    /// a GPU keeps the filtered backdrop while nothing behind it changes.
    pub cache: Option<u64>,
}

impl Default for Glass {
    fn default() -> Glass {
        Glass { shapes: Vec::new(), merge: 0.0, filter: crate::effect::filter([]), refraction: 0.5, edge: 12.0, dispersion: 0.15, highlight: 0.6, light: -45.0, tint: 0, adapt: 0.0, shade: 0.25, cache: None }
    }
}

impl Glass {
    /// The box the glass can touch: the shapes, and the room a smooth
    /// union can add around them.
    pub fn bounds(&self) -> Rect {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for s in self.shapes.iter().take(MAX_SHAPES) {
            b = [b[0].min(s.rect.x), b[1].min(s.rect.y), b[2].max(s.rect.x + s.rect.width), b[3].max(s.rect.y + s.rect.height)];
        }
        if b[0] >= b[2] || b[1] >= b[3] {
            return Rect::new(0.0, 0.0, 0.0, 0.0);
        }
        let grow = if self.shapes.len() > 1 { self.merge.max(0.0) * 0.5 } else { 0.0 };
        Rect::new(b[0] - grow, b[1] - grow, b[2] - b[0] + 2.0 * grow, b[3] - b[1] + 2.0 * grow)
    }

    pub fn move_by(&mut self, dx: f32, dy: f32) {
        for s in &mut self.shapes {
            s.rect.x += dx;
            s.rect.y += dy;
        }
    }

    /// The numbers a renderer works with, for shapes `k` times as large
    /// (pixels per logical pixel). `dispersion: false` leaves it out (a
    /// profile for small devices).
    pub fn numbers(&self, k: f32, dispersion: bool) -> Numbers {
        // the rim is never wider than half of the smallest shape: the bend
        // is 0 where the directions of two edges meet
        let half = self.shapes.iter().take(MAX_SHAPES).map(|s| s.rect.width.min(s.rect.height) * 0.5).fold(f32::MAX, f32::min);
        let edge = self.edge.max(0.0).min(half) * k;
        let (sin, cos) = self.light.to_radians().sin_cos();
        let ch = |shift: u32| ((self.tint >> shift) & 0xFF) as f32 / 255.0;
        Numbers {
            refraction: self.refraction.clamp(0.0, 1.0) * edge,
            edge,
            dispersion: if dispersion { self.dispersion.clamp(0.0, 1.0) } else { 0.0 },
            rim: RIM * k,
            tint: [ch(16), ch(8), ch(0), ch(24)],
            adapt: self.adapt.max(0.0),
            highlight: self.highlight.max(0.0),
            shade: self.shade.clamp(0.0, 1.0),
            merge: if self.shapes.len() > 1 { self.merge.max(0.0) * 2.0 * k } else { 0.0 },
            light: [sin, -cos],
        }
    }

    /// The shapes as a renderer takes them, `k` times as large and moved
    /// by `off` (logical pixels): x0 y0 x1 y1 and the four radii, each
    /// radius at most half of the shorter side.
    pub fn boxes(&self, off: (f32, f32), k: f32) -> Vec<[f32; 8]> {
        self.shapes
            .iter()
            .take(MAX_SHAPES)
            .map(|s| {
                let (x, y) = ((s.rect.x + off.0) * k, (s.rect.y + off.1) * k);
                let (w, h) = (s.rect.width.max(0.0) * k, s.rect.height.max(0.0) * k);
                let most = w.min(h) * 0.5;
                let r = s.radii.map(|r| (r * k).clamp(0.0, most));
                [x, y, x + w, y + h, r[0], r[1], r[2], r[3]]
            })
            .collect()
    }
}

/// What a renderer needs of a [`Glass`], in the pixels of its shapes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Numbers {
    /// How far the edge reads inside, in pixels.
    pub refraction: f32,
    pub edge: f32,
    pub dispersion: f32,
    /// The width of the highlight line.
    pub rim: f32,
    /// The tint: straight r g b and its strength.
    pub tint: [f32; 4],
    pub adapt: f32,
    pub highlight: f32,
    pub shade: f32,
    /// The reach of the smooth union (`k` of [`smooth_union`]): twice
    /// [`Glass::merge`], so two shapes join when the gap between them is
    /// less than `Glass::merge`.
    pub merge: f32,
    /// The unit vector that points to the light (y goes down).
    pub light: [f32; 2],
}

/// The distance from `q` to the edge of the rounded box `b` (x0 y0 x1 y1,
/// then the radii top left, top right, bottom right, bottom left),
/// negative inside, and the direction in which it grows (a unit vector).
pub fn box_field(q: [f32; 2], b: &[f32; 8]) -> [f32; 3] {
    let d = [q[0] - (b[0] + b[2]) * 0.5, q[1] - (b[1] + b[3]) * 0.5];
    let half = [(b[2] - b[0]) * 0.5, (b[3] - b[1]) * 0.5];
    let radius = if d[0] > 0.0 {
        if d[1] > 0.0 { b[6] } else { b[5] }
    } else if d[1] > 0.0 {
        b[7]
    } else {
        b[4]
    };
    // seen from the center of the corner's circle
    let a = [d[0].abs() - half[0] + radius, d[1].abs() - half[1] + radius];
    let sign = [if d[0] < 0.0 { -1.0 } else { 1.0 }, if d[1] < 0.0 { -1.0 } else { 1.0 }];
    let out = [a[0].max(0.0), a[1].max(0.0)];
    let len = (out[0] * out[0] + out[1] * out[1]).sqrt();
    let dist = len + a[0].max(a[1]).min(0.0) - radius;
    let g = if a[0] > 0.0 && a[1] > 0.0 {
        [out[0] / len, out[1] / len]
    } else if a[0] > a[1] {
        [1.0, 0.0]
    } else {
        [0.0, 1.0]
    };
    [dist, g[0] * sign[0], g[1] * sign[1]]
}

/// The smooth union of two fields (distance, direction): where the two
/// distances differ by less than `k` the shapes flow together. The
/// surface is at most `k / 4` outside the nearer shape, and two shapes
/// join when the gap between them is less than `k / 2`. `k` 0: the
/// nearer shape.
pub fn smooth_union(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    if k <= 0.0 {
        return if b[0] < a[0] { b } else { a };
    }
    let h = (0.5 + 0.5 * (b[0] - a[0]) / k).clamp(0.0, 1.0);
    let mix = |x: f32, y: f32| x + (y - x) * h;
    [mix(b[0], a[0]) - k * h * (1.0 - h), mix(b[1], a[1]), mix(b[2], a[2])]
}

/// The least slope a smooth union's number counts with (see [`field`]).
pub const MIN_SLOPE: f32 = 0.05;

/// The field of all `shapes` at `q`: the distance and the unit direction.
/// The number of a smooth union is divided by its slope (the length of
/// the mixed direction, at least [`MIN_SLOPE`]), which makes it a
/// distance next to the edge.
pub fn field(shapes: &[[f32; 8]], k: f32, q: [f32; 2]) -> [f32; 3] {
    let Some(first) = shapes.first() else { return [f32::MAX, 0.0, -1.0] };
    let mut f = box_field(q, first);
    for s in &shapes[1..] {
        f = smooth_union(f, box_field(q, s), k);
    }
    let len = f[1].hypot(f[2]);
    let d = f[0] / len.max(MIN_SLOPE);
    if len > 1e-6 { [d, f[1] / len, f[2] / len] } else { [d, 0.0, -1.0] }
}

/// How much the glass bends what is under it, `depth` pixels inside the
/// edge of a rim `edge` pixels wide: 1 on the edge, 0 from `edge` on,
/// with no kink where it ends.
pub fn bend(depth: f32, edge: f32) -> f32 {
    if edge <= 0.0 {
        return 0.0;
    }
    let u = 1.0 - (depth / edge).clamp(0.0, 1.0);
    u * u
}

/// Part of a pixel inside a half plane: `n` its unit normal (both parts
/// at least 0), `inside` the distance from the pixel center to the edge,
/// positive inside. The shader's `half_plane_coverage`.
pub fn half_plane_coverage(n: [f32; 2], inside: f32) -> f32 {
    let (a, b) = (n[0].max(n[1]), n[0].min(n[1]));
    let d = inside.abs();
    if d <= 0.5 * (a - b) {
        return 0.5 + inside / a;
    }
    let t = (0.5 * (a + b) - d).max(0.0);
    let corner = t * t / (2.0 * a * b.max(1e-6));
    if inside > 0.0 { 1.0 - corner } else { corner }
}

/// One pixel of the glass. `q`: the pixel center in the pixels of the
/// shapes. `inverse`: device pixels to those pixels (a b c d: the columns
/// of the 2 x 2 matrix; `[1, 0, 0, 1]` without a transform). `read`: the
/// filtered backdrop (r g b a, premultiplied, 0 to 1) at the pixel moved
/// by a device offset. Returns the premultiplied colour of the glass and
/// how much of the pixel the shape covers.
pub fn pixel(n: &Numbers, shapes: &[[f32; 8]], q: [f32; 2], inverse: [f32; 4], matrix: Option<&ColorMatrix>, read: impl Fn([f32; 2]) -> [f32; 4]) -> ([f32; 4], f32) {
    let f = field(shapes, n.merge, q);
    let normal = [f[1], f[2]];
    // the direction in device pixels
    let g = [inverse[0] * normal[0] + inverse[1] * normal[1], inverse[2] * normal[0] + inverse[3] * normal[1]];
    let len = g[0].hypot(g[1]).max(1e-6);
    let cover = half_plane_coverage([g[0].abs() / len, g[1].abs() / len], -f[0] / len).clamp(0.0, 1.0);
    if cover <= 0.0 {
        return ([0.0; 4], 0.0);
    }
    let seen = [g[0] / len, g[1] / len];
    let bend = bend(-f[0], n.edge);
    // the way inside, in device pixels
    let local = [-normal[0] * n.refraction * bend, -normal[1] * n.refraction * bend];
    let det = inverse[0] * inverse[3] - inverse[2] * inverse[1];
    let shift = [(inverse[3] * local[0] - inverse[2] * local[1]) / det, (-inverse[1] * local[0] + inverse[0] * local[1]) / det];
    let mut color = read(shift);
    if n.dispersion > 0.0 && bend > 0.0 {
        let red = read([shift[0] * (1.0 + n.dispersion), shift[1] * (1.0 + n.dispersion)]);
        let blue = read([shift[0] * (1.0 - n.dispersion), shift[1] * (1.0 - n.dispersion)]);
        color = [red[0], color[1], blue[2], color[3]];
    }
    if let Some(m) = matrix {
        let a = color[3];
        let straight = if a > 0.0 { [(color[0] / a).min(1.0), (color[1] / a).min(1.0), (color[2] / a).min(1.0), a] } else { [0.0; 4] };
        let [r, g, b, a] = m.apply(straight);
        color = [r * a, g * a, b * a, a];
    }
    let alpha = color[3];
    let lum = |c: &[f32]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let amount = (n.tint[3] + n.adapt * (lum(&color) - lum(&n.tint) * alpha).abs()).clamp(0.0, 1.0);
    let facing = seen[0] * n.light[0] + seen[1] * n.light[1];
    let shade = 1.0 - n.shade * bend * (0.6 - 0.4 * facing);
    let (toward, away) = (facing.max(0.0), (-facing).max(0.0));
    let rim = (1.0 + f[0] / n.rim).clamp(0.0, 1.0);
    let glow = n.highlight * (rim * rim * (0.25 + 0.75 * toward * toward + 0.4 * away * away) + 0.3 * bend * toward);
    for (c, t) in color.iter_mut().zip(n.tint).take(3) {
        let mixed = *c + (t * alpha - *c) * amount;
        *c = (mixed * shade + glow * alpha).min(alpha);
    }
    (color, cover)
}

/// The glass over a region of device pixels, on the CPU. `behind`: the
/// pixels under the region. `filtered`: the same after the filter of the
/// glass, but for a colour matrix at its end, which is `matrix`. `corner`:
/// the device pixel of the region's first pixel. `shapes` and `n` are in
/// the pixels of the shapes; `inverse` (a b c d e f) maps device pixels to
/// them. Returns the region's new pixels.
pub fn render(behind: &Pixels, filtered: &Pixels, matrix: Option<&ColorMatrix>, corner: [i32; 2], shapes: &[[f32; 8]], n: &Numbers, inverse: &crate::Transform) -> Pixels {
    let mut out = behind.clone();
    let inv = [inverse[0], inverse[1], inverse[2], inverse[3]];
    for y in 0..behind.height {
        for x in 0..behind.width {
            let p = [(corner[0] + x as i32) as f32 + 0.5, (corner[1] + y as i32) as f32 + 0.5];
            let q = [inverse[0] * p[0] + inverse[2] * p[1] + inverse[4], inverse[1] * p[0] + inverse[3] * p[1] + inverse[5]];
            let read = |shift: [f32; 2]| {
                let [b, g, r, a] = bilinear(filtered, x as f32 + shift[0], y as f32 + shift[1], Edge::Clamp);
                [r / 255.0, g / 255.0, b / 255.0, a / 255.0]
            };
            let (c, cover) = pixel(n, shapes, q, inv, matrix, read);
            if cover <= 0.0 {
                continue;
            }
            let i = (y * behind.width + x) as usize;
            let below = unpack(behind.data[i]);
            let glass = [c[2] * 255.0, c[1] * 255.0, c[0] * 255.0, c[3] * 255.0];
            out.data[i] = pack(std::array::from_fn(|j| below[j] + (glass[j] - below[j]) * cover));
        }
    }
    out
}
