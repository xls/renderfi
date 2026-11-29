//! Variable fonts (OpenType font variations) for TrueType outlines.
//!
//! - `fvar`: the axes (weight `wght`, width `wdth`, slant `slnt`, italic
//!   `ital`, optical size `opsz`, and any others) with their ranges.
//! - `avar`: how a value on an axis maps to the normalized range -1..1.
//! - `gvar`: how far every point of a glyph moves for a place in that
//!   range. Points a variation leaves out move by interpolation (IUP).
//! - `HVAR`: how the advance widths change. Without it, the advance comes
//!   from the moved "phantom" points of `gvar`.
//!
//! CFF2 outlines (variable CFF) are not read. A font instance holds the
//! normalized coordinates; the default instance has none and costs nothing.

use crate::font::{Tab, TableDir};
use crate::reader::*;

/// One axis of a variable font (`fvar`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    /// The axis tag, like `*b"wght"`.
    pub tag: [u8; 4],
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

/// The variation tables of a font.
#[derive(Clone, Debug, Default)]
pub(crate) struct VarTables {
    pub axes: Vec<Axis>,
    pub avar: Option<Tab>,
    pub gvar: Option<Tab>,
    pub hvar: Option<Tab>,
}

pub(crate) fn parse(data: &[u8], dir: &TableDir) -> VarTables {
    let Some(fvar) = dir.find(data, b"fvar") else { return VarTables::default() };
    let f = fvar.get(data);
    let (Some(off), Some(count), Some(size)) = (u16_at(f, 4), u16_at(f, 8), u16_at(f, 10)) else { return VarTables::default() };
    let fixed = |o: usize| u32_at(f, o).map(|v| v as i32 as f32 / 65536.0);
    let mut axes = Vec::new();
    for i in 0..count.min(64) as usize {
        let o = off as usize + i * size.max(20) as usize;
        let (Some(tag), Some(min), Some(default), Some(max)) = (tag_at(f, o), fixed(o + 4), fixed(o + 8), fixed(o + 12)) else { break };
        if min <= default && default <= max {
            axes.push(Axis { tag, min, default, max });
        }
    }
    if axes.is_empty() {
        return VarTables::default();
    }
    VarTables { axes, avar: dir.find(data, b"avar"), gvar: dir.find(data, b"gvar"), hvar: dir.find(data, b"HVAR") }
}

/// The normalized coordinates (-1..1 per axis, after `avar`) of the axis
/// values `settings`; axes not named keep their default (0).
pub(crate) fn normalize(data: &[u8], t: &VarTables, settings: &[([u8; 4], f32)]) -> Vec<f32> {
    let mut coords: Vec<f32> = t
        .axes
        .iter()
        .map(|a| {
            let v = settings.iter().rev().find(|s| s.0 == a.tag).map_or(a.default, |s| s.1).clamp(a.min, a.max.max(a.min));
            if v < a.default {
                (v - a.default) / (a.default - a.min)
            } else if v > a.default {
                (v - a.default) / (a.max - a.default)
            } else {
                0.0
            }
        })
        .collect();
    if let Some(avar) = t.avar.map(|t| t.get(data)) {
        let mut o = 8;
        for c in coords.iter_mut().take(u16_at(avar, 6).unwrap_or(0) as usize) {
            let Some(n) = u16_at(avar, o) else { break };
            let pairs: Vec<(f32, f32)> = (0..n as usize).filter_map(|k| Some((f2dot14_at(avar, o + 2 + 4 * k)?, f2dot14_at(avar, o + 4 + 4 * k)?))).collect();
            *c = map_segments(*c, &pairs);
            o += 2 + 4 * n as usize;
        }
    }
    // (rounded to F2Dot14, as the format stores them)
    coords.iter_mut().for_each(|c| *c = (*c * 16384.0).round() / 16384.0);
    coords
}

fn map_segments(v: f32, pairs: &[(f32, f32)]) -> f32 {
    if pairs.len() < 3 {
        return v;
    }
    for w in pairs.windows(2) {
        let ((a, am), (b, bm)) = (w[0], w[1]);
        if v <= b {
            if v < a || b == a {
                return am;
            }
            return am + (v - a) / (b - a) * (bm - am);
        }
    }
    pairs.last().map_or(v, |p| p.1)
}

