//! Glyph pixels: how text is smoothed, hinted and blended.
//!
//! Both backends use this module, so they show the same glyphs: the GPU
//! backends keep the masks in their atlas, the CPU backend blends them itself.
//!
//! - **Placing** (as Chrome and Skia do for upright text): the baseline of a
//!   run is on a whole device pixel row (`TextRender::snap`), after the
//!   scale of the screen and any transform that only moves or scales. Along
//!   `x` a glyph sits at one of [`SUBPIXEL_STEPS`] positions within a
//!   pixel, so its spacing stays true and the glyph cache stays small. Only
//!   text that moves or grows in a layout animation, or is drawn through a
//!   transform that turns or animates, is placed on quarter pixels in `y`.
//! - **Hinting** (`TextRender::hint`): the outline is fitted to the pixel rows
//!   by `rf_text` (only `y` moves).
//! - **Smoothing**: gray coverage, coverage per color channel for LCD screens
//!   ([`Smoothing::Lcd`]), or plain on/off pixels.
//! - **Contrast** (`TextRender::contrast`): blending happens on encoded
//!   colors, which makes light text on dark too thin. [`coverage_gamma`]
//!   gives the exponent that corrects the coverage for a text color, and
//!   small text gets slightly wider stems ([`embolden`]).

use crate::cpu::{Path2D, PathSink, rasterize_path};
use crate::{FillRule, GlyphInstance, Paint, Transform};
use rf_text::{Fit, FontCollection, FontId, GlyphId, OutlineSink};

/// How the color stripes of an LCD pixel are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubpixelOrder {
    /// Red, green, blue from left to right (most screens).
    Rgb,
    /// Blue, green, red from left to right.
    Bgr,
    /// Red, green, blue from top to bottom (a rotated screen).
    VRgb,
    /// Blue, green, red from top to bottom.
    VBgr,
}

impl SubpixelOrder {
    fn vertical(self) -> bool {
        matches!(self, SubpixelOrder::VRgb | SubpixelOrder::VBgr)
    }
    /// The first stripe (left or top) is blue.
    fn blue_first(self) -> bool {
        matches!(self, SubpixelOrder::Bgr | SubpixelOrder::VBgr)
    }
}

/// How glyph edges are smoothed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Smoothing {
    /// Pixels are on or off.
    None,
    /// One coverage value per pixel.
    #[default]
    Gray,
    /// One coverage value per color stripe. Only right on an opaque
    /// background: a backend draws gray instead where it cannot blend each
    /// channel on its own, or when the target is not opaque.
    Lcd(SubpixelOrder),
}

/// How one run of glyphs is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextRender {
    pub smoothing: Smoothing,
    /// Fit the glyphs to the pixel rows (light hinting). Hinted text is
    /// always snapped.
    pub hint: bool,
    /// Put the baseline on a whole device pixel row. Off only for text
    /// that moves or grows in a layout animation: its boxes are off the
    /// pixel grid too, and a text that jumped from row to row would shake
    /// against them.
    pub snap: bool,
    /// 0 to 1: how much light text is strengthened and small stems are
    /// widened. 0 blends the plain coverage.
    pub contrast: f32,
}

impl TextRender {
    /// The contrast used when nothing else is set.
    pub const CONTRAST: f32 = 0.5;
}

impl Default for TextRender {
    fn default() -> Self {
        TextRender { smoothing: Smoothing::Gray, hint: true, snap: true, contrast: TextRender::CONTRAST }
    }
}

/// The exponent for the coverage of text in `color` (straight 0xAARRGGBB):
/// `coverage.powf(e)`. Below 1 for light colors, which makes them stronger;
/// 1 for dark colors.
pub fn coverage_gamma(color: u32, contrast: f32) -> f32 {
    let channel = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
    let light = 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0);
    1.0 / (1.0 + contrast.clamp(0.0, 1.0) * LIGHT_BOOST * light * light)
}

/// How strong `coverage_gamma` is for white text at full contrast.
const LIGHT_BOOST: f32 = 1.2;

