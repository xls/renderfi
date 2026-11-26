//! Colour glyphs (emoji): the pixels of one glyph in colour.
//!
//! A separate path from outline glyphs (`glyph.rs`): a colour glyph is
//! never hinted, never LCD-filtered and sits on whole pixels. Both backends
//! call [`rasterize`], so they show the same pixels: the GPU backends keep
//! them in the colour atlas, the CPU backend blends them itself.
//!
//! Three kinds (see `rf_text::GlyphKind`):
//! - layers (`COLR` version 0 and 1): fatmap fills the layer outlines with
//!   solid colours and gradients, with clips, transforms and blend modes;
//! - pictures (`CBDT`, `sbix`): the PNG of the nearest strike is decoded
//!   and scaled to the size (the mean of the area when made smaller);
//! - SVG documents: drawn with `rf_svg` and fatmap. A document that holds
//!   more than one glyph is drawn whole (a known gap).
//!
//! The text colour only matters for layers that ask for it and for
//! `currentColor` in SVG glyphs: it is part of the key just for such fonts.

use crate::fatmap::{KeptPaints, Path2D, PathSink, Surface, build_path, draw_path};
use crate::glyph::{GlyphMask, NO_BOUNDS, grow, round_i32};
use crate::{FillRule, GlyphInstance, IDENTITY, Paint, Transform, invert, map_point, mul, svg};
use fatmap_sys as fm;
use rf_text::{Brush, ColorPainter, ColorStop, CompositeMode, Extend, Font, FontCollection, FontId, GlyphId, GlyphKind, OutlineSink};

/// Names the pixels of one colour glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorGlyphKey {
    /// Without the drawing flags.
    pub font: FontId,
    pub glyph: GlyphId,
    /// Bits of the size in device pixels per em.
    pub size: u32,
    /// The text colour (straight 0xAARRGGBB). Only its alpha when the
    /// font's glyphs can not use the text colour: the glyph fades with the
    /// text, but its colours are its own.
    pub color: u32,
}

/// The key of `g` drawn in text of `color`, and the whole device pixel its
/// origin (the pen position on the baseline) is at.
pub fn place(fonts: &FontCollection, g: &GlyphInstance, scale: f32, color: u32) -> (ColorGlyphKey, [i32; 2]) {
    let uses_color = fonts.get(g.font).is_some_and(Font::color_uses_foreground);
    let color = if uses_color { color } else { color & 0xFF00_0000 };
    let key = ColorGlyphKey { font: g.font.face(), glyph: g.glyph, size: (g.size * scale).to_bits(), color };
    (key, [round_i32(g.x * scale), round_i32(g.y * scale)])
}

/// Draw the glyph of `key`: premultiplied 0xAARRGGBB pixels. `None`: it is
/// not a colour glyph, it is empty, or it is larger than `max_size` pixels.
pub fn rasterize(fonts: &FontCollection, key: &ColorGlyphKey, max_size: u32) -> Option<GlyphMask> {
    let font = fonts.get(key.font)?;
    let ppem = f32::from_bits(key.size);
    if !(ppem > 0.0 && ppem.is_finite()) {
        return None;
    }
    // drawn opaque, then faded as a whole (layers must not show through each other)
    let foreground = key.color | 0xFF00_0000;
    let mut mask = match font.glyph_kind(key.glyph) {
        GlyphKind::Outline => None,
        GlyphKind::Layers => layers(font, key.glyph, ppem, foreground, max_size),
        GlyphKind::Bitmap => picture(font, key.glyph, ppem, max_size),
        GlyphKind::Svg => svg_glyph(font, key.glyph, ppem, foreground, max_size),
    }?;
    let alpha = key.color >> 24;
    if alpha < 255 {
        for p in &mut mask.pixels {
            let ch = |shift: u32| ((((*p >> shift) & 0xFF) * alpha + 127) / 255) << shift;
            *p = ch(24) | ch(16) | ch(8) | ch(0);
        }
    }
    mask.pixels.iter().any(|p| *p != 0).then_some(mask)
}

/// Whole-pixel bounds of the box (x0, y0, x1, y1). `None`: empty, not
/// finite or larger than `max_size`.
fn pixel_bounds(b: [f32; 4], max_size: u32) -> Option<[i32; 4]> {
    if !b.iter().all(|v| v.abs() < 1.0e6) || b[2] <= b[0] || b[3] <= b[1] {
        return None;
    }
    let b = [b[0].floor() as i32, b[1].floor() as i32, b[2].ceil() as i32, b[3].ceil() as i32];
    ((b[2] - b[0]) as u32 <= max_size && (b[3] - b[1]) as u32 <= max_size).then_some(b)
}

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