/// How much a region with these (start, peak, end) values per axis counts
/// at `coords`: 0 to 1.
fn region_scalar(coords: &[f32], axis: impl Fn(usize) -> Option<(f32, f32, f32)>, n: usize) -> f32 {
    let mut s = 1.0;
    for i in 0..n {
        let Some((start, peak, end)) = axis(i) else { return 0.0 };
        if peak == 0.0 || start > peak || peak > end || (start < 0.0 && end > 0.0) {
            continue;
        }
        let v = coords.get(i).copied().unwrap_or(0.0);
        if v == peak {
            continue;
        }
        if v <= start || v >= end {
            return 0.0;
        }
        s *= if v < peak { (v - start) / (peak - start) } else { (end - v) / (end - peak) };
    }
    s
}

// ---- gvar ------------------------------------------------------------------------

/// The point numbers of a packed list (`None`: all points).
fn packed_points(d: &[u8], o: &mut usize) -> Option<Option<Vec<u16>>> {
    let first = u8_at(d, *o)?;
    *o += 1;
    let count = if first & 0x80 != 0 {
        let c = ((first as usize & 0x7F) << 8) | u8_at(d, *o)? as usize;
        *o += 1;
        c
    } else {
        first as usize
    };
    if count == 0 {
        return Some(None);
    }
    let mut out = Vec::with_capacity(count);
    let mut last = 0u16;
    while out.len() < count {
        let control = u8_at(d, *o)?;
        *o += 1;
        let run = (control & 0x7F) as usize + 1;
        for _ in 0..run.min(count - out.len()) {
            let step = if control & 0x80 != 0 {
                let v = u16_at(d, *o)?;
                *o += 2;
                v
            } else {
                let v = u8_at(d, *o)? as u16;
                *o += 1;
                v
            };
            last = last.wrapping_add(step);
            out.push(last);
        }
    }
    Some(Some(out))
}

/// `count` packed deltas.
fn packed_deltas(d: &[u8], o: &mut usize, count: usize) -> Option<Vec<f32>> {
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let control = u8_at(d, *o)?;
        *o += 1;
        let run = (control & 0x3F) as usize + 1;
        for _ in 0..run.min(count - out.len()) {
            let v = match control & 0xC0 {
                0x80 => 0.0,
                0x40 => {
                    let v = i16_at(d, *o)? as f32;
                    *o += 2;
                    v
                }
                0xC0 => {
                    let v = u32_at(d, *o)? as i32 as f32;
                    *o += 4;
                    v
                }
                _ => {
                    let v = i8_at(d, *o)? as f32;
                    *o += 1;
                    v
                }
            };
            out.push(v);
        }
    }
    Some(out)
}

/// The moves of the `points.len()` points of glyph `gid` at `coords`, added
/// to `out` (one (dx, dy) per point). `points` are the default places, and
/// `ends` the last point of each contour (for interpolation; empty for a
/// composite glyph, whose "points" are its components). `None`: the data
/// is damaged, and `out` is left as it was (the default outline).
pub(crate) fn glyph_deltas(gvar: &[u8], gid: u16, coords: &[f32], points: &[(f32, f32)], ends: &[usize], out: &mut [(f32, f32)]) -> Option<()> {
    let mut moves = vec![(0.0f32, 0.0f32); out.len()];
    deltas_of(gvar, gid, coords, points, ends, &mut moves)?;
    if moves.iter().any(|d| !d.0.is_finite() || !d.1.is_finite()) {
        return None;
    }
    for (o, d) in out.iter_mut().zip(&moves) {
        o.0 += d.0;
        o.1 += d.1;
    }
    Some(())
}

