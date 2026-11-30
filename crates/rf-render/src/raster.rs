//! A small path rasterizer in Rust, for builds without fatmap (the web, and
//! builds without the feature `cpu-renderer`).
//!
//! The GPU builder draws glyphs and vector paths once on the CPU and keeps
//! them in an atlas ([`crate::gpu`]). Native builds draw them with fatmap.
//! The web build has no C code, so it draws them here. This module has the
//! same names as the parts of `fatmap.rs` that the builder uses:
//! [`Surface`], [`Path2D`], [`PathSink`], [`build_path`] and
//! [`rasterize_path`].
//!
//! How it works: curves are cut into short lines. Each line adds its signed
//! area to a buffer with one number per pixel, and a running sum along each
//! row gives the coverage of every pixel (the method of font-rs). A stroke
//! is a set of simple shapes (one box per line, plus joins and caps) that
//! all turn the same way, so their union is the non-zero fill of all of them.
//!
//! The pixels are close to fatmap's. In the pictures of the web tests
//! (text at scale 1, `scripts/test_web.sh`) they are the same; that is not
//! promised for every shape.

#![cfg_attr(all(feature = "cpu-renderer", not(target_arch = "wasm32")), allow(dead_code))]

use crate::damage::PixelRect;
use crate::{FillRule, LineCap, LineJoin, Paint, PathVerb, Spread, StrokeStyle, Transform, invert, map_point, mul};
use rf_text::OutlineSink;
use std::cell::RefCell;

/// An owned ARGB32 (premultiplied) pixel buffer.
pub struct Surface {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
    id: u64,
}

static SURFACES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many surfaces this process made so far.
pub fn surfaces_created() -> u64 {
    SURFACES.load(std::sync::atomic::Ordering::Relaxed)
}

impl Surface {
    /// The most pixels a surface has on one side.
    pub const MAX_SIDE: u32 = 32767;

    /// A new surface. Panics for a side of 0 or more than
    /// [`Surface::MAX_SIDE`]: check a size that comes from outside first.
    pub fn new(width: u32, height: u32) -> Surface {
        assert!(width > 0 && height > 0 && width <= Self::MAX_SIDE && height <= Self::MAX_SIDE, "surface size out of range");
        let id = SURFACES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        Surface { width, height, pixels: vec![0; width as usize * height as usize], id }
    }
    /// A number no other surface of this process has.
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn pixel(&self, x: u32, y: u32) -> u32 {
        self.pixels[(y * self.width + x) as usize]
    }
    pub fn clear(&mut self, color: u32) {
        self.pixels.fill(color);
    }
    pub fn rows(&self) -> impl Iterator<Item = &[u32]> {
        self.pixels.chunks(self.width as usize)
    }
    /// All pixels (premultiplied 0xAARRGGBB) and the row stride in pixels.
    pub fn pixels(&self) -> (&[u32], u32) {
        (&self.pixels, self.width)
    }
    /// All pixels, writable, and the row stride in pixels.
    pub fn pixels_mut(&mut self) -> (&mut [u32], u32) {
        (&mut self.pixels, self.width)
    }
    /// FNV-1a over the pixels: a cheap fingerprint for tests.
    pub fn hash(&self) -> u64 {
        crate::hash_rows(self.rows())
    }
    /// Copy the box `r` of `from` (a surface of the same size) to the same place here.
    pub fn copy_rect(&mut self, from: &Surface, r: PixelRect) {
        assert!((self.width, self.height) == (from.width, from.height));
        let r = r.intersect(&PixelRect::new(0, 0, self.width as i32, self.height as i32));
        let w = self.width as usize;
        for y in r.y0.max(0) as usize..r.y1.max(0) as usize {
            let (a, b) = (y * w + r.x0 as usize, y * w + r.x1 as usize);
            self.pixels[a..b].copy_from_slice(&from.pixels[a..b]);
        }
    }
}

/// A path under construction. Shared like fatmap's path object: a
/// [`PathSink`] adds to it through a shared reference.
pub(crate) struct Path2D(RefCell<Vec<PathVerb>>);

