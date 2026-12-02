//! Colour glyphs stored as pictures: `CBDT`/`CBLC` (Google) and `sbix`
//! (Apple) bitmap strikes, and the documents of the `SVG ` table.
//!
//! This module only finds the data of a glyph. Decoding the PNG or drawing
//! the SVG is the renderer's job, so this crate needs no image decoder.

use crate::BitmapGlyph;
use crate::reader::*;

/// Most strikes looked at (real fonts have a handful).
const MAX_STRIKES: usize = 64;

/// The strike to use for `ppem`: the smallest one that is at least as
/// large, else the largest. `sizes` gives each strike's pixels per em
/// (0: skip that strike).
fn pick_strike(sizes: impl Iterator<Item = u16>, ppem: f32) -> Option<usize> {
    let mut best: Option<(usize, u16)> = None;
    for (i, size) in sizes.enumerate() {
        if size == 0 {
            continue;
        }
        let better = match best {
            None => true,
            Some((_, b)) => {
                let (enough, was_enough) = (size as f32 >= ppem, b as f32 >= ppem);
                if enough != was_enough {
                    enough
                } else if enough {
                    size < b
                } else {
                    size > b
                }
            }
        };
        if better {
            best = Some((i, size));
        }
    }
    best.map(|(i, _)| i)
}

/// The glyph's PNG in the best strike that has one. `size(s)` is the pixels
/// per em of strike `s`, `get(s)` its picture of the glyph.
fn best_strike<'a>(n: usize, ppem: f32, size: impl Fn(usize) -> u16, get: impl Fn(usize) -> Option<BitmapGlyph<'a>>) -> Option<BitmapGlyph<'a>> {
    let mut tried = [false; MAX_STRIKES];
    loop {
        let s = pick_strike((0..n).map(|s| if tried[s] { 0 } else { size(s) }), ppem)?;
        tried[s] = true;
        if let Some(g) = get(s) {
            return Some(g);
        }
    }
}

/// A glyph of a `CBLC` strike: where its data is in `CBDT`, its image
/// format, and the metrics the index gives for all glyphs (formats 2 and 5).
struct Located {
    start: usize,
    end: usize,
    image_format: u16,
    /// Offset in `CBLC` of shared big metrics.
    shared_metrics: Option<usize>,
}

fn locate(cblc: &[u8], strike: usize, glyph: u16) -> Option<Located> {
    let rec = 8 + 48 * strike;
    let array = u32_at(cblc, rec)? as usize;
    let count = u32_at(cblc, rec + 8)? as usize;
    for i in 0..count.min(4096) {
        let e = array + 8 * i;
        let (first, last) = (u16_at(cblc, e)?, u16_at(cblc, e + 2)?);
        if glyph < first || glyph > last {
            continue;
        }
        let sub = array.checked_add(u32_at(cblc, e + 4)? as usize)?;
        let (index_format, image_format) = (u16_at(cblc, sub)?, u16_at(cblc, sub + 2)?);
        let data = u32_at(cblc, sub + 4)? as usize;
        let n = (glyph - first) as usize;
        let (start, end, shared_metrics) = match index_format {
            1 => (u32_at(cblc, sub + 8 + 4 * n)? as usize, u32_at(cblc, sub + 12 + 4 * n)? as usize, None),
            2 => {
                let size = u32_at(cblc, sub + 8)? as usize;
                (size.checked_mul(n)?, size.checked_mul(n + 1)?, Some(sub + 12))
            }
            3 => (u16_at(cblc, sub + 8 + 2 * n)? as usize, u16_at(cblc, sub + 10 + 2 * n)? as usize, None),
            4 => {
                let pairs = u32_at(cblc, sub + 8)? as usize;
                let k = (0..pairs.min(65536)).find(|&k| u16_at(cblc, sub + 12 + 4 * k) == Some(glyph))?;
                (u16_at(cblc, sub + 14 + 4 * k)? as usize, u16_at(cblc, sub + 18 + 4 * k)? as usize, None)
            }
            5 => {
                let size = u32_at(cblc, sub + 8)? as usize;
                let ids = u32_at(cblc, sub + 20)? as usize;
                let k = (0..ids.min(65536)).find(|&k| u16_at(cblc, sub + 24 + 2 * k) == Some(glyph))?;
                (size.checked_mul(k)?, size.checked_mul(k + 1)?, Some(sub + 12))
            }
            _ => return None,
        };
        if end <= start {
            return None; // no picture for this glyph
        }
        return Some(Located { start: data.checked_add(start)?, end: data.checked_add(end)?, image_format, shared_metrics });
    }
    None
}

