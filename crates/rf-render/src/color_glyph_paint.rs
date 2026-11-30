//! `COLR` layers (version 0 and 1) drawn in Rust, for builds without
//! fatmap: GPU-only native builds and the web. Without it such builds drew
//! no layered emoji at all, and on Windows every emoji was blank (Segoe UI
//! Emoji has layers). With fatmap, `color_glyph_vector.rs` draws them.
//!
//! Each clip is a coverage mask (the rasterizer of `raster.rs`); a fill
//! paints the brush where all open clips cover. Layers are buffers of
//! premultiplied colour that are put onto the one below with their
//! composite mode. The four modes that are not separable (hue, saturation,
//! color, luminosity) blend like normal: no emoji font uses them.

use super::layer_box;
use crate::glyph::GlyphMask;
use crate::raster::{Path2D, PathSink, build_path, path_coverage};
use crate::{PathVerb, Transform, invert, map_point, mul};
use rf_text::{Brush, ColorPainter, ColorStop, CompositeMode, Extend, Font, GlyphId};

/// Premultiplied red, green, blue and alpha, 0 to 1.
type Px = [f32; 4];

struct Painter<'a> {
    font: &'a Font,
    size: (u32, u32),
    /// Font units to pixels, for each open transform.
    transforms: Vec<Transform>,
    /// The coverage of each open clip.
    clips: Vec<Vec<f32>>,
    /// The open layers and how each goes onto the one below.
    layers: Vec<(Vec<Px>, CompositeMode)>,
}

impl Painter<'_> {
    fn top(&self) -> Transform {
        *self.transforms.last().expect("the base transform")
    }

    fn clip(&mut self, path: &Path2D) {
        let t = self.top();
        self.clips.push(path_coverage(self.size.0, self.size.1, path, &t));
    }
}

impl ColorPainter for Painter<'_> {
    fn push_transform(&mut self, t: [f32; 6]) {
        self.transforms.push(mul(&self.top(), &t));
    }
    fn pop_transform(&mut self) {
        if self.transforms.len() > 1 {
            self.transforms.pop();
        }
    }
    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        let path = Path2D::new();
        self.font.outline(glyph, &mut PathSink(&path));
        self.clip(&path);
    }
    fn push_clip_box(&mut self, b: [f32; 4]) {
        use PathVerb::*;
        let path = build_path(&[MoveTo(b[0], b[1]), LineTo(b[2], b[1]), LineTo(b[2], b[3]), LineTo(b[0], b[3]), Close]);
        self.clip(&path);
    }
    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill(&mut self, brush: &Brush) {
        let Some(back) = invert(&self.top()) else { return };
        let w = self.size.0 as usize;
        let Some((layer, _)) = self.layers.last_mut() else { return };
        for (i, dst) in layer.iter_mut().enumerate() {
            let cover = self.clips.iter().fold(1.0, |c, m| c * m[i]);
            if cover <= 0.0 {
                continue;
            }
            let (x, y) = map_point(&back, (i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
            let src = brush_at(brush, x, y);
            let a = src[3] * cover;
            for c in 0..4 {
                dst[c] = src[c] * cover + dst[c] * (1.0 - a);
            }
        }
    }

    fn push_layer(&mut self, mode: CompositeMode) {
        self.layers.push((vec![[0.0; 4]; self.size.0 as usize * self.size.1 as usize], mode));
    }

    fn pop_layer(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        let (top, mode) = self.layers.pop().expect("checked");
        let (below, _) = self.layers.last_mut().expect("checked");
        for (d, s) in below.iter_mut().zip(&top) {
            *d = composite(mode, *s, *d);
        }
    }
}

/// The colour of a straight 0xAARRGGBB colour, premultiplied.
fn premultiplied(c: u32) -> Px {
    let ch = |shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
    let a = ch(24);
    [ch(16) * a, ch(8) * a, ch(0) * a, a]
}

/// The colour of the stops at `t` (after `extend`).
fn stop_color(stops: &[ColorStop], t: f32, extend: Extend) -> Px {
    let t = match extend {
        Extend::Pad => t.clamp(0.0, 1.0),
        Extend::Repeat => t - t.floor(),
        Extend::Reflect => {
            let v = t.rem_euclid(2.0);
            if v > 1.0 { 2.0 - v } else { v }
        }
    };
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return [0.0; 4] };
    if t <= first.offset {
        return premultiplied(first.color);
    }
    for pair in stops.windows(2) {
        let (s0, s1) = (pair[0], pair[1]);
        if t <= s1.offset {
            let k = if s1.offset > s0.offset { (t - s0.offset) / (s1.offset - s0.offset) } else { 1.0 };
            let (c0, c1) = (premultiplied(s0.color), premultiplied(s1.color));
            return std::array::from_fn(|c| c0[c] + (c1[c] - c0[c]) * k);
        }
    }
    premultiplied(last.color)
}

