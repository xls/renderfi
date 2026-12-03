//! Strokes made of straight pieces, drawn by the GPU without the atlas.
//!
//! A stroked path whose paint is one color (a chart line, a node graph
//! wire, an SVG or canvas stroke) can be drawn as one GPU instance per
//! piece of the line (`KIND_LINE` in `shaders/ui.frag`). The shader finds
//! for each pixel how far it is from the stroke and covers it from that
//! distance: no rasterizing on the CPU, no sprite, no atlas upload. A path
//! that changes in every frame costs only its instances.
//!
//! This file has the parts both sides need:
//!
//! - [`Polylines::from_path`]: the path in device pixels as lines of
//!   points. Curves are cut into straight pieces (at most
//!   [`FLATNESS`] pixels away from the curve). Points sit on a grid of
//!   1/32 pixel, so the neighbors of a piece can be sent as exact offsets.
//! - [`Piece`]: one piece with its neighbors and its flags, as the
//!   instance carries it.
//! - [`coverage`]: the shader's math in Rust, the reference for tests.
//!   [`draw_reference`] draws pieces with it into pixels.
//!
//! # The shape
//!
//! The instance of a piece knows its two neighbors. With round joins a
//! piece is the area within half the width of its center line (round
//! ends). With miter and bevel joins a piece is a strip that goes on to
//! the line that halves the angle of each of its joins (that is the
//! miter), cut across the corner for a bevel or a miter past the limit,
//! and the shape is the nearest of the piece and its two neighbors. The
//! ends of a line get their caps (butt, round, square). Inside the line
//! the two sides of a join agree on the distance, so no seam shows.
//!
//! A pixel is drawn by exactly one piece: the one whose center line is
//! nearest (on a tie the later piece). So a translucent line is not
//! darker where two pieces meet. Pieces that are not neighbors do not
//! know of each other: where a line crosses itself, a translucent color
//! is drawn twice there. The GPU builder takes only opaque colors, or
//! lines that each run one way in x or in y (a chart) and whose boxes
//! do not overlap (the lines of a grid that run the same way): those
//! cannot cross ([`Polylines::cannot_overlap`]).
//!
//! The edge is smoothed over one pixel from the distance: coverage is
//! `0.5 - distance`, kept to 0..1. Lines thinner than one pixel are drawn
//! one pixel wide with the color's alpha scaled by the width.

use crate::{LineCap, LineJoin, PathVerb, Transform};

/// How far (device pixels) the straight pieces of a curve may be from it.
pub const FLATNESS: f32 = 0.05;
/// Points sit on a grid of this many steps per pixel.
pub const GRID: f32 = 32.0;
/// The largest offset to a neighbor that an instance can carry (pixels);
/// a longer neighbor is shortened to it (only its direction matters that
/// far away).
pub const MAX_OFFSET: f32 = 1000.0;
/// A path with more pieces is left to the atlas (its tiles for one frame):
/// that many instances would cost more.
pub const MAX_PIECES: usize = 16_384;

/// Flags of a piece (`Instance::uv[1]`): `a` is the right side of the
/// box (else the left side).
pub const LINE_AX: u16 = 1;
/// `a` is the bottom side of the box (else the top).
pub const LINE_AY: u16 = 2;
/// The piece has a neighbor before `a`.
pub const LINE_PREV: u16 = 4;
/// The piece has a neighbor after `b`.
pub const LINE_NEXT: u16 = 8;
/// Two bits from here: the join (0 round, 1 miter, 2 bevel).
pub const LINE_JOIN_SHIFT: u16 = 4;
/// Two bits from here: the cap at `a` when there is no neighbor (0 butt, 1 round, 2 square).
pub const LINE_START_SHIFT: u16 = 6;
/// Two bits from here: the cap at `b`.
pub const LINE_END_SHIFT: u16 = 8;

fn join_bits(join: LineJoin) -> u16 {
    match join {
        LineJoin::Round => 0,
        LineJoin::Miter => 1,
        LineJoin::Bevel => 2,
    }
}

fn cap_bits(cap: LineCap) -> u16 {
    match cap {
        LineCap::Butt => 0,
        LineCap::Round => 1,
        LineCap::Square => 2,
    }
}

/// How the pieces of a stroke are drawn, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineStyle {
    /// Half the width (at least 0.5: see [`LineStyle::new`]).
    pub half_width: f32,
    pub join: LineJoin,
    pub cap: LineCap,
    pub miter_limit: f32,
    /// The alpha of the color is multiplied by this (lines thinner than a pixel).
    pub alpha: f32,
}