/// `coverage_gamma` as a table for 8 bit coverage.
// Only the CPU renderer uses it.
#[cfg_attr(not(all(feature = "cpu-renderer", not(target_arch = "wasm32"))), allow(dead_code))]
pub(crate) fn gamma_table(gamma: f32) -> [u8; 256] {
    let mut table = [0u8; 256];
    for (i, v) in table.iter_mut().enumerate() {
        *v = if gamma == 1.0 { i as u8 } else { ((i as f32 / 255.0).powf(gamma) * 255.0).round() as u8 };
    }
    table
}

/// Extra stem width in device pixels for text of `ppem` pixels per em:
/// most for small text, none from `EMBOLDEN_END` on.
pub fn embolden(ppem: f32, contrast: f32) -> f32 {
    contrast.clamp(0.0, 1.0) * EMBOLDEN_MAX * ((EMBOLDEN_END - ppem) / (EMBOLDEN_END - EMBOLDEN_START)).clamp(0.0, 1.0)
}

const EMBOLDEN_MAX: f32 = 0.36;
const EMBOLDEN_START: f32 = 10.0;
const EMBOLDEN_END: f32 = 28.0;

/// Positions within a pixel that get their own sprite (per axis).
pub const SUBPIXEL_STEPS: i32 = 4;

/// The largest coordinate [`round_i32`] gives (2^30).
const COORD_LIMIT: f32 = 1_073_741_824.0;

/// `v` rounded to the nearest whole number (half goes up). Without a call
/// into the math library, which `f32::round` is on plain x86-64: this runs
/// for every glyph of every frame.
#[inline]
pub(crate) fn round_i32(v: f32) -> i32 {
    // Far-away text (a node at 1e9 px) stays in a range where the pixel
    // math after this (offsets, sizes) cannot overflow; it is off every
    // target anyway. NaN becomes 0.
    let v = v.clamp(-COORD_LIMIT, COORD_LIMIT) + 0.5;
    let whole = v as i32; // cuts toward zero
    whole - (v < whole as f32) as i32
}

/// Split a device coordinate into a whole pixel and a subpixel step.
#[inline]
pub fn split_subpixel(v: f32) -> (i32, u8) {
    let q = round_i32(v * SUBPIXEL_STEPS as f32);
    (q >> 2, (q & 3) as u8)
}
const _: () = assert!(SUBPIXEL_STEPS == 4, "split_subpixel shifts by 2");

pub(crate) fn subpixel_offset(step: u8) -> f32 {
    step as f32 / SUBPIXEL_STEPS as f32
}

/// What changes the pixels of a glyph besides its outline, size and
/// position: smoothing, hinting and stem widening, packed into one number
/// so that glyph keys are cheap to hash and compare.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphMode(u16);

impl GlyphMode {
    const HINT: u16 = 1 << 8;
    const SMOOTHING: u16 = 9;

    /// `embolden`: extra stem width in 1/64 device pixel.
    pub fn new(smoothing: Smoothing, hint: bool, embolden: u8) -> GlyphMode {
        let s = match smoothing {
            Smoothing::None => 0,
            Smoothing::Gray => 1,
            Smoothing::Lcd(order) => 2 + order as u16,
        };
        GlyphMode(embolden as u16 | if hint { Self::HINT } else { 0 } | s << Self::SMOOTHING)
    }
    pub fn smoothing(self) -> Smoothing {
        const ORDERS: [SubpixelOrder; 4] = [SubpixelOrder::Rgb, SubpixelOrder::Bgr, SubpixelOrder::VRgb, SubpixelOrder::VBgr];
        match self.0 >> Self::SMOOTHING {
            0 => Smoothing::None,
            1 => Smoothing::Gray,
            n => Smoothing::Lcd(ORDERS[(n as usize - 2) % 4]),
        }
    }
    pub fn hint(self) -> bool {
        self.0 & Self::HINT != 0
    }
    /// Extra stem width in 1/64 device pixel.
    pub fn embolden(self) -> u8 {
        self.0 as u8
    }
}