fn layers(font: &Font, glyph: GlyphId, ppem: f32, color: u32, max_size: u32) -> Option<GlyphMask> {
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
// pictures (CBDT, sbix)

/// For each of `n` output pixels: the first source pixel and the weight of
/// it and the ones after it. `scale`: output pixels per source pixel.
/// `offset`: where the source's left edge is in output pixels.
///
/// Made smaller: each output pixel is the mean of the source area under it
/// (no detail is skipped, flat areas stay flat). Made larger: a blend of
/// the two nearest source pixels.
fn filter_weights(n: usize, scale: f32, offset: f32) -> Vec<(i32, Vec<f32>)> {
    (0..n)
        .map(|i| {
            if scale < 1.0 {
                let (from, to) = ((i as f32 - offset) / scale, (i as f32 + 1.0 - offset) / scale);
                let first = from.floor() as i32;
                let w = (first..to.ceil() as i32).map(|s| ((s as f32 + 1.0).min(to) - (s as f32).max(from)).max(0.0) * scale).collect();
                (first, w)
            } else {
                let center = (i as f32 + 0.5 - offset) / scale - 0.5;
                let first = center.floor() as i32;
                let t = center - first as f32;
                (first, vec![1.0 - t, t])
            }
        })
        .collect()
}

/// Scale premultiplied pixels into a `w x h` image. Pixels outside the
/// source are transparent.
fn resample(src: &[u32], (sw, sh): (usize, usize), (w, h): (usize, usize), scale: f32, offset: (f32, f32)) -> Vec<u32> {
    // across first, as rows of four channels
    let wx = filter_weights(w, scale, offset.0);
    let mut rows = vec![[0f32; 4]; w * sh];
    for y in 0..sh {
        let row = &src[y * sw..][..sw];
        for (x, (first, weights)) in wx.iter().enumerate() {
            let mut acc = [0f32; 4];
            for (j, wt) in weights.iter().enumerate() {
                let sx = first + j as i32;
                if sx >= 0 && (sx as usize) < sw {
                    let p = row[sx as usize];
                    for (c, a) in acc.iter_mut().enumerate() {
                        *a += wt * ((p >> (8 * c)) & 0xFF) as f32;
                    }
                }
            }
            rows[y * w + x] = acc;
        }
    }
    // then down
    let wy = filter_weights(h, scale, offset.1);
    let mut out = Vec::with_capacity(w * h);
    for (first, weights) in &wy {
        for x in 0..w {
            let mut acc = [0f32; 4];
            for (j, wt) in weights.iter().enumerate() {
                let sy = first + j as i32;
                if sy >= 0 && (sy as usize) < sh {
                    let p = rows[sy as usize * w + x];
                    for c in 0..4 {
                        acc[c] += wt * p[c];
                    }
                }
            }
            let ch = |c: usize| (acc[c].round().clamp(0.0, 255.0) as u32) << (8 * c);
            // premultiplied: no channel above alpha
            let a = acc[3].round().clamp(0.0, 255.0) as u32;
            let low = |c: usize| (ch(c) >> (8 * c)).min(a) << (8 * c);
            out.push(a << 24 | low(2) | low(1) | low(0));
        }
    }
    out
}

fn picture(font: &Font, glyph: GlyphId, ppem: f32, max_size: u32) -> Option<GlyphMask> {
    let bitmap = font.bitmap_glyph(glyph, ppem)?;
    let image = rf_image::png::decode(bitmap.data).ok()?;
    let (sw, sh) = (image.width() as usize, image.height() as usize);
    let scale = ppem / bitmap.ppem.max(1) as f32;
    // the picture's box in device pixels, y down from the baseline
    let (x0, y0) = (bitmap.left * scale, -bitmap.top * scale);
    let b = pixel_bounds([x0, y0, x0 + sw as f32 * scale, y0 + sh as f32 * scale], max_size)?;
    let (w, h) = ((b[2] - b[0]) as usize, (b[3] - b[1]) as usize);
    let pixels = if scale == 1.0 && x0.fract() == 0.0 && y0.fract() == 0.0 {
        image.pixels().to_vec()
    } else {
        resample(image.pixels(), (sw, sh), (w, h), scale, (x0 - b[0] as f32, y0 - b[1] as f32))
    };
    Some(GlyphMask { width: w as u32, height: h as u32, offset: [b[0], b[1]], pixels })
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

fn svg_glyph(font: &Font, glyph: GlyphId, ppem: f32, color: u32, max_size: u32) -> Option<GlyphMask> {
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

    #[test]
    fn resample_keeps_flat_color_and_blends_edges() {
        // a 4x4 opaque red square made half the size: 2x2 opaque red
        let src = vec![0xFFFF_0000u32; 16];
        assert_eq!(resample(&src, (4, 4), (2, 2), 0.5, (0.0, 0.0)), vec![0xFFFF_0000; 4]);
        // made larger: the middle stays solid, nothing gets brighter than the source
        let big = resample(&src, (4, 4), (8, 8), 2.0, (0.0, 0.0));
        assert_eq!(big[3 * 8 + 3], 0xFFFF_0000);
        assert!(big.iter().all(|p| (p >> 16) & 0xFF <= p >> 24));
        // a checkerboard made much smaller turns into an even gray, not noise
        let checker: Vec<u32> = (0..64 * 64).map(|i| if (i % 64 + i / 64) % 2 == 0 { 0xFFFF_FFFF } else { 0xFF00_0000 }).collect();
        let small = resample(&checker, (64, 64), (8, 8), 0.125, (0.0, 0.0));
        let mid = small[4 * 8 + 4] & 0xFF;
        assert!((120..=135).contains(&mid), "{mid}");
    }
}
