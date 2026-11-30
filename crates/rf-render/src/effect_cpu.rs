//! The effects on pixels, in plain Rust. This file is the definition: the
//! CPU renderer calls these functions and the GPU shaders do the same steps,
//! so the two pictures can be compared.
//!
//! Pixels are premultiplied 0xAARRGGBB. Every step works in floats and rounds
//! to 8 bits per channel at its end, like a pass into an 8 bit texture.
//!
//! # The steps
//!
//! **Colour matrix** ([`color_matrix`]): divide the colour by the alpha,
//! apply the matrix, cut to 0..1, multiply by the new alpha.
//!
//! **Blur** ([`blur`]) with standard deviation `sigma` in pixels:
//! 1. `k` = [`blur_levels`]: the smallest `k` with `sigma / 2^k <= 4`. With
//!    `k = 0` the picture gets step 3 alone, at its own size.
//! 2. Halve the picture `k` times ([`halve`]). Each new texel is the
//!    weighted sum of 4 x 4 texels around its 2 x 2 block, with the weights
//!    1 3 3 1 (divided by 8) across and down. A halved picture keeps
//!    [`BLUR_MARGIN`] texels more on each side, so it holds all its texels
//!    that the blocks at its edge reach. With [`Edge::Clamp`] the margin
//!    repeats the texels at the edge, so the last column of pixels does not
//!    count as an endless band (a bright line at the edge of a glass would
//!    shine into it).
//! 3. A Gaussian with `sigma'` = [`small_sigma`] across, then down
//!    ([`gaussian`]): taps at whole texels from `-r` to `r`,
//!    `r = ceil(3 sigma')`, weights `exp(-i^2 / (2 sigma'^2))` divided by
//!    their sum. The halving and step 4 blur too: `sigma'` is smaller by
//!    that, so the three together have the variance `sigma^2`.
//! 4. Read the small picture back at the full size with a cubic B-spline
//!    over 4 x 4 texels ([`enlarge`]).
//!
//! The weights 1 3 3 1 and the B-spline are smooth: a picture that moves
//! under the blur by part of a pixel, or a blur that moves by a pixel over
//! the picture, gives the same blurred picture moved, with no flicker and
//! no edges between the texels.
//!
//! A pixel outside the picture counts as transparent ([`Edge::Transparent`],
//! CSS `filter`) or as the nearest pixel inside ([`Edge::Clamp`],
//! `backdrop-filter`). In a halved picture, "inside" means the texels it
//! keeps, with its margin.
//!
//! The GPU reads a texture with bilinear filtering where the weights of two
//! neighbour texels allow it: a pair of taps of the Gaussian is one read,
//! the halving is four reads and step 4 is four reads. That gives the same
//! sums as here, up to the precision of the filtering (8 bits for the
//! place between the two texels).
//!
//! **Drop shadow** ([`drop_shadow`]): the alpha of the picture times the
//! shadow colour, blurred, moved by whole pixels, with the picture over it.
//!
//! **Blend** ([`blend`]): the W3C formulas for the separable modes.

use crate::effect::{BlendMode, ColorMatrix, FilterOp};

/// A picture: `width * height` premultiplied 0xAARRGGBB pixels, row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u32>,
}

/// What a pixel outside the picture counts as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Transparent,
    Clamp,
}

/// A pixel as four floats: b, g, r, a (0 to 255).
pub type Px = [f32; 4];

/// A pixel as four floats.
pub fn unpack(p: u32) -> Px {
    [(p & 0xFF) as f32, ((p >> 8) & 0xFF) as f32, ((p >> 16) & 0xFF) as f32, (p >> 24) as f32]
}

/// Four floats (b, g, r, a, 0 to 255) as a pixel, rounded.
pub fn pack(p: Px) -> u32 {
    let c = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u32;
    c(p[0]) | (c(p[1]) << 8) | (c(p[2]) << 16) | (c(p[3]) << 24)
}

impl Pixels {
    pub fn new(width: u32, height: u32) -> Pixels {
        Pixels { width, height, data: vec![0; width as usize * height as usize] }
    }

