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
//! 1. `k` = [`blur_levels`]: the smallest `k` with `sigma / 2^k <= 4`.
//! 2. Halve the picture `k` times ([`halve`]): each new pixel is the mean
//!    of a 2 x 2 block.
//! 3. A Gaussian with `sigma' = sigma / 2^k` across, then down
//!    ([`gaussian`]): taps at whole pixels from `-r` to `r`,
//!    `r = ceil(3 sigma')`, weights `exp(-i^2 / (2 sigma'^2))` divided by
//!    their sum.
//! 4. Read the small picture back at the full size with bilinear filtering
//!    ([`enlarge`]).
//!
//! A pixel outside the picture counts as transparent ([`Edge::Transparent`],
//! CSS `filter`) or as the nearest pixel inside ([`Edge::Clamp`],
//! `backdrop-filter`).
//!
//! The GPU reads two neighbour taps of the Gaussian at once, with the
//! bilinear filtering of the sampler at the place between them that gives
//! each its weight. That is the same sum, up to the precision of the
//! filtering (8 bits for that place).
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
/// taps of the Gaussian in full size pixels, and one small pixel for the
/// bilinear read.
pub fn blur_reach(sigma: f32) -> u32 {
    let sigma = limit(sigma);
    if sigma < MIN_BLUR {
        return 0;
    }
    let k = blur_levels(sigma);
    ((3.0 * sigma / (1u32 << k) as f32).ceil() as u32 + 1) << k
}

/// How many device pixels past its input a filter can draw. `scale` is
/// device pixels per logical pixel (filter lengths are logical). A filter
/// graph draws nothing outside its region, which the layer's bounds hold:
/// it adds nothing.
pub fn filter_reach(ops: &[FilterOp], scale: f32) -> u32 {
    ops.iter()
        .map(|op| match op {
            FilterOp::Blur(sigma) => blur_reach(sigma * scale),
            FilterOp::Color(_) | FilterOp::Graph(_) => 0,
            FilterOp::DropShadow { dx, dy, blur, .. } => blur_reach(blur * scale).saturating_add(shadow_offset(*dx, *dy, scale).map(i32::unsigned_abs).into_iter().max().unwrap_or(0)),
        })
        .fold(0, u32::saturating_add)
}

/// How many device pixels around a pixel a filter reads: a picture that
/// is cut needs this much of its input around the cut. [`filter_reach`]
/// and what the filter graphs read (`filter_graph::reach`). At most 2^24.
pub fn filter_input_reach(ops: &[FilterOp], scale: f32) -> u32 {
    ops.iter()
        .map(|op| match op {
            FilterOp::Graph(g) => crate::filter_graph::reach(&g.graph, scale),
            other => filter_reach(std::slice::from_ref(other), scale),
        })
        .fold(0, u32::saturating_add)
        .min(1 << 24)
}

/// The most halvings any blur of the filter does. A layer's picture starts
/// at a device pixel that is a multiple of `2^this`, so the 2 x 2 blocks sit
/// at the same place however the layer is cut.
pub fn filter_levels(ops: &[FilterOp], scale: f32) -> u32 {
    ops.iter()
        .map(|op| match op {
            FilterOp::Blur(sigma) => blur_levels(sigma * scale),
            FilterOp::DropShadow { blur, .. } => blur_levels(blur * scale),
            FilterOp::Color(_) => 0,
            FilterOp::Graph(g) => crate::filter_graph::levels(&g.graph, scale),
        })
        .max()
        .unwrap_or(0)
}

/// The most pixels a layer's picture has across and down.
pub const MAX_PICTURE: i32 = 8192;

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
    // (a filter graph reads around a pixel, and draws nothing outside the bounds)
    let around = filter_input_reach(ops, scale) as i32;
    let Some(cut) = cut else { return layer_rect_with(bounds, reach, block, None) };
    if !bounds.iter().chain(&cut).all(|v| v.is_finite() && v.abs() < 1.0e9) {
        return None;
    }
    let whole = |r: [f32; 4], m: i32| [(r[0] + SNAP).floor() as i32 - m, (r[1] + SNAP).floor() as i32 - m, (r[2] - SNAP).ceil() as i32 + m, (r[3] - SNAP).ceil() as i32 + m];
    let meet = |a: [i32; 4], b: [i32; 4]| Some([a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]).filter(|r| r[0] < r[2] && r[1] < r[3]);
    let input = meet(whole(bounds, 0), whole(cut, around))?;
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
    let r = layer_rect_whole(bounds, reach, block, cut)?;
    Some([r[0], r[1], r[2].min(r[0] + MAX_PICTURE), r[3].min(r[1] + MAX_PICTURE)])
}

