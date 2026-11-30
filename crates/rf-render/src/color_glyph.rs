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
//!   more than one glyph is drawn whole (a known gap);
//! - pixels of a text provider (`rf_text::TextProvider::pixels`): the
//!   glyphs the browser draws on the web.
//!
//! The text colour only matters for layers that ask for it and for
//! `currentColor` in SVG glyphs: it is part of the key just for such fonts.

use crate::GlyphInstance;
use crate::glyph::{GlyphMask, round_i32};
use rf_text::{Font, FontCollection, FontId, GlyphId, GlyphKind};

#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
#[path = "color_glyph_vector.rs"]
mod vector;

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
    let uses_color = fonts.get(g.font).is_some_and(|f| f.glyph_uses_foreground(g.glyph));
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
        // the pixels of a provider (the browser's glyphs on the web)
        GlyphKind::Bitmap if font.provider().is_some() => provided(font, key.glyph, ppem, foreground, max_size),
        #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
        GlyphKind::Layers => vector::layers(font, key.glyph, ppem, foreground, max_size),
        GlyphKind::Bitmap => picture(font, key.glyph, ppem, max_size),
        #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
        GlyphKind::Svg => vector::svg_glyph(font, key.glyph, ppem, foreground, max_size),
        // vector colour glyphs need fatmap, which the web build and builds
        // without the feature `cpu-renderer` do not have
        #[cfg(not(all(feature = "cpu-renderer", not(target_arch = "wasm32"))))]
        GlyphKind::Layers | GlyphKind::Svg => {
            let _ = foreground;
            None
        }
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

fn provided(font: &Font, glyph: GlyphId, ppem: f32, foreground: u32, max_size: u32) -> Option<GlyphMask> {
    let p = font.provider()?.pixels(glyph, ppem, foreground)?;
    let fits = p.width > 0 && p.height > 0 && p.width <= max_size && p.height <= max_size && p.pixels.len() == (p.width * p.height) as usize;
    fits.then_some(GlyphMask { width: p.width, height: p.height, offset: p.offset, pixels: p.pixels })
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

#[cfg(test)]
mod tests {
    use super::*;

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
