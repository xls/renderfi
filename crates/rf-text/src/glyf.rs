//! TrueType 'glyf' outlines (simple and composite glyphs).

use crate::OutlineSink;
use crate::font::FontInfo;
use crate::reader::*;

const MAX_DEPTH: u32 = 8;
/// Upper bound on components visited per outline call (guards fan-out bombs).
const MAX_COMPONENTS: u32 = 1024;

#[derive(Clone, Copy)]
struct Xf {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Xf {
    const IDENTITY: Xf = Xf { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    #[inline]
    fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    /// `self` applied after `l`.
    fn then(&self, l: &Xf) -> Xf {
        Xf {
            a: self.a * l.a + self.c * l.b,
            b: self.b * l.a + self.d * l.b,
            c: self.a * l.c + self.c * l.d,
            d: self.b * l.c + self.d * l.d,
            e: self.a * l.e + self.c * l.f + self.e,
            f: self.b * l.e + self.d * l.f + self.f,
        }
    }
}

/// Raw glyph record, `Some(&[])` for empty glyphs, `None` when out of range / malformed.
fn glyph_data<'a>(data: &'a [u8], info: &FontInfo, gid: u16) -> Option<&'a [u8]> {
    if gid >= info.num_glyphs {
        return None;
    }
    let loca = info.loca?.get(data);
    let glyf = info.glyf?.get(data);
    let g = gid as usize;
    let (start, end) = if info.long_loca {
        (u32_at(loca, 4 * g)? as usize, u32_at(loca, 4 * g + 4)? as usize)
    } else {
        (u16_at(loca, 2 * g)? as usize * 2, u16_at(loca, 2 * g + 2)? as usize * 2)
    };
    if start >= end {
        return Some(&[]);
    }
    glyf.get(start..end)
}

/// The outline of `gid`; `coords`: the normalized coordinates of a
/// variable font instance (the points move by the deltas of `gvar`).
pub(crate) fn outline(data: &[u8], info: &FontInfo, gid: u16, coords: Option<&[f32]>, sink: &mut dyn OutlineSink) -> bool {
    let mut budget = MAX_COMPONENTS;
    let var = coords.zip(info.var.gvar.map(|t| t.get(data)));
    outline_rec(data, info, gid, &Xf::IDENTITY, 0, &mut budget, var, sink).unwrap_or(false)
}

/// The advance width and left side bearing of `gid` from `hmtx`.
fn h_metrics(data: &[u8], info: &FontInfo, gid: u16) -> (f32, f32) {
    let hmtx = info.hmtx.get(data);
    let n = info.num_hmetrics.max(1) as usize;
    let g = gid as usize;
    let adv = u16_at(hmtx, 4 * g.min(n - 1)).unwrap_or(0) as f32;
    let lsb = if g < n { i16_at(hmtx, 4 * g + 2) } else { i16_at(hmtx, 4 * n + 2 * (g - n)) };
    (adv, lsb.unwrap_or(0) as f32)
}

/// The four phantom points of `gid` (origin, advance, and two for
/// vertical text) with the glyph's xMin.
fn phantoms(data: &[u8], info: &FontInfo, gid: u16, x_min: f32) -> [(f32, f32); 4] {
    let (adv, lsb) = h_metrics(data, info, gid);
    let x0 = x_min - lsb;
    [(x0, 0.0), (x0 + adv, 0.0), (0.0, 0.0), (0.0, 0.0)]
}

/// The change of the advance of `gid` at `coords`, from the moves of its
/// phantom points (for variable fonts without `HVAR`).
pub(crate) fn phantom_advance_delta(data: &[u8], info: &FontInfo, gid: u16, coords: &[f32]) -> Option<f32> {
    let gvar = info.var.gvar?.get(data);
    let g = glyph_data(data, info, gid)?;
    let (mut points, ends) = match i16_at(g, 0) {
        None => (Vec::new(), Vec::new()),
        Some(n) if n >= 0 => {
            let (p, _, e) = decode_simple(g, n as usize)?;
            (p, e)
        }
        Some(_) => (vec![(0.0, 0.0); component_count(data, info, gid)], Vec::new()),
    };
    let x_min = i16_at(g, 2).unwrap_or(0) as f32;
    points.extend(phantoms(data, info, gid, x_min));
    let mut d = vec![(0.0, 0.0); points.len()];
    crate::var::glyph_deltas(gvar, gid, coords, &points, &ends, &mut d)?;
    let n = points.len();
    Some(d[n - 3].0 - d[n - 4].0)
}

