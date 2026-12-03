//! `text-decoration-skip-ink`: underlines and overlines leave a gap where
//! the ink of a glyph crosses them (the descenders of g, j, p, q, y), as
//! browsers draw them.
//!
//! The gaps are found on the CPU when the decoration lines are made with
//! the layout: per glyph, where its outline crosses the band of the line.
//! The line is then cut into pieces, each a rectangle (or a wave) of the
//! display list, so every backend draws the same. What a glyph covers in
//! a band is kept per font, glyph, size and band: a new layout of the same
//! text reads the outlines once. An idle frame makes no lines at all.

use rf_text::{FontCollection, FontId, GlyphId, OutlineSink, PositionedGlyph};
use rf_util::FastMap;

/// The most bands kept; past it the cache starts over.
const MAX_ENTRIES: usize = 1 << 14;

/// Steps a curve of an outline is cut into.
const CURVE_STEPS: u32 = 8;

/// A glyph at a size and a band: (font, glyph, size bits, band top and
/// bottom in 1/16 px from the baseline, y down).
type BandKey = (u32, u32, u32, i32, i32);

/// What the glyphs cover in the bands of decoration lines.
#[derive(Default)]
pub(crate) struct InkCache {
    /// The left and right edge of the ink in the band, in px from the
    /// glyph's origin (None: no ink there).
    map: FastMap<BandKey, Option<(f32, f32)>>,
}

impl InkCache {
    /// How many bands are kept.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// The x range (from the glyph's origin) where glyph `glyph` of
    /// `font` at `size` px has ink between `top` and `bottom` (px from the
    /// baseline, y down). None: no ink there (or no outline).
    pub fn ink(&mut self, fonts: &FontCollection, font: FontId, glyph: GlyphId, size: f32, top: f32, bottom: f32) -> Option<(f32, f32)> {
        let q = |v: f32| (v * 16.0).round() as i32;
        let key = (font.0, glyph.0 as u32, size.to_bits(), q(top), q(bottom));
        if let Some(&v) = self.map.get(&key) {
            return v;
        }
        // (the band of the key, so the answer does not depend on which
        // band of the key came first)
        let v = band_ink(fonts, font, glyph, size, key.3 as f32 / 16.0, key.4 as f32 / 16.0);
        if self.map.len() >= MAX_ENTRIES {
            self.map.clear();
        }
        self.map.insert(key, v);
        v
    }

    /// The pieces of the line from `x0` to `x1` (px, text coordinates)
    /// that are clear of the ink of `glyphs` in the band `top..bottom`
    /// (text coordinates, y down), with `gap` px of room on each side of
    /// the ink. Pieces shorter than half a pixel are left out.
    #[allow(clippy::too_many_arguments)]
    pub fn clear_pieces(&mut self, fonts: &FontCollection, glyphs: &[PositionedGlyph], x0: f32, x1: f32, top: f32, bottom: f32, gap: f32, out: &mut Vec<(f32, f32)>) {
        out.clear();
        let mut cuts: Vec<(f32, f32)> = Vec::new();
        for g in glyphs {
            // (a glyph wholly left or right of the line: its ink cannot reach it)
            if g.x > x1 + g.size * 2.0 || g.x < x0 - g.size * 2.0 {
                continue;
            }
            if let Some((a, z)) = self.ink(fonts, g.font, g.glyph, g.size, top - g.y, bottom - g.y) {
                cuts.push((g.x + a - gap, g.x + z + gap));
            }
        }
        rf_util::sort::sort_by(&mut cuts, |a, b| a.0.total_cmp(&b.0));
        let mut at = x0;
        for (a, z) in cuts {
            if a > at {
                push_piece(out, at, a.min(x1));
            }
            at = at.max(z);
            if at >= x1 {
                break;
            }
        }
        push_piece(out, at, x1);
    }
}

fn push_piece(out: &mut Vec<(f32, f32)>, a: f32, z: f32) {
    if z - a >= 0.5 {
        out.push((a, z));
    }
}

