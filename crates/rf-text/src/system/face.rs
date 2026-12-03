//! What the index needs from one face: names, style values and the code
//! points of the cmap. No outlines and no layout tables are read.

use crate::font::{self, Cmap, CmapKind};
use crate::reader::*;

/// One parsed face. `cov` is (start, length) in the range buffer it was
/// parsed into.
pub(crate) struct RawFace {
    pub index: u32,
    pub family: String,
    pub weight: u16,
    pub bits: u16,
    pub cov: (u32, u32),
}

/// Face flags as stored in `RawFace::bits` and in the cache. The width
/// class (1..=9) sits in bits 4..8.
pub(crate) const ITALIC: u16 = 1;
pub(crate) const MONOSPACE: u16 = 2;
pub(crate) const COLOR: u16 = 4;
pub(crate) const WIDTH_SHIFT: u16 = 4;

/// No face may give more ranges than this (hostile tables).
const MAX_RANGES: usize = 1 << 17;

/// The faces of one file and their ranges.
#[derive(Default)]
pub(crate) struct FileFaces {
    pub faces: Vec<RawFace>,
    pub ranges: Vec<(u32, u32)>,
    /// Coverage already walked in this file: (cmap offset, glyph count) -> ranges.
    /// The faces of a collection often share one cmap table.
    seen: Vec<((usize, u16), (u32, u32))>,
}

impl FileFaces {
    /// Parse every face of a font file. Bad faces are left out.
    pub fn parse(data: &[u8]) -> FileFaces {
        let mut out = FileFaces::default();
        for index in 0..font::face_count(data) {
            if let Some(face) = out.face(data, index) {
                out.faces.push(face);
            }
        }
        out
    }

    /// Parse one face. Its ranges are added to `self.ranges`.
    pub fn face(&mut self, data: &[u8], index: u32) -> Option<RawFace> {
        let dir = font::table_dir(data, index).ok()?;
        // The same tables `Font` needs, so every indexed face can be loaded.
        let head = dir.find(data, b"head")?.get(data);
        if u16_at(head, 18)? == 0 {
            return None;
        }
        let num_glyphs = u16_at(dir.find(data, b"maxp")?.get(data), 4)?;
        dir.find(data, b"hhea")?;
        dir.find(data, b"hmtx")?;
        let family = font::family_name(dir.find(data, b"name")?.get(data))?;
        if family.is_empty() {
            return None;
        }

        let Style { weight, width, italic, monospace } = style(data, &dir);
        let color = [b"COLR", b"CBDT", b"sbix", b"SVG "].iter().any(|tag| dir.find(data, tag).is_some());
        // colour bitmaps this crate cannot decode (iOS's emoji font): the
        // face is left out, so its characters go to the next face or to
        // the cluster fallback (which draws them with the system)
        if let Some(sbix) = dir.find(data, b"sbix")
            && !crate::bitmap::sbix_drawable(sbix.get(data), num_glyphs)
        {
            return None;
        }

        let cov = match dir.find(data, b"cmap").and_then(|t| font::select_cmap(data, t)) {
            Some(cmap) => {
                let key = (cmap.tab.off, num_glyphs);
                match self.seen.iter().find(|(k, _)| *k == key) {
                    Some((_, cov)) => *cov,
                    None => {
                        let start = self.ranges.len();
                        cmap_ranges(data, &cmap, num_glyphs, &mut self.ranges);
                        let cov = (start as u32, (self.ranges.len() - start) as u32);
                        self.seen.push((key, cov));
                        cov
                    }
                }
            }
            None => (0, 0),
        };
        let bits = (italic as u16 * ITALIC)
            | (monospace as u16 * MONOSPACE)
            | (color as u16 * COLOR)
            | (width << WIDTH_SHIFT);
        Some(RawFace { index, family, weight, bits, cov })
    }
}