/// [`layer_rect_with`] without the limit of 8192 pixels: all the pixels
/// the layer covers. A renderer that draws only a part of a large layer
/// starts from this (the corner is the same with and without the limit).
pub fn layer_rect_whole(bounds: [f32; 4], reach: i32, block: i32, cut: Option<[f32; 4]>) -> Option<[i32; 4]> {
    layer_rect_around(bounds, reach, reach, block, cut)
}

/// [`layer_rect_whole`] for a filter that reads `around` pixels around a
/// pixel (`filter_input_reach`, at least `reach`): the cut keeps that
/// much of the picture around it.
pub fn layer_rect_around(bounds: [f32; 4], reach: i32, around: i32, block: i32, cut: Option<[f32; 4]>) -> Option<[i32; 4]> {
    let whole = |r: [f32; 4], reach: i32| [(r[0] + SNAP).floor() as i32 - reach, (r[1] + SNAP).floor() as i32 - reach, (r[2] - SNAP).ceil() as i32 + reach, (r[3] - SNAP).ceil() as i32 + reach];
    if !bounds.iter().all(|v| v.is_finite() && v.abs() < 1.0e9) {
        return None;
    }
    let mut r = whole(bounds, reach);
    if let Some(cut) = cut {
        let c = whole(cut, around.max(reach));
        r = [r[0].max(c[0]), r[1].max(c[1]), r[2].min(c[2]), r[3].min(c[3])];
    }
    if r[0] >= r[2] || r[1] >= r[3] {
        return None;
    }
    (r[0], r[1]) = (r[0] - r[0].rem_euclid(block), r[1] - r[1].rem_euclid(block));
    Some(r)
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

/// Half the size (rounded up): each pixel is the mean of a 2 x 2 block.
pub fn halve(p: &Pixels, edge: Edge) -> Pixels {
    let mut out = Pixels::new(p.width.div_ceil(2), p.height.div_ceil(2));
    for y in 0..out.height as i32 {
        for x in 0..out.width as i32 {
            let mut sum = [0.0; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let v = p.at(2 * x + dx, 2 * y + dy, edge);
                sum = std::array::from_fn(|i| sum[i] + v[i]);
            }
            out.data[(y * out.width as i32 + x) as usize] = pack(sum.map(|v| v * 0.25));
        }
    }
    out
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

/// The taps (texel, weight) of the Gaussian for each of `n` texels in a
/// row (or column), from `-r` to `r`. A transparent tap reads texel 0 with
/// the weight 0, which adds nothing.
fn gaussian_taps(n: usize, weights: &[f32], edge: Edge) -> Vec<(usize, f32)> {
    let r = weights.len() as i64 - 1;
    let mut out = Vec::with_capacity(n * (2 * r as usize + 1));
    for o in 0..n as i64 {
        for i in -r..=r {
            out.push(tap(o + i, n, edge).map_or((0, 0.0), |t| (t, weights[i.unsigned_abs() as usize])));
        }
    }
    out
}

/// One pass of the Gaussian: across (`down` false) or down. Each sum is
/// made tap after tap from `-r` to `r` and rounded.
fn gaussian_pass(p: &Pixels, weights: &[f32], down: bool, edge: Edge) -> Pixels {
    let (w, h) = (p.width as usize, p.height as usize);
    let k = 2 * weights.len() - 1;
    let src: Vec<Px> = p.data.iter().map(|&v| unpack(v)).collect();
    let mut out = Vec::with_capacity(src.len());
    if down {
        let taps = gaussian_taps(h, weights, edge);
        let mut row = vec![[0.0f32; 4]; w];
        for t in taps.chunks_exact(k) {
            row.fill([0.0; 4]);
            for &(i, weight) in t {
                for (d, v) in row.iter_mut().zip(&src[i * w..(i + 1) * w]) {
                    *d = std::array::from_fn(|c| d[c] + v[c] * weight);
                }
            }
            out.extend(row.iter().map(|&v| pack(v)));
        }
    } else {
        let taps = gaussian_taps(w, weights, edge);
        for line in src.chunks_exact(w) {
            for t in taps.chunks_exact(k) {
                let mut sum = [0.0; 4];
                for &(i, weight) in t {
                    let v = line[i];
                    sum = std::array::from_fn(|c| sum[c] + v[c] * weight);
                }
                out.push(pack(sum));
            }
        }
    }
    Pixels { width: p.width, height: p.height, data: out }
}

/// A Gaussian blur at the picture's own size: across, then down.
pub fn gaussian(p: &Pixels, sigma: f32, edge: Edge) -> Pixels {
    let weights = gaussian_weights(sigma);
    gaussian_pass(&gaussian_pass(p, &weights, false, edge), &weights, true, edge)
}

/// Read `small` (the picture halved `levels` times) back at `width x
/// height` with bilinear filtering.
pub fn enlarge(small: &Pixels, levels: u32, width: u32, height: u32, edge: Edge) -> Pixels {
    let mut out = Pixels::new(width, height);
    let f = 1.0 / (1u32 << levels) as f32;
    for y in 0..height {
        for x in 0..width {
            out.data[(y * width + x) as usize] = pack(bilinear(small, (x as f32 + 0.5) * f - 0.5, (y as f32 + 0.5) * f - 0.5, edge));
        }
    }
    out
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
    let mut small = halve(p, edge);
    for _ in 1..levels {
        small = halve(&small, edge);
    }
    let small = gaussian(&small, sigma / (1u32 << levels) as f32, edge);
    enlarge(&small, levels, p.width, p.height, edge)
}

/// Half the width (rounded up): each pixel is the mean of two neighbours
/// in a row. With `down`: half the height, of two in a column.
pub fn halve_axis(p: &Pixels, down: bool, edge: Edge) -> Pixels {
    let (w, h) = if down { (p.width, p.height.div_ceil(2)) } else { (p.width.div_ceil(2), p.height) };
    let mut out = Pixels::new(w, h);
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let (a, b) = if down { (p.at(x, 2 * y, edge), p.at(x, 2 * y + 1, edge)) } else { (p.at(2 * x, y, edge), p.at(2 * x + 1, y, edge)) };
            out.data[(y * w as i32 + x) as usize] = pack(std::array::from_fn(|i| (a[i] + b[i]) * 0.5));
        }
    }
    out
}