    /// The pixel at (x, y), which may be outside.
    fn at(&self, x: i32, y: i32, edge: Edge) -> Px {
        let (w, h) = (self.width as i32, self.height as i32);
        if w == 0 || h == 0 {
            return [0.0; 4];
        }
        let inside = x >= 0 && y >= 0 && x < w && y < h;
        match edge {
            Edge::Transparent if !inside => [0.0; 4],
            _ => unpack(self.data[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize]),
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> u32 {
        self.data[(y * self.width + x) as usize]
    }
}

/// The largest standard deviation (pixels) of a blur. A larger one counts
/// as this: it is wider than the largest surface, where every blur gives
/// one flat color, and the tap counts stay inside `i32`.
pub const MAX_BLUR: f32 = 32768.0;

/// `sigma` inside the limit (NaN is no blur).
fn limit(sigma: f32) -> f32 {
    if sigma.is_nan() { 0.0 } else { sigma.min(MAX_BLUR) }
}

/// How often a blur with `sigma` (pixels) halves the picture first.
pub fn blur_levels(sigma: f32) -> u32 {
    let sigma = limit(sigma);
    let mut k = 0;
    while sigma / (1u32 << k) as f32 > 4.0 && k < 12 {
        k += 1;
    }
    k
}

/// A blur with less than this standard deviation (pixels) changes nothing.
pub const MIN_BLUR: f32 = 0.05;

/// How many pixels past the picture a blur with `sigma` can change: the
/// taps of the Gaussian, and with halving the texels the halving and the
/// B-spline reach (3.5 texels), in full size pixels.
pub fn blur_reach(sigma: f32) -> u32 {
    let sigma = limit(sigma);
    if sigma < MIN_BLUR {
        return 0;
    }
    let k = blur_levels(sigma);
    let r = (3.0 * small_sigma(sigma, k)).ceil() as u32;
    if k == 0 { r + 1 } else { (2 * r + 7) << (k - 1) }
}

/// Texels a halved picture keeps past its own on each side (see the module
/// text). Two hold every texel the 1 3 3 1 weights of its edge blocks
/// reach.
pub const BLUR_MARGIN: u32 = 2;

/// The standard deviation (texels of the small picture) of the Gaussian of
/// a blur with `sigma` (pixels) after `levels` halvings. The halvings add
/// the variance `(4^k - 1) / 4` and the B-spline `4^k / 3` (pixels
/// squared): the Gaussian adds the rest.
pub fn small_sigma(sigma: f32, levels: u32) -> f32 {
    let sigma = limit(sigma);
    if levels == 0 {
        return sigma;
    }
    let n2 = (1u64 << (2 * levels)) as f32;
    ((sigma * sigma - (n2 - 1.0) / 4.0 - n2 / 3.0) / n2).max(0.0).sqrt()
}

/// How many device pixels past its input a filter can draw. `scale` is
/// device pixels per logical pixel (filter lengths are logical).
pub fn filter_reach(ops: &[FilterOp], scale: f32) -> u32 {
    ops.iter()
        .map(|op| match *op {
            FilterOp::Blur(sigma) => blur_reach(sigma * scale),
            FilterOp::Color(_) => 0,
            FilterOp::DropShadow { dx, dy, blur, .. } => blur_reach(blur * scale).saturating_add(shadow_offset(dx, dy, scale).map(i32::unsigned_abs).into_iter().max().unwrap_or(0)),
        })
        .fold(0, u32::saturating_add)
}

/// The most halvings any blur of the filter does. A layer's picture starts
/// at a device pixel that is a multiple of `2^this`, so the 2 x 2 blocks sit
/// at the same place however the layer is cut.
pub fn filter_levels(ops: &[FilterOp], scale: f32) -> u32 {
    ops.iter()
        .map(|op| match *op {
            FilterOp::Blur(sigma) => blur_levels(sigma * scale),
            FilterOp::DropShadow { blur, .. } => blur_levels(blur * scale),
            FilterOp::Color(_) => 0,
        })
        .max()
        .unwrap_or(0)
}

/// The most pixels a layer's picture has across and down.
const MAX_PICTURE: i32 = 8192;

/// A pixel edge this close to a whole number counts as on it.
const SNAP: f32 = 0.01;

/// The whole pixels a layer's picture covers: x0, y0, x1, y1, or `None`
/// when nothing of it can show.
///
/// - `bounds`: the layer's bounds in the picture's pixels. They are grown
///   to whole pixels, then by the filter's reach (`filter_reach`).
/// - `cut`: the clip in the same pixels (`None`: do not cut). The picture
///   is cut to the clip grown to whole pixels and by the reach, so what
///   shows inside the clip is the same as without the cut.
/// - Then the top left corner moves up and left to a multiple of
///   `2^filter_levels`: a blur halves the same 2 x 2 blocks however the
///   layer was cut.
/// - A picture is at most 8192 pixels wide and high.
pub fn layer_rect(bounds: [f32; 4], ops: &[FilterOp], scale: f32, cut: Option<[f32; 4]>) -> Option<[i32; 4]> {
    layer_rect_with(bounds, filter_reach(ops, scale) as i32, 1 << filter_levels(ops, scale), cut)
}

/// [`layer_rect`] for a renderer that draws the picture once: it covers
/// only what can show. With a cut, the picture holds the part of the
/// bounds whose filter reaches into the cut (the input), and the part of
/// the bounds grown by the reach that is inside the cut (the output), plus
/// two of the blur's blocks (an enlarged blur reads one small pixel past).
/// Outside the bounds nothing is drawn, so a smaller picture gives the
/// same pixels inside the cut. A wide blur near a small window is then a
/// small picture, not one of 8192 x 8192 pixels.
pub fn layer_rect_shown(bounds: [f32; 4], ops: &[FilterOp], scale: f32, cut: Option<[f32; 4]>) -> Option<[i32; 4]> {
    let (reach, block) = (filter_reach(ops, scale).min(1 << 24) as i32, 1i32 << filter_levels(ops, scale));
    let Some(cut) = cut else { return layer_rect_with(bounds, reach, block, None) };
    if !bounds.iter().chain(&cut).all(|v| v.is_finite() && v.abs() < 1.0e9) {
        return None;
    }
    let whole = |r: [f32; 4], m: i32| [(r[0] + SNAP).floor() as i32 - m, (r[1] + SNAP).floor() as i32 - m, (r[2] - SNAP).ceil() as i32 + m, (r[3] - SNAP).ceil() as i32 + m];
    let meet = |a: [i32; 4], b: [i32; 4]| Some([a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]).filter(|r| r[0] < r[2] && r[1] < r[3]);
    let input = meet(whole(bounds, 0), whole(cut, reach))?;
    let output = meet(whole(bounds, reach), whole(cut, 2 * block))?;
    let mut r = [input[0].min(output[0]), input[1].min(output[1]), input[2].max(output[2]), input[3].max(output[3])];
    // at most 8192 pixels: around what shows (the input far from it counts least)
    for (a, b) in [(0, 2), (1, 3)] {
        if r[b] - r[a] > MAX_PICTURE {
            let middle = (output[a] + output[b]) / 2;
            r[a] = (middle - MAX_PICTURE / 2).clamp(r[a], r[b] - MAX_PICTURE);
            r[b] = r[a] + MAX_PICTURE - block;
        }
    }
    layer_rect_with([r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32], 0, block, None)
}

/// [`layer_rect`] with the room around the bounds (`reach`, at least the
/// filter's reach) and the grid the top left corner sits on (`block`, a
/// multiple of `2^filter_levels`) given. More room or a coarser grid does
/// not change the picture: the room is transparent and the 2 x 2 blocks
/// stay where they are. A renderer that keeps a layer's picture uses that
/// to get the same rectangle for filters of different reach.
pub fn layer_rect_with(bounds: [f32; 4], reach: i32, block: i32, cut: Option<[f32; 4]>) -> Option<[i32; 4]> {
    let whole = |r: [f32; 4]| [(r[0] + SNAP).floor() as i32 - reach, (r[1] + SNAP).floor() as i32 - reach, (r[2] - SNAP).ceil() as i32 + reach, (r[3] - SNAP).ceil() as i32 + reach];
    if !bounds.iter().all(|v| v.is_finite() && v.abs() < 1.0e9) {
        return None;
    }
    let mut r = whole(bounds);
    if let Some(cut) = cut {
        let c = whole(cut);
        r = [r[0].max(c[0]), r[1].max(c[1]), r[2].min(c[2]), r[3].min(c[3])];
    }
    if r[0] >= r[2] || r[1] >= r[3] {
        return None;
    }
    (r[0], r[1]) = (r[0] - r[0].rem_euclid(block), r[1] - r[1].rem_euclid(block));
    Some([r[0], r[1], r[2].min(r[0] + MAX_PICTURE), r[3].min(r[1] + MAX_PICTURE)])
}

/// The whole pixels a backdrop filter reads and writes: the box (`device`,
/// x0, y0, x1, y1 in device pixels) cut to `clip`, grown to whole pixels.
/// `None` when nothing is left.
pub fn backdrop_rect(device: [f32; 4], clip: [f32; 4]) -> Option<[i32; 4]> {
    let r = [device[0].max(clip[0]), device[1].max(clip[1]), device[2].min(clip[2]), device[3].min(clip[3])];
    if !r.iter().all(|v| v.is_finite()) || r[0] >= r[2] || r[1] >= r[3] {
        return None;
    }
    let r = [(r[0] + SNAP).floor() as i32, (r[1] + SNAP).floor() as i32, (r[2] - SNAP).ceil() as i32, (r[3] - SNAP).ceil() as i32];
    (r[0] < r[2] && r[1] < r[3]).then_some(r)
}

/// The offset of a drop shadow in whole device pixels.
pub fn shadow_offset(dx: f32, dy: f32, scale: f32) -> [i32; 2] {
    [(dx * scale).round() as i32, (dy * scale).round() as i32]
}

/// The weights of the halving: the texels `2x - 1` to `2x + 2` across (and
/// down) for the new texel `x`.
const HALVE: [(i64, f32); 4] = [(-1, 0.125), (0, 0.375), (1, 0.375), (2, 0.125)];

/// The texel a tap at `i` reads in a row (or column) of `n` texels: `None`
/// is a transparent one.
fn tap(i: i64, n: usize, edge: Edge) -> Option<usize> {
    if (0..n as i64).contains(&i) {
        Some(i as usize)
    } else if edge == Edge::Clamp && n > 0 {
        Some(i.clamp(0, n as i64 - 1) as usize)
    } else {
        None
    }
}

/// A filter along one direction: `k` taps (texel, weight) for each texel of
/// the result. `at(o, j)` is the place and weight of tap `j` of texel `o`.
/// A transparent tap reads texel 0 with the weight 0.
fn taps(len: usize, from: usize, k: usize, edge: Edge, at: impl Fn(usize, usize) -> (i64, f32)) -> Vec<(usize, f32)> {
    let mut out = Vec::with_capacity(len * k);
    for o in 0..len {
        for j in 0..k {
            let (i, w) = at(o, j);
            out.push(tap(i, from, edge).map_or((0, 0.0), |t| (t, w)));
        }
    }
    out
}

/// The filter `taps` (`k` for each new texel) across every row of `src`
/// (`width` texels wide). The sums are made tap after tap, in order.
fn across(src: &[Px], width: usize, taps: &[(usize, f32)], k: usize) -> Vec<Px> {
    let len = taps.len() / k;
    let mut out = Vec::with_capacity(len * src.len() / width.max(1));
    for row in src.chunks_exact(width) {
        for t in taps.chunks_exact(k) {
            let mut sum = [0.0; 4];
            for &(i, w) in t {
                let v = row[i];
                sum = std::array::from_fn(|c| sum[c] + v[c] * w);
            }
            out.push(sum);
        }
    }
    out
}

/// The filter `taps` (`k` for each new row) down every column of `src`.
fn down(src: &[Px], width: usize, taps: &[(usize, f32)], k: usize) -> Vec<Px> {
    let mut out = vec![[0.0; 4]; taps.len() / k * width];
    for (dst, t) in out.chunks_exact_mut(width.max(1)).zip(taps.chunks_exact(k)) {
        for &(i, w) in t {
            for (d, v) in dst.iter_mut().zip(&src[i * width..(i + 1) * width]) {
                *d = std::array::from_fn(|c| d[c] + v[c] * w);
            }
        }
    }
    out
}

fn floats(p: &Pixels) -> Vec<Px> {
    p.data.iter().map(|&v| unpack(v)).collect()
}

fn packed(width: u32, height: u32, data: &[Px]) -> Pixels {
    Pixels { width, height, data: data.iter().map(|&v| pack(v)).collect() }
}

/// Half the size (rounded up), with [`BLUR_MARGIN`] texels more on each
/// side. `p` has `margin` texels past its own picture on each side. Each
/// new texel `x` is the sum of the texels `2x - 1` to `2x + 2` of `p`,
/// across and then down, with the weights 1 3 3 1 (divided by 8). With
/// [`Edge::Clamp`] a texel of the margin is the nearest texel of the
/// picture: one column of pixels at the edge does not fill the margin.
pub fn halve(p: &Pixels, margin: u32, edge: Edge) -> Pixels {
    let (w, h) = ((p.width - 2 * margin).div_ceil(2), (p.height - 2 * margin).div_ceil(2));
    let (out_w, out_h) = (w + 2 * BLUR_MARGIN, h + 2 * BLUR_MARGIN);
    // the new texel `o` (with the margin) is the block at 2 (o - BLUR_MARGIN) + margin
    let m = BLUR_MARGIN as i64;
    let place = |len: u32| {
        move |o: usize, j: usize| {
            let x = o as i64 - m;
            let x = if edge == Edge::Clamp { x.clamp(0, len as i64 - 1) } else { x };
            (2 * x + margin as i64 + HALVE[j].0, HALVE[j].1)
        }
    };
    let half = across(&floats(p), p.width as usize, &taps(out_w as usize, p.width as usize, 4, edge, place(w)), 4);
    packed(out_w, out_h, &down(&half, out_w as usize, &taps(out_h as usize, p.height as usize, 4, edge, place(h)), 4))
}

/// The weights of the Gaussian for the taps 0 to `r` (the same on both sides).
pub fn gaussian_weights(sigma: f32) -> Vec<f32> {
    let sigma = limit(sigma);
    let r = (3.0 * sigma).ceil() as i32;
    // (the square as a float: `i * i` does not fit an i32 for a wide blur)
    let w: Vec<f32> = (0..=r).map(|i| (-(i as f32 * i as f32) / (2.0 * sigma * sigma)).exp()).collect();
    let sum: f32 = w[0] + 2.0 * w[1..].iter().sum::<f32>();
    w.into_iter().map(|v| v / sum).collect()
}

/// A Gaussian blur at the picture's own size: across, then down. Each
/// pass sums its taps from `-r` to `r` and rounds.
pub fn gaussian(p: &Pixels, sigma: f32, edge: Edge) -> Pixels {
    let weights = gaussian_weights(sigma);
    let r = weights.len() as i64 - 1;
    let k = 2 * r as usize + 1;
    let (w, h) = (p.width as usize, p.height as usize);
    let place = |o: usize, j: usize| (o as i64 + j as i64 - r, weights[(j as i64 - r).unsigned_abs() as usize]);
    let first = packed(p.width, p.height, &across(&floats(p), w, &taps(w, w, k, edge, place), k));
    packed(p.width, p.height, &down(&floats(&first), w, &taps(h, h, k, edge, place), k))
}

/// Read `small` (the picture halved `levels` times, with its margin) back
/// at `width x height` with a cubic B-spline: down, then across.
pub fn enlarge(small: &Pixels, levels: u32, width: u32, height: u32, edge: Edge) -> Pixels {
    let f = 1.0 / (1u32 << levels) as f32;
    // the 4 texels and weights for the pixel `o`
    let place = |o: usize, j: usize| {
        let u = (o as f32 + 0.5) * f - 0.5 + BLUR_MARGIN as f32;
        let base = u.floor();
        (base as i64 - 1 + j as i64, bspline_weights(u - base)[j])
    };
    let (sw, sh) = (small.width as usize, small.height as usize);
    let tall = down(&floats(small), sw, &taps(height as usize, sh, 4, edge, place), 4);
    packed(width, height, &across(&tall, sw, &taps(width as usize, sw, 4, edge, place), 4))
}

/// The weights of the cubic B-spline for the texels `i - 1` to `i + 2`
/// when the place is `t` (0 to 1) past texel `i`.
pub fn bspline_weights(t: f32) -> [f32; 4] {
    let s = 1.0 - t;
    let (w0, w1, w3) = (s * s * s / 6.0, (4.0 + t * t * (3.0 * t - 6.0)) / 6.0, t * t * t / 6.0);
    [w0, w1, 1.0 - w0 - w1 - w3, w3]
}

/// The picture at (x, y), where whole numbers are pixel centers.
pub fn bilinear(p: &Pixels, x: f32, y: f32, edge: Edge) -> [f32; 4] {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (x0, y0) = (x0 as i32, y0 as i32);
    let (a, b, c, d) = (p.at(x0, y0, edge), p.at(x0 + 1, y0, edge), p.at(x0, y0 + 1, edge), p.at(x0 + 1, y0 + 1, edge));
    std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
}

/// A Gaussian blur with standard deviation `sigma` in pixels (see the
/// module text). The result has the size of `p`.
pub fn blur(p: &Pixels, sigma: f32, edge: Edge) -> Pixels {
    let sigma = limit(sigma);
    if sigma < MIN_BLUR || p.data.is_empty() {
        return p.clone();
    }
    let levels = blur_levels(sigma);
    if levels == 0 {
        return gaussian(p, sigma, edge);
    }
    let mut small = halve(p, 0, edge);
    for _ in 1..levels {
        small = halve(&small, BLUR_MARGIN, edge);
    }
    let small = gaussian(&small, small_sigma(sigma, levels), edge);
    enlarge(&small, levels, p.width, p.height, edge)
}

/// The colour matrix on one premultiplied pixel.
pub fn color_matrix_pixel(m: &ColorMatrix, p: u32) -> u32 {
    let [b, g, r, a] = unpack(p);
    let straight = if a > 0.0 { [(r / a).min(1.0), (g / a).min(1.0), (b / a).min(1.0), a / 255.0] } else { [0.0; 4] };
    let [r, g, b, a] = m.apply(straight);
    pack([b * a * 255.0, g * a * 255.0, r * a * 255.0, a * 255.0])
}

/// The colour matrix on every pixel.
pub fn color_matrix(p: &mut Pixels, m: &ColorMatrix) {
    for px in &mut p.data {
        *px = color_matrix_pixel(m, *px);
    }
}

/// The matrix that turns a picture into its shadow: the picture's alpha
/// times `color` (straight alpha 0xAARRGGBB).
pub fn shadow_matrix(color: u32) -> ColorMatrix {
    let ch = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
    let mut m = [0.0; 20];
    (m[4], m[9], m[14], m[18]) = (ch(16), ch(8), ch(0), ch(24));
    ColorMatrix(m)
}

/// Premultiplied `src` over `dst`.
pub fn over(src: u32, dst: u32) -> u32 {
    let (s, d) = (unpack(src), unpack(dst));
    let k = 1.0 - s[3] / 255.0;
    pack(std::array::from_fn(|i| s[i] + d[i] * k))
}

/// CSS `drop-shadow()`: `sigma` in pixels, `offset` in whole pixels.
pub fn drop_shadow(p: &Pixels, offset: [i32; 2], sigma: f32, color: u32, edge: Edge) -> Pixels {
    let mut shadow = p.clone();
    color_matrix(&mut shadow, &shadow_matrix(color));
    let shadow = blur(&shadow, sigma, edge);
    let mut out = Pixels::new(p.width, p.height);
    for y in 0..p.height as i32 {
        for x in 0..p.width as i32 {
            let under = pack(shadow.at(x - offset[0], y - offset[1], Edge::Transparent));
            let i = (y * p.width as i32 + x) as usize;
            out.data[i] = over(p.data[i], under);
        }
    }
    out
}

/// The whole filter on `p`. `scale`: pixels of `p` per logical pixel.
pub fn apply_filter(p: &Pixels, ops: &[FilterOp], scale: f32, edge: Edge) -> Pixels {
    let mut out = p.clone();
    for op in ops {
        match *op {
            FilterOp::Blur(sigma) => out = blur(&out, sigma * scale, edge),
            FilterOp::Color(m) => color_matrix(&mut out, &m),
            FilterOp::DropShadow { dx, dy, blur, color } => out = drop_shadow(&out, shadow_offset(dx, dy, scale), blur * scale, color, edge),
        }
    }
    out
}

/// Multiply every pixel of `p` by the alpha of the same pixel of `mask`.
pub fn multiply_alpha(p: &mut Pixels, mask: &Pixels) {
    for (px, m) in p.data.iter_mut().zip(&mask.data) {
        let k = (m >> 24) as f32 / 255.0;
        *px = pack(unpack(*px).map(|v| v * k));
    }
}

/// The blend function B(cb, cs) of a mode on one channel, 0 to 1 (W3C
/// Compositing and Blending Level 1). `cb` is the colour below.
pub fn blend_channel(mode: BlendMode, cb: f32, cs: f32) -> f32 {
    let screen = |a: f32, b: f32| a + b - a * b;
    let hard_light = |cb: f32, cs: f32| if cs <= 0.5 { cb * 2.0 * cs } else { screen(cb, 2.0 * cs - 1.0) };
    match mode {
        BlendMode::Normal => cs,
        BlendMode::Multiply => cb * cs,
        BlendMode::Screen => screen(cb, cs),
        BlendMode::Overlay => hard_light(cs, cb),
        BlendMode::Darken => cb.min(cs),
        BlendMode::Lighten => cb.max(cs),
        BlendMode::ColorDodge => {
            if cb <= 0.0 {
                0.0
            } else if cs >= 1.0 {
                1.0
            } else {
                (cb / (1.0 - cs)).min(1.0)
            }
        }
        BlendMode::ColorBurn => {
            if cb >= 1.0 {
                1.0
            } else if cs <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - cb) / cs).min(1.0)
            }
        }
        BlendMode::HardLight => hard_light(cb, cs),
        BlendMode::SoftLight => {
            if cs <= 0.5 {
                cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
            } else {
                let d = if cb <= 0.25 { ((16.0 * cb - 12.0) * cb + 4.0) * cb } else { cb.sqrt() };
                cb + (2.0 * cs - 1.0) * (d - cb)
            }
        }
        BlendMode::Difference => (cb - cs).abs(),
        BlendMode::Exclusion => cb + cs - 2.0 * cb * cs,
        // (the other modes mix whole colours: see `blend_color`)
        _ => cs,
    }
}