impl Path2D {
    pub(crate) fn new() -> Path2D {
        Path2D(RefCell::new(Vec::new()))
    }
}

pub(crate) struct PathSink<'a>(pub(crate) &'a Path2D);
impl OutlineSink for PathSink<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.0.borrow_mut().push(PathVerb::MoveTo(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.0.borrow_mut().push(PathVerb::LineTo(x, y));
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.0.borrow_mut().push(PathVerb::QuadTo(cx, cy, x, y));
    }
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        self.0.0.borrow_mut().push(PathVerb::CubicTo(c1x, c1y, c2x, c2y, x, y));
    }
    fn close(&mut self) {
        self.0.0.borrow_mut().push(PathVerb::Close);
    }
}

pub(crate) fn build_path(verbs: &[PathVerb]) -> Path2D {
    Path2D(RefCell::new(verbs.to_vec()))
}

pub(crate) fn clamp_radius(r: &crate::Rect, radius: f32) -> f32 {
    radius.min(r.width / 2.0).min(r.height / 2.0).max(0.0)
}

type Pt = (f32, f32);

/// One run of lines of a path.
struct Contour {
    pts: Vec<Pt>,
    closed: bool,
}

/// Cut the curves of a path into lines that are at most `tol` (path
/// units) away from the curve.
fn flatten(verbs: &[PathVerb], tol: f32) -> Vec<Contour> {
    let mut out: Vec<Contour> = Vec::new();
    let mut cur: Vec<Pt> = Vec::new();
    let end = |cur: &mut Vec<Pt>, closed: bool, out: &mut Vec<Contour>| {
        if cur.len() > 1 {
            out.push(Contour { pts: std::mem::take(cur), closed });
        } else {
            cur.clear();
        }
    };
    let steps = |dd: f32, k: f32| ((k * dd / tol).sqrt().ceil() as usize).clamp(1, 128);
    for v in verbs {
        match *v {
            PathVerb::MoveTo(x, y) => {
                end(&mut cur, false, &mut out);
                cur.push((x, y));
            }
            PathVerb::LineTo(x, y) => cur.push((x, y)),
            PathVerb::QuadTo(cx, cy, x, y) => {
                let p0 = *cur.last().unwrap_or(&(cx, cy));
                let dd = ((p0.0 - 2.0 * cx + x).powi(2) + (p0.1 - 2.0 * cy + y).powi(2)).sqrt();
                let n = steps(dd, 0.25);
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    cur.push((u * u * p0.0 + 2.0 * u * t * cx + t * t * x, u * u * p0.1 + 2.0 * u * t * cy + t * t * y));
                }
            }
            PathVerb::CubicTo(ax, ay, bx, by, x, y) => {
                let p0 = *cur.last().unwrap_or(&(ax, ay));
                let d1 = ((p0.0 - 2.0 * ax + bx).powi(2) + (p0.1 - 2.0 * ay + by).powi(2)).sqrt();
                let d2 = ((ax - 2.0 * bx + x).powi(2) + (ay - 2.0 * by + y).powi(2)).sqrt();
                let n = steps(d1.max(d2), 0.75);
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    cur.push((a * p0.0 + b * ax + c * bx + d * x, a * p0.1 + b * ay + c * by + d * y));
                }
            }
            PathVerb::Close => {
                let first = cur.first().copied();
                end(&mut cur, true, &mut out);
                // a path goes on from the start of the closed part
                cur.extend(first);
            }
        }
    }
    end(&mut cur, false, &mut out);
    out
}

/// Coverage of each pixel, from the lines of closed shapes.
struct Coverage {
    width: usize,
    height: usize,
    /// One number per pixel and two more at the end of each row.
    acc: Vec<f32>,
}

impl Coverage {
    fn new(width: usize, height: usize) -> Coverage {
        Coverage { width, height, acc: vec![0.0; (width + 2) * height] }
    }