/// Names the pixels of one glyph: the key of every glyph cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    pub font: FontId,
    pub glyph: GlyphId,
    /// Bits of the size in device pixels per em.
    pub size: u32,
    pub sub_x: u8,
    /// Quarter pixels down (0 for snapped text: its baseline is on a row).
    pub sub_y: u8,
    pub mode: GlyphMode,
}

/// Makes the cache keys and pixel positions of the glyphs of one run.
pub struct GlyphRun {
    scale: f32,
    contrast: f32,
    smoothing: Smoothing,
    hint: bool,
    /// The baseline goes on a whole pixel row.
    snap: bool,
    /// The size (logical pixels) that `device_size` and `mode` are for.
    size: f32,
    device_size: u32,
    mode: GlyphMode,
    /// Added to the place of every glyph (logical pixels): the offset of a
    /// nested display list.
    offset: (f32, f32),
}

impl GlyphRun {
    /// Move every glyph of the run by `offset` (logical pixels).
    pub fn with_offset(mut self, offset: (f32, f32)) -> GlyphRun {
        self.offset = offset;
        self
    }

    /// `scale`: device pixels per logical pixel. `lcd`: the backend can
    /// draw `Smoothing::Lcd` into this target (else such a run is gray).
    pub fn new(render: &TextRender, scale: f32, lcd: bool) -> GlyphRun {
        let smoothing = match render.smoothing {
            Smoothing::Lcd(_) if !lcd => Smoothing::Gray,
            s => s,
        };
        GlyphRun { scale, contrast: render.contrast, smoothing, hint: render.hint, snap: render.hint || render.snap, size: f32::NAN, device_size: 0, mode: GlyphMode::new(smoothing, render.hint, 0), offset: (0.0, 0.0) }
    }

    /// The run is drawn with a coverage per color channel.
    pub fn is_lcd(&self) -> bool {
        matches!(self.smoothing, Smoothing::Lcd(_))
    }

    /// The key of `g`, and the whole device pixel its origin (the pen
    /// position on the baseline) is at. The baseline is on a whole pixel
    /// row, so all glyphs of a line share the grid hinting fits them to.
    #[inline]
    pub fn place(&mut self, g: &GlyphInstance) -> (GlyphKey, [i32; 2]) {
        if g.size != self.size {
            // glyphs of a run mostly have one size
            let size = g.size * self.scale;
            self.size = g.size;
            self.device_size = size.to_bits();
            self.mode = GlyphMode::new(self.smoothing, self.hint, (embolden(size, self.contrast) * 64.0).round() as u8);
        }
        let (gx, gy) = (g.x + self.offset.0, g.y + self.offset.1);
        let (x, sub_x) = match self.smoothing {
            // on/off pixels gain nothing from positions within a pixel
            Smoothing::None => (round_i32(gx * self.scale), 0),
            _ => split_subpixel(gx * self.scale),
        };
        // The baseline sits on a whole pixel row (hinting fits the glyphs
        // to the rows, and unhinted upright text gets crisp tops and bottoms
        // too); text in a layout animation sits on quarter pixels, so it
        // moves smoothly with its boxes.
        let (y, sub_y) = match self.smoothing {
            _ if self.snap => (round_i32(gy * self.scale), 0),
            Smoothing::None => (round_i32(gy * self.scale), 0),
            _ => split_subpixel(gy * self.scale),
        };
        let key = GlyphKey { font: g.font, glyph: g.glyph, size: self.device_size, sub_x, sub_y, mode: self.mode };
        (key, [x, y])
    }
}

/// The glyphs of a run inside a transform that only moves them, at their
/// new places. `None`: the transform turns or scales. `device` maps the
/// run's pixels to device pixels (so it holds `scale`). Text that is only
/// moved stays on the pixel grid and is drawn like any other text, with
/// its baseline on a whole pixel row.
pub(crate) fn moved(glyphs: &[GlyphInstance], origin: (f32, f32), device: &Transform, scale: f32) -> Option<Vec<GlyphInstance>> {
    if device[..4] != [scale, 0.0, 0.0, scale] {
        return None;
    }
    let (dx, dy) = (device[4] / scale, device[5] / scale);
    Some(glyphs.iter().map(|g| GlyphInstance { x: g.x + (origin.0 + dx), y: g.y + (origin.1 + dy), ..*g }).collect())
}