/// The luminosity of a straight colour r g b (W3C: 0.3, 0.59, 0.11).
fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

/// `c` moved to the luminosity `l`, with the colour cut back into 0..1
/// along the line to its gray.
fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    let c = c.map(|v| v + d);
    let l = lum(c);
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    c.map(|v| {
        let mut v = v;
        if n < 0.0 && l - n > 1e-6 {
            v = l + (v - l) * l / (l - n);
        }
        if x > 1.0 && x - l > 1e-6 {
            v = l + (v - l) * (1.0 - l) / (x - l);
        }
        v
    })
}

fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

/// `c` with the saturation `s`: its largest channel becomes `s`, its
/// smallest 0 and the middle one in proportion.
fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    if x <= n {
        return [0.0; 3];
    }
    c.map(|v| (v - n) * s / (x - n))
}

/// The blend function B(Cb, Cs) of a mode on a straight colour r g b,
/// 0 to 1: the separable modes channel by channel, `hue`, `saturation`,
/// `color` and `luminosity` on the whole colour.
pub fn blend_color(mode: BlendMode, cb: [f32; 3], cs: [f32; 3]) -> [f32; 3] {
    match mode {
        BlendMode::Hue => set_lum(set_sat(cs, sat(cb)), lum(cb)),
        BlendMode::Saturation => set_lum(set_sat(cb, sat(cs)), lum(cb)),
        BlendMode::Color => set_lum(cs, lum(cb)),
        BlendMode::Luminosity => set_lum(cb, lum(cs)),
        _ => std::array::from_fn(|i| blend_channel(mode, cb[i], cs[i])),
    }
}