impl LineStyle {
    /// A stroke `width` device pixels wide.
    pub fn new(width: f32, join: LineJoin, cap: LineCap, miter_limit: f32) -> LineStyle {
        let (half_width, alpha) = if width < 1.0 { (0.5, width.max(0.0)) } else { (width * 0.5, 1.0) };
        LineStyle { half_width, join, cap, miter_limit: miter_limit.max(1.0), alpha }
    }
}

/// How far from its center line a piece can draw (device pixels): the
/// half width, or the miter limit times it.
pub fn reach(half_width: f32, flags: u16, miter_limit: f32) -> f32 {
    if (flags >> LINE_JOIN_SHIFT) & 3 == 1 { half_width * miter_limit.max(1.0) } else { half_width }
}

/// Lines of points in device pixels, on the grid of 1/[`GRID`] pixel.
#[derive(Clone, Debug, Default)]
pub struct Polylines {
    pub points: Vec<[f32; 2]>,
    /// Each line: its first point, how many points, closed.
    pub lines: Vec<(u32, u32, bool)>,
}

fn snap(v: f32) -> f32 {
    (v * GRID).round() / GRID
}

impl Polylines {
    pub fn clear(&mut self) {
        self.points.clear();
        self.lines.clear();
    }

    /// The pieces of all lines.
    pub fn pieces(&self) -> usize {
        self.lines.iter().map(|&(_, n, closed)| if closed { n as usize } else { n as usize - 1 }).sum()
    }

    /// The path through `device` (path units to device pixels) as lines.
    /// False when it cannot be drawn this way exactly: a line of one
    /// point that draws a dot, or a number that is not finite. `out` is
    /// cleared first.
    pub fn from_path(&mut self, verbs: &[PathVerb], device: &Transform) -> bool {
        self.clear();
        let map = |x: f32, y: f32| [device[0] * x + device[2] * y + device[4], device[1] * x + device[3] * y + device[5]];
        let mut start = 0usize;
        let mut drawn = false; // the open line has a piece (a LineTo or a curve)
        let mut at = [0.0f32; 2];
        let mut first = [0.0f32; 2];
        for v in verbs {
            match *v {
                PathVerb::MoveTo(x, y) => {
                    if !self.end_line(start, false, drawn) {
                        return false;
                    }
                    start = self.points.len();
                    drawn = false;
                    at = map(x, y);
                    first = at;
                    self.push(at);
                }
                PathVerb::LineTo(x, y) => {
                    at = map(x, y);
                    self.push(at);
                    drawn = true;
                }
                PathVerb::QuadTo(cx, cy, x, y) => {
                    let (c, to) = (map(cx, cy), map(x, y));
                    self.quad(at, c, to);
                    at = to;
                    drawn = true;
                }
                PathVerb::CubicTo(ax, ay, bx, by, x, y) => {
                    let (c1, c2, to) = (map(ax, ay), map(bx, by), map(x, y));
                    self.cubic(at, c1, c2, to);
                    at = to;
                    drawn = true;
                }
                PathVerb::Close => {
                    if !self.end_line(start, true, true) {
                        return false;
                    }
                    // a new line starts where the closed one started
                    start = self.points.len();
                    drawn = false;
                    at = first;
                    self.push(at);
                }
            }
        }
        self.end_line(start, false, drawn) && self.points.iter().all(|p| p[0].is_finite() && p[1].is_finite())
    }

    /// Add a point, on the grid, unless it is the last one again.
    fn push(&mut self, p: [f32; 2]) {
        let p = [snap(p[0]), snap(p[1])];
        let open = self.lines.last().map_or(0, |&(s, n, _)| (s + n) as usize);
        if self.points.len() > open && self.points.last() == Some(&p) {
            return;
        }
        self.points.push(p);
    }

    /// The points from `start` on are one line. False: it is a dot (one
    /// point, but drawn).
    fn end_line(&mut self, start: usize, closed: bool, drawn: bool) -> bool {
        let mut n = self.points.len() - start;
        if closed && n > 1 && self.points[start] == self.points[start + n - 1] {
            // the closing piece is there by itself
            self.points.pop();
            n -= 1;
        }
        match n {
            0 => true,
            1 => {
                self.points.truncate(start);
                // a line of one point draws nothing with butt caps, but a
                // dot with the others: the caller cannot tell, so no
                !drawn
            }
            2 if closed => {
                // back and forth: two pieces on top of each other
                self.lines.push((start as u32, 2, false));
                false
            }
            _ => {
                self.lines.push((start as u32, n as u32, closed));
                true
            }
        }
    }