    /// Add the closed shape `pts` (the last point joins the first).
    fn polygon(&mut self, pts: &[Pt]) {
        for i in 0..pts.len() {
            self.line(pts[i], pts[(i + 1) % pts.len()]);
        }
    }

    fn line(&mut self, p0: Pt, p1: Pt) {
        if p0.1 == p1.1 || !(p0.0.is_finite() && p0.1.is_finite() && p1.0.is_finite() && p1.1.is_finite()) {
            return;
        }
        let (dir, p0, p1) = if p0.1 < p1.1 { (1.0, p0, p1) } else { (-1.0, p1, p0) };
        let dxdy = (p1.0 - p0.0) / (p1.1 - p0.1);
        let mut x = p0.0;
        if p0.1 < 0.0 {
            x -= p0.1 * dxdy;
        }
        let (w, stride) = (self.width as f32, self.width + 2);
        let y_end = (p1.1.ceil().max(0.0) as usize).min(self.height);
        for y in p0.1.max(0.0) as usize..y_end {
            let row = y * stride;
            let dy = ((y + 1) as f32).min(p1.1) - (y as f32).max(p0.1);
            let xnext = x + dxdy * dy;
            let d = dy * dir;
            // lines outside the buffer count as lines along its side
            let (a, b) = (x.clamp(0.0, w), xnext.clamp(0.0, w));
            let (x0, x1) = if a < b { (a, b) } else { (b, a) };
            let x0floor = x0.floor();
            let x0i = x0floor as usize;
            let x1ceil = x1.ceil();
            let x1i = x1ceil as usize;
            if x1i <= x0i + 1 {
                let xmf = 0.5 * (a + b) - x0floor;
                self.acc[row + x0i] += d - d * xmf;
                self.acc[row + x0i + 1] += d * xmf;
            } else {
                let s = (x1 - x0).recip();
                let x0f = x0 - x0floor;
                let a0 = 0.5 * s * (1.0 - x0f) * (1.0 - x0f);
                let x1f = x1 - x1ceil + 1.0;
                let am = 0.5 * s * x1f * x1f;
                self.acc[row + x0i] += d * a0;
                if x1i == x0i + 2 {
                    self.acc[row + x0i + 1] += d * (1.0 - a0 - am);
                } else {
                    let a1 = s * (1.5 - x0f);
                    self.acc[row + x0i + 1] += d * (a1 - a0);
                    for xi in x0i + 2..x1i - 1 {
                        self.acc[row + xi] += d * s;
                    }
                    let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                    self.acc[row + x1i - 1] += d * (1.0 - a2 - am);
                }
                self.acc[row + x1i] += d * am;
            }
            x = xnext;
        }
    }

    /// Blend `paint` over `target` where the shapes cover it.
    fn blend(&self, target: &mut Surface, rule: FillRule, paint: &Shader) {
        let stride = self.width + 2;
        for y in 0..self.height {
            let mut sum = 0.0f32;
            for x in 0..self.width {
                sum += self.acc[y * stride + x];
                let cover = match rule {
                    FillRule::NonZero => sum.abs().min(1.0),
                    FillRule::EvenOdd => {
                        let v = sum.abs() % 2.0;
                        if v > 1.0 { 2.0 - v } else { v }
                    }
                };
                if cover < 1.0 / 512.0 {
                    continue;
                }
                let src = paint.at(x as f32 + 0.5, y as f32 + 0.5);
                let a = cover * (src >> 24) as f32 / 255.0;
                if a <= 0.0 {
                    continue;
                }
                let dst = &mut target.pixels[y * self.width + x];
                let ch = |shift: u32| {
                    let s = ((src >> shift) & 0xFF) as f32 * cover;
                    let d = ((*dst >> shift) & 0xFF) as f32;
                    ((s + d * (1.0 - a)).round().min(255.0) as u32) << shift
                };
                *dst = ch(24) | ch(16) | ch(8) | ch(0);
            }
        }
    }
}

fn premultiply(c: u32) -> u32 {
    let a = c >> 24;
    let ch = |shift: u32| ((((c >> shift) & 0xFF) * a + 127) / 255) << shift;
    (a << 24) | ch(16) | ch(8) | ch(0)
}