/// Premultiplied `src` blended onto premultiplied `dst` with `mode`:
/// `co = cs (1 - ab) + cb (1 - as) + as ab B(Cb, Cs)`, `ao = as + ab - as ab`
/// (small letters premultiplied, capitals straight). The operators:
/// `plus-lighter` is `min(s + d, 1)`, `source-in` is `s ab`, `source-out`
/// is `s (1 - ab)`, `xor` is `s (1 - ab) + d (1 - as)`.
pub fn blend(mode: BlendMode, src: u32, dst: u32) -> u32 {
    let (s, d) = (unpack(src).map(|v| v / 255.0), unpack(dst).map(|v| v / 255.0));
    let (sa, da) = (s[3], d[3]);
    let out: [f32; 4] = match mode {
        BlendMode::PlusLighter => std::array::from_fn(|i| (s[i] + d[i]).min(1.0)),
        BlendMode::SourceIn => s.map(|v| v * da),
        BlendMode::SourceOut => s.map(|v| v * (1.0 - da)),
        BlendMode::Xor => std::array::from_fn(|i| s[i] * (1.0 - da) + d[i] * (1.0 - sa)),
        _ => {
            // (pixels are b g r a: the colour functions take r g b)
            let straight = |p: &[f32; 4], a: f32| if a > 0.0 { [(p[2] / a).min(1.0), (p[1] / a).min(1.0), (p[0] / a).min(1.0)] } else { [0.0; 3] };
            let b = blend_color(mode, straight(&d, da), straight(&s, sa));
            let mut out = [0.0; 4];
            for i in 0..3 {
                out[i] = s[i] * (1.0 - da) + d[i] * (1.0 - sa) + sa * da * b[2 - i];
            }
            out[3] = sa + da - sa * da;
            out
        }
    };
    pack(out.map(|v| v * 255.0))
}
