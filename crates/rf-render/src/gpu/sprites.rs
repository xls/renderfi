//! Sprites: glyphs and vector paths drawn once by fatmap and kept in the atlas.
//!
//! A sprite is a region of an atlas page plus where it sits relative to a
//! whole-pixel origin. Sprites are cached by key:
//! - glyph: font, glyph, size in device pixels, x position within the pixel
//!   (4 steps). The baseline is snapped to a whole pixel, like fatmap does.
//! - path: path id, the 2x2 part of the device transform, the position within
//!   the pixel (4 steps each way) and what is drawn (fill rule, stroke style,
//!   or both paints when one is a gradient).
//!
//! A very large path is not cached. It is cut to the visible area, split into
//! tiles and put in pages that are reused every frame.

use super::atlas::{Atlas, PageFormat, Region};
use crate::fatmap::{Path2D, PathSink, build_path, rasterize_path};
use crate::{FillRule, Paint, Path, PathVerb, StrokeStyle, Transform};
use rf_text::{FontCollection, FontId, GlyphId, OutlineSink};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};

/// Positions within a pixel that get their own sprite (per axis).
pub const SUBPIXEL_STEPS: i32 = 4;

/// Split a device coordinate into a whole pixel and a subpixel step.
pub fn split_subpixel(v: f32) -> (i32, u8) {
    let q = (v * SUBPIXEL_STEPS as f32).round() as i32;
    (q.div_euclid(SUBPIXEL_STEPS), q.rem_euclid(SUBPIXEL_STEPS) as u8)
}

fn subpixel_offset(step: u8) -> f32 {
    step as f32 / SUBPIXEL_STEPS as f32
}

/// A fast hasher for small keys (the "Fx" multiply-rotate hash).
#[derive(Default)]
pub struct FastHasher(u64);

impl Hasher for FastHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|&b| self.write_u64(b as u64));
    }
    fn write_u8(&mut self, v: u8) {
        self.write_u64(v as u64)
    }
    fn write_u16(&mut self, v: u16) {
        self.write_u64(v as u64)
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64)
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64)
    }
}

type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

/// Where a cached drawing is: its atlas region and the offset of its top
/// left corner from the whole-pixel origin. An empty region draws nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sprite {
    pub region: Region,
    pub offset: [i32; 2],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    pub font: FontId,
    pub glyph: GlyphId,
    /// Bits of the size in device pixels per em.
    pub size: u32,
    pub sub_x: u8,
}

type FillPaint = (Paint, FillRule);
type StrokePaint = (Paint, StrokeStyle);

/// What of a path is drawn into one sprite.
#[derive(Clone, PartialEq)]
pub enum PathPart {
    /// Coverage of the fill. The color comes from the instance.
    Fill(FillRule),
    /// Coverage of the stroke. The color comes from the instance.
    Stroke(StrokeStyle),
    /// Fill then stroke in color (used when a paint is a gradient).
    Color(Option<FillPaint>, Option<StrokePaint>),
}

const WHITE: Paint = Paint::Solid(0xFFFF_FFFF);

impl PathPart {
    pub fn format(&self) -> PageFormat {
        match self {
            PathPart::Color(..) => PageFormat::Bgra8,
            _ => PageFormat::A8,
        }
    }

    /// The fill and stroke fatmap draws for this part.
    fn paints(&self) -> (Option<FillPaint>, Option<StrokePaint>) {
        match self {
            PathPart::Fill(rule) => (Some((WHITE, *rule)), None),
            PathPart::Stroke(style) => (None, Some((WHITE, style.clone()))),
            PathPart::Color(fill, stroke) => (fill.clone(), stroke.clone()),
        }
    }

    /// How far the drawing can reach outside the path's bounds (path units).
    fn outset(&self) -> f32 {
        let style = match self {
            PathPart::Fill(_) | PathPart::Color(_, None) => return 0.0,
            PathPart::Stroke(style) | PathPart::Color(_, Some((_, style))) => style,
        };
        // miter joins and square caps reach further than half the width
        style.width.abs() * 0.5 * style.miter_limit.max(1.5)
    }
}

#[derive(Clone, PartialEq)]
struct PathKey {
    id: u64,
    /// Bits of the 2x2 part of the device transform.
    linear: [u32; 4],
    sub: [u8; 2],
    part: PathPart,
}

// Keys with NaN never match and are drawn again each time: slow but harmless.
impl Eq for PathKey {}

impl Hash for PathKey {
    fn hash<H: Hasher>(&self, h: &mut H) {
        // The part is left out: parts of one path rarely collide, and `eq` checks it.
        self.id.hash(h);
        self.linear.hash(h);
        self.sub.hash(h);
    }
}

/// A fatmap path with its bounds (x0, y0, x1, y1) in its own units.
struct Shape {
    path: Path2D,
    bounds: [f32; 4],
}

const NO_BOUNDS: [f32; 4] = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];

