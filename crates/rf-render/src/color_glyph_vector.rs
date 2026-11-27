//! Colour glyphs made of vector shapes: `COLR` layers and SVG documents.
//! fatmap draws them (fills, gradients, clips, blend modes), so builds
//! without fatmap (the web) do not have this file: there such glyphs are
//! not drawn, and only picture glyphs (`CBDT`, `sbix`) show in colour.

use super::pixel_bounds;
use crate::fatmap::{KeptPaints, Path2D, PathSink, Surface, build_path, draw_path};
use crate::glyph::{GlyphMask, NO_BOUNDS, grow};
use crate::{FillRule, IDENTITY, Paint, Transform, invert, map_point, mul, svg};
use fatmap_sys as fm;
use rf_text::{Brush, ColorPainter, ColorStop, CompositeMode, Extend, Font, GlyphId, OutlineSink};

/// The pixels of a surface as a mask whose top left pixel is at `origin`.
fn mask_of(surface: &Surface, origin: [i32; 2]) -> GlyphMask {
    let (width, height) = (surface.width(), surface.height());
    let mut pixels = Vec::with_capacity(width as usize * height as usize);
    surface.rows().for_each(|row| pixels.extend_from_slice(row));
    GlyphMask { width, height, offset: origin, pixels }
}

// ---------------------------------------------------------------------------
// layers (COLR)

/// Tracks the bounds of an outline (control points included).
struct BoundsSink<'a> {
    bounds: &'a mut [f32; 4],
    t: Transform,
}

impl BoundsSink<'_> {
    fn add(&mut self, x: f32, y: f32) {
        let (x, y) = map_point(&self.t, x, y);
        grow(self.bounds, x, y);
    }
}

impl OutlineSink for BoundsSink<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.add(x, y)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.add(x, y)
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.add(cx, cy);
        self.add(x, y)
    }
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        self.add(c1x, c1y);
        self.add(c2x, c2y);
        self.add(x, y)
    }
    fn close(&mut self) {}
}

/// Finds the bounds of a layered glyph: every outline it clips to.
struct BoundsPainter<'a> {
    font: &'a Font,
    transforms: Vec<Transform>,
    bounds: [f32; 4],
}

impl ColorPainter for BoundsPainter<'_> {
    fn push_transform(&mut self, t: [f32; 6]) {
        let top = *self.transforms.last().unwrap_or(&IDENTITY);
        self.transforms.push(mul(&top, &t));
    }
    fn pop_transform(&mut self) {
        self.transforms.pop();
    }
    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        let t = *self.transforms.last().unwrap_or(&IDENTITY);
        self.font.outline(glyph, &mut BoundsSink { bounds: &mut self.bounds, t });
    }
    fn push_clip_box(&mut self, _: [f32; 4]) {}
    fn pop_clip(&mut self) {}
    fn fill(&mut self, _: &Brush) {}
    fn push_layer(&mut self, _: CompositeMode) {}
    fn pop_layer(&mut self) {}
}

enum Clip {
    Glyph(Path2D),
    Box([f32; 4]),
}

/// Draws a layered glyph with fatmap.
struct LayerPainter<'a> {
    font: &'a Font,
    size: (u32, u32),
    /// The open layers: surface, canvas, and how it goes onto the one below.
    layers: Vec<(Surface, *mut fm::fm2d_ctx, Option<i32>)>,
    /// Font units to pixels of the surface, for each open transform.
    transforms: Vec<Transform>,
    /// The open clips with the transform they were pushed in.
    clips: Vec<(Clip, Transform)>,
    paints: KeptPaints,
    /// Finished layers: fatmap may still read them.
    done: Vec<Surface>,
}

/// The fatmap operator of a composite mode. `None`: draws nothing (`Dest`).
fn composite_op(mode: CompositeMode) -> Option<i32> {
    use CompositeMode::*;
    // the order of fatmap's fm_composite_op
    Some(match mode {
        SrcOver => 0,
        SrcIn => 1,
        SrcOut => 2,
        SrcAtop => 3,
        DestOver => 4,
        DestIn => 5,
        DestOut => 6,
        DestAtop => 7,
        Plus => 8,
        Src => 9,
        Xor => 10,
        Clear => 11,
        Multiply => 12,
        Screen => 13,
        Overlay => 14,
        Darken => 15,
        Lighten => 16,
        ColorDodge => 17,
        ColorBurn => 18,
        HardLight => 19,
        SoftLight => 20,
        Difference => 21,
        Exclusion => 22,
        Hue => 23,
        Saturation => 24,
        Color => 25,
        Luminosity => 26,
        Dest => return None,
    })
}