    fn quad(&mut self, p0: [f32; 2], p1: [f32; 2], p2: [f32; 2]) {
        let dd = ((p0[0] - 2.0 * p1[0] + p2[0]).powi(2) + (p0[1] - 2.0 * p1[1] + p2[1]).powi(2)).sqrt();
        let n = ((dd / (4.0 * FLATNESS)).sqrt().ceil() as usize).clamp(1, 512);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let (a, b, c) = (u * u, 2.0 * u * t, t * t);
            self.push([a * p0[0] + b * p1[0] + c * p2[0], a * p0[1] + b * p1[1] + c * p2[1]]);
        }
    }

    fn cubic(&mut self, p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2]) {
        let d = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| ((a[0] - 2.0 * b[0] + c[0]).powi(2) + (a[1] - 2.0 * b[1] + c[1]).powi(2)).sqrt();
        let dd = d(p0, p1, p2).max(d(p1, p2, p3));
        let n = ((0.75 * dd / FLATNESS).sqrt().ceil() as usize).clamp(1, 512);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let (a, b, c, e) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.push([a * p0[0] + b * p1[0] + c * p2[0] + e * p3[0], a * p0[1] + b * p1[1] + c * p2[1] + e * p3[1]]);
        }
    }

    /// True when no pixel is drawn by two pieces that are not neighbors,
    /// so a translucent stroke is not darker anywhere. That is so when
    /// every line is open and runs one way in x, or one way in y (it
    /// cannot cross itself), and the boxes of the lines, grown by `reach`
    /// pixels, do not overlap (a chart line; the lines of a grid that
    /// all run the same way). `reach`: how far a piece draws from its
    /// center line.
    pub fn cannot_overlap(&self, reach: f32) -> bool {
        let mut boxes = Vec::with_capacity(self.lines.len());
        for &(s, n, closed) in &self.lines {
            if closed {
                return false;
            }
            let pts = &self.points[s as usize..(s + n) as usize];
            let one_way = |k: usize| pts.windows(2).all(|w| w[1][k] >= w[0][k]) || pts.windows(2).all(|w| w[1][k] <= w[0][k]);
            if !(one_way(0) || one_way(1)) {
                return false;
            }
            if self.lines.len() > 1 {
                let b = pts.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]);
                boxes.push([b[0] - reach, b[1] - reach, b[2] + reach, b[3] + reach]);
            }
        }
        // sweep along x; give up (draw another way) after many comparisons
        rf_util::sort::sort_by(&mut boxes, |a, b| a[0].total_cmp(&b[0]));
        let mut budget = 4096usize;
        for (i, a) in boxes.iter().enumerate() {
            for b in &boxes[i + 1..] {
                if b[0] >= a[2] {
                    break;
                }
                if b[1] < a[3] && a[1] < b[3] {
                    return false;
                }
                budget -= 1;
                if budget == 0 {
                    return false;
                }
            }
        }
        true
    }

    /// Every piece of every line, in order, with its neighbors.
    pub fn each_piece(&self, style: &LineStyle, mut f: impl FnMut(Piece)) {
        let join = join_bits(style.join) << LINE_JOIN_SHIFT;
        let cap = cap_bits(style.cap);
        for &(s, n, closed) in &self.lines {
            let pts = &self.points[s as usize..(s + n) as usize];
            let n = pts.len();
            let count = if closed { n } else { n - 1 };
            for i in 0..count {
                let (a, b) = (pts[i], pts[(i + 1) % n]);
                let prev = if i > 0 { Some(pts[i - 1]) } else if closed { Some(pts[n - 1]) } else { None };
                let next = if i + 1 < count || closed { Some(pts[(i + 2) % n]) } else { None };
                let mut flags = join;
                match prev {
                    Some(_) => flags |= LINE_PREV,
                    None => flags |= cap << LINE_START_SHIFT,
                }
                match next {
                    Some(_) => flags |= LINE_NEXT,
                    None => flags |= cap << LINE_END_SHIFT,
                }
                if a[0] > b[0] {
                    flags |= LINE_AX;
                }
                if a[1] > b[1] {
                    flags |= LINE_AY;
                }
                f(Piece { a, b, prev: prev.map(|p| offset(a, p)).map(|o| [a[0] + o[0], a[1] + o[1]]), next: next.map(|p| offset(b, p)).map(|o| [b[0] + o[0], b[1] + o[1]]), flags });
            }
        }
    }
}

