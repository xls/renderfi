//! Colour glyphs made of layers: the `COLR` table (versions 0 and 1) with
//! the colours of `CPAL`.
//!
//! Version 0: a glyph is a stack of outline glyphs, each in one palette
//! colour. Version 1: a glyph is a graph of paints (solid colours, linear,
//! radial and sweep gradients, transforms, glyph clips, layers and composite
//! modes). Both are walked by [`paint`], which calls a [`ColorPainter`]; the
//! renderer implements the painter and makes the pixels.
//!
//! Variable fonts: the variable paint formats are read like their fixed
//! twins (the default instance). Palette 0 is used.
//!
//! All coordinates are font units, y up.

use crate::reader::*;
use crate::{Brush, ColorPainter, ColorStop, CompositeMode, Extend, GlyphId};

/// Paints nested deeper than this are not drawn (guards against cycles).
const MAX_DEPTH: u32 = 32;
/// Most paints one glyph may visit (guards against graphs that fan out).
const MAX_PAINTS: u32 = 1 << 16;
/// The palette index that means "the text colour".
const FOREGROUND: u16 = 0xFFFF;

/// Where the parts of a `COLR` table are (offsets inside the table).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Colr {
    /// Version 0 base glyph records: offset and count.
    base: (usize, usize),
    /// Version 0 layer records: offset and count.
    layers: (usize, usize),
    /// Version 1 lists (0: none).
    base_list: usize,
    layer_list: usize,
    clip_list: usize,
}

pub(crate) fn parse(colr: &[u8]) -> Option<Colr> {
    let version = u16_at(colr, 0)?;
    let mut out = Colr {
        base: (u32_at(colr, 4)? as usize, u16_at(colr, 2)? as usize),
        layers: (u32_at(colr, 8)? as usize, u16_at(colr, 12)? as usize),
        ..Colr::default()
    };
    if version >= 1 {
        out.base_list = u32_at(colr, 14).unwrap_or(0) as usize;
        out.layer_list = u32_at(colr, 18).unwrap_or(0) as usize;
        out.clip_list = u32_at(colr, 22).unwrap_or(0) as usize;
    }
    Some(out)
}

/// Binary search in records of `size` bytes that start with a glyph id.
fn find_record(d: &[u8], start: usize, count: usize, size: usize, glyph: u16) -> Option<usize> {
    let (mut lo, mut hi) = (0usize, count);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let rec = start.checked_add(mid.checked_mul(size)?)?;
        match u16_at(d, rec)?.cmp(&glyph) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => return Some(rec),
        }
    }
    None
}

impl Colr {
    /// The version 1 paint of `glyph`: offset of its paint table.
    fn v1_paint(&self, colr: &[u8], glyph: u16) -> Option<usize> {
        if self.base_list == 0 {
            return None;
        }
        let n = u32_at(colr, self.base_list)? as usize;
        let rec = find_record(colr, self.base_list + 4, n, 6, glyph)?;
        self.base_list.checked_add(u32_at(colr, rec + 2)? as usize)
    }

    /// The version 0 layers of `glyph`: first layer index and count.
    fn v0_layers(&self, colr: &[u8], glyph: u16) -> Option<(usize, usize)> {
        let rec = find_record(colr, self.base.0, self.base.1, 6, glyph)?;
        Some((u16_at(colr, rec + 2)? as usize, u16_at(colr, rec + 4)? as usize))
    }

    pub(crate) fn has_glyph(&self, colr: &[u8], glyph: u16) -> bool {
        self.v1_paint(colr, glyph).is_some() || self.v0_layers(colr, glyph).is_some()
    }