fn extend_of(e: Extend) -> i32 {
    match e {
        Extend::Pad => fm::FM_EXTEND_PAD,
        Extend::Repeat => fm::FM_EXTEND_REPEAT,
        Extend::Reflect => fm::FM_EXTEND_REFLECT,
    }
}

/// The stops of a sweep from `start` to `end` degrees as stops of a full
/// turn that begins at angle 0 (what fatmap's conic gradient takes).
fn sweep_stops(stops: &[ColorStop], start: f32, end: f32, extend: Extend) -> Vec<(f32, u32)> {
    let (a0, a1) = (start / 360.0, end / 360.0);
    let span = a1 - a0;
    let (first, last) = (stops[0].color, stops[stops.len() - 1].color);
    if span.abs() < 1.0e-6 {
        // no sweep: a hard edge at the angle
        return vec![(0.0, first), (a0.clamp(0.0, 1.0), first), (a0.clamp(0.0, 1.0), last), (1.0, last)];
    }
    let mut out = Vec::new();
    match extend {
        Extend::Pad => {
            out.push((0.0, first));
            out.extend(stops.iter().map(|s| ((a0 + s.offset * span).clamp(0.0, 1.0), s.color)));
            out.push((1.0, last));
        }
        Extend::Repeat | Extend::Reflect => {
            // copies of the stops, one per span, until the turn is full
            let from = (-a0 / span).floor() as i32;
            let to = ((1.0 - a0) / span).ceil() as i32;
            for n in from.min(to)..from.max(to).min(from.min(to) + 64) {
                let flip = extend == Extend::Reflect && n.rem_euclid(2) == 1;
                let at = |o: f32| a0 + (n as f32 + if flip { 1.0 - o } else { o }) * span;
                let mut copy: Vec<(f32, u32)> = stops.iter().map(|s| (at(s.offset), s.color)).collect();
                if copy.first().map(|s| s.0) > copy.last().map(|s| s.0) {
                    copy.reverse();
                }
                out.extend(copy);
            }
            out.sort_by(|a, b| a.0.total_cmp(&b.0));
            out.retain(|s| (0.0..=1.0).contains(&s.0));
        }
    }
    out
}

impl LayerPainter<'_> {
    fn ctx(&self) -> *mut fm::fm2d_ctx {
        self.layers.last().expect("the base layer").1
    }

    fn top(&self) -> Transform {
        *self.transforms.last().expect("the base transform")
    }

    /// Make `brush` the fill paint. `place` maps the brush's coordinates to
    /// the canvas' user space.
    fn set_paint(&mut self, brush: &Brush, place: &Transform) {
        let ctx = self.ctx();
        let add = |p: *mut fm::fm2d_paint, stops: &mut dyn Iterator<Item = (f32, u32)>, extend: Extend| unsafe {
            for (offset, color) in stops {
                fm::fm2d_paint_add_stop(p, offset, color);
            }
            fm::fm2d_paint_set_extend(p, extend_of(extend));
            let m = fm::fm_affine { a: place[0], b: place[1], c: place[2], d: place[3], e: place[4], f: place[5] };
            fm::fm2d_paint_set_transform(p, &m);
            fm::fm2d_set_fill_paint(ctx, p);
            p
        };
        let plain = |stops: &[ColorStop]| stops.iter().map(|s| (s.offset, s.color)).collect::<Vec<_>>();
        let paint = unsafe {
            match *brush {
                Brush::Solid(c) => {
                    fm::fm2d_set_fill_color(ctx, c);
                    return;
                }
                Brush::Linear { p0, p1, stops, extend } => add(fm::fm2d_paint_linear(p0[0], p0[1], p1[0], p1[1]), &mut plain(stops).into_iter(), extend),
                Brush::Radial { c0, r0, c1, r1, stops, extend } => {
                    add(fm::fm2d_paint_radial(c0[0], c0[1], r0, c1[0], c1[1], r1), &mut plain(stops).into_iter(), extend)
                }
                Brush::Sweep { center, start_angle, end_angle, stops, extend } => {
                    let turn = sweep_stops(stops, start_angle, end_angle, extend);
                    add(fm::fm2d_paint_conic(0.0, center[0], center[1]), &mut turn.into_iter(), Extend::Pad)
                }
            }
        };
        self.paints.push(paint);
    }
}

fn set_transform(ctx: *mut fm::fm2d_ctx, t: &Transform) {
    unsafe { fm::fm2d_set_transform(ctx, t[0], t[1], t[2], t[3], t[4], t[5]) }
}