/// Gives the color (premultiplied) of a paint at a device pixel.
enum Shader {
    Solid(u32),
    Gradient {
        /// Device pixels to the space of the gradient.
        inverse: Transform,
        /// 256 colors along the gradient.
        ramp: Vec<u32>,
        spread: Spread,
        shape: Shape,
    },
}

enum Shape {
    /// From `p` along `d`: `d` is divided by its squared length.
    Linear { p: Pt, d: Pt },
    /// From the point `f` to the circle around `c` with radius `r`.
    Radial { f: Pt, c: Pt, r: f32 },
}

impl Shader {
    fn new(paint: &Paint, device: &Transform) -> Shader {
        let (stops, spread, transform, shape) = match paint {
            Paint::Solid(c) => return Shader::Solid(premultiply(*c)),
            Paint::Linear { x1, y1, x2, y2, stops, spread, transform } => {
                let (dx, dy) = (x2 - x1, y2 - y1);
                let len = (dx * dx + dy * dy).max(1e-12);
                (stops, *spread, transform, Shape::Linear { p: (*x1, *y1), d: (dx / len, dy / len) })
            }
            Paint::Radial { cx, cy, r, fx, fy, stops, spread, transform } => (stops, *spread, transform, Shape::Radial { f: (*fx, *fy), c: (*cx, *cy), r: *r }),
        };
        let Some(inverse) = invert(&mul(device, transform)) else {
            return Shader::Solid(stops.last().map_or(0, |s| premultiply(s.1)));
        };
        let mut ramp = Vec::with_capacity(256);
        for i in 0..256 {
            let t = i as f32 / 255.0;
            ramp.push(color_at(stops, t));
        }
        Shader::Gradient { inverse, ramp, spread, shape }
    }

    fn at(&self, x: f32, y: f32) -> u32 {
        let (inverse, ramp, spread, shape) = match self {
            Shader::Solid(c) => return *c,
            Shader::Gradient { inverse, ramp, spread, shape } => (inverse, ramp, spread, shape),
        };
        let (x, y) = map_point(inverse, x, y);
        let t = match *shape {
            Shape::Linear { p, d } => (x - p.0) * d.0 + (y - p.1) * d.1,
            Shape::Radial { f, c, r } => {
                // the largest t with |p - (f + t (c - f))| = t r
                let (cdx, cdy, pdx, pdy) = (c.0 - f.0, c.1 - f.1, x - f.0, y - f.1);
                let (a, b, cc) = (cdx * cdx + cdy * cdy - r * r, pdx * cdx + pdy * cdy, pdx * pdx + pdy * pdy);
                if a.abs() < 1e-9 {
                    if b.abs() < 1e-12 {
                        return 0;
                    }
                    cc / (2.0 * b)
                } else {
                    let disc = b * b - a * cc;
                    if disc < 0.0 {
                        return 0;
                    }
                    let root = disc.sqrt();
                    let (t0, t1) = ((b + root) / a, (b - root) / a);
                    let t = t0.max(t1);
                    if t < 0.0 {
                        return 0;
                    }
                    t
                }
            }
        };
        let t = match spread {
            Spread::Pad => t.clamp(0.0, 1.0),
            Spread::Repeat => t - t.floor(),
            Spread::Reflect => {
                let v = t.rem_euclid(2.0);
                if v > 1.0 { 2.0 - v } else { v }
            }
        };
        ramp[((t * 255.0).round() as usize).min(255)]
    }
}

/// The color of a list of stops at `t`, premultiplied.
fn color_at(stops: &[(f32, u32)], t: f32) -> u32 {
    let Some(first) = stops.first() else { return 0 };
    if t <= first.0 {
        return premultiply(first.1);
    }
    for pair in stops.windows(2) {
        let ((o0, c0), (o1, c1)) = (pair[0], pair[1]);
        if t <= o1 {
            let k = if o1 > o0 { (t - o0) / (o1 - o0) } else { 1.0 };
            let (c0, c1) = (premultiply(c0), premultiply(c1));
            let ch = |shift: u32| {
                let (a, b) = (((c0 >> shift) & 0xFF) as f32, ((c1 >> shift) & 0xFF) as f32);
                ((a + (b - a) * k).round() as u32) << shift
            };
            return ch(24) | ch(16) | ch(8) | ch(0);
        }
    }
    premultiply(stops[stops.len() - 1].1)
}