    /// The clip box of a version 1 glyph (x0, y0, x1, y1), if it has one.
    pub(crate) fn clip_box(&self, colr: &[u8], glyph: u16) -> Option<[f32; 4]> {
        if self.clip_list == 0 {
            return None;
        }
        let list = self.clip_list;
        let n = u32_at(colr, list + 1)? as usize;
        let (mut lo, mut hi) = (0usize, n);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let rec = list + 5 + 7 * mid;
            if u16_at(colr, rec + 2)? < glyph {
                lo = mid + 1;
            } else if u16_at(colr, rec)? > glyph {
                hi = mid;
            } else {
                let b = list.checked_add(u24_at(colr, rec + 4)? as usize)?;
                let v = |i: usize| i16_at(colr, b + 1 + 2 * i).map(f32::from);
                return Some([v(0)?, v(1)?, v(2)?, v(3)?]);
            }
        }
        None
    }
}

/// One colour of palette 0 as straight 0xAARRGGBB with `alpha` applied.
/// Index 0xFFFF is `foreground`. A missing colour is opaque black.
fn color(cpal: &[u8], index: u16, alpha: f32, foreground: u32) -> u32 {
    let c = if index == FOREGROUND {
        foreground
    } else {
        (|| {
            let entries = u16_at(cpal, 2)?;
            let records = u32_at(cpal, 8)? as usize;
            let first = u16_at(cpal, 12)? as usize;
            if index >= entries {
                return None;
            }
            // stored as blue, green, red, alpha
            let b = slice(cpal, records.checked_add(4 * (first + index as usize))?, 4)?;
            Some(u32::from_be_bytes([b[3], b[2], b[1], b[0]]))
        })()
        .unwrap_or(0xFF00_0000)
    };
    let a = ((c >> 24) as f32 * alpha.clamp(0.0, 1.0)).round() as u32;
    (a << 24) | (c & 0x00FF_FFFF)
}

struct Walker<'a> {
    colr: &'a [u8],
    cpal: &'a [u8],
    info: &'a Colr,
    foreground: u32,
    painter: &'a mut dyn ColorPainter,
    /// Paints visited so far.
    work: u32,
}

/// Paint `glyph` into `painter`. False: the glyph has no colour layers.
pub(crate) fn paint(colr: &[u8], cpal: &[u8], info: &Colr, glyph: u16, foreground: u32, painter: &mut dyn ColorPainter) -> bool {
    let mut w = Walker { colr, cpal, info, foreground, painter, work: 0 };
    if let Some(p) = info.v1_paint(colr, glyph) {
        let clip = info.clip_box(colr, glyph);
        if let Some(b) = clip {
            w.painter.push_clip_box(b);
        }
        w.paint(p, 0);
        if clip.is_some() {
            w.painter.pop_clip();
        }
        return true;
    }
    let Some((first, count)) = info.v0_layers(colr, glyph) else { return false };
    for i in first..(first + count).min(info.layers.1) {
        let rec = info.layers.0 + 4 * i;
        let (Some(g), Some(pal)) = (u16_at(colr, rec), u16_at(colr, rec + 2)) else { break };
        w.painter.push_clip_glyph(GlyphId(g));
        w.painter.fill(&Brush::Solid(color(cpal, pal, 1.0, foreground)));
        w.painter.pop_clip();
    }
    true
}

/// Angles are stored as half turns.
fn degrees(d: &[u8], o: usize) -> Option<f32> {
    f2dot14_at(d, o).map(|v| v * 180.0)
}

fn fword(d: &[u8], o: usize) -> Option<f32> {
    i16_at(d, o).map(f32::from)
}

/// `m` done around the point (cx, cy).
fn around(m: [f32; 6], cx: f32, cy: f32) -> [f32; 6] {
    [m[0], m[1], m[2], m[3], cx - m[0] * cx - m[2] * cy + m[4], cy - m[1] * cx - m[3] * cy + m[5]]
}