/// Number of components if `gid` is a composite glyph (0 for simple/empty glyphs).
pub(crate) fn component_count(data: &[u8], info: &FontInfo, gid: u16) -> usize {
    let Some(g) = glyph_data(data, info, gid) else { return 0 };
    if i16_at(g, 0).is_none_or(|n| n >= 0) {
        return 0;
    }
    let mut off = 10;
    let mut count = 0;
    loop {
        let Some(flags) = u16_at(g, off) else { return count };
        count += 1;
        off += component_len(flags);
        if flags & MORE_COMPONENTS == 0 || count > MAX_COMPONENTS as usize {
            return count;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn outline_rec(
    data: &[u8],
    info: &FontInfo,
    gid: u16,
    xf: &Xf,
    depth: u32,
    budget: &mut u32,
    var: Option<(&[f32], &[u8])>,
    sink: &mut dyn OutlineSink,
) -> Option<bool> {
    let g = glyph_data(data, info, gid)?;
    if g.is_empty() {
        return Some(false);
    }
    let n = i16_at(g, 0)?;
    match var {
        _ if n < 0 => composite(data, info, gid, g, xf, depth, budget, var, sink),
        None => simple(g, n as usize, xf, sink),
        Some((coords, gvar)) => {
            // a variable instance: move the points, then draw them
            let (mut points, on, ends) = decode_simple(g, n as usize)?;
            let real = points.len();
            points.extend(phantoms(data, info, gid, i16_at(g, 2)? as f32));
            let mut d = vec![(0.0, 0.0); points.len()];
            crate::var::glyph_deltas(gvar, gid, coords, &points, &ends, &mut d);
            let mut emitted = false;
            let mut first = 0;
            for &end in &ends {
                let mut cb = Contour::default();
                for i in first..=end.min(real - 1) {
                    let (x, y) = xf.apply(points[i].0 + d[i].0, points[i].1 + d[i].1);
                    cb.push(x, y, on[i], sink);
                }
                emitted |= cb.close(sink);
                first = end + 1;
            }
            Some(emitted)
        }
    }
}

/// The points of a simple glyph: places, on-curve flags and the last
/// point of each contour.
type Points = (Vec<(f32, f32)>, Vec<bool>, Vec<usize>);

fn decode_simple(g: &[u8], n_contours: usize) -> Option<Points> {
    let mut out: Points = (Vec::new(), Vec::new(), Vec::with_capacity(n_contours));
    for c in 0..n_contours {
        out.2.push(u16_at(g, 10 + 2 * c)? as usize);
    }
    for_points(g, n_contours, &mut |_, x, y, on| {
        out.0.push((x as f32, y as f32));
        out.1.push(on);
    })?;
    Some(out)
}

const ON_CURVE: u8 = 0x01;
const X_SHORT: u8 = 0x02;
const Y_SHORT: u8 = 0x04;
const REPEAT: u8 = 0x08;
const X_SAME_POS: u8 = 0x10;
const Y_SAME_POS: u8 = 0x20;

struct Flags<'a> {
    d: &'a [u8],
    pos: usize,
    repeat: u8,
    cur: u8,
}

impl Flags<'_> {
    #[inline]
    fn next(&mut self) -> Option<u8> {
        if self.repeat > 0 {
            self.repeat -= 1;
            return Some(self.cur);
        }
        self.cur = u8_at(self.d, self.pos)?;
        self.pos += 1;
        if self.cur & REPEAT != 0 {
            self.repeat = u8_at(self.d, self.pos)?;
            self.pos += 1;
        }
        Some(self.cur)
    }
}

fn simple(g: &[u8], n_contours: usize, xf: &Xf, sink: &mut dyn OutlineSink) -> Option<bool> {
    if n_contours == 0 {
        return Some(false);
    }
    let (mut c, mut end) = (0, u16_at(g, 10)? as usize);
    let mut cb = Contour::default();
    let mut emitted = false;
    for_points(g, n_contours, &mut |i, x, y, on| {
        let (px, py) = xf.apply(x as f32, y as f32);
        cb.push(px, py, on, sink);
        if i == end {
            emitted |= cb.close(sink);
            cb = Contour::default();
            c += 1;
            end = u16_at(g, 10 + 2 * c).map_or(usize::MAX, |e| e as usize);
        }
    })?;
    Some(emitted)
}

/// Decode the points of a simple glyph: `f(index, x, y, on_curve)` for each.
fn for_points(g: &[u8], n_contours: usize, f: &mut impl FnMut(usize, i32, i32, bool)) -> Option<()> {
    if n_contours == 0 {
        return Some(());
    }
    // Validate end points and compute the point count.
    let mut prev: i32 = -1;
    for i in 0..n_contours {
        let e = u16_at(g, 10 + 2 * i)? as i32;
        if e < prev {
            return None;
        }
        prev = e;
    }
    let n_points = (prev + 1) as usize;
    let ins_len = u16_at(g, 10 + 2 * n_contours)? as usize;
    let flags_off = 12 + 2 * n_contours + ins_len;

    // Pass 1: size of the flag, x and y arrays.
    let mut fl = Flags { d: g, pos: flags_off, repeat: 0, cur: 0 };
    let (mut xs, mut ys) = (0usize, 0usize);
    for _ in 0..n_points {
        let f = fl.next()?;
        xs += if f & X_SHORT != 0 {
            1
        } else if f & X_SAME_POS != 0 {
            0
        } else {
            2
        };
        ys += if f & Y_SHORT != 0 {
            1
        } else if f & Y_SAME_POS != 0 {
            0
        } else {
            2
        };
    }
    let x_off = fl.pos;
    let y_off = x_off + xs;
    if y_off + ys > g.len() {
        return None;
    }

    // Pass 2: decode.
    let mut fl = Flags { d: g, pos: flags_off, repeat: 0, cur: 0 };
    let (mut xp, mut yp) = (x_off, y_off);
    let (mut x, mut y) = (0i32, 0i32);
    for point in 0..n_points {
        let fb = fl.next()?;
        if fb & X_SHORT != 0 {
            let v = u8_at(g, xp)? as i32;
            xp += 1;
            x += if fb & X_SAME_POS != 0 { v } else { -v };
        } else if fb & X_SAME_POS == 0 {
            x += i16_at(g, xp)? as i32;
            xp += 2;
        }
        if fb & Y_SHORT != 0 {
            let v = u8_at(g, yp)? as i32;
            yp += 1;
            y += if fb & Y_SAME_POS != 0 { v } else { -v };
        } else if fb & Y_SAME_POS == 0 {
            y += i16_at(g, yp)? as i32;
            yp += 2;
        }
        f(point, x, y, fb & ON_CURVE != 0);
    }
    Some(())
}

/// Streams one quadratic contour, handling implied on-curve midpoints and
/// contours that start off-curve, without buffering points.
#[derive(Default)]
struct Contour {
    first_on: Option<(f32, f32)>,
    first_off: Option<(f32, f32)>,
    last_off: Option<(f32, f32)>,
    cur: (f32, f32),
}

#[inline]
fn mid(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5)
}