/// `to - from` on the grid, shortened to [`MAX_OFFSET`].
fn offset(from: [f32; 2], to: [f32; 2]) -> [f32; 2] {
    let d = [to[0] - from[0], to[1] - from[1]];
    let m = d[0].abs().max(d[1].abs());
    if m <= MAX_OFFSET {
        return d;
    }
    let k = MAX_OFFSET / m;
    [snap(d[0] * k), snap(d[1] * k)]
}

/// One piece of a line, as its instance carries it: from `a` to `b`, the
/// neighbor points (already as the shader decodes them) and the flags.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub prev: Option<[f32; 2]>,
    pub next: Option<[f32; 2]>,
    pub flags: u16,
}

/// An offset to a neighbor as 32 bits: x in the low and y in the high
/// 16 bits, each in 1/[`GRID`] pixel (two's complement). As a color
/// `0xAARRGGBB` that is: y in A and R, x in G and B.
pub fn encode_offset(o: [f32; 2]) -> u32 {
    let q = |v: f32| ((v * GRID).round() as i32).clamp(-32_767, 32_767) as i16 as u16 as u32;
    q(o[0]) | (q(o[1]) << 16)
}

impl Piece {
    /// The box of the center line: x0 y0 x1 y1.
    pub fn rect(&self) -> [f32; 4] {
        [self.a[0].min(self.b[0]), self.a[1].min(self.b[1]), self.a[0].max(self.b[0]), self.a[1].max(self.b[1])]
    }

    /// The offsets to the neighbors, for the instance (0 without one).
    pub fn offsets(&self) -> (u32, u32) {
        let enc = |from: [f32; 2], to: Option<[f32; 2]>| to.map_or(0, |p| encode_offset([p[0] - from[0], p[1] - from[1]]));
        (enc(self.a, self.prev), enc(self.b, self.next))
    }
}

// ---- the shader's math (shaders/ui.frag, `line_coverage`) ----------------------
// Written in the same steps, so the reference is what the GPU computes up
// to rounding.

fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

fn len(a: [f32; 2]) -> f32 {
    dot(a, a).sqrt()
}

fn unit(a: [f32; 2]) -> [f32; 2] {
    let l = len(a);
    if l > 0.0 { [a[0] / l, a[1] / l] } else { [1.0, 0.0] }
}