/// Number of strikes in a `CBLC` table.
fn cblc_strikes(cblc: &[u8]) -> usize {
    (u32_at(cblc, 4).unwrap_or(0) as usize).min(MAX_STRIKES)
}

/// True when some strike has a picture for `glyph`.
pub(crate) fn cbdt_has(cblc: &[u8], glyph: u16) -> bool {
    (0..cblc_strikes(cblc)).any(|s| locate(cblc, s, glyph).is_some())
}

/// The PNG of `glyph` in the strike that fits `ppem` best.
pub(crate) fn cbdt_glyph<'a>(cblc: &[u8], cbdt: &'a [u8], glyph: u16, ppem: f32) -> Option<BitmapGlyph<'a>> {
    let size = |s: usize| u8_at(cblc, 8 + 48 * s + 45).unwrap_or(0) as u16;
    best_strike(cblc_strikes(cblc), ppem, size, |s| {
        let at = locate(cblc, s, glyph)?;
        // metrics: height, width, bearing x, bearing y, ...
        let (metrics_in, metrics, png) = match at.image_format {
            17 => (cbdt, at.start, at.start + 5),
            18 => (cbdt, at.start, at.start + 8),
            19 => (cblc, at.shared_metrics?, at.start),
            _ => return None, // not a PNG
        };
        let len = u32_at(cbdt, png)? as usize;
        let data = slice(cbdt, png + 4, len.min(at.end.saturating_sub(png + 4)))?;
        Some(BitmapGlyph { data, ppem: size(s), left: i8_at(metrics_in, metrics + 2)? as f32, top: i8_at(metrics_in, metrics + 3)? as f32 })
    })
}

/// The data of `glyph` in strike `s` of an `sbix` table: (x, y, type, data).
fn sbix_data(sbix: &[u8], strike: usize, glyph: u16, num_glyphs: u16) -> Option<(i16, i16, [u8; 4], &[u8])> {
    let mut glyph = glyph;
    // a 'dupe' record points to another glyph: follow it a few times
    for _ in 0..4 {
        if glyph >= num_glyphs {
            return None;
        }
        let s = u32_at(sbix, 8 + 4 * strike)? as usize;
        let start = s.checked_add(u32_at(sbix, s + 4 + 4 * glyph as usize)? as usize)?;
        let end = s.checked_add(u32_at(sbix, s + 8 + 4 * glyph as usize)? as usize)?;
        if end < start.checked_add(8)? {
            return None;
        }
        let kind = tag_at(sbix, start + 4)?;
        let data = sbix.get(start + 8..end)?;
        if &kind == b"dupe" {
            glyph = u16_at(data, 0)?;
            continue;
        }
        return Some((i16_at(sbix, start)?, i16_at(sbix, start + 2)?, kind, data));
    }
    None
}

fn sbix_strikes(sbix: &[u8]) -> usize {
    (u32_at(sbix, 4).unwrap_or(0) as usize).min(MAX_STRIKES)
}

/// False when the bitmaps of an `sbix` table are in a format this crate
/// does not decode: the glyphs it has are not PNG (iOS's Apple Color Emoji
/// keeps them as `emjc`, a format of its own). The first glyphs with data
/// in the first strike decide; a table without any says true.
pub(crate) fn sbix_drawable(sbix: &[u8], num_glyphs: u16) -> bool {
    if sbix_strikes(sbix) == 0 {
        return true;
    }
    let mut seen = 0;
    for glyph in 0..num_glyphs {
        if let Some((_, _, kind, _)) = sbix_data(sbix, 0, glyph, num_glyphs) {
            if &kind == b"png " {
                return true;
            }
            seen += 1;
            if seen == 32 {
                return false;
            }
        }
    }
    seen == 0
}