impl Walker<'_> {
    fn paint(&mut self, p: usize, depth: u32) {
        self.work += 1;
        if depth > MAX_DEPTH || self.work > MAX_PAINTS {
            return;
        }
        // a malformed paint draws nothing
        let _ = self.paint_inner(p, depth);
    }

    /// The paint an Offset24 at `p + at` points to.
    fn child(&self, p: usize, at: usize) -> Option<usize> {
        p.checked_add(u24_at(self.colr, p + at)? as usize)
    }

    fn transformed(&mut self, p: usize, depth: u32, t: [f32; 6]) -> Option<()> {
        let child = self.child(p, 1)?;
        self.painter.push_transform(t);
        self.paint(child, depth + 1);
        self.painter.pop_transform();
        Some(())
    }

    fn paint_inner(&mut self, p: usize, depth: u32) -> Option<()> {
        let d = self.colr;
        let format = u8_at(d, p)?;
        match format {
            // layers
            1 => {
                let n = u8_at(d, p + 1)? as usize;
                let first = u32_at(d, p + 2)? as usize;
                let list = self.info.layer_list;
                if list == 0 {
                    return None;
                }
                let total = u32_at(d, list)? as usize;
                for i in first..first.checked_add(n)?.min(total) {
                    let child = list.checked_add(u32_at(d, list + 4 + 4 * i)? as usize)?;
                    self.paint(child, depth + 1);
                }
            }
            // solid
            2 | 3 => {
                let c = color(self.cpal, u16_at(d, p + 1)?, f2dot14_at(d, p + 3)?, self.foreground);
                self.painter.fill(&Brush::Solid(c));
            }
            // linear gradient
            4 | 5 => {
                let (stops, extend) = self.color_line(self.child(p, 1)?, format == 5)?;
                let v = |i: usize| fword(d, p + 4 + 2 * i);
                let (p0, p1, p2) = ([v(0)?, v(1)?], [v(2)?, v(3)?], [v(4)?, v(5)?]);
                // p2 turns the gradient: the end point is p1 projected on
                // the line through p0 at a right angle to p0 -> p2
                let (dx, dy) = (p2[0] - p0[0], p2[1] - p0[1]);
                let (px, py) = (dy, -dx);
                let len = px * px + py * py;
                if len == 0.0 || p0 == p1 {
                    // no direction: the last colour everywhere
                    self.painter.fill(&Brush::Solid(stops.last()?.color));
                    return Some(());
                }
                let k = ((p1[0] - p0[0]) * px + (p1[1] - p0[1]) * py) / len;
                let end = [p0[0] + k * px, p0[1] + k * py];
                self.painter.fill(&Brush::Linear { p0, p1: end, stops: &stops, extend });
            }
            // radial gradient
            6 | 7 => {
                let (stops, extend) = self.color_line(self.child(p, 1)?, format == 7)?;
                let c0 = [fword(d, p + 4)?, fword(d, p + 6)?];
                let r0 = u16_at(d, p + 8)? as f32;
                let c1 = [fword(d, p + 10)?, fword(d, p + 12)?];
                let r1 = u16_at(d, p + 14)? as f32;
                self.painter.fill(&Brush::Radial { c0, r0, c1, r1, stops: &stops, extend });
            }
            // sweep gradient
            8 | 9 => {
                let (stops, extend) = self.color_line(self.child(p, 1)?, format == 9)?;
                let center = [fword(d, p + 4)?, fword(d, p + 6)?];
                let (start, end) = (degrees(d, p + 8)? + 180.0, degrees(d, p + 10)? + 180.0);
                self.painter.fill(&Brush::Sweep { center, start_angle: start, end_angle: end, stops: &stops, extend });
            }
            // an outline glyph filled with a paint
            10 => {
                let child = self.child(p, 1)?;
                self.painter.push_clip_glyph(GlyphId(u16_at(d, p + 4)?));
                self.paint(child, depth + 1);
                self.painter.pop_clip();
            }
            // another colour glyph
            11 => {
                let glyph = u16_at(d, p + 1)?;
                let child = self.info.v1_paint(d, glyph)?;
                let clip = self.info.clip_box(d, glyph);
                if let Some(b) = clip {
                    self.painter.push_clip_box(b);
                }
                self.paint(child, depth + 1);
                if clip.is_some() {
                    self.painter.pop_clip();
                }
            }
            // transforms
            12 | 13 => {
                let t = self.child(p, 4)?;
                let v = |i: usize| u32_at(d, t + 4 * i).map(|v| v as i32 as f32 / 65536.0);
                self.transformed(p, depth, [v(0)?, v(1)?, v(2)?, v(3)?, v(4)?, v(5)?])?;
            }
            14 | 15 => self.transformed(p, depth, [1.0, 0.0, 0.0, 1.0, fword(d, p + 4)?, fword(d, p + 6)?])?,
            16..=23 => {
                let uniform = format >= 20;
                let sx = f2dot14_at(d, p + 4)?;
                let (sy, rest) = if uniform { (sx, p + 6) } else { (f2dot14_at(d, p + 6)?, p + 8) };
                let mut t = [sx, 0.0, 0.0, sy, 0.0, 0.0];
                if matches!(format, 18 | 19 | 22 | 23) {
                    t = around(t, fword(d, rest)?, fword(d, rest + 2)?);
                }
                self.transformed(p, depth, t)?;
            }
            24..=27 => {
                let (sin, cos) = degrees(d, p + 4)?.to_radians().sin_cos();
                let mut t = [cos, sin, -sin, cos, 0.0, 0.0];
                if format >= 26 {
                    t = around(t, fword(d, p + 6)?, fword(d, p + 8)?);
                }
                self.transformed(p, depth, t)?;
            }
            28..=31 => {
                let (x, y) = (degrees(d, p + 4)?.to_radians().tan(), degrees(d, p + 6)?.to_radians().tan());
                let mut t = [1.0, y, -x, 1.0, 0.0, 0.0];
                if format >= 30 {
                    t = around(t, fword(d, p + 8)?, fword(d, p + 10)?);
                }
                self.transformed(p, depth, t)?;
            }
            // composite: the source over the backdrop with a blend mode
            32 => {
                let source = self.child(p, 1)?;
                let mode = composite_mode(u8_at(d, p + 4)?)?;
                let backdrop = self.child(p, 5)?;
                self.painter.push_layer(CompositeMode::SrcOver);
                self.paint(backdrop, depth + 1);
                self.painter.push_layer(mode);
                self.paint(source, depth + 1);
                self.painter.pop_layer();
                self.painter.pop_layer();
            }
            _ => return None,
        }
        Some(())
    }

    /// The stops of a colour line, sorted by offset.
    fn color_line(&self, at: usize, variable: bool) -> Option<(Vec<ColorStop>, Extend)> {
        let d = self.colr;
        let extend = match u8_at(d, at)? {
            1 => Extend::Repeat,
            2 => Extend::Reflect,
            _ => Extend::Pad,
        };
        let n = u16_at(d, at + 1)? as usize;
        let size = if variable { 10 } else { 6 };
        let mut stops = Vec::with_capacity(n.min(256));
        for i in 0..n {
            let s = at + 3 + size * i;
            let c = color(self.cpal, u16_at(d, s + 2)?, f2dot14_at(d, s + 4)?, self.foreground);
            stops.push(ColorStop { offset: f2dot14_at(d, s)?, color: c });
        }
        if stops.is_empty() {
            return None;
        }
        rf_util::sort::sort_by(&mut stops, |a, b| a.offset.total_cmp(&b.offset));
        Some((stops, extend))
    }
}

fn composite_mode(v: u8) -> Option<CompositeMode> {
    use CompositeMode::*;
    const MODES: [CompositeMode; 28] = [
        Clear, Src, Dest, SrcOver, DestOver, SrcIn, DestIn, SrcOut, DestOut, SrcAtop, DestAtop, Xor, Plus, Screen, Overlay, Darken, Lighten,
        ColorDodge, ColorBurn, HardLight, SoftLight, Difference, Exclusion, Multiply, Hue, Saturation, Color, Luminosity,
    ];
    MODES.get(v as usize).copied()
}