fn deltas_of(gvar: &[u8], gid: u16, coords: &[f32], points: &[(f32, f32)], ends: &[usize], out: &mut [(f32, f32)]) -> Option<()> {
    let axis_count = u16_at(gvar, 4)? as usize;
    let shared_count = u16_at(gvar, 6)? as usize;
    let shared_off = u32_at(gvar, 8)? as usize;
    let glyph_count = u16_at(gvar, 12)?;
    let long = u16_at(gvar, 14)? & 1 != 0;
    let array = u32_at(gvar, 16)? as usize;
    if gid >= glyph_count {
        return Some(());
    }
    let at = |i: usize| if long { u32_at(gvar, 20 + 4 * i).map(|v| v as usize) } else { u16_at(gvar, 20 + 2 * i).map(|v| v as usize * 2) };
    let (start, end) = (at(gid as usize)?, at(gid as usize + 1)?);
    if end <= start {
        return Some(());
    }
    let g = slice(gvar, array + start, end - start)?;
    let n = points.len();
    let count_word = u16_at(g, 0)?;
    let tuples = (count_word & 0x0FFF) as usize;
    let mut data = u16_at(g, 2)? as usize;
    let shared_points = if count_word & 0x8000 != 0 { packed_points(g, &mut data)? } else { None };
    let mut head = 4;
    let mut touched = vec![false; n];
    let mut tmp = vec![(0.0f32, 0.0f32); n];
    for _ in 0..tuples {
        let size = u16_at(g, head)? as usize;
        let index = u16_at(g, head + 2)?;
        head += 4;
        let peak: Vec<f32> = if index & 0x8000 != 0 {
            let v = (0..axis_count).map(|i| f2dot14_at(g, head + 2 * i)).collect::<Option<Vec<_>>>()?;
            head += 2 * axis_count;
            v
        } else {
            let o = shared_off + (index & 0x0FFF) as usize * 2 * axis_count;
            if (index & 0x0FFF) as usize >= shared_count {
                return None;
            }
            (0..axis_count).map(|i| f2dot14_at(gvar, o + 2 * i)).collect::<Option<Vec<_>>>()?
        };
        let region: Option<(Vec<f32>, Vec<f32>)> = if index & 0x4000 != 0 {
            let s = (0..axis_count).map(|i| f2dot14_at(g, head + 2 * i)).collect::<Option<Vec<_>>>()?;
            let e = (0..axis_count).map(|i| f2dot14_at(g, head + 2 * (axis_count + i))).collect::<Option<Vec<_>>>()?;
            head += 4 * axis_count;
            Some((s, e))
        } else {
            None
        };
        let this = data;
        data += size;
        let scalar = region_scalar(
            coords,
            |i| {
                let p = *peak.get(i)?;
                Some(match &region {
                    Some((s, e)) => (*s.get(i)?, p, *e.get(i)?),
                    None => (p.min(0.0), p, p.max(0.0)),
                })
            },
            axis_count,
        );
        if scalar == 0.0 {
            continue;
        }
        let mut o = this;
        let own;
        let list = if index & 0x2000 != 0 {
            own = packed_points(g, &mut o)?;
            &own
        } else {
            &shared_points
        };
        let m = list.as_ref().map_or(n, Vec::len);
        let xs = packed_deltas(g, &mut o, m)?;
        let ys = packed_deltas(g, &mut o, m)?;
        match list {
            None => {
                for (i, d) in out.iter_mut().enumerate() {
                    d.0 += xs[i] * scalar;
                    d.1 += ys[i] * scalar;
                }
            }
            Some(list) => {
                touched.iter_mut().for_each(|t| *t = false);
                tmp.iter_mut().for_each(|t| *t = (0.0, 0.0));
                for (k, &p) in list.iter().enumerate() {
                    if let Some(t) = tmp.get_mut(p as usize) {
                        *t = (xs[k], ys[k]);
                        touched[p as usize] = true;
                    }
                }
                interpolate(points, ends, &touched, &mut tmp);
                for (d, t) in out.iter_mut().zip(&tmp) {
                    d.0 += t.0 * scalar;
                    d.1 += t.1 * scalar;
                }
            }
        }
    }
    Some(())
}