pub(crate) fn sbix_has(sbix: &[u8], glyph: u16, num_glyphs: u16) -> bool {
    (0..sbix_strikes(sbix)).any(|s| sbix_data(sbix, s, glyph, num_glyphs).is_some_and(|d| &d.2 == b"png "))
}

/// The PNG of `glyph` in the `sbix` strike that fits `ppem` best.
pub(crate) fn sbix_glyph(sbix: &[u8], glyph: u16, num_glyphs: u16, ppem: f32) -> Option<BitmapGlyph<'_>> {
    let size = |s: usize| u32_at(sbix, 8 + 4 * s).and_then(|o| u16_at(sbix, o as usize)).unwrap_or(0);
    best_strike(sbix_strikes(sbix), ppem, size, |s| {
        let (x, y, kind, data) = sbix_data(sbix, s, glyph, num_glyphs)?;
        if &kind != b"png " {
            return None;
        }
        // the origin is the bottom left corner: the top needs the height,
        // which the PNG header has (bytes 20..24)
        let height = u32_at(data, 20)? as f32;
        Some(BitmapGlyph { data, ppem: size(s), left: x as f32, top: y as f32 + height })
    })
}

/// The SVG document that draws `glyph` (it may be gzip data).
pub(crate) fn svg_document(svg: &[u8], glyph: u16) -> Option<&[u8]> {
    let list = u32_at(svg, 2)? as usize;
    let n = u16_at(svg, list)? as usize;
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let rec = list + 2 + 12 * mid;
        if u16_at(svg, rec + 2)? < glyph {
            lo = mid + 1;
        } else if u16_at(svg, rec)? > glyph {
            hi = mid;
        } else {
            let off = list.checked_add(u32_at(svg, rec + 4)? as usize)?;
            return slice(svg, off, u32_at(svg, rec + 8)? as usize);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::pick_strike;

    #[test]
    fn nearest_strike() {
        let pick = |sizes: &[u16], ppem: f32| pick_strike(sizes.iter().copied(), ppem).map(|i| sizes[i]);
        assert_eq!(pick(&[20, 32, 40, 72, 96, 160], 16.0), Some(20));
        assert_eq!(pick(&[20, 32, 40, 72, 96, 160], 33.0), Some(40));
        assert_eq!(pick(&[160, 20, 96], 96.0), Some(96));
        assert_eq!(pick(&[20, 32], 500.0), Some(32), "nothing is large enough: the largest");
        assert_eq!(pick(&[0, 109], 12.0), Some(109));
        assert_eq!(pick(&[], 12.0), None);
    }
}

#[cfg(test)]
mod sbix_format_tests {
    use super::sbix_drawable;

    /// An `sbix` table with one strike and one record per glyph of `kinds`
    /// (an empty kind: no data for that glyph).
    fn sbix(kinds: &[&[u8; 4]]) -> Vec<u8> {
        let n = kinds.len();
        let mut t = vec![0, 1, 0, 1, 0, 0, 0, 1];
        t.extend(12u32.to_be_bytes()); // the strike's offset
        let strike = t.len();
        t.extend([0, 20, 0, 72]); // ppem, ppi
        let records = 4 + 4 * (n + 1);
        let mut at = records;
        let mut data = Vec::new();
        for k in kinds {
            t.extend((at as u32).to_be_bytes());
            if k != &b"    " {
                data.extend([0, 0, 0, 0]);
                data.extend(*k);
                data.extend([1, 2, 3]);
                at += 11;
            }
        }
        t.extend((at as u32).to_be_bytes());
        t.extend(data);
        assert_eq!(t.len(), strike + at);
        t
    }

    #[test]
    fn png_bitmaps_are_drawable_and_emjc_ones_are_not() {
        assert!(sbix_drawable(&sbix(&[b"    ", b"png "]), 2));
        assert!(sbix_drawable(&sbix(&[b"emjc", b"png "]), 2), "one PNG is enough");
        assert!(!sbix_drawable(&sbix(&[b"emjc", b"    ", b"emjc"]), 3));
        // no data at all: nothing speaks against it
        assert!(sbix_drawable(&sbix(&[b"    ", b"    "]), 2));
    }
}