impl Contour {
    fn push(&mut self, x: f32, y: f32, on: bool, sink: &mut dyn OutlineSink) {
        let p = (x, y);
        if self.first_on.is_none() {
            if on {
                self.first_on = Some(p);
                sink.move_to(x, y);
                self.cur = p;
            } else if let Some(fo) = self.first_off {
                let m = mid(fo, p);
                self.first_on = Some(m);
                sink.move_to(m.0, m.1);
                self.cur = m;
                self.last_off = Some(p);
            } else {
                self.first_off = Some(p);
            }
            return;
        }
        if on {
            match self.last_off.take() {
                Some(c) => sink.quad_to(c.0, c.1, x, y),
                None => sink.line_to(x, y),
            }
            self.cur = p;
        } else {
            if let Some(c) = self.last_off {
                let m = mid(c, p);
                sink.quad_to(c.0, c.1, m.0, m.1);
                self.cur = m;
            }
            self.last_off = Some(p);
        }
    }

    fn close(&mut self, sink: &mut dyn OutlineSink) -> bool {
        let Some(start) = self.first_on else {
            // Zero or one off-curve point: nothing drawable.
            return false;
        };
        match (self.first_off, self.last_off) {
            (Some(fo), Some(lo)) => {
                let m = mid(lo, fo);
                sink.quad_to(lo.0, lo.1, m.0, m.1);
                sink.quad_to(fo.0, fo.1, start.0, start.1);
            }
            (Some(fo), None) => sink.quad_to(fo.0, fo.1, start.0, start.1),
            (None, Some(lo)) => sink.quad_to(lo.0, lo.1, start.0, start.1),
            (None, None) => {
                if self.cur != start {
                    sink.line_to(start.0, start.1);
                }
            }
        }
        sink.close();
        true
    }
}