/// The style values of a face.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Style {
    /// 1..=1000 (400: regular, 700: bold).
    pub weight: u16,
    /// The width class, 1..=9 (5: normal).
    pub width: u16,
    pub italic: bool,
    pub monospace: bool,
}

impl Default for Style {
    fn default() -> Self {
        Style { weight: 400, width: 5, italic: false, monospace: false }
    }
}

/// Read the style values from `OS/2`, `head` and `post`.
pub(crate) fn style(data: &[u8], dir: &font::TableDir) -> Style {
    let mac_style = dir.find(data, b"head").and_then(|t| u16_at(t.get(data), 44)).unwrap_or(0);
    let os2 = dir.find(data, b"OS/2").map_or(&[][..], |t| t.get(data));
    let weight = match u16_at(os2, 4) {
        // Some old fonts store 1..=9 for 100..=900.
        Some(w @ 1..=9) => w * 100,
        Some(w @ 10..=1000) => w,
        Some(w) if w > 1000 => 1000,
        _ if mac_style & 1 != 0 => 700,
        _ => 400,
    };
    let width = u16_at(os2, 6).filter(|w| (1..=9).contains(w)).unwrap_or(5);
    let italic = match u16_at(os2, 62) {
        Some(sel) => sel & 0x201 != 0,
        None => mac_style & 2 != 0,
    };
    let fixed_pitch = dir.find(data, b"post").and_then(|t| u32_at(t.get(data), 12)).is_some_and(|v| v != 0);
    // PANOSE: Latin text family (2) with proportion "monospaced" (9).
    let panose_mono = u8_at(os2, 32) == Some(2) && u8_at(os2, 35) == Some(9);
    Style { weight, width, italic, monospace: fixed_pitch || panose_mono }
}

/// Collects code point ranges at the end of a buffer, merged while they
/// come in order. `finish` sorts and merges the rest.
struct Ranges<'a> {
    out: &'a mut Vec<(u32, u32)>,
    base: usize,
    sorted: bool,
    /// Highest code point taken (127 for Mac Roman subtables).
    max: u32,
}

impl Ranges<'_> {
    #[inline]
    fn add(&mut self, start: u32, end: u32) {
        let end = end.min(self.max);
        if start > end {
            return;
        }
        if let Some(last) = self.out[self.base..].last_mut() {
            if start >= last.0 && start <= last.1.saturating_add(1) {
                last.1 = last.1.max(end);
                return;
            }
            if start < last.0 {
                self.sorted = false;
            }
        }
        if self.out.len() - self.base < MAX_RANGES {
            self.out.push((start, end));
        }
    }

    fn finish(self) {
        if self.sorted {
            return;
        }
        let tail = &mut self.out[self.base..];
        rf_util::sort::sort(tail);
        let mut w = 0;
        for r in 1..tail.len() {
            if tail[r].0 <= tail[w].1.saturating_add(1) {
                tail[w].1 = tail[w].1.max(tail[r].1);
            } else {
                w += 1;
                tail[w] = tail[r];
            }
        }
        let keep = self.base + (w + 1).min(tail.len());
        self.out.truncate(keep);
    }
}

/// Add the code points of `cmap` that have a glyph (not 0, below
/// `num_glyphs`) to `out`, as sorted and merged ranges. Gives the same
/// answers as `font::cmap_lookup` for well-formed tables.
fn cmap_ranges(data: &[u8], cmap: &Cmap, num_glyphs: u16, out: &mut Vec<(u32, u32)>) {
    let s = cmap.tab.get(data);
    let base = out.len();
    let mut r = Ranges { out, base, sorted: true, max: if cmap.mac { 127 } else { 0x10FFFF } };
    let _ = match cmap.kind {
        CmapKind::Format4 => walk4(s, num_glyphs, &mut r),
        CmapKind::Format12 => walk12(s, num_glyphs, &mut r),
        CmapKind::Format0 => walk_array(0, 256, num_glyphs, &mut r, |i| u8_at(s, 6 + i).map(u16::from)),
        CmapKind::Format6 => match (u16_at(s, 6), u16_at(s, 8)) {
            (Some(first), Some(count)) => {
                walk_array(first as u32, count as u32, num_glyphs, &mut r, |i| u16_at(s, 10 + 2 * i))
            }
            _ => None,
        },
    };
    if cmap.symbol {
        // Symbol fonts: U+F000 + byte is also found as the byte itself.
        let n = r.out.len();
        for i in base..n {
            let (a, b) = r.out[i];
            if b >= 0xF000 && a <= 0xF0FF {
                r.add(a.max(0xF000) - 0xF000, b.min(0xF0FF) - 0xF000);
            }
        }
    }
    r.finish();
}