/// Interpolate the moves of the points no delta names (IUP), contour by
/// contour, from the nearest named points before and after them.
fn interpolate(points: &[(f32, f32)], ends: &[usize], touched: &[bool], d: &mut [(f32, f32)]) {
    let mut first = 0;
    for &end in ends {
        if end >= points.len() || end < first {
            break;
        }
        let range = first..=end;
        let named: Vec<usize> = range.clone().filter(|&i| touched[i]).collect();
        if named.is_empty() {
            first = end + 1;
            continue;
        }
        if named.len() == 1 {
            let v = d[named[0]];
            for i in range.clone() {
                if !touched[i] {
                    d[i] = v;
                }
            }
            first = end + 1;
            continue;
        }
        for (k, &a) in named.iter().enumerate() {
            let b = named[(k + 1) % named.len()];
            // the points after a, up to b (round the end of the contour)
            let mut i = if a == end { first } else { a + 1 };
            while i != b {
                for axis in 0..2 {
                    let get = |p: (f32, f32)| if axis == 0 { p.0 } else { p.1 };
                    let (pa, pb, pi) = (get(points[a]), get(points[b]), get(points[i]));
                    let (da, db) = (get(d[a]), get(d[b]));
                    let (lo, hi, dlo, dhi) = if pa <= pb { (pa, pb, da, db) } else { (pb, pa, db, da) };
                    let v = if pi <= lo {
                        dlo
                    } else if pi >= hi {
                        dhi
                    } else if hi == lo {
                        dlo
                    } else {
                        dlo + (pi - lo) / (hi - lo) * (dhi - dlo)
                    };
                    if axis == 0 {
                        d[i].0 = v
                    } else {
                        d[i].1 = v
                    }
                }
                i = if i == end { first } else { i + 1 };
            }
        }
        first = end + 1;
    }
}

// ---- HVAR ------------------------------------------------------------------------

/// The change of the advance of `gid` at `coords`, in font units. `None`:
/// the font has no usable HVAR.
pub(crate) fn advance_delta(hvar: &[u8], gid: u16, coords: &[f32]) -> Option<f32> {
    let store = u32_at(hvar, 4)? as usize;
    let map = u32_at(hvar, 8)? as usize;
    let (outer, inner) = if map == 0 { (0, gid as usize) } else { delta_set_index(hvar.get(map..)?, gid as usize)? };
    store_delta(hvar.get(store..)?, outer, inner, coords)
}

fn delta_set_index(m: &[u8], i: usize) -> Option<(usize, usize)> {
    let format = u8_at(m, 0)?;
    let entry = u8_at(m, 1)?;
    let (count, data) = if format == 0 { (u16_at(m, 2)? as usize, 4) } else { (u32_at(m, 2)? as usize, 6) };
    if count == 0 {
        return None;
    }
    let size = ((entry >> 4) & 3) as usize + 1;
    let bits = (entry & 0xF) as u32 + 1;
    let o = data + size * i.min(count - 1);
    let mut v = 0u32;
    for k in 0..size {
        v = (v << 8) | u8_at(m, o + k)? as u32;
    }
    Some(((v >> bits) as usize, (v & ((1 << bits) - 1)) as usize))
}