/// Cut the contours at the dashes of `style`.
fn dashed(contours: Vec<Contour>, style: &StrokeStyle) -> Vec<Contour> {
    let total: f32 = style.dash.iter().sum();
    if style.dash.is_empty() || total <= 0.0 || total.is_nan() || style.dash.iter().any(|d| *d < 0.0 || d.is_nan()) {
        return contours;
    }
    // an odd list is used twice, so "on" and "off" alternate
    let n = style.dash.len() * if style.dash.len() % 2 == 1 { 2 } else { 1 };
    let dash = |i: usize| style.dash[i % style.dash.len()];
    let period = total * (n / style.dash.len()) as f32;
    let mut out = Vec::new();
    for c in contours {
        let mut pts = c.pts;
        if c.closed {
            pts.push(pts[0]);
        }
        // where the pattern is at the start of the contour
        let mut pos = style.dash_offset.rem_euclid(period);
        let mut index = 0;
        while pos >= dash(index) {
            pos -= dash(index);
            index = (index + 1) % n;
        }
        let mut left = dash(index) - pos;
        let mut cur: Vec<Pt> = if index % 2 == 0 { vec![pts[0]] } else { Vec::new() };
        for pair in pts.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
            let mut done = 0.0;
            while len - done > left {
                done += left;
                let k = done / len;
                let p = (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
                if index % 2 == 0 {
                    cur.push(p);
                    out.push(Contour { pts: std::mem::take(&mut cur), closed: false });
                } else {
                    cur = vec![p];
                }
                index = (index + 1) % n;
                left = dash(index);
            }
            left -= len - done;
            if index % 2 == 0 {
                cur.push(b);
            }
        }
        if cur.len() > 1 {
            out.push(Contour { pts: cur, closed: false });
        }
    }
    out
}