/// Distance from `p` to the segment `a b`.
fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let ab = sub(b, a);
    let ap = sub(p, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 0.0 { (dot(ap, ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    len([ap[0] - ab[0] * t, ap[1] - ab[1] * t])
}

/// Signed distance to the strip of half width `hw` along a piece, at
/// `along` and `across` (from its start, in its direction) of a piece of
/// length `l`. `lo` and `hi`: how far the strip reaches before the start
/// and after the end, or negative when it does not end there (a join).
fn strip_distance(along: f32, across: f32, l: f32, hw: f32, lo: f32, hi: f32) -> f32 {
    let before = if lo >= 0.0 { -along - lo } else { -1e9 };
    let after = if hi >= 0.0 { along - l - hi } else { -1e9 };
    let e = [before.max(after), across - hw];
    len([e[0].max(0.0), e[1].max(0.0)]) + e[0].max(e[1]).min(0.0)
}

/// The normal of the line that splits two pieces at a join: from the
/// direction `u` (in) and `v` (out). Its positive side is the side of the
/// piece after the join.
fn split_normal(u: [f32; 2], v: [f32; 2]) -> [f32; 2] {
    let m = [u[0] + v[0], u[1] + v[1]];
    let l = len(m);
    if l < 1e-6 { [-u[1], u[0]] } else { [m[0] / l, m[1] / l] }
}

/// The corner of a miter or bevel join at `j` from `u` (in) to `v` (out),
/// cut from `d`: the line across the tip of the miter, or across the
/// bevel (also for a miter longer than the limit). `end`: the join is at
/// the end of the piece (else at its start).
#[allow(clippy::too_many_arguments)]
fn join_cut(d: f32, p: [f32; 2], j: [f32; 2], u: [f32; 2], v: [f32; 2], hw: f32, join: u16, limit: f32, end: bool) -> f32 {
    let q = sub(p, j);
    let c = u[0] * v[1] - u[1] * v[0];
    let cut = if c.abs() < 1e-6 {
        if dot(u, v) > 0.0 {
            return d; // straight on: no corner
        }
        // turned back: the strip ends at the join
        if end { dot(q, u) } else { -dot(q, v) }
    } else {
        let s = if c > 0.0 { 1.0 } else { -1.0 };
        let nu = [u[1] * s, -u[0] * s];
        let nv = [v[1] * s, -v[0] * s];
        let m = unit([nu[0] + nv[0], nu[1] + nv[1]]);
        let cos_half = dot(m, nu);
        if join == 1 && cos_half * limit >= 1.0 { dot(q, m) - hw / cos_half } else { dot(q, m) - hw * cos_half }
    };
    // (outside both: the distance to their corner)
    len([d.max(0.0), cut.max(0.0)]) + d.max(cut).min(0.0)
}

/// How a strip goes past the line that splits a join: `split` is how far
/// the pixel is past it, `other` its distance to the strip of the piece on
/// the other side. A pixel past the line counts only where it is in that
/// strip too, and up to a pixel past it: the two sides overlap there, so
/// no seam shows, and nothing sticks out of the corner.
fn past(split: f32, other: f32) -> f32 {
    if split <= 0.0 { split - 1.0 } else { (split - 1.0).max(other) }
}

/// Signed distance to the shape of one piece `a b` with miter or bevel
/// joins: the strip, reaching `lo` before `a` (negative: a join there,
/// coming in along `u`) and `hi` after `b` (negative: a join there, going
/// on along `v`). At a join the strip goes on to the line that splits the
/// join, and a pixel further (the 1 is a pixel of room, so the two sides
/// overlap and no seam shows), and the corner is cut.
#[allow(clippy::too_many_arguments)]
fn piece_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2], hw: f32, lo: f32, hi: f32, u: [f32; 2], v: [f32; 2], join: u16, limit: f32) -> f32 {
    let dir = unit(sub(b, a));
    let q = sub(p, a);
    let mut d = strip_distance(dot(q, dir), (dir[0] * q[1] - dir[1] * q[0]).abs(), len(sub(b, a)), hw, lo, hi);
    if lo < 0.0 {
        d = d.max(past(-dot(q, split_normal(u, dir)), (u[0] * q[1] - u[1] * q[0]).abs() - hw));
        d = join_cut(d, p, a, u, dir, hw, join, limit, false);
    }
    if hi < 0.0 {
        let r = sub(p, b);
        d = d.max(past(dot(r, split_normal(dir, v)), (v[0] * r[1] - v[1] * r[0]).abs() - hw));
        d = join_cut(d, p, b, dir, v, hw, join, limit, true);
    }
    d
}

/// The part of the pixel with center `p` that the piece draws (0 when a
/// neighbor draws the pixel). `hw` is the half width, `limit` the miter
/// limit.
///
/// The nearest center line draws the pixel (on a tie the later piece).
/// Round joins: the shape is the distance to that center line (pieces
/// with round ends). Miter and bevel joins: the shape is the nearest of
/// the piece and its two neighbors, each a strip up to the line that
/// halves the angle of its join, cut across the corner.
pub fn coverage(p: [f32; 2], piece: &Piece, hw: f32, limit: f32) -> f32 {
    let (a, b, f) = (piece.a, piece.b, piece.flags);
    let join = (f >> LINE_JOIN_SHIFT) & 3;
    let start = (f >> LINE_START_SHIFT) & 3;
    let end = (f >> LINE_END_SHIFT) & 3;
    let big = 1e9f32;
    let own = segment_distance(p, a, b);
    let before = piece.prev.map_or(big, |pr| segment_distance(p, pr, a));
    let after = piece.next.map_or(big, |nx| segment_distance(p, b, nx));
    if before < own || after <= own {
        return 0.0;
    }
    let dir = unit(sub(b, a));
    // the ends of the line: butt (0), square (a half width more) or round (a disc)
    let cap = |kind: u16| if kind == 2 { hw } else { 0.0 };
    let mut d;
    if join == 0 {
        // pieces with round ends, except at a butt or square cap
        let q = sub(p, a);
        let (l, along) = (len(sub(b, a)), dot(q, dir));
        let round0 = piece.prev.is_some() || start == 1;
        let round1 = piece.next.is_some() || end == 1;
        d = if round0 && along < 0.0 {
            len(q) - hw
        } else if round1 && along > l {
            len(sub(p, b)) - hw
        } else {
            let lo = if round0 { -1.0 } else { cap(start) };
            let hi = if round1 { -1.0 } else { cap(end) };
            strip_distance(along, (dir[0] * q[1] - dir[1] * q[0]).abs(), l, hw, lo, hi)
        };
    } else {
        let u = piece.prev.map_or(dir, |pr| unit(sub(a, pr)));
        let v = piece.next.map_or(dir, |nx| unit(sub(nx, b)));
        let lo = if piece.prev.is_some() { -1.0 } else { cap(start) };
        let hi = if piece.next.is_some() { -1.0 } else { cap(end) };
        d = piece_distance(p, a, b, hw, lo, hi, u, v, join, limit);
        if piece.prev.is_none() && start == 1 {
            d = d.min(len(sub(p, a)) - hw);
        }
        if piece.next.is_none() && end == 1 {
            d = d.min(len(sub(p, b)) - hw);
        }
        // the neighbors (their far ends as butt ends)
        if let Some(pr) = piece.prev {
            d = d.min(piece_distance(p, pr, a, hw, 0.0, -1.0, u, dir, join, limit));
        }
        if let Some(nx) = piece.next {
            d = d.min(piece_distance(p, b, nx, hw, -1.0, 0.0, dir, v, join, limit));
        }
    }
    let mut c = (0.5 - d).clamp(0.0, 1.0);
    // In the inner corner of a join two edges can cross one pixel: the
    // edge of the neighbor covers a part of what this edge leaves.
    if let Some(pr) = piece.prev {
        c = inner_corner(c, p, pr, a, dir, hw, before);
    }
    if let Some(nx) = piece.next {
        c = inner_corner(c, p, b, nx, dir, hw, after);
    }
    c
}

/// Add to `c` (the coverage from the nearest edge) what the edge of the
/// neighbor `a b` covers, at distance `d` from its center line, where the
/// pixel is beside the neighbor (not past its ends) and the join turns
/// enough that the two edges are apart: an inner corner. `dir`: the
/// direction of this piece. (For a curve made of short pieces the edges
/// of two neighbors are the same edge: nothing is added.)
fn inner_corner(c: f32, p: [f32; 2], a: [f32; 2], b: [f32; 2], dir: [f32; 2], hw: f32, d: f32) -> f32 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 0.0 { dot(sub(p, a), ab) / l2 } else { 0.0 };
    let n = unit(ab);
    let turn = (n[0] * dir[1] - n[1] * dir[0]).abs();
    let w = ((turn - 0.3) / 0.4).clamp(0.0, 1.0);
    if t > 0.0 && t < 1.0 && w > 0.0 { c + w * (0.5 - (d - hw)).clamp(0.0, 1.0) * (1.0 - c) } else { c }
}