const ARG_1_AND_2_ARE_WORDS: u16 = 0x0001;
const ARGS_ARE_XY_VALUES: u16 = 0x0002;
const WE_HAVE_A_SCALE: u16 = 0x0008;
const MORE_COMPONENTS: u16 = 0x0020;
const WE_HAVE_AN_X_AND_Y_SCALE: u16 = 0x0040;
const WE_HAVE_A_TWO_BY_TWO: u16 = 0x0080;
const SCALED_COMPONENT_OFFSET: u16 = 0x0800;
const UNSCALED_COMPONENT_OFFSET: u16 = 0x1000;

fn component_len(flags: u16) -> usize {
    let mut n = 4 + if flags & ARG_1_AND_2_ARE_WORDS != 0 { 4 } else { 2 };
    if flags & WE_HAVE_A_SCALE != 0 {
        n += 2;
    } else if flags & WE_HAVE_AN_X_AND_Y_SCALE != 0 {
        n += 4;
    } else if flags & WE_HAVE_A_TWO_BY_TWO != 0 {
        n += 8;
    }
    n
}

#[allow(clippy::too_many_arguments)]
fn composite(
    data: &[u8],
    info: &FontInfo,
    gid: u16,
    g: &[u8],
    xf: &Xf,
    depth: u32,
    budget: &mut u32,
    var: Option<(&[f32], &[u8])>,
    sink: &mut dyn OutlineSink,
) -> Option<bool> {
    if depth >= MAX_DEPTH {
        return None;
    }
    // a variable instance: each component's offset is a point that moves
    let moves = var.map(|(coords, gvar)| {
        let n = component_count(data, info, gid);
        let mut points = vec![(0.0, 0.0); n];
        points.extend(phantoms(data, info, gid, i16_at(g, 2).unwrap_or(0) as f32));
        let mut d = vec![(0.0, 0.0); points.len()];
        crate::var::glyph_deltas(gvar, gid, coords, &points, &[], &mut d);
        d
    });
    let mut off = 10usize;
    let mut emitted = false;
    let mut index = 0;
    loop {
        if *budget == 0 {
            return Some(emitted);
        }
        *budget -= 1;
        let flags = u16_at(g, off)?;
        let child = u16_at(g, off + 2)?;
        let mut p = off + 4;
        let (dx, dy) = if flags & ARG_1_AND_2_ARE_WORDS != 0 {
            let r = if flags & ARGS_ARE_XY_VALUES != 0 {
                (i16_at(g, p)? as f32, i16_at(g, p + 2)? as f32)
            } else {
                u16_at(g, p + 2)?;
                (0.0, 0.0)
            };
            p += 4;
            r
        } else {
            let r = if flags & ARGS_ARE_XY_VALUES != 0 {
                (i8_at(g, p)? as f32, i8_at(g, p + 1)? as f32)
            } else {
                // Point-matching anchors are not supported: no offset.
                u8_at(g, p + 1)?;
                (0.0, 0.0)
            };
            p += 2;
            r
        };
        let mut l = Xf::IDENTITY;
        if flags & WE_HAVE_A_SCALE != 0 {
            let s = f2dot14_at(g, p)?;
            l.a = s;
            l.d = s;
            p += 2;
        } else if flags & WE_HAVE_AN_X_AND_Y_SCALE != 0 {
            l.a = f2dot14_at(g, p)?;
            l.d = f2dot14_at(g, p + 2)?;
            p += 4;
        } else if flags & WE_HAVE_A_TWO_BY_TWO != 0 {
            l.a = f2dot14_at(g, p)?;
            l.b = f2dot14_at(g, p + 2)?;
            l.c = f2dot14_at(g, p + 4)?;
            l.d = f2dot14_at(g, p + 6)?;
            p += 8;
        }
        if flags & SCALED_COMPONENT_OFFSET != 0 && flags & UNSCALED_COMPONENT_OFFSET == 0 {
            l.e = l.a * dx + l.c * dy;
            l.f = l.b * dx + l.d * dy;
        } else {
            l.e = dx;
            l.f = dy;
        }
        if flags & ARGS_ARE_XY_VALUES != 0
            && let Some(&(mx, my)) = moves.as_ref().and_then(|m| m.get(index))
        {
            l.e += mx;
            l.f += my;
        }
        index += 1;
        let combined = xf.then(&l);
        if let Some(e) = outline_rec(data, info, child, &combined, depth + 1, budget, var, sink) {
            emitted |= e;
        }
        off = p;
        if flags & MORE_COMPONENTS == 0 {
            break;
        }
    }
    Some(emitted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Tab;

    #[derive(Default)]
    struct Rec {
        pts: Vec<(char, f32, f32)>,
    }
    impl OutlineSink for Rec {
        fn move_to(&mut self, x: f32, y: f32) {
            self.pts.push(('M', x, y));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.pts.push(('L', x, y));
        }
        fn quad_to(&mut self, _: f32, _: f32, x: f32, y: f32) {
            self.pts.push(('Q', x, y));
        }
        fn cubic_to(&mut self, _: f32, _: f32, _: f32, _: f32, x: f32, y: f32) {
            self.pts.push(('C', x, y));
        }
        fn close(&mut self) {
            self.pts.push(('Z', 0.0, 0.0));
        }
    }

    fn be(v: &mut Vec<u8>, x: u16) {
        v.extend_from_slice(&x.to_be_bytes());
    }

    /// glyph 0: square (0,0)-(100,100) all on-curve; glyph 1: all-off-curve diamond;
    /// glyph 2: composite of glyph 0 with a 2x2 matrix [1.5,0,0,0.5] and offset (10,20),
    /// plus glyph 0 again via a uniform scale of 0.5, point-matched (offset ignored).
    fn build() -> (Vec<u8>, FontInfo) {
        let mut glyf = Vec::new();
        // Glyph 0.
        be(&mut glyf, 1);
        glyf.extend_from_slice(&[0; 8]);
        be(&mut glyf, 3); // endPts
        be(&mut glyf, 0); // no instructions
        glyf.extend_from_slice(&[0x01, 0x01, 0x01, 0x01]); // on-curve, long coords
        for x in [0i16, 100, 0, -100] {
            be(&mut glyf, x as u16);
        }
        for y in [0i16, 0, 100, 0] {
            be(&mut glyf, y as u16);
        }
        let g1 = glyf.len();
        // Glyph 1: four off-curve points (short coords).
        be(&mut glyf, 1);
        glyf.extend_from_slice(&[0; 8]);
        be(&mut glyf, 3);
        be(&mut glyf, 0);
        // flags: X_SHORT|Y_SHORT with sign bits.
        // points: (50,0) (100,50) (50,100) (0,50)
        // dx: +50, +50, -50, -50 ; dy: 0, +50, +50, -50
        glyf.extend_from_slice(&[0x02 | 0x10 | 0x20, 0x02 | 0x04 | 0x10 | 0x20, 0x02 | 0x04 | 0x20, 0x02 | 0x04]);
        glyf.extend_from_slice(&[50, 50, 50, 50]);
        glyf.extend_from_slice(&[50, 50, 50]);
        while glyf.len() % 2 != 0 {
            glyf.push(0);
        }
        let g2 = glyf.len();
        be(&mut glyf, (-1i16) as u16);
        glyf.extend_from_slice(&[0; 8]);
        be(&mut glyf, ARGS_ARE_XY_VALUES | WE_HAVE_A_TWO_BY_TWO | MORE_COMPONENTS);
        be(&mut glyf, 0);
        glyf.extend_from_slice(&[10, 20]);
        be(&mut glyf, 0x6000); // 1.5
        be(&mut glyf, 0);
        be(&mut glyf, 0);
        be(&mut glyf, 0x2000); // 0.5
        be(&mut glyf, WE_HAVE_A_SCALE); // point matching (no ARGS_ARE_XY_VALUES)
        be(&mut glyf, 0);
        glyf.extend_from_slice(&[1, 2]);
        be(&mut glyf, 0x2000);
        let end = glyf.len();
        let mut data = Vec::new();
        for o in [0, g1, g2, end] {
            data.extend_from_slice(&(o as u32).to_be_bytes());
        }
        let loca = Tab { off: 0, len: 16 };
        let glyf_tab = Tab { off: 16, len: glyf.len() };
        data.extend_from_slice(&glyf);
        let info =
            FontInfo { num_glyphs: 3, long_loca: true, loca: Some(loca), glyf: Some(glyf_tab), ..Default::default() };
        (data, info)
    }

    #[test]
    fn simple_square() {
        let (data, info) = build();
        let mut r = Rec::default();
        assert!(outline(&data, &info, 0, None, &mut r));
        let ops: String = r.pts.iter().map(|p| p.0).collect();
        assert_eq!(ops, "MLLLLZ"); // explicit closing line back to the start
        assert_eq!(r.pts[2], ('L', 100.0, 100.0));
        assert_eq!(r.pts[3], ('L', 0.0, 100.0));
    }

    #[test]
    fn all_off_curve_contour() {
        let (data, info) = build();
        let mut r = Rec::default();
        assert!(outline(&data, &info, 1, None, &mut r));
        let ops: String = r.pts.iter().map(|p| p.0).collect();
        assert_eq!(ops, "MQQQQZ");
        // Starts at the implied midpoint of the first two off-curve points and ends there.
        assert_eq!(r.pts[0], ('M', 75.0, 25.0));
        assert_eq!(r.pts[4], ('Q', 75.0, 25.0));
    }

    #[test]
    fn composite_transforms() {
        let (data, info) = build();
        let mut r = Rec::default();
        assert!(outline(&data, &info, 2, None, &mut r));
        assert_eq!(component_count(&data, &info, 2), 2);
        let ops: String = r.pts.iter().map(|p| p.0).collect();
        assert_eq!(ops, "MLLLLZMLLLLZ");
        // First component: x*1.5+10, y*0.5+20.
        assert_eq!(r.pts[0], ('M', 10.0, 20.0));
        assert_eq!(r.pts[2], ('L', 160.0, 70.0));
        // Second component: scaled by 0.5, point-matching offset ignored.
        assert_eq!(r.pts[8], ('L', 50.0, 50.0));
    }

    #[test]
    fn truncated_glyphs_do_not_panic() {
        let (data, info) = build();
        for cut in 0..data.len() {
            let d = &data[..cut];
            for g in 0..4 {
                let _ = outline(d, &info, g, None, &mut Rec::default());
                let _ = component_count(d, &info, g);
            }
        }
    }
}