/// The shapes of a stroke along `contours`, in path space. Each shape is
/// closed; together they cover the stroke.
fn stroke_shapes(contours: &[Contour], style: &StrokeStyle, tol: f32) -> Vec<Vec<Pt>> {
    let hw = style.width / 2.0;
    let mut out: Vec<Vec<Pt>> = Vec::new();
    if hw <= 0.0 || hw.is_nan() {
        return out;
    }
    // a circle as a shape (round joins and caps)
    let sides = ((std::f32::consts::PI / (1.0 - (tol / hw).min(0.5)).acos()).ceil() as usize).clamp(8, 64);
    let circle = |c: Pt, out: &mut Vec<Vec<Pt>>| {
        out.push(
            (0..sides)
                .map(|i| {
                    let a = i as f32 / sides as f32 * std::f32::consts::TAU;
                    (c.0 + hw * a.cos(), c.1 + hw * a.sin())
                })
                .collect(),
        );
    };
    for c in contours {
        let mut pts: Vec<Pt> = Vec::with_capacity(c.pts.len());
        for p in &c.pts {
            if pts.last().is_none_or(|l| (l.0 - p.0).abs() + (l.1 - p.1).abs() > 1e-6) {
                pts.push(*p);
            }
        }
        let mut closed = c.closed;
        if closed && pts.len() > 2 && pts[0] == pts[pts.len() - 1] {
            pts.pop();
        }
        if pts.len() < 2 {
            // a dot: round and square caps still show
            if let Some(p) = pts.first() {
                match style.cap {
                    LineCap::Round => circle(*p, &mut out),
                    LineCap::Square => out.push(vec![(p.0 - hw, p.1 - hw), (p.0 + hw, p.1 - hw), (p.0 + hw, p.1 + hw), (p.0 - hw, p.1 + hw)]),
                    LineCap::Butt => {}
                }
            }
            continue;
        }
        if pts.len() == 2 {
            closed = false;
        }
        let count = if closed { pts.len() } else { pts.len() - 1 };
        // direction (unit) and left normal (length hw) of each line
        let dir = |i: usize| {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
            ((b.0 - a.0) / len, (b.1 - a.1) / len)
        };
        for i in 0..count {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let d = dir(i);
            let n = (-d.1 * hw, d.0 * hw);
            out.push(vec![(a.0 + n.0, a.1 + n.1), (b.0 + n.0, b.1 + n.1), (b.0 - n.0, b.1 - n.1), (a.0 - n.0, a.1 - n.1)]);
        }
        // joins
        let joins = if closed { 0..pts.len() } else { 1..pts.len() - 1 };
        for i in joins {
            let v = pts[i];
            let (d1, d2) = (dir((i + pts.len() - 1) % pts.len()), dir(i));
            let (n1, n2) = ((-d1.1 * hw, d1.0 * hw), (-d2.1 * hw, d2.0 * hw));
            let cross = d1.0 * d2.1 - d1.1 * d2.0;
            if cross.abs() < 1e-6 && d1.0 * d2.0 + d1.1 * d2.1 > 0.0 {
                continue; // straight on
            }
            if style.join == LineJoin::Round {
                circle(v, &mut out);
                continue;
            }
            // the outer side of the turn
            let s = if cross > 0.0 { -1.0 } else { 1.0 };
            let (a, b) = ((v.0 + s * n1.0, v.1 + s * n1.1), (v.0 + s * n2.0, v.1 + s * n2.1));
            let cos = d1.0 * d2.0 + d1.1 * d2.1; // also the angle between the normals
            let half = ((1.0 + cos) / 2.0).max(0.0).sqrt();
            if style.join == LineJoin::Miter && half > 1e-4 && 1.0 / half <= style.miter_limit {
                let k = s / (1.0 + cos);
                out.push(vec![v, a, (v.0 + (n1.0 + n2.0) * k, v.1 + (n1.1 + n2.1) * k), b]);
            } else {
                out.push(vec![v, a, b]);
            }
        }
        if !closed {
            for (p, d) in [(pts[0], dir(0)), (pts[pts.len() - 1], { let d = dir(pts.len() - 2); (-d.0, -d.1) })] {
                match style.cap {
                    LineCap::Butt => {}
                    LineCap::Round => circle(p, &mut out),
                    LineCap::Square => {
                        let n = (-d.1 * hw, d.0 * hw);
                        let e = (p.0 - d.0 * hw, p.1 - d.1 * hw);
                        out.push(vec![(p.0 + n.0, p.1 + n.1), (p.0 - n.0, p.1 - n.1), (e.0 - n.0, e.1 - n.1), (e.0 + n.0, e.1 + n.1)]);
                    }
                }
            }
        }
    }
    out
}

/// How much of each pixel the non-zero fill of `path` covers (0 to 1, row
/// by row). `device` maps path space to the pixels.
pub(crate) fn path_coverage(width: u32, height: u32, path: &Path2D, device: &Transform) -> Vec<f32> {
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0.0; w * h];
    let scale = (device[0] * device[3] - device[1] * device[2]).abs().sqrt();
    if !(scale > 0.0 && scale.is_finite()) {
        return out;
    }
    let mut cover = Coverage::new(w, h);
    for c in &flatten(&path.0.borrow(), 0.1 / scale) {
        let pts: Vec<Pt> = c.pts.iter().map(|p| map_point(device, p.0, p.1)).collect();
        cover.polygon(&pts);
    }
    for (y, row) in out.chunks_mut(w).enumerate() {
        let mut sum = 0.0f32;
        for (x, v) in row.iter_mut().enumerate() {
            sum += cover.acc[y * (w + 2) + x];
            *v = sum.abs().min(1.0);
        }
    }
    out
}