/// Draw `pieces` in `color` (straight alpha 0xAARRGGBB) over `pixels`
/// (premultiplied 0xAARRGGBB, `width` per row), with the shader's math:
/// the reference for the GPU's lines.
pub fn draw_reference(pixels: &mut [u32], width: u32, pieces: &[Piece], style: &LineStyle, color: u32) {
    let height = pixels.len() as u32 / width.max(1);
    let a = ((color >> 24) & 255) as f32 / 255.0 * style.alpha;
    let ch = |shift: u32| ((color >> shift) & 255) as f32 / 255.0 * a;
    let src = [ch(16), ch(8), ch(0), a];
    for piece in pieces {
        let e = reach(style.half_width, piece.flags, style.miter_limit) + 2.0;
        let r = piece.rect();
        let (x0, y0) = (((r[0] - e).floor().max(0.0)) as u32, ((r[1] - e).floor().max(0.0)) as u32);
        let (x1, y1) = (((r[2] + e).ceil().max(0.0) as u32).min(width), ((r[3] + e).ceil().max(0.0) as u32).min(height));
        for y in y0..y1 {
            for x in x0..x1 {
                let c = coverage([x as f32 + 0.5, y as f32 + 0.5], piece, style.half_width, style.miter_limit);
                if c <= 0.0 {
                    continue;
                }
                let px = &mut pixels[(y * width + x) as usize];
                let dst = [((*px >> 16) & 255) as f32 / 255.0, ((*px >> 8) & 255) as f32 / 255.0, (*px & 255) as f32 / 255.0, (*px >> 24) as f32 / 255.0];
                let out: Vec<u32> = (0..4).map(|k| ((src[k] * c + dst[k] * (1.0 - a * c)) * 255.0).round().clamp(0.0, 255.0) as u32).collect();
                *px = (out[3] << 24) | (out[0] << 16) | (out[1] << 8) | out[2];
            }
        }
    }
}

#[cfg(test)]
#[path = "lines_tests.rs"]
mod tests;