/// The colour of a brush at (x, y) in its own space (font units, y up).
fn brush_at(brush: &Brush, x: f32, y: f32) -> Px {
    match *brush {
        Brush::Solid(c) => premultiplied(c),
        Brush::Linear { p0, p1, stops, extend } => {
            let (dx, dy) = (p1[0] - p0[0], p1[1] - p0[1]);
            let len = (dx * dx + dy * dy).max(1.0e-12);
            stop_color(stops, ((x - p0[0]) * dx + (y - p0[1]) * dy) / len, extend)
        }
        Brush::Radial { c0, r0, c1, r1, stops, extend } => {
            // the largest t whose circle (c0 + t (c1 - c0), r0 + t (r1 - r0))
            // goes through the point, with a radius of 0 or more
            let (cdx, cdy, dr) = (c1[0] - c0[0], c1[1] - c0[1], r1 - r0);
            let (px, py) = (x - c0[0], y - c0[1]);
            let a = cdx * cdx + cdy * cdy - dr * dr;
            let b = px * cdx + py * cdy + r0 * dr;
            let c = px * px + py * py - r0 * r0;
            let ok = |t: f32| r0 + t * dr >= 0.0;
            let t = if a.abs() < 1.0e-6 {
                (b.abs() > 1.0e-9).then(|| c / (2.0 * b)).filter(|t| ok(*t))
            } else {
                let disc = b * b - a * c;
                (disc >= 0.0).then(|| {
                    let root = disc.sqrt();
                    let (t0, t1) = ((b + root) / a, (b - root) / a);
                    let (hi, lo) = (t0.max(t1), t0.min(t1));
                    if ok(hi) { Some(hi) } else { Some(lo).filter(|t| ok(*t)) }
                })
                .flatten()
            };
            t.map_or([0.0; 4], |t| stop_color(stops, t, extend))
        }
        Brush::Sweep { center, start_angle, end_angle, stops, extend } => {
            let angle = (y - center[1]).atan2(x - center[0]).to_degrees().rem_euclid(360.0);
            let span = end_angle - start_angle;
            if span.abs() < 1.0e-6 {
                let s = if angle < start_angle { stops.first() } else { stops.last() };
                return s.map_or([0.0; 4], |s| premultiplied(s.color));
            }
            stop_color(stops, (angle - start_angle) / span, extend)
        }
    }
}

/// `s` put onto `d` with `mode` (premultiplied colours).
fn composite(mode: CompositeMode, s: Px, d: Px) -> Px {
    use CompositeMode::*;
    let (sa, da) = (s[3], d[3]);
    // Porter-Duff: the share of the source and of the destination
    let porter_duff = |fs: f32, fd: f32| -> Px { std::array::from_fn(|c| (s[c] * fs + d[c] * fd).min(1.0)) };
    let blend: fn(f32, f32) -> f32 = match mode {
        Clear => return [0.0; 4],
        Src => return s,
        Dest => return d,
        SrcOver => return porter_duff(1.0, 1.0 - sa),
        DestOver => return porter_duff(1.0 - da, 1.0),
        SrcIn => return porter_duff(da, 0.0),
        DestIn => return porter_duff(0.0, sa),
        SrcOut => return porter_duff(1.0 - da, 0.0),
        DestOut => return porter_duff(0.0, 1.0 - sa),
        SrcAtop => return porter_duff(da, 1.0 - sa),
        DestAtop => return porter_duff(1.0 - da, sa),
        Xor => return porter_duff(1.0 - da, 1.0 - sa),
        Plus => return porter_duff(1.0, 1.0),
        Multiply => |s, d| s * d,
        Screen => |s, d| s + d - s * d,
        Overlay => |s, d| hard_light(d, s),
        Darken => f32::min,
        Lighten => f32::max,
        ColorDodge => |s, d| if d <= 0.0 { 0.0 } else if s >= 1.0 { 1.0 } else { (d / (1.0 - s)).min(1.0) },
        ColorBurn => |s, d| if d >= 1.0 { 1.0 } else if s <= 0.0 { 0.0 } else { 1.0 - ((1.0 - d) / s).min(1.0) },
        HardLight => hard_light,
        SoftLight => |s, d| {
            if s <= 0.5 {
                d - (1.0 - 2.0 * s) * d * (1.0 - d)
            } else {
                let dd = if d <= 0.25 { ((16.0 * d - 12.0) * d + 4.0) * d } else { d.sqrt() };
                d + (2.0 * s - 1.0) * (dd - d)
            }
        },
        Difference => |s, d| (s - d).abs(),
        Exclusion => |s, d| s + d - 2.0 * s * d,
        Hue | Saturation | Color | Luminosity => |s, _| s,
    };
    // a blend mode: the blended colour where both are, each alone elsewhere
    let un = |p: Px, a: f32, c: usize| if a > 0.0 { (p[c] / a).min(1.0) } else { 0.0 };
    let mut out: Px = std::array::from_fn(|c| s[c] * (1.0 - da) + d[c] * (1.0 - sa) + sa * da * blend(un(s, sa, c), un(d, da, c)));
    out[3] = sa + da - sa * da;
    out
}