/// The glyphs of a run placed from `origin` (`Cmd::Glyphs`) at their
/// places, for the ways of drawing that want them so (in a transform).
pub(crate) fn placed(glyphs: &[GlyphInstance], origin: (f32, f32)) -> std::borrow::Cow<'_, [GlyphInstance]> {
    if origin == (0.0, 0.0) {
        return std::borrow::Cow::Borrowed(glyphs);
    }
    std::borrow::Cow::Owned(glyphs.iter().map(|g| GlyphInstance { x: g.x + origin.0, y: g.y + origin.1, ..*g }).collect())
}

/// The pixels of one glyph. Gray and on/off: the coverage is in the top
/// byte (0xAA000000). LCD: 0xFFRRGGBB, the coverage of each color channel.
pub struct GlyphMask {
    pub width: u32,
    pub height: u32,
    /// Where the top left pixel is, relative to the glyph's origin.
    pub offset: [i32; 2],
    pub pixels: Vec<u32>,
}

pub(crate) const NO_BOUNDS: [f32; 4] = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];

pub(crate) fn grow(b: &mut [f32; 4], x: f32, y: f32) {
    *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
}

/// Whole-pixel bounds (x0, y0, x1, y1) of `bounds` after `t`. `None` when
/// empty or not finite.
pub(crate) fn device_bounds(bounds: &[f32; 4], t: &Transform) -> Option<[i32; 4]> {
    let mut d = NO_BOUNDS;
    for (x, y) in [(bounds[0], bounds[1]), (bounds[2], bounds[1]), (bounds[0], bounds[3]), (bounds[2], bounds[3])] {
        grow(&mut d, t[0] * x + t[2] * y + t[4], t[1] * x + t[3] * y + t[5]);
    }
    // the limit keeps the sizes far from integer overflow
    let ok = d.iter().all(|v| v.abs() < 1.0e7) && d[2] > d[0] && d[3] > d[1];
    // hinted edges sit on whole pixels: rounding noise must not add a row
    const NOISE: f32 = 1.0 / 1024.0;
    ok.then(|| [(d[0] + NOISE).floor() as i32, (d[1] + NOISE).floor() as i32, (d[2] - NOISE).ceil() as i32, (d[3] - NOISE).ceil() as i32])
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

/// The FreeType LCD filter: each stripe takes part of its neighbours'
/// coverage, which removes color fringes. The weights add up to 256.
const LCD_FILTER: [u32; 5] = [0x08, 0x4D, 0x56, 0x4D, 0x08];
/// Samples the filter reads on each side of a stripe.
const LCD_REACH: i32 = 2;

/// Draw the glyph of `key`. `None`: it has no outline (a space), or it is
/// larger than `max_size` pixels.
pub(crate) fn rasterize(fonts: &FontCollection, key: &GlyphKey, max_size: u32) -> Option<GlyphMask> {
    let ppem = f32::from_bits(key.size);
    let fit = Fit { ppem, hint: key.mode.hint(), embolden: key.mode.embolden() as f32 / 64.0 };
    rasterize_with(fonts, key.font, key.glyph, &fit, [ppem, 0.0, 0.0, ppem], [key.sub_x, key.sub_y], key.mode.smoothing(), max_size)
}

/// Draw a glyph as it shows through a transform that stays (rotated or
/// scaled text). `linear` maps a 1 em square (y down) to device pixels and
/// `sub` is the position within the pixel. Gray, and neither hinted nor
/// widened: the rows of such text are not the pixel rows of the screen.
pub(crate) fn rasterize_transformed(fonts: &FontCollection, font: FontId, glyph: GlyphId, linear: [f32; 4], sub: [u8; 2], max_size: u32) -> Option<GlyphMask> {
    rasterize_with(fonts, font, glyph, &Fit::default(), linear, sub, Smoothing::Gray, max_size)
}

#[allow(clippy::too_many_arguments)]
fn rasterize_with(
    fonts: &FontCollection,
    font: FontId,
    glyph: GlyphId,
    fit: &Fit,
    linear: [f32; 4],
    sub: [u8; 2],
    smoothing: Smoothing,
    max_size: u32,
) -> Option<GlyphMask> {
    let em = fonts.get(font)?.metrics().units_per_em.max(1) as f32;
    let path = Path2D::new();
    let mut sink = ShapeSink { path: PathSink(&path), bounds: NO_BOUNDS };
    if !fonts.outline(font, glyph, fit, &mut sink) {
        return None;
    }
    // LCD: three samples per pixel across the stripes, plus the filter's reach
    let (nx, ny) = match smoothing {
        Smoothing::Lcd(order) if order.vertical() => (1, 3),
        Smoothing::Lcd(_) => (3, 1),
        _ => (1, 1),
    };
    let reach = |n: i32| if n == 3 { LCD_REACH } else { 0 };
    // font units are y up, device pixels are y down
    let (kx, ky) = (nx as f32 / em, ny as f32 / em);
    let t = [linear[0] * kx, linear[1] * ky, -linear[2] * kx, -linear[3] * ky, subpixel_offset(sub[0]) * nx as f32, subpixel_offset(sub[1]) * ny as f32];
    let b = device_bounds(&sink.bounds, &t)?;
    // the whole pixels that the samples touch
    let (x0, x1) = ((b[0] - reach(nx)).div_euclid(nx), (b[2] + reach(nx) + nx - 1).div_euclid(nx));
    let (y0, y1) = ((b[1] - reach(ny)).div_euclid(ny), (b[3] + reach(ny) + ny - 1).div_euclid(ny));
    let (width, height) = ((x1 - x0) as u32, (y1 - y0) as u32);
    if width > max_size || height > max_size {
        return None; // text that big should be drawn as a path
    }
    if width == 0 || height == 0 {
        return None; // squashed to nothing (a scale of 0): no pixels
    }
    // the sample grid starts `reach` samples before the first pixel
    let (sx0, sy0) = (x0 * nx - reach(nx), y0 * ny - reach(ny));
    let (sw, sh) = (width * nx as u32 + 2 * reach(nx) as u32, height * ny as u32 + 2 * reach(ny) as u32);
    let t = [t[0], t[1], t[2], t[3], t[4] - sx0 as f32, t[5] - sy0 as f32];
    let surface = rasterize_path(sw, sh, &path, &t, Some(&(Paint::Solid(0xFFFF_FFFF), FillRule::NonZero)), None);
    let (samples, stride) = surface.pixels();
    let rows = samples.chunks(stride as usize);
    let mut pixels = Vec::with_capacity(width as usize * height as usize);
    match smoothing {
        Smoothing::Gray => rows.for_each(|row| pixels.extend(row[..width as usize].iter().map(|p| p & 0xFF00_0000))),
        Smoothing::None => rows.for_each(|row| pixels.extend(row[..width as usize].iter().map(|p| if p >> 24 >= 128 { 0xFF00_0000 } else { 0 }))),
        Smoothing::Lcd(order) => {
            // sample `i` of pixel (x, y): along the stripes, the filter's reach included
            let (step_x, step_y) = if order.vertical() { (0, stride as usize) } else { (1, 0) };
            let (nx, ny) = (nx as usize, ny as usize);
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let first = y * ny * stride as usize + x * nx;
                    let stripe = |c: usize| {
                        let sum: u32 = LCD_FILTER.iter().enumerate().map(|(j, w)| w * (samples[first + (c + j) * (step_x + step_y)] >> 24)).sum();
                        sum >> 8
                    };
                    let (a, g, c) = (stripe(0), stripe(1), stripe(2));
                    let (r, b) = if order.blue_first() { (c, a) } else { (a, c) };
                    pixels.push(0xFF00_0000 | r << 16 | g << 8 | b);
                }
            }
        }
    }
    Some(GlyphMask { width, height, offset: [x0, y0], pixels })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts() -> (FontCollection, FontId) {
        let mut fonts = FontCollection::new();
        let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSans-Regular.ttf")).unwrap();
        let id = fonts.add(rf_text::Font::from_bytes(data).unwrap());
        (fonts, id)
    }

    fn mask(fonts: &FontCollection, font: FontId, ch: char, size: f32, x: f32, render: &TextRender) -> (GlyphMask, GlyphKey) {
        let glyph = fonts.get(font).unwrap().glyph_id(ch).unwrap();
        let (key, _) = GlyphRun::new(render, 1.0, true).place(&GlyphInstance { font, glyph, x, y: 20.0, size });
        (rasterize(fonts, &key, 4096).unwrap(), key)
    }

    /// Coverage (0..=255) of each row of a gray mask, as the mean of the row.
    fn row_means(m: &GlyphMask) -> Vec<f32> {
        m.pixels.chunks(m.width as usize).map(|row| row.iter().map(|p| (p >> 24) as f32).sum::<f32>() / row.len() as f32).collect()
    }

    #[test]
    fn the_mode_is_part_of_the_key() {
        let (fonts, font) = fonts();
        let glyph = fonts.get(font).unwrap().glyph_id('e').unwrap();
        let g = GlyphInstance { font, glyph, x: 3.3, y: 7.6, size: 12.0 };
        let base = TextRender::default();
        let place = |g: &GlyphInstance, render: TextRender, lcd: bool| GlyphRun::new(&render, 1.0, lcd).place(g);
        let lcd = |order| TextRender { smoothing: Smoothing::Lcd(order), ..base };
        let (hinted, at) = place(&g, base, true);
        assert_eq!((at, hinted.sub_x, hinted.sub_y), ([3, 8], 1, 0), "x in quarter pixels, the baseline on a whole row");
        // unhinted text (geometricPrecision): the baseline on a whole row too
        let (exact, at) = place(&g, TextRender { hint: false, ..base }, true);
        assert_eq!((at, exact.sub_x, exact.sub_y), ([3, 8], 1, 0), "the baseline on a whole row");
        // text in a layout animation: the baseline on quarter pixels
        let (loose, at) = place(&g, TextRender { hint: false, snap: false, ..base }, true);
        assert_eq!((at, loose.sub_x, loose.sub_y), ([3, 7], 1, 2), "7.6 is 7 and two quarters");
        // (hinting fits glyphs to the rows: hinted text is always snapped)
        assert_eq!(place(&g, TextRender { snap: false, ..base }, true), place(&g, base, true));
        let keys = [
            hinted,
            place(&g, TextRender { hint: false, ..base }, true).0,
            place(&g, TextRender { hint: false, snap: false, ..base }, true).0,
            place(&g, lcd(SubpixelOrder::Rgb), true).0,
            place(&g, lcd(SubpixelOrder::Bgr), true).0,
            place(&g, TextRender { contrast: 0.0, ..base }, true).0,
        ];
        let hash = |k: &GlyphKey| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            k.hash(&mut h);
            h.finish()
        };
        for (i, a) in keys.iter().enumerate() {
            assert!(keys[i + 1..].iter().all(|b| a != b && hash(a) != hash(b)), "key {i} is not unique");
        }
        // a backend without LCD blending draws gray: the same key as gray
        assert_eq!(place(&g, lcd(SubpixelOrder::Rgb), false).0, hinted);
        // on/off pixels have one position per pixel
        let (mono, at) = place(&g, TextRender { smoothing: Smoothing::None, ..base }, true);
        assert_eq!((mono.sub_x, at[0]), (0, 3));
        // large text gets no wider stems, so contrast does not split its cache
        let big = GlyphInstance { size: 40.0, ..g };
        assert_eq!(place(&big, base, true).0, place(&big, TextRender { contrast: 0.0, ..base }, true).0);
        // one run, two sizes: each glyph gets the key of its own size
        let mut run = GlyphRun::new(&base, 2.0, true);
        let (small, large, again) = (run.place(&g).0, run.place(&big).0, run.place(&g).0);
        assert_eq!((f32::from_bits(small.size), f32::from_bits(large.size)), (24.0, 80.0));
        assert_eq!(small, again);
        assert!(small.mode.embolden() > large.mode.embolden());
        let mode = GlyphMode::new(Smoothing::Lcd(SubpixelOrder::VRgb), true, 23);
        assert_eq!((mode.smoothing(), mode.hint(), mode.embolden()), (Smoothing::Lcd(SubpixelOrder::VRgb), true, 23));
    }

    #[test]
    fn hinted_rows_are_full_or_empty() {
        // "x" has a flat top and bottom: when hinted, no row is partly covered
        // along its whole width, unhinted the top and bottom rows are
        let (fonts, font) = fonts();
        let hinted = TextRender { contrast: 0.0, ..TextRender::default() };
        for size in [11.0, 12.0, 13.0] {
            let rows = |render: &TextRender| mask(&fonts, font, 'z', size, 0.0, render).0;
            let h = rows(&hinted);
            let means = row_means(&h);
            let x_rows = (536.0 * size / 1000.0f32).round() as usize;
            assert_eq!(h.height as usize, x_rows, "size {size}: the x-height is a whole number of rows");
            // the top and bottom bars of "z" fill their rows
            assert!(means[0] > 3.0 * means[1] && means[x_rows - 1] > 3.0 * means[1], "size {size}: {means:?}");
            // 255 * (bar width / mask width): the bars are fully covered
            let full = means[0].max(means[x_rows - 1]);
            assert!(means[0] > 0.9 * full && means[x_rows - 1] > 0.9 * full, "size {size}: {means:?}");
        }
    }

    #[test]
    fn hinting_keeps_the_width() {
        let (fonts, font) = fonts();
        let flat = TextRender { contrast: 0.0, ..TextRender::default() };
        for ch in "HeglM".chars() {
            let (a, _) = mask(&fonts, font, ch, 12.0, 0.25, &flat);
            let (b, _) = mask(&fonts, font, ch, 12.0, 0.25, &TextRender { hint: false, ..flat });
            assert_eq!((a.width, a.offset[0]), (b.width, b.offset[0]), "{ch}");
        }
    }

    #[test]
    fn lcd_masks_have_three_channels_and_keep_the_ink() {
        let (fonts, font) = fonts();
        let base = TextRender { contrast: 0.0, ..TextRender::default() };
        let (gray, _) = mask(&fonts, font, 'l', 13.0, 0.0, &base);
        let ink = |m: &GlyphMask, shift: u32| m.pixels.iter().map(|p| (p >> shift) & 0xFF).sum::<u32>();
        let gray_ink = ink(&gray, 24);
        for order in [SubpixelOrder::Rgb, SubpixelOrder::Bgr, SubpixelOrder::VRgb, SubpixelOrder::VBgr] {
            let (m, _) = mask(&fonts, font, 'l', 13.0, 0.0, &TextRender { smoothing: Smoothing::Lcd(order), ..base });
            assert_eq!(m.pixels.len(), (m.width * m.height) as usize);
            for shift in [16, 8, 0] {
                // the filter moves coverage between stripes but keeps the total
                let diff = ink(&m, shift).abs_diff(gray_ink);
                assert!(diff * 20 < gray_ink, "{order:?}: channel {shift} has {} of {gray_ink}", ink(&m, shift));
            }
        }
        // a stem that starts in the middle of a pixel covers the right stripes
        // of that pixel first: blue with RGB stripes
        let (m, _) = mask(&fonts, font, 'l', 13.0, 0.5, &TextRender { smoothing: Smoothing::Lcd(SubpixelOrder::Rgb), ..base });
        let row = &m.pixels[(m.width * (m.height / 2)) as usize..][..m.width as usize];
        let left = row.iter().find(|p| *p & 0x00FF_FFFF != 0).unwrap();
        assert!(left & 0xFF > (left >> 16) & 0xFF, "left edge {left:08x} of {row:08x?}");
        // the stem of "l" is sharper than a pixel: the channels differ at its sides
        let (rgb, _) = mask(&fonts, font, 'l', 13.0, 0.25, &TextRender { smoothing: Smoothing::Lcd(SubpixelOrder::Rgb), ..base });
        let (bgr, _) = mask(&fonts, font, 'l', 13.0, 0.25, &TextRender { smoothing: Smoothing::Lcd(SubpixelOrder::Bgr), ..base });
        assert!(rgb.pixels.iter().any(|p| (p >> 16) & 0xFF != p & 0xFF), "no color at the edges");
        let swapped: Vec<u32> = rgb.pixels.iter().map(|p| (p & 0xFF00_FF00) | (p & 0xFF) << 16 | (p >> 16) & 0xFF).collect();
        assert_eq!(swapped, bgr.pixels, "BGR is RGB with red and blue swapped");
    }

    #[test]
    fn no_smoothing_is_on_or_off() {
        let (fonts, font) = fonts();
        let (m, _) = mask(&fonts, font, 'g', 12.0, 0.4, &TextRender { smoothing: Smoothing::None, ..TextRender::default() });
        assert!(m.pixels.iter().all(|&p| p == 0 || p == 0xFF00_0000));
        assert!(m.pixels.iter().any(|&p| p != 0));
    }

    #[test]
    fn contrast_strengthens_light_text_and_small_stems() {
        assert_eq!(coverage_gamma(0xFF00_0000, 1.0), 1.0, "black text keeps its coverage");
        assert_eq!(coverage_gamma(0xFFFF_FFFF, 0.0), 1.0, "no contrast: plain coverage");
        let white = coverage_gamma(0xFFFF_FFFF, TextRender::CONTRAST);
        assert!(white < 0.9 && white > 0.45, "{white}");
        assert!(gamma_table(white)[128] > 128);
        assert_eq!(gamma_table(1.0)[77], 77);
        assert!(embolden(11.0, 0.5) > embolden(20.0, 0.5) && embolden(20.0, 0.5) > 0.0);
        assert_eq!(embolden(30.0, 1.0), 0.0);
        assert_eq!(embolden(11.0, 0.0), 0.0);
        // wider stems: more ink
        let (fonts, font) = fonts();
        let ink = |contrast: f32| mask(&fonts, font, 'l', 11.0, 0.0, &TextRender { contrast, ..TextRender::default() }).0.pixels.iter().map(|p| p >> 24).sum::<u32>();
        assert!(ink(1.0) > ink(0.0));
    }

    /// The coverage of a text's glyph masks, added up.
    fn ink_of(fonts: &FontCollection, font: FontId, text: &str, size: f32) -> f64 {
        let render = TextRender::default();
        text.chars().filter(|c| *c != ' ').map(|ch| mask(fonts, font, ch, size, 0.0, &render).0.pixels.iter().map(|p| (p >> 24) as f64).sum::<f64>()).sum()
    }

    #[test]
    fn weights_made_by_drawing_get_darker_step_by_step() {
        let (mut fonts, regular) = fonts();
        let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSans-Bold.ttf")).unwrap();
        let bold = fonts.add(rf_text::Font::from_bytes(data).unwrap());
        const TEXT: &str = "Hamburgefonstiv";
        for size in [13.0, 24.0, 40.0] {
            // every step of 25 is darker than the one before, also where
            // the face changes from regular to bold (500 to 525)
            let mut last = (0, 0.0);
            for weight in (100..=900).step_by(25) {
                let ink = ink_of(&fonts, fonts.styled_weight(regular, weight, false), TEXT, size);
                assert!(ink > last.1, "size {size}: weight {weight} has {ink:.0}, {} had {:.0}", last.0, last.1);
                last = (weight, ink);
            }
            // 700 made from the regular face is close to the real bold face
            let made = ink_of(&fonts, regular.with_synth_weight(300), TEXT, size);
            let real = ink_of(&fonts, bold, TEXT, size);
            assert!((made / real - 1.0).abs() < 0.06, "size {size}: made {made:.0}, real {real:.0}");
        }
    }
}