impl ColorPainter for LayerPainter<'_> {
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
        self.clips.push((Clip::Glyph(path), self.top()));
    }
    fn push_clip_box(&mut self, bounds: [f32; 4]) {
        self.clips.push((Clip::Box(bounds), self.top()));
    }
    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill(&mut self, brush: &Brush) {
        let ctx = self.ctx();
        let fill_in = self.top();
        // the innermost glyph is the shape to fill; all other clips clip it
        let shape = self.clips.iter().rposition(|(c, _)| matches!(c, Clip::Glyph(_)));
        unsafe {
            fm::fm2d_save(ctx);
            for (i, (clip, t)) in self.clips.iter().enumerate() {
                if Some(i) == shape {
                    continue;
                }
                set_transform(ctx, t);
                match clip {
                    Clip::Glyph(path) => fm::fm2d_clip_path(ctx, path.raw(), fm::FM_FILL_NONZERO),
                    Clip::Box(b) => {
                        fm::fm2d_begin_path(ctx);
                        fm::fm2d_rect(ctx, b[0], b[1], b[2] - b[0], b[3] - b[1]);
                        fm::fm2d_clip(ctx, fm::FM_FILL_NONZERO);
                    }
                }
            }
        }
        match shape {
            Some(i) => {
                // the outline sits in its own transform; the brush in the current one
                let t = self.clips[i].1;
                if let Some(back) = invert(&t) {
                    set_transform(ctx, &t);
                    self.set_paint(brush, &mul(&back, &fill_in));
                    let Clip::Glyph(path) = &self.clips[i].0 else { unreachable!() };
                    unsafe { fm::fm2d_fill_path(ctx, path.raw(), fm::FM_FILL_NONZERO) };
                }
            }
            None => {
                set_transform(ctx, &IDENTITY);
                self.set_paint(brush, &fill_in);
                unsafe { fm::fm2d_fill_rect(ctx, 0.0, 0.0, self.size.0 as f32, self.size.1 as f32) };
            }
        }
        unsafe { fm::fm2d_restore(ctx) };
    }

    fn push_layer(&mut self, mode: CompositeMode) {
        let mut surface = Surface::new(self.size.0, self.size.1);
        let ctx = unsafe {
            let ctx = fm::fm2d_create(surface.raw());
            fm::fm2d_clear(ctx, 0);
            ctx
        };
        self.layers.push((surface, ctx, composite_op(mode)));
    }

    fn pop_layer(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        let (surface, ctx, op) = self.layers.pop().expect("checked");
        let below = self.ctx();
        unsafe {
            fm::fm2d_flush(ctx);
            fm::fm2d_destroy(ctx);
            if let Some(op) = op {
                fm::fm2d_save(below);
                fm::fm2d_reset_transform(below);
                fm::fm2d_set_composite_op(below, op);
                fm::fm2d_draw_image(below, surface.raw_const(), 0.0, 0.0);
                fm::fm2d_restore(below);
            }
        }
        self.done.push(surface);
    }
}

pub(super) fn layers(font: &Font, glyph: GlyphId, ppem: f32, color: u32, max_size: u32) -> Option<GlyphMask> {
    let k = ppem / font.metrics().units_per_em.max(1) as f32;
    // bounds in font units (y up): the font's clip box, else the outlines
    let bounds = font.color_clip_box(glyph).or_else(|| {
        let mut p = BoundsPainter { font, transforms: Vec::new(), bounds: NO_BOUNDS };
        font.paint_color_glyph(glyph, color, &mut p);
        Some(p.bounds)
    })?;
    let b = pixel_bounds([bounds[0] * k, -bounds[3] * k, bounds[2] * k, -bounds[1] * k], max_size)?;
    let size = ((b[2] - b[0]) as u32, (b[3] - b[1]) as u32);
    let mut painter = LayerPainter {
        font,
        size,
        layers: Vec::new(),
        transforms: vec![[k, 0.0, 0.0, -k, -b[0] as f32, -b[1] as f32]],
        clips: Vec::new(),
        paints: KeptPaints::new(),
        done: Vec::new(),
    };
    painter.push_layer(CompositeMode::SrcOver);
    font.paint_color_glyph(glyph, color, &mut painter);
    // close layers a broken font left open
    while painter.layers.len() > 1 {
        painter.pop_layer();
    }
    let (surface, ctx, _) = painter.layers.pop()?;
    unsafe {
        fm::fm2d_flush(ctx);
        fm::fm2d_destroy(ctx);
        for p in painter.paints.drain(..) {
            fm::fm2d_paint_release(p);
        }
    }
    Some(mask_of(&surface, [b[0], b[1]]))
}

// ---------------------------------------------------------------------------
// SVG documents