/// Draw one path into a new transparent surface: fill, then stroke.
/// `device` maps path space to the pixels of the surface.
pub(crate) fn rasterize_path(
    width: u32,
    height: u32,
    path: &Path2D,
    device: &Transform,
    fill: Option<&(Paint, FillRule)>,
    stroke: Option<&(Paint, StrokeStyle)>,
) -> Surface {
    let mut target = Surface::new(width, height);
    // a tenth of a pixel, in path units
    let scale = (device[0] * device[3] - device[1] * device[2]).abs().sqrt();
    if !(scale > 0.0 && scale.is_finite()) {
        return target;
    }
    let contours = flatten(&path.0.borrow(), 0.1 / scale);
    let to_device = |pts: &[Pt]| pts.iter().map(|p| map_point(device, p.0, p.1)).collect::<Vec<Pt>>();
    if let Some((paint, rule)) = fill {
        let mut cover = Coverage::new(width as usize, height as usize);
        for c in &contours {
            cover.polygon(&to_device(&c.pts));
        }
        cover.blend(&mut target, *rule, &Shader::new(paint, device));
    }
    if let Some((paint, style)) = stroke {
        let mut cover = Coverage::new(width as usize, height as usize);
        for shape in stroke_shapes(&dashed(contours, style), style, 0.1 / scale) {
            let mut pts = to_device(&shape);
            // all shapes turn the same way, so they add up and never cancel
            let area: f32 = (0..pts.len()).map(|i| pts[i].0 * pts[(i + 1) % pts.len()].1 - pts[(i + 1) % pts.len()].0 * pts[i].1).sum();
            if area < 0.0 {
                pts.reverse();
            }
            cover.polygon(&pts);
        }
        cover.blend(&mut target, FillRule::NonZero, &Shader::new(paint, device));
    }
    target
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::IDENTITY;
    use std::sync::Arc;

    fn square() -> Path2D {
        build_path(&[PathVerb::MoveTo(2.0, 2.0), PathVerb::LineTo(8.0, 2.0), PathVerb::LineTo(8.0, 8.0), PathVerb::LineTo(2.0, 8.0), PathVerb::Close])
    }

    #[test]
    fn fills_whole_and_half_pixels() {
        let s = rasterize_path(10, 10, &square(), &IDENTITY, Some(&(Paint::Solid(0xFFFF_0000), FillRule::NonZero)), None);
        assert_eq!(s.pixel(5, 5), 0xFFFF_0000);
        assert_eq!(s.pixel(1, 5), 0);
        assert_eq!(s.pixel(8, 5), 0);
        // moved by half a pixel: the sides cover half
        let s = rasterize_path(10, 10, &square(), &[1.0, 0.0, 0.0, 1.0, 0.5, 0.0], Some(&(Paint::Solid(0xFFFF_FFFF), FillRule::NonZero)), None);
        assert_eq!(s.pixel(2, 5) >> 24, 128);
        assert_eq!(s.pixel(8, 5) >> 24, 128);
    }

    #[test]
    fn even_odd_leaves_a_hole() {
        let path = build_path(&[
            PathVerb::MoveTo(0.0, 0.0),
            PathVerb::LineTo(10.0, 0.0),
            PathVerb::LineTo(10.0, 10.0),
            PathVerb::LineTo(0.0, 10.0),
            PathVerb::Close,
            PathVerb::MoveTo(3.0, 3.0),
            PathVerb::LineTo(7.0, 3.0),
            PathVerb::LineTo(7.0, 7.0),
            PathVerb::LineTo(3.0, 7.0),
            PathVerb::Close,
        ]);
        let white = Paint::Solid(0xFFFF_FFFF);
        let s = rasterize_path(10, 10, &path, &IDENTITY, Some(&(white.clone(), FillRule::EvenOdd)), None);
        assert_eq!((s.pixel(1, 1) >> 24, s.pixel(5, 5) >> 24), (255, 0));
        let s = rasterize_path(10, 10, &path, &IDENTITY, Some(&(white, FillRule::NonZero)), None);
        assert_eq!(s.pixel(5, 5) >> 24, 255);
    }

    #[test]
    fn strokes_with_joins_caps_and_dashes() {
        let style = |cap, join, dash: &[f32]| StrokeStyle { width: 2.0, cap, join, miter_limit: 4.0, dash: Arc::from(dash), dash_offset: 0.0 };
        let white = Paint::Solid(0xFFFF_FFFF);
        let alpha = |s: &Surface, x, y| s.pixel(x, y) >> 24;
        // a closed square: the line is 2 wide around the path, the middle is empty
        let s = rasterize_path(10, 10, &square(), &IDENTITY, None, Some(&(white.clone(), style(LineCap::Butt, LineJoin::Miter, &[]))));
        assert_eq!((alpha(&s, 1, 5), alpha(&s, 2, 5), alpha(&s, 5, 5)), (255, 255, 0));
        assert_eq!(alpha(&s, 1, 1), 255, "the miter fills the corner");
        let s = rasterize_path(10, 10, &square(), &IDENTITY, None, Some(&(white.clone(), style(LineCap::Butt, LineJoin::Bevel, &[]))));
        assert!(alpha(&s, 1, 1) < 200, "the bevel cuts the corner");
        // a line with caps
        let line = build_path(&[PathVerb::MoveTo(3.0, 5.0), PathVerb::LineTo(7.0, 5.0)]);
        let s = rasterize_path(10, 10, &line, &IDENTITY, None, Some(&(white.clone(), style(LineCap::Butt, LineJoin::Miter, &[]))));
        assert_eq!((alpha(&s, 2, 5), alpha(&s, 3, 5), alpha(&s, 6, 5), alpha(&s, 7, 5)), (0, 255, 255, 0));
        let s = rasterize_path(10, 10, &line, &IDENTITY, None, Some(&(white.clone(), style(LineCap::Square, LineJoin::Miter, &[]))));
        assert_eq!((alpha(&s, 1, 5), alpha(&s, 2, 5), alpha(&s, 7, 5), alpha(&s, 8, 5)), (0, 255, 255, 0));
        // dashes: 2 on, 2 off
        let long = build_path(&[PathVerb::MoveTo(0.0, 5.0), PathVerb::LineTo(10.0, 5.0)]);
        let s = rasterize_path(10, 10, &long, &IDENTITY, None, Some(&(white, style(LineCap::Butt, LineJoin::Miter, &[2.0, 2.0]))));
        let row: Vec<u32> = (0..10).map(|x| alpha(&s, x, 5)).collect();
        assert_eq!(row, [255, 255, 0, 0, 255, 255, 0, 0, 255, 255]);
    }

    #[test]
    fn gradients() {
        let stops: Arc<[(f32, u32)]> = Arc::from([(0.0, 0xFF00_0000), (1.0, 0xFFFF_FFFF)].as_slice());
        let paint = Paint::Linear { x1: 0.0, y1: 0.0, x2: 10.0, y2: 0.0, stops: stops.clone(), spread: Spread::Pad, transform: IDENTITY };
        let whole = build_path(&[PathVerb::MoveTo(0.0, 0.0), PathVerb::LineTo(10.0, 0.0), PathVerb::LineTo(10.0, 10.0), PathVerb::LineTo(0.0, 10.0), PathVerb::Close]);
        let s = rasterize_path(10, 10, &whole, &IDENTITY, Some(&(paint, FillRule::NonZero)), None);
        let (dark, light) = (s.pixel(0, 5) & 0xFF, s.pixel(9, 5) & 0xFF);
        assert!(dark < 20 && light > 235, "{dark} {light}");
        let paint = Paint::Radial { cx: 5.0, cy: 5.0, r: 5.0, fx: 5.0, fy: 5.0, stops, spread: Spread::Pad, transform: IDENTITY };
        let s = rasterize_path(10, 10, &whole, &IDENTITY, Some(&(paint, FillRule::NonZero)), None);
        assert!(s.pixel(5, 5) & 0xFF < 40 && s.pixel(0, 5) & 0xFF > 220);
    }
}