fn grow(b: &mut [f32; 4], x: f32, y: f32) {
    *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
}

/// Builds a fatmap path from a font outline and tracks its bounds. Control
/// points are included, so the bounds are safe but can be a little large.
struct ShapeSink<'a> {
    path: PathSink<'a>,
    bounds: [f32; 4],
}

impl OutlineSink for ShapeSink<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        grow(&mut self.bounds, x, y);
        self.path.move_to(x, y)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        grow(&mut self.bounds, x, y);
        self.path.line_to(x, y)
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        grow(&mut self.bounds, cx, cy);
        grow(&mut self.bounds, x, y);
        self.path.quad_to(cx, cy, x, y)
    }
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        grow(&mut self.bounds, c1x, c1y);
        grow(&mut self.bounds, c2x, c2y);
        grow(&mut self.bounds, x, y);
        self.path.cubic_to(c1x, c1y, c2x, c2y, x, y)
    }
    fn close(&mut self) {
        self.path.close()
    }
}

fn path_bounds(verbs: &[PathVerb]) -> [f32; 4] {
    let mut b = NO_BOUNDS;
    for v in verbs {
        match *v {
            PathVerb::MoveTo(x, y) | PathVerb::LineTo(x, y) => grow(&mut b, x, y),
            PathVerb::QuadTo(cx, cy, x, y) => {
                grow(&mut b, cx, cy);
                grow(&mut b, x, y);
            }
            PathVerb::CubicTo(ax, ay, bx, by, x, y) => {
                grow(&mut b, ax, ay);
                grow(&mut b, bx, by);
                grow(&mut b, x, y);
            }
            PathVerb::Close => {}
        }
    }
    b
}

/// Whole-pixel bounds (x0, y0, x1, y1) of `bounds` after `t`. `None` when
/// empty or not finite.
fn device_bounds(bounds: &[f32; 4], t: &Transform) -> Option<[i32; 4]> {
    let mut d = NO_BOUNDS;
    for (x, y) in [(bounds[0], bounds[1]), (bounds[2], bounds[1]), (bounds[0], bounds[3]), (bounds[2], bounds[3])] {
        grow(&mut d, t[0] * x + t[2] * y + t[4], t[1] * x + t[3] * y + t[5]);
    }
    // the limit keeps the sizes far from integer overflow
    let ok = d.iter().all(|v| v.abs() < 1.0e7) && d[2] > d[0] && d[3] > d[1];
    ok.then(|| [d[0].floor() as i32, d[1].floor() as i32, d[2].ceil() as i32, d[3].ceil() as i32])
}

/// The sprite cache and the atlas it draws into.
pub struct Sprites {
    atlas: Atlas,
    glyphs: FastMap<GlyphKey, Sprite>,
    paths: FastMap<PathKey, Sprite>,
    /// Font outlines in font units (y up). `None`: the glyph has no outline.
    outlines: FastMap<(FontId, GlyphId), Option<Shape>>,
    /// Converted vector paths by `Path::id`. Only needed to draw a new sprite.
    shapes: FastMap<u64, Shape>,
    /// Sprites drawn since the last `take_drawn`.
    drawn: usize,
}

impl Sprites {
    pub fn new(page_size: u32) -> Sprites {
        Sprites {
            atlas: Atlas::new(page_size),
            glyphs: FastMap::default(),
            paths: FastMap::default(),
            outlines: FastMap::default(),
            shapes: FastMap::default(),
            drawn: 0,
        }
    }

    pub fn atlas(&self) -> &Atlas {
        &self.atlas
    }

    pub fn atlas_mut(&mut self) -> &mut Atlas {
        &mut self.atlas
    }

    pub fn take_drawn(&mut self) -> usize {
        std::mem::take(&mut self.drawn)
    }

    /// Start a frame: the pages for uncached sprites are free again.
    pub fn begin_frame(&mut self) {
        self.atlas.recycle_transient();
        if self.shapes.len() > 256 {
            self.shapes.clear();
        }
    }

    /// Forget every sprite and free the atlas. Font outlines are kept.
    pub fn reset(&mut self) {
        self.glyphs.clear();
        self.paths.clear();
        self.atlas.reset();
    }

    /// Forget everything made from fonts (call after fonts were unloaded).
    pub fn clear_fonts(&mut self) {
        self.outlines.clear();
        self.reset();
    }

    /// The sprite of a glyph. The origin is the pen position, snapped.
    pub fn glyph(&mut self, key: GlyphKey, fonts: &FontCollection) -> Sprite {
        if let Some(s) = self.glyphs.get(&key) {
            return *s;
        }
        let sprite = self.draw_glyph(key, fonts).unwrap_or_default();
        self.glyphs.insert(key, sprite);
        sprite
    }