/// The deflate data inside a gzip file.
fn gzip_body(d: &[u8]) -> Option<&[u8]> {
    let flags = *d.get(3)?;
    let mut at = 10;
    if flags & 4 != 0 {
        at += 2 + u16::from_le_bytes([*d.get(at)?, *d.get(at + 1)?]) as usize;
    }
    for bit in [8, 16] {
        if flags & bit != 0 {
            at += d.get(at..)?.iter().position(|&b| b == 0)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    d.get(at..)
}

pub(super) fn svg_glyph(font: &Font, glyph: GlyphId, ppem: f32, color: u32, max_size: u32) -> Option<GlyphMask> {
    /// Largest SVG document after unpacking.
    const LIMIT: usize = 16 << 20;
    let doc = font.svg_glyph(glyph)?;
    let unpacked;
    let doc = if doc.starts_with(&[0x1F, 0x8B]) {
        unpacked = rf_image::inflate::deflate(gzip_body(doc)?, doc.len() * 4, LIMIT).ok()?;
        &unpacked[..]
    } else {
        doc
    };
    let parsed = rf_svg::parse(std::str::from_utf8(doc).ok()?).ok()?;
    // SVG glyph units are font units, y down, from the pen position
    let k = ppem / font.metrics().units_per_em.max(1) as f32;
    let place: Transform = [k, 0.0, 0.0, k, 0.0, 0.0];
    let mut bounds = NO_BOUNDS;
    let items: Vec<_> = parsed
        .items
        .iter()
        .map(|it| {
            let t = mul(&place, &it.transform);
            let verbs = svg::verbs(&it.path);
            // the stroke reaches outside the path
            let pad = it.stroke.as_ref().map_or(0.0, |s| s.width.abs() * 0.5 * s.miter_limit.max(1.5));
            for v in &verbs {
                let mut add = |x: f32, y: f32| {
                    for (dx, dy) in [(-pad, -pad), (pad, pad), (-pad, pad), (pad, -pad)] {
                        let (x, y) = map_point(&t, x + dx, y + dy);
                        grow(&mut bounds, x, y);
                    }
                };
                match *v {
                    crate::PathVerb::MoveTo(x, y) | crate::PathVerb::LineTo(x, y) => add(x, y),
                    crate::PathVerb::QuadTo(a, b, x, y) => {
                        add(a, b);
                        add(x, y)
                    }
                    crate::PathVerb::CubicTo(a, b, c, d, x, y) => {
                        add(a, b);
                        add(c, d);
                        add(x, y)
                    }
                    crate::PathVerb::Close => {}
                }
            }
            (build_path(&verbs), t, it)
        })
        .collect();
    let b = pixel_bounds(bounds, max_size)?;
    let mut surface = Surface::new((b[2] - b[0]) as u32, (b[3] - b[1]) as u32);
    let mut paints = KeptPaints::new();
    let resolve = |p: &rf_svg::Paint, opacity: f32| svg::fade(&svg::paint(p).unwrap_or(Paint::Solid(color)), opacity);
    unsafe {
        let ctx = fm::fm2d_create(surface.raw());
        fm::fm2d_clear(ctx, 0);
        for (path, t, it) in &items {
            let t = [t[0], t[1], t[2], t[3], t[4] - b[0] as f32, t[5] - b[1] as f32];
            let fill: Option<(Paint, FillRule)> = it.fill.as_ref().map(|p| (resolve(p, it.opacity * it.fill_opacity), svg::fill_rule(it.fill_rule)));
            let stroke = it.stroke.as_ref().map(|s| (resolve(&s.paint, it.opacity * s.opacity), svg::stroke_style(s)));
            draw_path(ctx, path, &t, fill.as_ref(), stroke.as_ref(), &mut paints);
        }
        fm::fm2d_flush(ctx);
        fm::fm2d_destroy(ctx);
        for p in paints {
            fm::fm2d_paint_release(p);
        }
    }
    Some(mask_of(&surface, [b[0], b[1]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_stops_cover_the_turn() {
        let stops = [ColorStop { offset: 0.0, color: 1 }, ColorStop { offset: 1.0, color: 2 }];
        let pad = sweep_stops(&stops, 90.0, 180.0, Extend::Pad);
        assert_eq!(pad, [(0.0, 1), (0.25, 1), (0.5, 2), (1.0, 2)]);
        let rep = sweep_stops(&stops, 0.0, 90.0, Extend::Repeat);
        assert_eq!(rep.len(), 8);
        assert!(rep.windows(2).all(|w| w[0].0 <= w[1].0));
        let refl = sweep_stops(&stops, 0.0, 180.0, Extend::Reflect);
        assert_eq!(refl.iter().map(|s| s.1).collect::<Vec<_>>(), [1, 2, 2, 1]);
    }
}