/// One delta of an ItemVariationStore at `coords`.
pub(crate) fn store_delta(s: &[u8], outer: usize, inner: usize, coords: &[f32]) -> Option<f32> {
    let regions = s.get(u32_at(s, 2)? as usize..)?;
    let count = u16_at(s, 6)? as usize;
    if outer >= count {
        return Some(0.0);
    }
    let item = s.get(u32_at(s, 8 + 4 * outer)? as usize..)?;
    let items = u16_at(item, 0)? as usize;
    let words = u16_at(item, 2)?;
    let region_count = u16_at(item, 4)? as usize;
    if inner >= items {
        return Some(0.0);
    }
    let long = words & 0x8000 != 0;
    let wc = (words & 0x7FFF) as usize;
    let row = if long { 4 * wc + 2 * (region_count - wc.min(region_count)) } else { 2 * wc + (region_count - wc.min(region_count)) };
    let base = 6 + 2 * region_count + row * inner;
    let axis_count = u16_at(regions, 0)? as usize;
    let region_total = u16_at(regions, 2)? as usize;
    let mut sum = 0.0;
    let mut o = base;
    for k in 0..region_count {
        let delta = match (long, k < wc) {
            (true, true) => {
                let v = u32_at(item, o)? as i32 as f32;
                o += 4;
                v
            }
            (true, false) | (false, true) => {
                let v = i16_at(item, o)? as f32;
                o += 2;
                v
            }
            (false, false) => {
                let v = i8_at(item, o)? as f32;
                o += 1;
                v
            }
        };
        let r = u16_at(item, 6 + 2 * k)? as usize;
        if r >= region_total || delta == 0.0 {
            continue;
        }
        let ro = 4 + r * axis_count * 6;
        let scalar = region_scalar(coords, |i| Some((f2dot14_at(regions, ro + 6 * i)?, f2dot14_at(regions, ro + 6 * i + 2)?, f2dot14_at(regions, ro + 6 * i + 4)?)), axis_count);
        sum += delta * scalar;
    }
    Some(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn be16(v: &mut Vec<u8>, x: u16) {
        v.extend_from_slice(&x.to_be_bytes());
    }

    #[test]
    fn segment_map() {
        let pairs = [(-1.0, -1.0), (0.0, 0.0), (0.5, 0.8), (1.0, 1.0)];
        assert_eq!(map_segments(0.25, &pairs), 0.4);
        assert_eq!(map_segments(0.75, &pairs), 0.9);
        assert_eq!(map_segments(-0.5, &pairs), -0.5);
    }

    #[test]
    fn packed_point_and_delta_runs() {
        // 3 points: 1, 3, 4 (byte runs, cumulative)
        let d = [3u8, 2, 1, 2, 1];
        let mut o = 0;
        assert_eq!(packed_points(&d, &mut o), Some(Some(vec![1, 3, 4])));
        // all points
        let mut o = 0;
        assert_eq!(packed_points(&[0u8], &mut o), Some(None));
        // deltas: two bytes (5, -3), then two zeros, then one word (300)
        let d = [0x01u8, 5, 0xFD, 0x81, 0x40, 0x01, 0x2C];
        let mut o = 0;
        assert_eq!(packed_deltas(&d, &mut o, 5), Some(vec![5.0, -3.0, 0.0, 0.0, 300.0]));
    }

    #[test]
    fn untouched_points_are_interpolated() {
        // a square; only the corners 0 and 2 move
        let pts = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let mut d = [(0.0, 0.0), (0.0, 0.0), (10.0, 20.0), (0.0, 0.0)];
        interpolate(&pts, &[3], &[true, false, true, false], &mut d);
        // point 1 is at x of point 2 (moves 10 in x) and y of point 0 (0 in y)
        assert_eq!(d[1], (10.0, 0.0));
        assert_eq!(d[3], (0.0, 20.0));
    }

    /// A gvar with one glyph of 2 points (+4 phantom points) and one
    /// tuple at wght peak 1.0 that moves every point by (10, 0).
    #[test]
    fn gvar_tuple_scales_with_the_coordinate() {
        let mut g = Vec::new();
        be16(&mut g, 1); // major
        be16(&mut g, 0);
        be16(&mut g, 1); // axis count
        be16(&mut g, 0); // shared tuples
        g.extend_from_slice(&24u32.to_be_bytes()); // shared tuples offset
        be16(&mut g, 1); // glyph count
        be16(&mut g, 0); // short offsets
        g.extend_from_slice(&24u32.to_be_bytes()); // data array
        let mut glyph = Vec::new();
        be16(&mut glyph, 1); // one tuple
        be16(&mut glyph, 10); // data offset
        be16(&mut glyph, 4); // data size
        be16(&mut glyph, 0x8000); // embedded peak
        be16(&mut glyph, 0x4000); // peak 1.0
        // serialized: x deltas: 6 bytes of 10; y deltas: zeros
        glyph.extend_from_slice(&[0x05, 10, 10, 10, 10, 10, 10, 0x85]);
        let _ = &mut glyph;
        // fix the size: 1 control + 6 bytes + 1 control
        glyph[4..6].copy_from_slice(&8u16.to_be_bytes());
        be16(&mut g, 0);
        be16(&mut g, (glyph.len() / 2) as u16 + (glyph.len() % 2) as u16);
        g.extend_from_slice(&glyph);
        if glyph.len() % 2 == 1 {
            g.push(0);
        }
        let points = [(0.0, 0.0), (50.0, 50.0), (0.0, 0.0), (100.0, 0.0), (0.0, 0.0), (0.0, 0.0)];
        let mut out = [(0.0, 0.0); 6];
        glyph_deltas(&g, 0, &[0.5], &points, &[1], &mut out).unwrap();
        assert_eq!(out[0], (5.0, 0.0));
        assert_eq!(out[3], (5.0, 0.0));
        let mut out = [(0.0, 0.0); 6];
        glyph_deltas(&g, 0, &[-0.5], &points, &[1], &mut out).unwrap();
        assert_eq!(out[1], (0.0, 0.0), "the other side of the axis does not move");
    }
}