/// [`InkCache::ink`] without the cache: the outline, flattened, cut to
/// the band.
fn band_ink(fonts: &FontCollection, font: FontId, glyph: GlyphId, size: f32, top: f32, bottom: f32) -> Option<(f32, f32)> {
    let em = fonts.get(font)?.metrics().units_per_em.max(1) as f32;
    let k = size / em;
    if !(k > 0.0 && k.is_finite()) {
        return None;
    }
    // font units are y up: the band from the baseline, in units
    let mut sink = Band { lo: -bottom / k, hi: -top / k, at: (0.0, 0.0), start: (0.0, 0.0), min: f32::INFINITY, max: f32::NEG_INFINITY };
    if !fonts.outline(font, glyph, &rf_text::Fit::default(), &mut sink) {
        return None;
    }
    (sink.min <= sink.max).then_some((sink.min * k, sink.max * k))
}

/// Takes an outline and keeps the leftmost and rightmost x of its parts
/// that are in the band `lo..hi` (font units, y up).
struct Band {
    lo: f32,
    hi: f32,
    at: (f32, f32),
    start: (f32, f32),
    min: f32,
    max: f32,
}

impl Band {
    fn segment(&mut self, (x0, y0): (f32, f32), (x1, y1): (f32, f32)) {
        let mut take = |x: f32| {
            self.min = self.min.min(x);
            self.max = self.max.max(x);
        };
        if y0 == y1 {
            if y0 >= self.lo && y0 <= self.hi {
                take(x0);
                take(x1);
            }
            return;
        }
        // the part of the segment between the two heights
        let (ta, tb) = ((self.lo - y0) / (y1 - y0), (self.hi - y0) / (y1 - y0));
        let (t0, t1) = (ta.min(tb).max(0.0), ta.max(tb).min(1.0));
        if t0 > t1 {
            return;
        }
        take(x0 + (x1 - x0) * t0);
        take(x0 + (x1 - x0) * t1);
    }

    fn to(&mut self, p: (f32, f32)) {
        let from = self.at;
        self.segment(from, p);
        self.at = p;
    }
}

impl OutlineSink for Band {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at = (x, y);
        self.start = (x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.to((x, y));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (sx, sy) = self.at;
        for i in 1..=CURVE_STEPS {
            let t = i as f32 / CURVE_STEPS as f32;
            let u = 1.0 - t;
            self.to((u * u * sx + 2.0 * u * t * cx + t * t * x, u * u * sy + 2.0 * u * t * cy + t * t * y));
        }
    }

    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        let (sx, sy) = self.at;
        for i in 1..=CURVE_STEPS {
            let t = i as f32 / CURVE_STEPS as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.to((a * sx + b * c1x + c * c2x + d * x, a * sy + b * c1y + c * c2y + d * y));
        }
    }

    fn close(&mut self) {
        let start = self.start;
        self.to(start);
    }
}

#[cfg(test)]
mod tests {
    use super::Band;
    use rf_text::OutlineSink;

    #[test]
    fn a_band_keeps_the_ink_inside_it() {
        // a square from (0, -100) to (50, 0) in font units: a descender
        let mut b = Band { lo: -60.0, hi: -40.0, at: (0.0, 0.0), start: (0.0, 0.0), min: f32::INFINITY, max: f32::NEG_INFINITY };
        b.move_to(0.0, -100.0);
        b.line_to(50.0, -100.0);
        b.line_to(50.0, 0.0);
        b.line_to(0.0, 0.0);
        b.close();
        assert_eq!((b.min, b.max), (0.0, 50.0));
        // a band below it: nothing
        let mut b = Band { lo: -200.0, hi: -150.0, at: (0.0, 0.0), start: (0.0, 0.0), min: f32::INFINITY, max: f32::NEG_INFINITY };
        b.move_to(0.0, -100.0);
        b.line_to(50.0, -100.0);
        b.close();
        assert!(b.min > b.max);
    }
}