/// A Gaussian blur with a standard deviation per axis (`feGaussianBlur
/// stdDeviation="8 2"`), in pixels. With the same on both axes it is
/// [`blur`]. Else each axis is halved by itself ([`blur_levels`] of its
/// own deviation, [`halve_axis`]), blurred, and the picture is read back
/// at the full size with bilinear filtering: a blur across does not
/// smear down.
pub fn blur_xy(p: &Pixels, sigma: [f32; 2], edge: Edge) -> Pixels {
    let sigma = sigma.map(limit);
    if sigma[0] == sigma[1] {
        return blur(p, sigma[0], edge);
    }
    if p.data.is_empty() {
        return p.clone();
    }
    let levels = sigma.map(|s| if s < MIN_BLUR { 0 } else { blur_levels(s) });
    let mut small = p.clone();
    for (axis, &n) in levels.iter().enumerate() {
        for _ in 0..n {
            small = halve_axis(&small, axis == 1, edge);
        }
    }
    for axis in 0..2 {
        if sigma[axis] >= MIN_BLUR {
            small = gaussian_pass(&small, &gaussian_weights(sigma[axis] / (1u32 << levels[axis]) as f32), axis == 1, edge);
        }
    }
    if levels == [0, 0] {
        return small;
    }
    let mut out = Pixels::new(p.width, p.height);
    let f = levels.map(|n| 1.0 / (1u32 << n) as f32);
    for y in 0..p.height {
        for x in 0..p.width {
            out.data[(y * p.width + x) as usize] = pack(bilinear(&small, (x as f32 + 0.5) * f[0] - 0.5, (y as f32 + 0.5) * f[1] - 0.5, edge));
        }
    }
    out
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
/// A graph (`FilterOp::Graph`) counts as starting at the picture's corner
/// and gets no `feImage` pictures: see [`apply_filter_at`].
pub fn apply_filter(p: &Pixels, ops: &[FilterOp], scale: f32, edge: Edge) -> Pixels {
    apply_filter_at(p, ops, scale, edge, [0.0; 2], &mut |_, _| None)
}

/// [`apply_filter`] for a picture whose pixel `origin` is where the
/// coordinates of the filter's graphs start (the corner of the layer's
/// bounds, or of the backdrop's box). `image`: draw the list of an
/// `feImage` primitive at the picture's size; it gets the graph and the
/// index of the primitive.
pub fn apply_filter_at(p: &Pixels, ops: &[FilterOp], scale: f32, edge: Edge, origin: [f32; 2], image: &mut dyn FnMut(&crate::filter_graph::GraphOp, u32) -> Option<Pixels>) -> Pixels {
    let mut out = p.clone();
    for op in ops {
        match op {
            FilterOp::Blur(sigma) => out = blur(&out, sigma * scale, edge),
            FilterOp::Color(m) => color_matrix(&mut out, m),
            FilterOp::DropShadow { dx, dy, blur, color } => out = drop_shadow(&out, shadow_offset(*dx, *dy, scale), blur * scale, *color, edge),
            FilterOp::Graph(g) if crate::SVG_FILTERS => {
                let place = crate::filter_graph::Place { scale, origin, size: [out.width, out.height], backdrop: edge == Edge::Clamp };
                out = crate::filter_graph::run(&crate::filter_graph::compile(g, place), &out, &mut |index| image(g, index));
            }
            FilterOp::Graph(_) => {}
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