fn hard_light(s: f32, d: f32) -> f32 {
    if s <= 0.5 { d * 2.0 * s } else { let s = 2.0 * s - 1.0; d + s - d * s }
}

pub(super) fn layers(font: &Font, glyph: GlyphId, ppem: f32, color: u32, max_size: u32) -> Option<GlyphMask> {
    let (place, b) = layer_box(font, glyph, ppem, color, max_size)?;
    let size = ((b[2] - b[0]) as u32, (b[3] - b[1]) as u32);
    let mut painter = Painter { font, size, transforms: vec![place], clips: Vec::new(), layers: Vec::new() };
    painter.push_layer(CompositeMode::SrcOver);
    font.paint_color_glyph(glyph, color, &mut painter);
    // close layers a broken font left open
    while painter.layers.len() > 1 {
        painter.pop_layer();
    }
    let (base, _) = painter.layers.pop()?;
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let pixels = base.iter().map(|p| byte(p[3]) << 24 | byte(p[0]) << 16 | byte(p[1]) << 8 | byte(p[2])).collect();
    Some(GlyphMask { width: size.0, height: size.1, offset: [b[0], b[1]], pixels })
}

#[cfg(test)]
mod tests {
    use rf_text::{FontCollection, FontId, GlyphKind};

    fn font(name: &str) -> FontCollection {
        let path = format!("{}/../rf-text/tests/fonts/{name}-subset.ttf", env!("CARGO_MANIFEST_DIR"));
        let mut fc = FontCollection::new();
        fc.add(rf_text::Font::from_bytes(std::fs::read(path).unwrap()).unwrap());
        fc
    }

    /// The painter in Rust draws the layered emoji of a COLR v0 and a COLR
    /// v1 font with the pixels fatmap draws (the moons of the markers demo
    /// on Windows were blank in GPU-only builds: no fatmap, no layers).
    #[test]
    fn layers_in_rust_match_fatmap() {
        for name in ["TwemojiColrV0", "NotoColrV1"] {
            let fc = font(name);
            let f = fc.get(FontId(0)).unwrap();
            let mut drawn = 0;
            for ch in ['\u{1F600}', '\u{2764}', '\u{1F44D}', '\u{1F308}', '\u{1F311}', '\u{1F315}'] {
                let Some(g) = f.glyph_id(ch) else { continue };
                if f.glyph_kind(g) != GlyphKind::Layers {
                    continue;
                }
                for ppem in [14.0, 32.0] {
                    let ours = super::layers(f, g, ppem, 0xFF00_0000, 512).expect("pixels");
                    let theirs = super::super::vector::layers(f, g, ppem, 0xFF00_0000, 512).expect("pixels");
                    assert_eq!((ours.width, ours.height, ours.offset), (theirs.width, theirs.height, theirs.offset));
                    let ink = ours.pixels.iter().filter(|p| **p >> 24 > 0).count();
                    assert!(ink > ours.pixels.len() / 4, "{name} {ch:?} at {ppem}: {ink} of {} pixels drawn", ours.pixels.len());
                    // the same colours, but for the edges of shapes
                    let far = ours.pixels.iter().zip(&theirs.pixels).filter(|(a, b)| (0..4).any(|i| ((**a >> (i * 8)) & 0xFF).abs_diff((**b >> (i * 8)) & 0xFF) > 48)).count();
                    assert!(far * 10 <= ours.pixels.len(), "{name} {ch:?} at {ppem}: {far} of {} pixels differ", ours.pixels.len());
                    drawn += 1;
                }
            }
            assert!(drawn >= 2, "{name}: {drawn} layered glyphs tried");
        }
    }
}