    fn draw_glyph(&mut self, key: GlyphKey, fonts: &FontCollection) -> Option<Sprite> {
        let font = fonts.get(key.font)?;
        let k = f32::from_bits(key.size) / font.metrics().units_per_em.max(1) as f32;
        let outline = self.outlines.entry((key.font, key.glyph)).or_insert_with(|| {
            let path = Path2D::new();
            let mut sink = ShapeSink { path: PathSink(&path), bounds: NO_BOUNDS };
            let bounds = font.outline(key.glyph, &mut sink).then_some(sink.bounds)?;
            Some(Shape { path, bounds })
        });
        let Shape { path, bounds } = outline.as_ref()?;
        // font units are y up, device pixels are y down
        let t = [k, 0.0, 0.0, -k, subpixel_offset(key.sub_x), 0.0];
        let b = device_bounds(bounds, &t)?;
        let page = self.atlas.page_size() as i32;
        if b[2] - b[0] > page || b[3] - b[1] > page {
            return None; // a glyph larger than a page: text that big should be drawn as a path
        }
        self.drawn += 1;
        Some(store(&mut self.atlas, PageFormat::A8, false, b, path, &t, Some(&(WHITE, FillRule::NonZero)), None))
    }

    /// Sprites that draw one part of `path`, added to `out` with the device
    /// position of their top left corner.
    ///
    /// `device` maps path units to device pixels. `visible` is the part of the
    /// target that can show (x0, y0, x1, y1); only a very large path is cut to it.
    pub fn path(&mut self, path: &Path, device: &Transform, part: PathPart, visible: &[f32; 4], out: &mut Vec<(Region, [i32; 2])>) {
        let ((ix, sub_x), (iy, sub_y)) = (split_subpixel(device[4]), split_subpixel(device[5]));
        let key = PathKey { id: path.id(), linear: [device[0], device[1], device[2], device[3]].map(f32::to_bits), sub: [sub_x, sub_y], part };
        if let Some(s) = self.paths.get(&key) {
            if s.region.width > 0 {
                out.push((s.region, [ix + s.offset[0], iy + s.offset[1]]));
            }
            return;
        }
        let shape = self.shapes.entry(key.id).or_insert_with(|| Shape { path: build_path(&path.verbs), bounds: path_bounds(&path.verbs) });
        let pad = key.part.outset();
        let bounds = [shape.bounds[0] - pad, shape.bounds[1] - pad, shape.bounds[2] + pad, shape.bounds[3] + pad];
        // the transform relative to the whole-pixel origin
        let local = [device[0], device[1], device[2], device[3], subpixel_offset(sub_x), subpixel_offset(sub_y)];
        let (fill, stroke) = key.part.paints();
        let format = key.part.format();
        let page = self.atlas.page_size() as i32;
        let (atlas, drawn) = (&mut self.atlas, &mut self.drawn);
        let mut draw = |transient: bool, b: [i32; 4]| {
            *drawn += 1;
            store(atlas, format, transient, b, &shape.path, &local, fill.as_ref(), stroke.as_ref())
        };

        let Some(b) = device_bounds(&bounds, &local) else {
            self.paths.insert(key, Sprite::default());
            return;
        };
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        if w <= page && h <= page && w as i64 * h as i64 <= page as i64 * page as i64 / 4 {
            let sprite = draw(false, b);
            out.push((sprite.region, [ix + b[0], iy + b[1]]));
            self.paths.insert(key, sprite);
            return;
        }
        // Too large to keep: draw only what can show, in tiles, into pages reused next frame.
        let x0 = b[0].max(visible[0].floor() as i32 - ix);
        let y0 = b[1].max(visible[1].floor() as i32 - iy);
        let x1 = b[2].min(visible[2].ceil() as i32 - ix);
        let y1 = b[3].min(visible[3].ceil() as i32 - iy);
        for ty in (y0..y1).step_by(page as usize) {
            for tx in (x0..x1).step_by(page as usize) {
                let sprite = draw(true, [tx, ty, (tx + page).min(x1), (ty + page).min(y1)]);
                out.push((sprite.region, [ix + tx, iy + ty]));
            }
        }
    }
}

/// Draw a shape with fatmap and put the pixels into the atlas. `bounds` is the
/// part to draw (x0, y0, x1, y1) in the space `t` maps to.
#[allow(clippy::too_many_arguments)]
fn store(
    atlas: &mut Atlas,
    format: PageFormat,
    transient: bool,
    bounds: [i32; 4],
    path: &Path2D,
    t: &Transform,
    fill: Option<&FillPaint>,
    stroke: Option<&StrokePaint>,
) -> Sprite {
    let (width, height) = ((bounds[2] - bounds[0]) as u32, (bounds[3] - bounds[1]) as u32);
    let t = [t[0], t[1], t[2], t[3], t[4] - bounds[0] as f32, t[5] - bounds[1] as f32];
    let surface = rasterize_path(width, height, path, &t, fill, stroke);
    let region = atlas.alloc(format, width, height, transient);
    let (pixels, stride) = surface.pixels();
    atlas.write(region, pixels, stride as usize);
    Sprite { region, offset: [bounds[0], bounds[1]] }
}