/// A plain glyph array (formats 0 and 6): `count` code points from `first`.
fn walk_array(first: u32, count: u32, num_glyphs: u16, r: &mut Ranges, glyph: impl Fn(usize) -> Option<u16>) -> Option<()> {
    for i in 0..count {
        let g = glyph(i as usize)?;
        if g != 0 && g < num_glyphs {
            r.add(first + i, first + i);
        }
    }
    Some(())
}

/// Format 4: segments of the 16 bit plane. At most 65536 steps in total,
/// because every code point is looked at once.
fn walk4(s: &[u8], num_glyphs: u16, r: &mut Ranges) -> Option<()> {
    let segx2 = u16_at(s, 6)? as usize;
    let seg = segx2 / 2;
    let (ends, starts, deltas, offsets) = (14, 16 + segx2, 16 + 2 * segx2, 16 + 3 * segx2);
    // The first code point no earlier segment has claimed.
    let mut next = 0u32;
    for i in 0..seg {
        let end = u16_at(s, ends + 2 * i)? as u32;
        let seg_start = u16_at(s, starts + 2 * i)? as u32;
        let delta = u16_at(s, deltas + 2 * i)?;
        let ro = u16_at(s, offsets + 2 * i)? as usize;
        let start = seg_start.max(next);
        if start > end {
            continue;
        }
        next = end + 1;
        // Collect runs of code points that have a glyph.
        let mut run: Option<u32> = None;
        for c in start..=end {
            let g = if ro == 0 {
                (c as u16).wrapping_add(delta)
            } else {
                // The glyph array must be read: a 0 there means "no glyph".
                match u16_at(s, offsets + 2 * i + ro + 2 * (c - seg_start) as usize) {
                    Some(0) | None => 0,
                    Some(g) => g.wrapping_add(delta),
                }
            };
            if g != 0 && g < num_glyphs {
                run.get_or_insert(c);
            } else if let Some(a) = run.take() {
                r.add(a, c - 1);
            }
        }
        if let Some(a) = run {
            r.add(a, end);
        }
    }
    Some(())
}

/// Format 12: groups of (first code point, last code point, first glyph).
/// One step per group, not per code point.
fn walk12(s: &[u8], num_glyphs: u16, r: &mut Ranges) -> Option<()> {
    let n = (u32_at(s, 12)? as usize).min(s.len().saturating_sub(16) / 12);
    let glyphs = num_glyphs as u32;
    for g in s.get(16..16 + 12 * n)?.as_chunks::<12>().0 {
        let start = u32::from_be_bytes([g[0], g[1], g[2], g[3]]);
        let end = u32::from_be_bytes([g[4], g[5], g[6], g[7]]);
        let glyph = u32::from_be_bytes([g[8], g[9], g[10], g[11]]);
        if start > end || start > r.max || glyph >= glyphs {
            continue;
        }
        // Glyph 0 means "no glyph": skip the first code point then.
        let lo = start + (glyph == 0) as u32;
        // Stop where the glyph ids run past the glyph count.
        let hi = end.min(start.saturating_add(glyphs - 1 - glyph));
        r.add(lo, hi);
    }
    Some(())
}
