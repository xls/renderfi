//! A GPU backend against fatmap: the same display list must give the same picture.
//! Skipped (with a note) on machines without a GPU for the backend.
//!
//! Shared by the GPU backends: `crates/rf-vulkan/tests` and
//! `crates/rf-metal/tests` include this file. `crate::backend` names the
//! renderer under test.

mod common;

use common::{CLEAR, Limits, compare, compare_on, compare_surfaces, renderer};
use rf_render::{
    DisplayList, Fill, FillRule, GlyphInstance, IDENTITY, LineCap, LineJoin, Paint, Path, PathVerb, Rect, Smoothing, Spread, StrokeStyle, SubpixelOrder,
    Surface, TextRender,
};
use crate::backend::{Gpu, Options};
use rf_render::gpu::BuilderOptions;
use rf_text::{Font, FontCollection, FontId};
use std::sync::Arc;

/// Flat areas must match almost exactly (rounding only).
const EXACT: Limits = Limits { exact: 2, edge_fraction: 0.0, worst: 2 };

fn fonts() -> (FontCollection, FontId) {
    let mut fonts = FontCollection::new();
    let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSans-Regular.ttf")).unwrap();
    let id = fonts.add(Font::from_bytes(data).unwrap());
    (fonts, id)
}

fn text(fonts: &FontCollection, font: FontId, s: &str, x: f32, y: f32, size: f32) -> Vec<GlyphInstance> {
    let f = fonts.get(font).unwrap();
    let k = size / f.metrics().units_per_em as f32;
    let mut pen = x;
    s.chars()
        .map(|ch| {
            let glyph = f.glyph_id(ch).unwrap();
            let g = GlyphInstance { font, glyph, x: pen, y, size };
            pen += f.advance(glyph) * k;
            g
        })
        .collect()
}

#[test]
fn solid_rects_match_exactly() {
    let Some(mut gpu) = renderer() else { return };
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(10.0, 10.0, 100.0, 60.0), 0.0, Fill::Solid(0xFFCC_3311));
    dl.rect(Rect::new(60.0, 40.0, 100.0, 60.0), 0.0, Fill::Solid(0x8011_AA44)); // blended
    dl.rect(Rect::new(20.5, 120.25, 80.5, 30.5), 0.0, Fill::Solid(0xFF33_66FF)); // edges inside pixels
    dl.rect(Rect::new(130.0, 120.0, 0.4, 40.0), 0.0, Fill::Solid(0xFFFF_FFFF)); // thinner than a pixel
    dl.rect(Rect::new(140.3, 120.0, 0.5, 40.0), 0.0, Fill::Solid(0xFFFF_FFFF));
    dl.rect(Rect::new(150.0, 130.6, 40.0, 0.7), 0.0, Fill::Solid(0xC0FF_FF00)); // over two rows
    dl.rect(Rect::new(-20.0, 180.0, 60.0, 40.0), 0.0, Fill::Solid(0xFF00_AAAA)); // partly outside
    dl.border(Rect::new(100.0, 180.0, 80.0, 30.0), 0.0, 3.0, 0xFFEE_EE22);
    dl.border(Rect::new(100.5, 215.5, 80.0, 30.0), 0.0, 1.0, 0x80EE_22EE);
    dl.rect(Rect::new(10.0, 230.0, 60.0, 20.0), 0.0, Fill::Solid(0xFF22_4466));
    dl.border(Rect::new(10.0, 230.0, 60.0, 20.0), 0.0, 2.0, 0x90FF_FFFF); // joins the rect before it
    compare(&mut gpu, "solid-rects", &dl, &FontCollection::new(), 200, 260, 1.0, EXACT);
    assert_eq!(gpu.stats().draws, 1);
}

#[test]
fn gradients_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(10.0, 10.0, 80.0, 180.0), 0.0, Fill::VerticalGradient(0xFFFF_0000, 0xFF00_00FF));
    dl.rect(Rect::new(100.0, 10.0, 80.0, 90.5), 0.0, Fill::VerticalGradient(0xFF10_2030, 0x0010_2030)); // fades out
    dl.rect(Rect::new(100.0, 110.0, 80.0, 25.0), 0.0, Fill::VerticalGradient(0x80FF_FFFF, 0xFF00_0000));
    // fatmap reads a 256 step table, so a few levels of difference are normal
    compare(&mut gpu, "gradients", &dl, &FontCollection::new(), 200, 200, 1.0, Limits { exact: 3, edge_fraction: 0.0, worst: 3 });
}

#[test]
fn rounded_rects_and_borders_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut dl = DisplayList::new();
    for (i, radius) in [2.0, 4.0, 8.0, 16.0, 100.0].into_iter().enumerate() {
        let x = 10.0 + i as f32 * 58.0;
        dl.rect(Rect::new(x, 10.0, 50.0, 40.0), radius, Fill::Solid(0xFF3D_7BE0));
        dl.border(Rect::new(x, 60.0, 50.0, 40.0), radius, 1.0, 0xFFE0_E0E0);
        dl.rect(Rect::new(x + 0.5, 110.5, 50.0, 40.0), radius, Fill::VerticalGradient(0xFF50_5560, 0xFF30_3338));
        dl.border(Rect::new(x + 0.5, 110.5, 50.0, 40.0), radius, 2.5, 0xC0FF_AA00);
        dl.border(Rect::new(x, 160.0, 50.0, 40.0), radius, 30.0, 0x80FF_FFFF); // wider than half: filled
    }
    // Only pixels on the corner arcs differ: fatmap turns an arc into a few
    // straight lines, the shader uses the true circle (checked against a
    // supersampled circle: the shader is within 1/255 of it). Where a border
    // that lets the fill through lies on a fill of the same shape, the
    // shader works out both in one pixel; fatmap draws one after the other,
    // so on the outer edge a little more of the fill shows.
    compare(&mut gpu, "rounded", &dl, &FontCollection::new(), 300, 210, 1.0, Limits { exact: 2, edge_fraction: 0.04, worst: 32 });
    compare(&mut gpu, "rounded-2x", &dl, &FontCollection::new(), 600, 420, 2.0, Limits { exact: 2, edge_fraction: 0.02, worst: 32 });
}

#[test]
fn clips_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut dl = DisplayList::new();
    let stripes = |dl: &mut DisplayList, x: f32, y: f32| {
        for i in 0..8 {
            dl.rect(Rect::new(x - 20.0, y - 20.0 + i as f32 * 15.0, 140.0, 10.0), 3.0, Fill::Solid(0xFF30_90D0 + i * 0x1000));
        }
    };
    dl.push_clip(Rect::new(10.0, 10.0, 80.0, 80.0), 0.0);
    stripes(&mut dl, 10.0, 10.0);
    dl.pop_clip();
    dl.push_clip(Rect::new(110.5, 10.25, 80.0, 80.5), 0.0); // edges inside pixels
    stripes(&mut dl, 110.0, 10.0);
    dl.pop_clip();
    dl.push_clip(Rect::new(210.0, 10.0, 80.0, 80.0), 20.0); // rounded
    stripes(&mut dl, 210.0, 10.0);
    dl.pop_clip();
    dl.push_clip(Rect::new(10.0, 110.0, 80.0, 80.0), 24.0); // rounded, then cut by a plain clip
    dl.push_clip(Rect::new(40.0, 100.0, 100.0, 60.0), 0.0);
    stripes(&mut dl, 10.0, 110.0);
    dl.pop_clip();
    dl.rect(Rect::new(0.0, 170.0, 100.0, 10.0), 0.0, Fill::Solid(0xFFFF_FFFF)); // back in the rounded clip
    dl.pop_clip();
    dl.rect(Rect::new(110.0, 110.0, 80.0, 80.0), 0.0, Fill::Solid(0xFF80_4020)); // no clip again
    compare(&mut gpu, "clips", &dl, &FontCollection::new(), 300, 200, 1.0, Limits { exact: 2, edge_fraction: 0.005, worst: 32 });
}

#[test]
fn text_matches() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 400.0, 60.0), 0.0, Fill::Solid(0xFFF4_F4F4));
    dl.glyphs(0xFF10_1010, text(&fonts, font, "The quick brown fox jumps over the lazy dog", 8.0, 24.0, 14.0));
    dl.glyphs(0xFF10_60C0, text(&fonts, font, "Sphinx of black quartz, judge my vow 0123456789", 8.3, 46.7, 12.0));
    dl.glyphs(0xFFE8_E8E8, text(&fonts, font, "Light on dark, size 18: Vulkan & fatmap", 8.0, 90.0, 18.0));
    dl.glyphs(0x80FF_C040, text(&fonts, font, "half transparent text, 11 px", 8.6, 115.5, 11.0));
    dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "Big 40", 8.0, 170.0, 40.0));
    dl.push_clip(Rect::new(200.0, 130.0, 120.0, 30.0), 0.0);
    dl.glyphs(0xFFFF_8080, text(&fonts, font, "clipped clipped clipped clipped", 190.0, 158.0, 24.0));
    dl.pop_clip();
    // Glyphs sit at 1/4 pixel steps on x, fatmap at the exact position: the
    // edges of glyphs differ a little, never the solid parts.
    let limits = Limits { exact: 2, edge_fraction: 0.08, worst: 40 };
    compare(&mut gpu, "text", &dl, &fonts, 400, 190, 1.0, limits);
    assert_eq!(gpu.stats().draws, 1, "rects and glyphs share one draw call");
    assert!(gpu.stats().atlas_bytes > 0);
    compare(&mut gpu, "text-2x", &dl, &fonts, 800, 380, 2.0, limits);

    // a second frame of the same list uploads only instances and clips
    gpu.render_to_surface(&dl, &fonts, 800, 380, 2.0, 0xFF00_0000).unwrap();
    let s = gpu.stats();
    assert_eq!((s.atlas_bytes, s.build.sprites_drawn), (0, 0));
    assert_eq!(s.buffer_bytes, s.build.instances * 48 + s.build.clips * 128);
}

#[test]
fn weights_made_by_drawing_match() {
    // a face drawn heavier or lighter (FontId::WEIGHT): the same outlines on both
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 400.0, 250.0), 0.0, Fill::Solid(0xFFF4_F4F4));
    for (i, weight) in [-300, -200, -100, 100, 200, 300, 500].into_iter().enumerate() {
        let id = font.with_synth_weight(weight);
        let y = 24.0 + i as f32 * 32.0;
        dl.glyphs(0xFF10_1010, text(&fonts, id, &format!("{} Hamburgefonstiv", 400 + weight), 8.0, y, if i % 2 == 0 { 22.0 } else { 13.0 }));
    }
    let limits = Limits { exact: 2, edge_fraction: 0.08, worst: 40 };
    compare(&mut gpu, "synthetic-weights", &dl, &fonts, 400, 250, 1.0, limits);
}

#[test]
fn text_at_whole_pixels_matches_closely() {
    // At a whole-pixel pen position the sprite is exactly what fatmap draws.
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let mut dl = DisplayList::new();
    let f = fonts.get(font).unwrap();
    for (i, ch) in "Hamburgefonstiv".chars().enumerate() {
        let g = GlyphInstance { font, glyph: f.glyph_id(ch).unwrap(), x: 10.0 + i as f32 * 22.0, y: 40.0, size: 28.0 };
        dl.glyphs(0xFFFF_FFFF, vec![g]);
    }
    compare(&mut gpu, "text-whole-pixels", &dl, &fonts, 350, 60, 1.0, Limits { exact: 2, edge_fraction: 0.0, worst: 2 });
}

/// Small text in every way it can be drawn, on a light and a dark panel.
fn text_modes(fonts: &FontCollection, font: FontId, smoothing: Smoothing) -> DisplayList {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 300.0, 70.0), 0.0, Fill::Solid(0xFFF4_F4F4));
    dl.rect(Rect::new(0.0, 70.0, 300.0, 70.0), 0.0, Fill::Solid(0xFF1E_1F22));
    let base = TextRender { smoothing, ..TextRender::default() };
    let line = |dl: &mut DisplayList, color: u32, s: &str, x: f32, y: f32, size: f32, render: TextRender| {
        dl.glyphs_with(color, text(fonts, font, s, x, y, size), render);
    };
    for (top, color) in [(0.0, 0xFF1A_1A1Au32), (70.0, 0xFFE6_E6E6)] {
        line(&mut dl, color, "Hinted 11 px: Extrude Bevel Inset 0123", 6.3, top + 14.4, 11.0, base);
        line(&mut dl, color, "Hinted 13 px: minimum illegal fjord", 6.6, top + 30.0, 13.0, base);
        line(&mut dl, color, "Not hinted 12 px: geometric precision", 6.0, top + 45.7, 12.0, TextRender { hint: false, ..base });
        line(&mut dl, color, "No contrast 12 px: plain coverage", 6.25, top + 60.2, 12.0, TextRender { contrast: 0.0, ..base });
    }
    // colored text, and text cut by a rounded clip
    line(&mut dl, 0xFF4A_8CFF, "accent", 250.0, 86.0, 13.0, base);
    dl.push_clip(Rect::new(236.0, 20.0, 50.0, 30.0), 8.0);
    line(&mut dl, 0xFFC0_2020, "clipped clip", 230.0, 34.0, 16.0, base);
    dl.pop_clip();
    dl
}

/// Pixels with a color tint (channels far apart): the fringes of LCD text.
fn tinted_pixels(s: &Surface, rows: std::ops::Range<usize>) -> usize {
    let tinted = |p: &u32| {
        let (r, g, b) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
        r.max(g).max(b) - r.min(g).min(b) > 24
    };
    s.rows().skip(rows.start).take(rows.len()).map(|row| row.iter().filter(|p| tinted(p)).count()).sum()
}

/// Rows of `text_modes` that hold only gray text on a gray panel.
const GRAY_ROWS: std::ops::Range<usize> = 96..140;

#[test]
fn hinted_gray_text_matches() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let dl = text_modes(&fonts, font, Smoothing::Gray);
    // both backends blend the same glyph masks: only rounding differs
    let limits = Limits { exact: 2, edge_fraction: 0.001, worst: 24 };
    let (_, image) = compare_on(&mut gpu, "text-hinted-gray", &dl, &fonts, 300, 140, 1.0, 0xFF20_2428, limits);
    assert_eq!(tinted_pixels(&image, GRAY_ROWS), 0, "gray smoothing has no color fringes");
    compare(&mut gpu, "text-hinted-gray-1.5x", &dl, &fonts, 450, 210, 1.5, limits);
    assert_eq!(gpu.stats().draws, 1);
    // on/off pixels
    let dl = text_modes(&fonts, font, Smoothing::None);
    compare(&mut gpu, "text-aliased", &dl, &fonts, 300, 140, 1.0, limits);
}

#[test]
fn lcd_text_matches() {
    let Some(mut gpu) = renderer() else { return };
    if !gpu.lcd_text() {
        eprintln!("SKIPPED: this GPU has no dual-source blending");
        return;
    }
    let (fonts, font) = fonts();
    // The CPU blends LCD text with a multiply and an add, the GPU in one
    // step: a level or two of rounding per channel.
    let limits = Limits { exact: 3, edge_fraction: 0.001, worst: 24 };
    for (name, order) in [("rgb", SubpixelOrder::Rgb), ("bgr", SubpixelOrder::Bgr), ("vrgb", SubpixelOrder::VRgb), ("vbgr", SubpixelOrder::VBgr)] {
        let dl = text_modes(&fonts, font, Smoothing::Lcd(order));
        let (_, image) = compare_on(&mut gpu, &format!("text-lcd-{name}"), &dl, &fonts, 300, 140, 1.0, 0xFF20_2428, limits);
        assert!(tinted_pixels(&image, GRAY_ROWS) > 200, "{name}: LCD text has color fringes");
        // the two large panels are drawn with the plain blend; the text and
        // the small shapes between it share one batch with the LCD blend
        assert_eq!(gpu.stats().draws, 2, "{name}");
    }
    let dl = text_modes(&fonts, font, Smoothing::Lcd(SubpixelOrder::Rgb));
    compare(&mut gpu, "text-lcd-1.5x", &dl, &fonts, 450, 210, 1.5, limits);

    // a target that is not opaque: both backends draw LCD text gray
    let (_, image) = compare_on(&mut gpu, "text-lcd-on-transparent", &dl, &fonts, 300, 140, 1.0, 0x8020_2428, limits);
    assert_eq!(tinted_pixels(&image, GRAY_ROWS), 0, "no LCD text on a target with alpha");
}

#[test]
fn lcd_text_is_gray_without_dual_source_blending() {
    // what a GPU without the dualSrcBlend feature does
    let Ok(mut gpu) = Gpu::new(&Options { lcd_text: Some(false), ..Default::default() }) else { return };
    assert!(!gpu.lcd_text());
    let (fonts, font) = fonts();
    let lcd = text_modes(&fonts, font, Smoothing::Lcd(SubpixelOrder::Rgb));
    let gray = text_modes(&fonts, font, Smoothing::Gray);
    let image = gpu.render_to_surface(&lcd, &fonts, 300, 140, 1.0, 0xFF20_2428).unwrap();
    assert_eq!(tinted_pixels(&image, GRAY_ROWS), 0);
    // the same picture as gray text, and the other shapes still match fatmap
    let same = gpu.render_to_surface(&gray, &fonts, 300, 140, 1.0, 0xFF20_2428).unwrap();
    assert_eq!(image.hash(), same.hash());
    compare(&mut gpu, "text-gray-no-dual-source", &gray, &fonts, 300, 140, 1.0, Limits { exact: 2, edge_fraction: 0.001, worst: 24 });
}

fn star(cx: f32, cy: f32, r: f32) -> Vec<PathVerb> {
    let mut v = Vec::new();
    for i in 0..5 {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * 4.0 * std::f32::consts::PI / 5.0;
        let p = (cx + r * a.cos(), cy + r * a.sin());
        v.push(if i == 0 { PathVerb::MoveTo(p.0, p.1) } else { PathVerb::LineTo(p.0, p.1) });
    }
    v.push(PathVerb::Close);
    v
}

#[test]
fn paths_match() {
    let Some(mut gpu) = renderer() else { return };
    let stroke = |width: f32, cap, join, dash: &[f32]| StrokeStyle { width, cap, join, miter_limit: 4.0, dash: dash.into(), dash_offset: 0.0 };
    let solid = |c| Paint::Solid(c);
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 400.0, 220.0), 0.0, Fill::Solid(0xFF18_1C22));

    // an SVG-like icon: curves, filled and stroked
    let icon = Arc::new(Path::new(vec![
        PathVerb::MoveTo(4.0, 20.0),
        PathVerb::CubicTo(4.0, 4.0, 28.0, 4.0, 28.0, 20.0),
        PathVerb::QuadTo(28.0, 34.0, 16.0, 30.0),
        PathVerb::LineTo(8.0, 36.0),
        PathVerb::Close,
    ]));
    dl.path(
        icon.clone(),
        [1.0, 0.0, 0.0, 1.0, 10.0, 10.0],
        Some((solid(0xFF2E_86DE), FillRule::NonZero)),
        Some((solid(0xFFFF_FFFF), stroke(1.5, LineCap::Butt, LineJoin::Round, &[]))),
    );
    dl.path(
        icon.clone(),
        [2.5, 0.0, 0.0, 2.5, 60.3, 8.7],
        Some((solid(0xC0E0_4040), FillRule::NonZero)),
        Some((solid(0xFFFF_E080), stroke(2.0, LineCap::Round, LineJoin::Miter, &[]))),
    );
    // rotated and only stroked, with dashes
    let (s, c) = (0.5f32.sin(), 0.5f32.cos());
    dl.path(
        icon.clone(),
        [3.0 * c, 3.0 * s, -3.0 * s, 3.0 * c, 230.0, 5.0],
        None,
        Some((solid(0xFF60_E0A0), stroke(1.2, LineCap::Square, LineJoin::Bevel, &[4.0, 3.0]))),
    );

    // a star: the two fill rules differ in the middle
    let star_path = Arc::new(Path::new(star(0.0, 0.0, 40.0)));
    dl.path(star_path.clone(), [1.0, 0.0, 0.0, 1.0, 50.0, 160.0], Some((solid(0xFFF0_C020), FillRule::NonZero)), None);
    dl.path(star_path.clone(), [1.0, 0.0, 0.0, 1.0, 140.0, 160.0], Some((solid(0xFFF0_C020), FillRule::EvenOdd)), None);

    // gradients: fatmap draws them in color into the atlas
    let stops: Arc<[(f32, u32)]> = Arc::new([(0.0, 0xFFFF_4060), (0.5, 0xFF40_60FF), (1.0, 0x8040_FFA0)]);
    let linear = Paint::Linear { x1: -40.0, y1: 0.0, x2: 40.0, y2: 0.0, stops: stops.clone(), spread: Spread::Pad, transform: IDENTITY };
    let radial = Paint::Radial { cx: 0.0, cy: 0.0, r: 30.0, fx: -8.0, fy: -8.0, stops, spread: Spread::Reflect, transform: IDENTITY };
    dl.path(
        star_path.clone(),
        [1.0, 0.0, 0.0, 1.0, 230.0, 160.0],
        Some((linear, FillRule::NonZero)),
        Some((solid(0xFFFF_FFFF), stroke(2.0, LineCap::Butt, LineJoin::Miter, &[]))),
    );
    dl.path(
        star_path,
        [1.0, 0.0, 0.0, 1.0, 330.0, 160.0],
        Some((radial.clone(), FillRule::EvenOdd)),
        Some((radial, stroke(3.0, LineCap::Butt, LineJoin::Round, &[]))),
    );

    // Paths sit at 1/4 pixel steps; these use whole or quarter positions except
    // the second icon, so only its edges differ.
    let limits = Limits { exact: 2, edge_fraction: 0.008, worst: 32 };
    compare(&mut gpu, "paths", &dl, &FontCollection::new(), 400, 220, 1.0, limits);
    assert_eq!(gpu.stats().draws, 1, "one mask page and one color page: one draw call");
    compare(&mut gpu, "paths-1.5x", &dl, &FontCollection::new(), 600, 330, 1.5, limits);
}

#[test]
fn a_huge_path_is_tiled_and_matches() {
    let Some(mut gpu) = renderer() else { return };
    // a curve across a 2400 pixel wide target: wider than one 2048 atlas page
    let wave = Arc::new(Path::new(vec![PathVerb::MoveTo(0.0, 150.0), PathVerb::CubicTo(800.0, -150.0, 1600.0, 450.0, 2400.0, 150.0)]));
    let style = StrokeStyle { width: 6.0, cap: LineCap::Round, join: LineJoin::Round, miter_limit: 4.0, dash: Arc::new([]), dash_offset: 0.0 };
    let mut dl = DisplayList::new();
    dl.path(wave, IDENTITY, None, Some((Paint::Solid(0xFFFF_D040), style)));
    compare(&mut gpu, "huge-path", &dl, &FontCollection::new(), 2400, 300, 1.0, EXACT);
    assert_eq!(gpu.stats().build.instances, 2, "two tiles");
}

#[test]
fn many_frames_and_sizes_reuse_the_renderer() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    for i in 0..12u32 {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(4.0, 4.0, 60.0 + i as f32, 30.0), 6.0, Fill::Solid(0xFF40_80C0));
        dl.glyphs(0xFFFF_FFFF, text(&fonts, font, &format!("frame {i}"), 8.0, 24.0, 12.0 + i as f32));
        let (w, h) = (120 + (i % 3) * 40, 60 + (i % 2) * 30);
        let s = gpu.render_to_surface(&dl, &fonts, w, h, 1.0, 0xFF00_0000).unwrap();
        assert_eq!((s.width(), s.height()), (w, h));
        assert_eq!(s.pixel(w - 1, h - 1), 0xFF00_0000, "the clear color");
        assert_eq!(s.pixel(20, 6), 0xFF40_80C0, "the rect");
    }
    // an empty list is fine too
    let s = gpu.render_to_surface(&DisplayList::new(), &fonts, 16, 16, 1.0, 0x8000_FF00).unwrap();
    assert_eq!(s.pixel(3, 3), 0x8000_FF00, "a transparent clear color comes back as straight alpha");
}

#[test]
fn shadows_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 400.0, 220.0), 0.0, Fill::Solid(0xFFE8_E8EC));
    for (i, (blur, radius)) in [(0.0, 0.0), (4.0, 2.0), (12.0, 6.0), (24.0, 12.0)].into_iter().enumerate() {
        let x = 20.0 + i as f32 * 95.0;
        dl.shadow(Rect::new(x + 2.0, 34.0, 70.0, 60.0), radius, blur, 0x6600_0000);
        dl.rect(Rect::new(x, 30.0, 70.0, 60.0), radius, Fill::Solid(0xFFFF_FFFF));
        // a colored shadow on its own
        dl.shadow(Rect::new(x, 130.0, 70.0, 50.0), radius, blur, 0xCC33_66FF);
    }
    // Both use the same formula; the CPU snaps the shadow box to whole pixels
    // and the GPU does not, which moves soft edges by less than a pixel.
    compare(&mut gpu, "shadows", &dl, &FontCollection::new(), 400, 220, 1.0, Limits { exact: 3, edge_fraction: 0.03, worst: 40 });
}

#[test]
fn images_match() {
    let Some(mut gpu) = renderer() else { return };
    // a test card: four colored quadrants
    let (w, h) = (64u32, 48u32);
    let mut px = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            px.push(match (x < w / 2, y < h / 2) {
                (true, true) => 0xFFFF_0000,
                (false, true) => 0xFF00_FF00,
                (true, false) => 0xFF00_00FF,
                (false, false) => 0x80FF_FFFF,
            });
        }
    }
    let img = Arc::new(rf_render::Image::new(w, h, px.clone()));
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 300.0, 120.0), 0.0, Fill::Solid(0xFF20_2428));
    dl.image(Rect::new(10.0, 10.0, 64.0, 48.0), img.clone()); // 1:1
    dl.image(Rect::new(90.0, 10.0, 128.0, 96.0), img.clone()); // scaled 2x
    compare(&mut gpu, "images", &dl, &FontCollection::new(), 300, 120, 1.0, Limits { exact: 3, edge_fraction: 0.03, worst: 255 });
    // a new version of the same image is uploaded again
    let v2 = Arc::new(img.next(w, h, vec![0xFF12_3456; (w * h) as usize]));
    let mut dl2 = DisplayList::new();
    dl2.image(Rect::new(10.0, 10.0, 64.0, 48.0), v2);
    compare(&mut gpu, "images-v2", &dl2, &FontCollection::new(), 100, 80, 1.0, EXACT);
}

/// The colours of a picture that has no colour of `colors` mixed in
/// (pixels inside `r` only).
fn foreign_pixels(s: &Surface, r: [u32; 4], colors: &[u32]) -> usize {
    let mut n = 0;
    for y in r[1]..r[3] {
        for x in r[0]..r[2] {
            n += !colors.contains(&s.pixel(x, y)) as usize;
        }
    }
    n
}

#[test]
fn nearest_images_match_and_stay_sharp() {
    // CSS `image-rendering: pixelated`: a 4 x 4 checker scaled up 12 times
    // has only its own colours, on the GPU as on the CPU, also through a
    // transform that scales it up
    let Some(mut gpu) = renderer() else { return };
    let (a, b) = (0xFFE0_3020u32, 0xFF20_60E0u32);
    let px: Vec<u32> = (0..16).map(|i| if (i % 4 + i / 4) % 2 == 0 { a } else { b }).collect();
    let img = Arc::new(rf_render::Image::new(4, 4, px));
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 200.0, 120.0), 0.0, Fill::Solid(0xFF20_2428));
    dl.image_sampled(Rect::new(4.0, 4.0, 48.0, 48.0), img.clone(), 1.0, rf_render::Sampling::Nearest);
    dl.image_sampled(Rect::new(60.0, 4.0, 48.0, 48.0), img.clone(), 1.0, rf_render::Sampling::Smooth);
    // scaled 3 times by a transform that moves (animating: filtered by the shader)
    dl.push_transform([3.0, 0.0, 0.0, 3.0, 116.0, 4.0], true);
    dl.image_sampled(Rect::new(0.0, 0.0, 16.0, 16.0), img.clone(), 1.0, rf_render::Sampling::Nearest);
    dl.pop_transform();
    let (_, got) = compare_on(&mut gpu, "images-nearest", &dl, &FontCollection::new(), 200, 120, 1.0, CLEAR, Limits { exact: 3, edge_fraction: 0.05, worst: 255 });
    assert_eq!(foreign_pixels(&got, [4, 4, 52, 52], &[a, b]), 0, "pixelated: only the picture's own colours");
    assert!(foreign_pixels(&got, [60, 4, 108, 52], &[a, b]) > 100, "smooth: the colours are mixed at the edges of the pixels");
    // through the transform: sharp but for a thin line at the edges of the pixels
    let mixed = foreign_pixels(&got, [117, 5, 163, 51], &[a, b]);
    assert!(mixed < 46 * 46 / 3, "pixelated through a transform stays nearly sharp: {mixed} mixed pixels");
}

#[test]
fn volatile_paths_match() {
    // paths the app replaces each frame (canvas drawings) are not cached on the GPU
    let Some(mut gpu) = renderer() else { return };
    for frame in 0..3 {
        let mut verbs = vec![rf_render::PathVerb::MoveTo(10.0, 60.0)];
        verbs.push(rf_render::PathVerb::CubicTo(60.0, 60.0 - frame as f32 * 10.0, 90.0, 10.0, 190.0, 20.0));
        let mut p = rf_render::Path::new(verbs);
        p.set_volatile(true);
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 200.0, 80.0), 0.0, Fill::Solid(0xFF20_2428));
        let style = rf_render::StrokeStyle { width: 2.0, cap: rf_render::LineCap::Round, join: rf_render::LineJoin::Round, miter_limit: 4.0, dash: Arc::from([]), dash_offset: 0.0 };
        dl.path(Arc::new(p), rf_render::IDENTITY, None, Some((rf_render::Paint::Solid(0xFF4A_8CFF), style)));
        compare(&mut gpu, &format!("volatile-{frame}"), &dl, &FontCollection::new(), 200, 80, 1.0, Limits { exact: 3, edge_fraction: 0.02, worst: 255 });
    }
}

// ---- transforms ---------------------------------------------------------------

/// Rotate by `degrees` and scale by (`sx`, `sy`) around the point (cx, cy).
fn around(cx: f32, cy: f32, degrees: f32, sx: f32, sy: f32) -> rf_render::Transform {
    let (s, c) = degrees.to_radians().sin_cos();
    let m = [c * sx, s * sx, -s * sy, c * sy, 0.0, 0.0];
    rf_render::mul(&rf_render::mul(&[1.0, 0.0, 0.0, 1.0, cx, cy], &m), &[1.0, 0.0, 0.0, 1.0, -cx, -cy])
}

/// A card: shadow, gradient, border, round corners.
fn card(dl: &mut DisplayList, r: Rect, radius: f32) {
    dl.shadow(Rect::new(r.x + 2.0, r.y + 3.0, r.width, r.height), radius, 6.0, 0x8000_0000);
    dl.rect(r, radius, Fill::VerticalGradient(0xFF4A_8CFF, 0xFF20_3C80));
    dl.border(r, radius, 2.0, 0xFFFF_FFFF);
}

#[test]
fn rotated_and_scaled_rects_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 400.0, 240.0), 0.0, Fill::Solid(0xFF30_3438));
    for (i, (degrees, sx, sy)) in [(0.0, 1.0, 1.0), (15.0, 1.0, 1.0), (45.0, 1.0, 1.0), (90.0, 1.0, 1.0), (-30.0, 1.3, 0.7)].into_iter().enumerate() {
        let x = 15.0 + i as f32 * 78.0;
        let r = Rect::new(x, 20.0, 50.0, 40.0);
        dl.push_transform(around(x + 25.0, 40.0, degrees, sx, sy), false);
        card(&mut dl, r, 8.0);
        dl.pop_transform();
        // sharp corners, a thin border, a line thinner than a pixel
        dl.push_transform(around(x + 25.0, 110.0, degrees, sx, sy), false);
        dl.rect(Rect::new(x, 95.0, 50.0, 30.0), 0.0, Fill::Solid(0xC0E0_6030));
        dl.border(Rect::new(x, 95.0, 50.0, 30.0), 0.0, 1.0, 0xFFFF_FFFF);
        dl.rect(Rect::new(x, 132.0, 50.0, 0.5), 0.0, Fill::Solid(0xFFFF_FFFF));
        dl.pop_transform();
        // a diamond: a square turned 45 degrees, scaled, inside a turned group
        dl.push_transform(around(x + 25.0, 190.0, degrees, 1.0, 1.0), false);
        dl.push_transform(around(x + 25.0, 190.0, 45.0, 0.5 + i as f32 * 0.2, 0.5 + i as f32 * 0.2), true);
        dl.rect(Rect::new(x + 10.0, 175.0, 30.0, 30.0), 3.0, Fill::Solid(0xFFF0_C020));
        dl.pop_transform();
        dl.pop_transform();
    }
    // Edges are antialiased by different methods (exact area on the CPU, one
    // edge at a time in the shader): only edge pixels differ, and not by much.
    let limits = Limits { exact: 3, edge_fraction: 0.03, worst: 64 };
    compare(&mut gpu, "transform-rects", &dl, &FontCollection::new(), 400, 240, 1.0, limits);
    assert_eq!(gpu.stats().draws, 1);
    compare(&mut gpu, "transform-rects-2x", &dl, &FontCollection::new(), 800, 480, 2.0, limits);
}

#[test]
fn transformed_text_matches() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 400.0, 200.0), 0.0, Fill::Solid(0xFFF4_F4F4));
    // scaled: sharp glyphs at the final size
    dl.push_transform(around(10.0, 30.0, 0.0, 1.5, 1.5), false);
    dl.glyphs(0xFF10_1010, text(&fonts, font, "Scaled one and a half times", 10.0, 30.0, 14.0));
    dl.pop_transform();
    dl.push_transform(around(10.0, 60.0, 0.0, 0.75, 0.75), false);
    dl.glyphs(0xFF10_60C0, text(&fonts, font, "Scaled down to three quarters of the size", 10.0, 60.0, 14.0));
    dl.pop_transform();
    // rotated
    dl.push_transform(around(200.0, 120.0, -12.0, 1.0, 1.0), false);
    dl.glyphs(0xFFC0_2020, text(&fonts, font, "Rotated text stays sharp", 120.0, 120.0, 16.0));
    dl.pop_transform();
    dl.push_transform(around(40.0, 130.0, 90.0, 1.0, 1.0), false);
    dl.glyphs(0xFF20_8020, text(&fonts, font, "Upright", 40.0, 130.0, 13.0));
    dl.pop_transform();
    let limits = Limits { exact: 2, edge_fraction: 0.08, worst: 48 };
    compare(&mut gpu, "transform-text", &dl, &fonts, 400, 200, 1.0, limits);
    assert_eq!(gpu.stats().draws, 1);
    compare(&mut gpu, "transform-text-2x", &dl, &fonts, 800, 400, 2.0, limits);
    // a transform that stays draws its sprites once
    gpu.render_to_surface(&dl, &fonts, 800, 400, 2.0, 0xFF00_0000).unwrap();
    assert_eq!((gpu.stats().atlas_bytes, gpu.stats().build.sprites_drawn), (0, 0));
}

fn icon_path() -> Arc<Path> {
    Arc::new(Path::new(vec![
        PathVerb::MoveTo(4.0, 20.0),
        PathVerb::CubicTo(4.0, 4.0, 28.0, 4.0, 28.0, 20.0),
        PathVerb::QuadTo(28.0, 34.0, 16.0, 30.0),
        PathVerb::LineTo(8.0, 36.0),
        PathVerb::Close,
    ]))
}

fn icon_stroke() -> StrokeStyle {
    StrokeStyle { width: 1.5, cap: LineCap::Round, join: LineJoin::Round, miter_limit: 4.0, dash: Arc::new([]), dash_offset: 0.0 }
}

/// Icons (paths with a fill and a stroke) and text, turned and scaled.
fn turned_icons(fonts: &FontCollection, font: FontId, animating: bool) -> DisplayList {
    let icon = icon_path();
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 400.0, 110.0), 0.0, Fill::Solid(0xFF18_1C22));
    for (i, (degrees, k)) in [(0.0, 1.0), (30.0, 1.0), (90.0, 1.0), (180.0, 1.5), (-45.0, 2.0), (200.0, 0.75)].into_iter().enumerate() {
        let x = 10.0 + i as f32 * 65.0;
        dl.push_transform(around(x + 16.0, 30.0, degrees, k, k), animating);
        dl.path(
            icon.clone(),
            [1.0, 0.0, 0.0, 1.0, x, 10.0],
            Some((Paint::Solid(0xFF2E_86DE), FillRule::NonZero)),
            Some((Paint::Solid(0xFFFF_FFFF), icon_stroke())),
        );
        dl.pop_transform();
        dl.push_transform(around(x + 16.0, 85.0, degrees, k, k), animating);
        dl.glyphs(0xFFFF_E080, text(fonts, font, "Ag", x + 6.0, 90.0, 16.0));
        dl.pop_transform();
    }
    dl
}

#[test]
fn rotated_paths_match() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let dl = turned_icons(&fonts, font, false);
    let limits = Limits { exact: 2, edge_fraction: 0.04, worst: 64 };
    compare(&mut gpu, "transform-paths", &dl, &fonts, 400, 110, 1.0, limits);
    compare(&mut gpu, "transform-paths-2x", &dl, &fonts, 800, 220, 2.0, limits);
}

#[test]
fn animating_transforms_reuse_sprites() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let dl = turned_icons(&fonts, font, true);
    // Sprites are filtered here, so curved edges are softer than fatmap's:
    // more edge pixels differ, flat areas still match.
    let limits = Limits { exact: 3, edge_fraction: 0.1, worst: 160 };
    compare(&mut gpu, "transform-animating", &dl, &fonts, 400, 110, 1.0, limits);
    assert_eq!(gpu.stats().draws, 1);
    // other angles and sizes need no new sprites: the shader turns the ones in the atlas
    let mut other = DisplayList::new();
    other.push_transform(around(200.0, 55.0, 77.0, 1.3, 1.3), true);
    other.cmds.extend(dl.cmds.iter().cloned());
    other.pop_transform();
    gpu.render_to_surface(&other, &fonts, 400, 110, 1.0, 0xFF00_0000).unwrap();
    assert_eq!((gpu.stats().atlas_bytes, gpu.stats().build.sprites_drawn), (0, 0));
}

#[test]
fn transforms_and_clips_match() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let stripes = |dl: &mut DisplayList, x: f32, y: f32| {
        for i in 0..8 {
            dl.rect(Rect::new(x - 20.0, y - 20.0 + i as f32 * 15.0, 140.0, 10.0), 3.0, Fill::Solid(0xFF30_90D0 + i * 0x1000));
        }
    };
    let mut dl = DisplayList::new();
    // a turned group inside an upright clip
    dl.push_clip(Rect::new(10.0, 10.0, 80.0, 80.0), 0.0);
    dl.push_transform(around(50.0, 50.0, 30.0, 1.0, 1.0), false);
    stripes(&mut dl, 10.0, 10.0);
    dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "clipped text", 0.0, 60.0, 18.0));
    dl.pop_transform();
    dl.pop_clip();
    // a clip inside a turned group: the clip turns too
    dl.push_transform(around(150.0, 50.0, 30.0, 1.0, 1.0), false);
    dl.push_clip(Rect::new(115.0, 15.0, 70.0, 70.0), 0.0);
    stripes(&mut dl, 110.0, 10.0);
    dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "clipped text", 100.0, 60.0, 18.0));
    dl.pop_clip();
    dl.pop_transform();
    // a rounded clip inside a turned, scaled group, cut again by a plain clip
    dl.push_transform(around(250.0, 50.0, -20.0, 1.2, 0.9), false);
    dl.push_clip(Rect::new(215.0, 15.0, 70.0, 70.0), 20.0);
    dl.push_clip(Rect::new(230.0, 0.0, 100.0, 60.0), 0.0);
    stripes(&mut dl, 210.0, 10.0);
    dl.pop_clip();
    dl.rect(Rect::new(200.0, 70.0, 100.0, 8.0), 0.0, Fill::Solid(0xFFFF_FFFF));
    dl.pop_clip();
    dl.pop_transform();
    // a scaled group (a popup growing) inside a rounded clip: corners stay round
    dl.push_clip(Rect::new(10.0, 110.0, 80.0, 80.0), 24.0);
    dl.push_transform(around(50.0, 150.0, 0.0, 1.25, 1.25), false);
    stripes(&mut dl, 10.0, 110.0);
    dl.pop_transform();
    dl.pop_clip();
    // A transform in a clip in a transform, and a scale of zero (nothing shows).
    // (The outer transform only scales: a rotated clip would act as its
    // bounding box inside the inner transform, see rf-render::gpu.)
    dl.push_transform(around(150.0, 150.0, 0.0, 0.9, 1.1), false);
    dl.push_clip(Rect::new(115.0, 115.0, 70.0, 70.0), 0.0);
    dl.push_transform(around(150.0, 150.0, 25.0, 0.8, 0.8), false);
    stripes(&mut dl, 110.0, 110.0);
    dl.pop_transform();
    dl.pop_clip();
    dl.pop_transform();
    dl.push_transform(around(250.0, 150.0, 0.0, 0.0, 0.0), false);
    stripes(&mut dl, 210.0, 110.0);
    dl.pop_transform();
    dl.rect(Rect::new(210.0, 110.0, 80.0, 80.0), 0.0, Fill::Solid(0xFF80_4020)); // no clip or transform again
    let limits = Limits { exact: 3, edge_fraction: 0.03, worst: 64 };
    compare(&mut gpu, "transform-clips", &dl, &fonts, 300, 200, 1.0, limits);
    compare(&mut gpu, "transform-clips-2x", &dl, &fonts, 600, 400, 2.0, limits);
}

#[test]
fn transformed_images_match() {
    let Some(mut gpu) = renderer() else { return };
    let (w, h) = (64u32, 48u32);
    let px: Vec<u32> = (0..w * h).map(|i| if (i % w / 8 + i / w / 8) % 2 == 0 { 0xFFE0_4040 } else { 0xFF40_60E0 }).collect();
    let img = Arc::new(rf_render::Image::new(w, h, px));
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 300.0, 120.0), 0.0, Fill::Solid(0xFF20_2428));
    dl.push_transform(around(42.0, 34.0, 0.0, 1.25, 1.25), false); // scaled: drawn at the final size
    dl.image(Rect::new(10.0, 10.0, 64.0, 48.0), img.clone());
    dl.pop_transform();
    dl.push_transform(around(150.0, 60.0, 20.0, 1.0, 1.0), false); // turned: filtered
    dl.image(Rect::new(118.0, 36.0, 64.0, 48.0), img.clone());
    dl.pop_transform();
    dl.push_transform(around(245.0, 60.0, 90.0, 1.0, 1.0), true);
    dl.image(Rect::new(213.0, 36.0, 64.0, 48.0), img);
    dl.pop_transform();
    // both filter the turned image the same way: only its outer edge differs a little
    compare(&mut gpu, "transform-images", &dl, &FontCollection::new(), 300, 120, 1.0, Limits { exact: 3, edge_fraction: 0.02, worst: 32 });
}

#[test]
fn rounded_clips_keep_their_corners_through_rotation() {
    let Some(mut gpu) = renderer() else { return };
    let fill = |dl: &mut DisplayList, x: f32, y: f32| {
        dl.rect(Rect::new(x - 40.0, y - 40.0, 180.0, 180.0), 0.0, Fill::VerticalGradient(0xFF30_90D0, 0xFFD0_6030));
    };
    let mut dl = DisplayList::new();
    // a rounded clip with a turned group inside it (a spinner in a pill)
    dl.push_clip(Rect::new(10.0, 10.0, 80.0, 80.0), 24.0);
    dl.push_transform(around(50.0, 50.0, 30.0, 1.0, 1.0), false);
    fill(&mut dl, 10.0, 10.0);
    dl.pop_transform();
    dl.pop_clip();
    // a round clip; the group inside turns, stretches and animates
    dl.push_clip(Rect::new(110.0, 10.0, 80.0, 80.0), 40.0);
    dl.push_transform(around(150.0, 50.0, -50.0, 1.3, 0.8), true);
    fill(&mut dl, 110.0, 10.0);
    dl.pop_transform();
    dl.pop_clip();
    // a rounded clip inside a turned group, with another turn inside the clip
    dl.push_transform(around(250.0, 50.0, 20.0, 1.0, 1.0), false);
    dl.push_clip(Rect::new(215.0, 20.0, 70.0, 60.0), 18.0);
    dl.push_transform(around(250.0, 50.0, 35.0, 1.2, 1.2), false);
    fill(&mut dl, 210.0, 10.0);
    dl.pop_transform();
    dl.pop_clip();
    dl.pop_transform();
    let limits = Limits { exact: 3, edge_fraction: 0.03, worst: 64 };
    let (_, image) = compare_on(&mut gpu, "transform-round-clips", &dl, &FontCollection::new(), 300, 100, 1.0, CLEAR, limits);
    // inside the clips' boxes but outside their round corners: nothing is drawn
    for (x, y) in [(13, 13), (86, 13), (13, 86), (115, 15), (184, 84)] {
        assert_eq!(image.pixel(x, y), CLEAR, "the corner at {x},{y} is cut");
    }
    assert_ne!(image.pixel(50, 50), CLEAR);
    assert_ne!(image.pixel(150, 50), CLEAR);
    assert_eq!(gpu.stats().draws, 1);
    compare(&mut gpu, "transform-round-clips-2x", &dl, &FontCollection::new(), 600, 200, 2.0, limits);
}

/// A picture with soft color changes and some alpha: a seam or a pixel
/// drawn twice shows in it.
fn soft_picture(w: u32, h: u32) -> Arc<rf_render::Image> {
    let px = (0..w * h).map(|i| {
        let (x, y) = (i % w, i / w);
        // premultiplied: no channel above the alpha
        0xC000_0000 | (x * 0xC0 / w) << 16 | (y * 0xC0 / h) << 8 | 0x60
    });
    Arc::new(rf_render::Image::new(w, h, px.collect()))
}

#[test]
fn a_large_image_shows_no_seam_inside_a_rotation() {
    // atlas pages of 64 texels: the image is cut into 3 x 2 tiles
    let small_pages = Options { builder: BuilderOptions { page_size: 64, ..Default::default() }, ..Default::default() };
    let (Ok(mut tiled), Some(mut whole)) = (Gpu::new(&small_pages), renderer()) else { return };
    let fonts = FontCollection::new();
    let image = soft_picture(150, 100);
    for (name, animating) in [("tiles-turned", false), ("tiles-turning", true)] {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 240.0, 200.0), 0.0, Fill::Solid(0xFFF0_F0F0));
        dl.push_transform(around(120.0, 100.0, 25.0, 1.1, 0.9), animating);
        dl.image(Rect::new(45.0, 50.0, 150.0, 100.0), image.clone());
        dl.pop_transform();
        let in_tiles = tiled.render_to_surface(&dl, &fonts, 240, 200, 1.0, CLEAR).unwrap();
        assert_eq!(tiled.stats().build.instances, 7, "the background and six tiles");
        // the same picture as from one sprite, but for rounding: no seam, no pixel drawn twice
        let in_one = whole.render_to_surface(&dl, &fonts, 240, 200, 1.0, CLEAR).unwrap();
        assert_eq!(whole.stats().build.instances, 2);
        compare_surfaces(name, &in_one, &in_tiles, Limits { exact: 1, edge_fraction: 0.0, worst: 1 });
        compare(&mut tiled, &format!("{name}-fatmap"), &dl, &fonts, 240, 200, 1.0, Limits { exact: 3, edge_fraction: 0.02, worst: 32 });
    }
}

#[test]
fn image_opacity_matches() {
    let Some(mut gpu) = renderer() else { return };
    let image = soft_picture(64, 48);
    let white = Arc::new(rf_render::Image::new(8, 8, vec![0xFFFF_FFFF; 64]));
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 300.0, 120.0), 0.0, Fill::VerticalGradient(0xFF20_2428, 0xFF60_7080));
    dl.image_with_opacity(Rect::new(10.0, 10.0, 64.0, 48.0), image.clone(), 1.0);
    dl.image_with_opacity(Rect::new(84.0, 10.0, 64.0, 48.0), image.clone(), 0.5);
    dl.image_with_opacity(Rect::new(158.0, 10.0, 96.0, 72.0), image.clone(), 0.2); // scaled
    dl.push_transform(around(60.0, 90.0, 15.0, 1.0, 1.0), false);
    dl.image_with_opacity(Rect::new(28.0, 66.0, 64.0, 48.0), image.clone(), 0.6);
    dl.pop_transform();
    dl.rect(Rect::new(270.0, 10.0, 20.0, 20.0), 0.0, Fill::Solid(0xFF00_0000));
    dl.image_with_opacity(Rect::new(270.0, 10.0, 20.0, 20.0), white, 0.5);
    let limits = Limits { exact: 3, edge_fraction: 0.02, worst: 32 };
    let (_, picture) = compare_on(&mut gpu, "image-opacity", &dl, &FontCollection::new(), 300, 120, 1.0, CLEAR, limits);
    // white at half opacity over black
    let gray = picture.pixel(280, 20) & 0xFF;
    assert!((0x7E..=0x82).contains(&gray), "{gray:#x}");
    assert_eq!(gpu.stats().draws, 1, "opacity needs no batch of its own");
}

#[test]
fn images_shown_smaller_are_read_from_smaller_copies() {
    let Some(mut gpu) = renderer() else { return };
    // Lines one pixel wide, black and white. Shown at a fifth of the size
    // they must give an even gray; read without smaller copies, most lines
    // are skipped and the picture is striped.
    let (w, h) = (250u32, 200u32);
    let image = Arc::new(rf_render::Image::new(w, h, (0..w * h).map(|i| if i % w % 2 == 0 { 0xFFFF_FFFF } else { 0xFF00_0000 }).collect()));
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 300.0, 120.0), 0.0, Fill::Solid(0xFF20_2428));
    dl.image(Rect::new(10.0, 10.0, 51.0, 41.0), image.clone());
    // made smaller by a transform that stays, and by one that turns and animates
    dl.push_transform(around(100.0, 30.0, 0.0, 0.23, 0.23), false);
    dl.image(Rect::new(-25.0, -70.0, 250.0, 200.0), image.clone());
    dl.pop_transform();
    for (x, animating) in [(180.0, false), (250.0, true)] {
        dl.push_transform(around(x, 60.0, 30.0, 0.2, 0.2), animating);
        dl.image(Rect::new(x - 125.0, -40.0, 250.0, 200.0), image.clone());
        dl.pop_transform();
    }
    let limits = Limits { exact: 6, edge_fraction: 0.04, worst: 140 };
    let (_, picture) = compare_on(&mut gpu, "images-small", &dl, &FontCollection::new(), 300, 120, 1.0, CLEAR, limits);
    for (x, y) in [(20, 20), (50, 40), (35, 30), (100, 30), (90, 20), (180, 60), (170, 55), (250, 60), (258, 66)] {
        let p = picture.pixel(x, y);
        let (r, b) = ((p >> 16) & 0xFF, p & 0xFF);
        assert!((0x70..=0x90).contains(&r) && r == b, "an even gray at {x},{y}: {p:#x}");
    }
    // a second frame draws no new sprites: the sizes are kept
    gpu.render_to_surface(&dl, &FontCollection::new(), 300, 120, 1.0, CLEAR).unwrap();
    assert_eq!(gpu.stats().build.sprites_drawn, 0);
}

#[test]
fn lcd_text_stays_lcd_inside_a_move() {
    let Some(mut gpu) = renderer() else { return };
    if !gpu.lcd_text() {
        eprintln!("SKIPPED: this GPU has no dual-source blending");
        return;
    }
    let (fonts, font) = fonts();
    let lcd = Arc::new(text_modes(&fonts, font, Smoothing::Lcd(SubpixelOrder::Rgb)));
    // moved by a transform, with a nested list moved again inside it
    let mut dl = DisplayList::new();
    dl.push_transform([1.0, 0.0, 0.0, 1.0, 4.0, 2.5], false);
    dl.list(lcd.clone(), (3.0, 0.5));
    dl.pop_transform();
    let limits = Limits { exact: 3, edge_fraction: 0.001, worst: 24 };
    let (_, moved) = compare_on(&mut gpu, "text-lcd-moved", &dl, &fonts, 310, 146, 1.0, 0xFF20_2428, limits);
    assert!(tinted_pixels(&moved, GRAY_ROWS.start + 3..GRAY_ROWS.end + 3) > 200, "the moved text is LCD text");
    assert_eq!(gpu.stats().draws, 2, "as without the move");
    // the same pixels as the list drawn at that place
    let mut placed = DisplayList::new();
    placed.list(lcd, (7.0, 3.0));
    let placed = gpu.render_to_surface(&placed, &fonts, 310, 146, 1.0, 0xFF20_2428).unwrap();
    assert_eq!(moved.hash(), placed.hash());
}

/// A cached drawing with every kind of command: what a native widget or a
/// canvas keeps and a frame shows as one `Cmd::List`.
fn fragment(fonts: &FontCollection, font: FontId) -> Arc<DisplayList> {
    let mut dl = DisplayList::new();
    dl.shadow(Rect::new(6.0, 6.0, 60.0, 34.0), 6.0, 8.0, 0x9000_0000);
    dl.rect(Rect::new(6.0, 6.0, 60.0, 34.0), 6.0, Fill::VerticalGradient(0xFF3A_70D0, 0xFF18_3060));
    dl.border(Rect::new(6.0, 6.0, 60.0, 34.0), 6.0, 1.0, 0xFFE8_E8E8);
    // a rounded clip of its own: the text is cut on the right
    dl.push_clip(Rect::new(8.0, 8.0, 44.0, 30.0), 6.0);
    dl.glyphs(0xFFFF_FFFF, text(fonts, font, "Nested list", 11.5, 28.25, 13.0));
    dl.pop_clip();
    dl.path(icon_path(), [1.0, 0.0, 0.0, 1.0, 70.0, 8.0], Some((Paint::Solid(0xFFFF_C040), FillRule::NonZero)), Some((Paint::Solid(0xFF10_1010), icon_stroke())));
    // a transform of its own, with a clip inside it
    dl.push_transform(around(40.0, 60.0, 20.0, 1.1, 1.1), false);
    dl.push_clip(Rect::new(10.0, 50.0, 50.0, 20.0), 0.0);
    dl.rect(Rect::new(5.0, 52.0, 70.0, 14.0), 4.0, Fill::Solid(0xFF40_B060));
    dl.glyphs(0xFF10_1010, text(fonts, font, "turned", 14.0, 63.0, 11.0));
    dl.pop_clip();
    dl.pop_transform();
    Arc::new(dl)
}

/// Frames with nested lists: at offsets, under clips, nested two deep and
/// inside transforms.
fn nested_frame(fonts: &FontCollection, font: FontId) -> DisplayList {
    let part = fragment(fonts, font);
    // a list of lists: a row of three, the last one between pixels
    let mut row = DisplayList::new();
    row.rect(Rect::new(0.0, 0.0, 290.0, 84.0), 8.0, Fill::Solid(0xFF2C_3038));
    row.list(part.clone(), (0.0, 0.0));
    row.list(part.clone(), (95.0, 2.0));
    row.push_clip(Rect::new(190.0, 0.0, 70.0, 60.0), 0.0);
    row.list(part.clone(), (190.25, 4.5));
    row.pop_clip();
    let row = Arc::new(row);

    let mut dl = DisplayList::new();
    dl.list(row.clone(), (5.0, 5.0));
    // scrolled inside a clip: the same list, cut at the left and the right
    dl.push_clip(Rect::new(10.0, 100.0, 230.0, 70.0), 0.0);
    dl.list(row.clone(), (-20.0, 80.0));
    dl.pop_clip();
    // scaled: offsets are in the transform's coordinates
    dl.push_transform([1.5, 0.0, 0.0, 1.5, 250.0, 95.0], false);
    dl.list(part.clone(), (4.0, 2.0));
    dl.pop_transform();
    // a list of lists made smaller (a clip inside a transform that only
    // scales, then the transform of the innermost list)
    dl.push_transform([0.6, 0.0, 0.0, 0.6, 5.0, 190.0], false);
    dl.list(row, (0.0, 0.0));
    dl.pop_transform();
    // turned inside an upright clip, in a transform that animates
    dl.push_clip(Rect::new(10.0, 250.0, 200.0, 85.0), 10.0);
    dl.push_transform(around(100.0, 290.0, -15.0, 1.0, 1.0), true);
    dl.list(part.clone(), (10.0, 250.0));
    dl.list(part.clone(), (105.0, 250.0));
    dl.pop_transform();
    dl.pop_clip();
    // only moved by a transform
    dl.push_transform([1.0, 0.0, 0.0, 1.0, 300.0, 180.0], false);
    dl.list(part, (0.0, 10.0));
    dl.pop_transform();
    dl
}

#[test]
fn nested_lists_match() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let dl = nested_frame(&fonts, font);
    // the turned group animates: its sprites are filtered, so edges are softer than fatmap's
    // (the rounded clip of the right part reaches past the turned group's
    // rounded clip: it is a layer, and its text is filtered once more)
    let limits = Limits { exact: 3, edge_fraction: 0.06, worst: 224 };
    compare(&mut gpu, "nested-lists", &dl, &fonts, 400, 340, 1.0, limits);
    compare(&mut gpu, "nested-lists-2x", &dl, &fonts, 800, 680, 2.0, limits);
    compare(&mut gpu, "nested-lists-1.5x", &dl, &fonts, 600, 510, 1.5, limits);
}

#[test]
fn nested_lists_draw_like_their_commands_copied() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let dl = nested_frame(&fonts, font);
    let flat = dl.flatten();
    assert!(flat.len() > dl.total_len() && dl.len() < 20, "a few commands stand for {} ", flat.len());
    for (w, h, scale) in [(400, 340, 1.0), (600, 510, 1.5)] {
        let nested = gpu.render_to_surface(&dl, &fonts, w, h, scale, 0xFF20_2428).unwrap();
        let (instances, draws) = (gpu.stats().build.instances, gpu.stats().draws);
        let copied = gpu.render_to_surface(&flat, &fonts, w, h, scale, 0xFF20_2428).unwrap();
        assert_eq!((gpu.stats().build.instances, gpu.stats().draws), (instances, draws));
        assert_eq!(nested.hash(), copied.hash(), "scale {scale}: the same pixels");
    }
}

#[test]
fn a_nested_list_moves_with_its_offset() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let part = fragment(&fonts, font);
    // a widget that scrolls: one list, another offset each frame, no new sprites
    let frame = |y: f32| {
        let mut dl = DisplayList::new();
        dl.push_clip(Rect::new(0.0, 20.0, 120.0, 60.0), 0.0);
        dl.list(part.clone(), (10.0, y));
        dl.pop_clip();
        dl
    };
    let limits = Limits { exact: 3, edge_fraction: 0.06, worst: 72 };
    compare(&mut gpu, "nested-scroll-0", &frame(10.0), &fonts, 120, 100, 1.0, limits);
    for (i, y) in [-10.0, -30.0, 30.0].into_iter().enumerate() {
        let d = frame(y);
        let (_, got) = compare_on(&mut gpu, &format!("nested-scroll-{}", i + 1), &d, &fonts, 120, 100, 1.0, 0xFF20_2428, limits);
        assert_eq!(gpu.stats().build.sprites_drawn, 0, "whole pixel moves reuse every sprite");
        assert_eq!(got.pixel(60, 10) & 0xFFFFFF, 0x202428, "nothing above the clip");
    }
}

/// Noto Sans with one of the small emoji test fonts of rf-text behind it.
fn emoji_fonts(name: &str) -> FontCollection {
    let (mut fonts, sans) = fonts();
    let path = format!("{}/../rf-text/tests/fonts/{name}-subset.ttf", env!("CARGO_MANIFEST_DIR"));
    let emoji = fonts.add(Font::from_bytes(std::fs::read(path).unwrap()).unwrap());
    fonts.set_fallbacks(vec![sans, emoji]);
    fonts
}

/// Lay out `s` (text and emoji) with the pen at (x, y).
fn shaped(fonts: &FontCollection, s: &str, x: f32, y: f32, size: f32) -> Vec<GlyphInstance> {
    let style = rf_text::TextStyle { size, ..Default::default() };
    let l = rf_text::layout(fonts, &[rf_text::Span { text: s, style }], &rf_text::LayoutOptions::default());
    l.glyphs.iter().map(|g| GlyphInstance { font: g.font, glyph: g.glyph, x: x + g.x, y, size }).collect()
}

/// A face, a heart, a thumb with a skin tone, a flag and a keycap in text.
const EMOJI_LINE: &str = "Hi \u{1F600} \u{2764}\u{FE0F} ok \u{1F44D}\u{1F3FD} \u{1F1E9}\u{1F1EA} 1\u{FE0F}\u{20E3} done";

fn emoji_list(fonts: &FontCollection) -> DisplayList {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 360.0, 75.0), 0.0, Fill::Solid(0xFFF4_F4F4));
    let lcd = TextRender { smoothing: Smoothing::Lcd(SubpixelOrder::Rgb), ..TextRender::default() };
    dl.glyphs(0xFF10_1010, shaped(fonts, EMOJI_LINE, 8.3, 22.6, 14.0));
    dl.glyphs_with(0xFF10_1010, shaped(fonts, EMOJI_LINE, 8.0, 48.0, 16.0), lcd);
    dl.glyphs(0xFF20_40A0, shaped(fonts, EMOJI_LINE, 8.6, 68.2, 11.0));
    // on dark, large, and half transparent (the emoji fade with the text)
    dl.glyphs(0xFFE8_E8E8, shaped(fonts, EMOJI_LINE, 8.0, 118.0, 30.0));
    dl.glyphs(0x80FF_FFFF, shaped(fonts, EMOJI_LINE, 8.5, 150.0, 20.0));
    dl.push_clip(Rect::new(20.0, 160.0, 200.0, 26.0), 10.0);
    dl.glyphs(0xFFFF_FFFF, shaped(fonts, "\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}", 12.0, 190.0, 36.0));
    dl.pop_clip();
    dl
}

#[test]
fn colour_glyphs_match() {
    for name in ["NotoColrV1", "TwemojiColrV0", "NotoCbdt", "NotoSbix"] {
        // (a renderer keeps glyphs by font id: one per set of fonts)
        let Some(mut gpu) = renderer() else { return };
        let fonts = emoji_fonts(name);
        let dl = emoji_list(&fonts);
        assert!(dl.cmds.iter().any(|c| matches!(c, rf_render::Cmd::Glyphs { glyphs, .. } if glyphs.iter().any(|g| g.font.is_color()))));
        // Both backends blend the same pixels of every emoji. What differs
        // is only the text around them (rounding of the glyph masks).
        let limits = Limits { exact: 2, edge_fraction: 0.002, worst: 24 };
        let (_, got) = compare_on(&mut gpu, &format!("emoji-{name}"), &dl, &fonts, 360, 200, 1.0, 0xFF20_2428, limits);
        // the emoji are in colour: yellow faces on the light panel
        let yellow = got.rows().take(75).flatten().filter(|p| (*p >> 16) & 0xFF > 200 && (*p >> 8) & 0xFF > 150 && *p & 0xFF < 110).count();
        assert!(yellow > 150, "{name}: {yellow} yellow pixels");
        assert!(gpu.stats().build.glyphs_drawn > 0);
        compare(&mut gpu, &format!("emoji-{name}-2x"), &dl, &fonts, 720, 400, 2.0, limits);
        // a second frame draws nothing new: the emoji are cached like other glyphs
        gpu.render_to_surface(&dl, &fonts, 720, 400, 2.0, 0xFF00_0000).unwrap();
        assert_eq!((gpu.stats().atlas_bytes, gpu.stats().build.sprites_drawn), (0, 0), "{name}");
    }
    // SVG glyphs (the test font has two)
    let Some(mut gpu) = renderer() else { return };
    let fonts = emoji_fonts("TwemojiSvg");
    let mut dl = DisplayList::new();
    dl.glyphs(0xFFFF_FFFF, shaped(&fonts, "a \u{1F600} b \u{2764} c", 8.0, 40.0, 32.0));
    compare(&mut gpu, "emoji-svg", &dl, &fonts, 220, 60, 1.0, Limits { exact: 2, edge_fraction: 0.002, worst: 24 });
}

#[test]
fn colour_glyphs_inside_transforms_match() {
    let Some(mut gpu) = renderer() else { return };
    let fonts = emoji_fonts("NotoColrV1");
    for animating in [false, true] {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 400.0, 160.0), 0.0, Fill::Solid(0xFF30_3438));
        // only moved: still on the pixel grid
        dl.push_transform([1.0, 0.0, 0.0, 1.0, 20.0, 6.0], animating);
        dl.glyphs(0xFFFF_FFFF, shaped(&fonts, EMOJI_LINE, 0.0, 24.0, 16.0));
        dl.pop_transform();
        // turned, and made larger
        dl.push_transform(around(100.0, 95.0, -12.0, 1.0, 1.0), animating);
        dl.glyphs(0xFFFF_FFFF, shaped(&fonts, "turn \u{1F600}\u{2764}\u{FE0F}\u{1F44D}", 40.0, 100.0, 24.0));
        dl.pop_transform();
        dl.push_transform(around(300.0, 95.0, 0.0, 1.6, 1.6), animating);
        dl.glyphs(0xFFFF_FFFF, shaped(&fonts, "x \u{1F600}\u{1F308}", 270.0, 100.0, 20.0));
        dl.pop_transform();
        // The emoji are the upright pixels read through the transform on both
        // backends, filtered in different ways: their edges differ a little.
        // (Text in a changing transform is drawn from its upright sprites
        // too, so it differs more there: the limits of `transform-animating`.)
        let limits = if animating { Limits { exact: 3, edge_fraction: 0.1, worst: 160 } } else { Limits { exact: 3, edge_fraction: 0.02, worst: 64 } };
        let name = if animating { "emoji-transform-animating" } else { "emoji-transform" };
        compare(&mut gpu, name, &dl, &fonts, 400, 160, 1.0, limits);
        compare(&mut gpu, &format!("{name}-2x"), &dl, &fonts, 800, 320, 2.0, limits);
    }
}

/// A transparent window's frame: the clear color is transparent, the
/// pixels are premultiplied alpha, and text that asks for LCD smoothing is
/// gray (there is no opaque background for the color stripes).
#[test]
fn a_transparent_frame_is_premultiplied_and_has_no_lcd_text() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let lcd = TextRender { smoothing: Smoothing::Lcd(SubpixelOrder::Rgb), ..TextRender::default() };
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(10.0, 8.0, 120.0, 30.0), 6.0, Fill::Solid(0x80FF_0000));
    dl.glyphs_with(0xFFFF_FFFF, text(&fonts, font, "Glass window", 12.0, 62.0, 16.0), lcd);
    let limits = Limits { exact: 2, edge_fraction: 0.01, worst: 24 };
    let (_, got) = compare_on(&mut gpu, "transparent-window", &dl, &fonts, 150, 76, 1.0, 0x0000_0000, limits);
    let mut cpu = Surface::new(150, 76);
    rf_render::FatmapRenderer::new(1).render(&dl, &fonts, &mut cpu, 1.0, 0x0000_0000);
    for (who, s) in [("fatmap", &cpu), ("gpu", &got)] {
        let rows: Vec<&[u32]> = s.rows().collect();
        let px = |x: usize, y: usize| rows[y][x];
        // nothing was drawn in the corner, and the panel is half red: 0x80 in
        // alpha and in red (the color times the alpha)
        assert_eq!(px(2, 2), 0, "{who}");
        let panel = px(70, 22);
        assert!((panel >> 24).abs_diff(0x80) <= 1 && ((panel >> 16) & 0xFF).abs_diff(0x80) <= 1 && panel & 0xFFFF == 0, "{who}: {panel:08X}");
        let mut ink = 0;
        for (y, row) in rows.iter().enumerate() {
            for (x, p) in row[..150].iter().enumerate() {
                let [b, g, r, a] = p.to_le_bytes();
                // premultiplied: no channel is above the alpha
                assert!(r <= a && g <= a && b <= a, "{who}: pixel ({x}, {y}) is {p:08X}");
                if y > 44 {
                    // white text on nothing, gray smoothing: one coverage for all channels
                    assert!(r == g && g == b && b == a, "{who}: text pixel ({x}, {y}) is {p:08X}");
                    ink += (a > 0) as usize;
                }
            }
        }
        assert!(ink > 200, "{who}: the text shows ({ink} pixels)");
    }
}

/// An atlas page that is full grows (`rf-render/src/gpu/atlas.rs`): its
/// texture is made new with the texels it had. The frame that makes it
/// grow, and the frames after it, draw the glyphs of the old part and of
/// the new part right.
#[test]
fn text_is_right_after_its_atlas_page_grew() {
    let options = Options { builder: BuilderOptions { page_size: 128, ..Default::default() }, ..Default::default() };
    let mut gpu = match Gpu::new(&options) {
        Ok(gpu) => gpu,
        Err(e) => return eprintln!("SKIPPED: no {} device ({e})", crate::backend::NAME),
    };
    let (fonts, font) = fonts();
    let page = |lines: usize| {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 420.0, 300.0), 0.0, Fill::Solid(0xFF18_2030));
        for line in 0..lines {
            let s: String = "Atlas pages grow".chars().map(|c| if c == ' ' { ' ' } else { char::from_u32(c as u32 + line as u32 % 3).unwrap_or(c) }).collect();
            dl.glyphs(0xFFFF_FFFF, text(&fonts, font, &s, 6.0, 30.0 + line as f32 * 34.0, 22.0 + line as f32 * 2.0));
        }
        dl
    };
    let limits = Limits { exact: 2, edge_fraction: 0.05, worst: 60 };
    // more lines in every frame: new glyphs, and the page grows on the way
    for lines in [1, 2, 3, 4, 4, 2] {
        compare(&mut gpu, &format!("atlas-grows-{lines}"), &page(lines), &fonts, 420, 300, 1.0, limits);
    }
    // one page, larger than it started (coverage: 128 x 128 bytes; LCD text: a color page of 64 x 64 texels)
    let s = gpu.stats().build;
    assert!(s.atlas_pages == 1 && s.atlas_size >= 256 * 256, "{} pages, {} bytes", s.atlas_pages, s.atlas_size);
}

/// A picture with detail in every pixel (stripes, and noise if asked
/// for), not opaque in one corner.
fn photo(width: u32, height: u32, seed: u32, noise: bool) -> Arc<rf_render::Image> {
    let pixels = (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let blue = if noise { i.wrapping_mul(2_654_435_761) >> 24 } else { (x + y) / 8 % 256 };
            let rgb = ((x * 7 + seed) % 256) << 16 | ((y * 5 + seed * 3) % 256) << 8 | blue;
            if x < 40 && y < 40 { 0x8000_0000 | (rgb >> 1) & 0x7F_7F7F } else { 0xFF00_0000 | rgb }
        })
        .collect();
    Arc::new(rf_render::Image::new(width, height, pixels))
}

/// Large pictures are cut into tiles of at most 510 x 254 pixels in atlas
/// pages of 1024 x 1024 (`rf-render/src/gpu/sprites.rs`, `TILE`). The
/// frame is the same to the bit as with one tile for a picture: on the
/// pixel grid, scaled, through transforms (the tiles are filtered across
/// their shared edges) and with the nearest pixel.
#[test]
fn pictures_in_tiles_are_the_same_picture() {
    let Some(mut gpu) = renderer() else { return };
    let none = FontCollection::new();
    // (new images for each way: a picture that is in the atlas stays as it is)
    let page = |seed: u32, noise: bool| {
        let (large, tall) = (photo(1100, 620, seed, noise), photo(300, 900, seed + 1, noise));
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 900.0, 700.0), 0.0, Fill::Solid(0xFF20_2428));
        // texel for pixel at a place between pixels, and scaled down
        dl.image(Rect::new(3.4, 2.6, 1100.0, 620.0), large.clone());
        dl.image_with_opacity(Rect::new(20.0, 400.0, 640.0, 280.0), large.clone(), 0.8);
        dl.image(Rect::new(700.0, 30.0, 150.0, 450.0), tall.clone());
        // through a turn that animates and a scale that stays: read with filtering
        dl.push_transform(around(450.0, 350.0, 17.0, 0.9, 0.9), true);
        dl.image(Rect::new(100.0, 100.0, 700.0, 395.0), large.clone());
        dl.pop_transform();
        dl.push_transform([1.3, 0.0, 0.0, 1.3, -40.0, 60.0], false);
        dl.image_with_opacity(Rect::new(300.0, 250.0, 300.0, 900.0), tall.clone(), 0.7);
        dl.pop_transform();
        dl.push_transform(around(300.0, 500.0, -8.0, 1.6, 1.6), false);
        dl.image_sampled(Rect::new(200.0, 400.0, 420.0, 237.0), large, 1.0, rf_render::Sampling::Nearest);
        dl.pop_transform();
        dl
    };
    for scale in [1.0f32, 2.0] {
        let (w, h) = ((900.0 * scale) as u32, (700.0 * scale) as u32);
        gpu.set_picture_tiles(false);
        let whole = gpu.render_to_surface(&page(1, true), &none, w, h, scale, CLEAR).unwrap();
        let instances = gpu.render_stats().instances;
        gpu.set_picture_tiles(true);
        let tiled = gpu.render_to_surface(&page(1, true), &none, w, h, scale, CLEAR).unwrap();
        assert!(gpu.render_stats().instances > instances + 10, "the pictures are in tiles");
        let differ = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| whole.pixel(x, y) != tiled.pixel(x, y)).count();
        assert_eq!(differ, 0, "at {scale}: pixels differ between pictures in tiles and in one tile");
    }
    // and against fatmap, with pictures without noise (through transforms
    // they are filtered by other code: the hard edges of the stripes differ)
    compare(&mut gpu, "pictures-in-tiles", &page(7, false), &none, 900, 700, 1.0, Limits { exact: 8, edge_fraction: 0.25, worst: 255 });
}

/// A large still picture of a window host comes in parts over some
/// frames (`Sprites::image_in_parts`), with a small copy in its place
/// until it is whole. The whole picture is the one that a renderer
/// without an upload budget draws at once, and no frame uploads more than
/// a part.
#[test]
fn a_picture_in_parts_ends_as_the_same_picture() {
    let Some(mut once) = renderer() else { return };
    let options = Options { builder: BuilderOptions { upload_budget: Some(std::time::Duration::ZERO), ..Default::default() }, ..Default::default() };
    let Ok(mut parts) = Gpu::new(&options) else { return };
    let none = FontCollection::new();
    let large = photo(1000, 1700, 3, true);
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 600.0, 900.0), 0.0, Fill::Solid(0xFF20_2428));
    dl.image(Rect::new(10.5, 10.25, 580.0, 870.0), large);
    let (w, h) = (1200, 1800);
    let whole = once.render_to_surface(&dl, &none, w, h, 2.0, CLEAR).unwrap();
    let all = once.render_stats().upload_bytes;
    assert!(all > 1160 * 1740 * 4, "the picture at once: {all} bytes in one frame");
    // seven rows of tiles of 254 pixels: seven frames
    let mut frames = 0;
    let last = loop {
        let frame = parts.render_to_surface(&dl, &none, w, h, 2.0, CLEAR).unwrap();
        frames += 1;
        let s = parts.render_stats();
        // (one row of tiles, and the small copy in the first frame; regions next to each other go up as one box)
        assert!(s.upload_bytes <= 1164 * 256 * 4 + 200 * 256 * 4, "frame {frames}: {} bytes", s.upload_bytes);
        if parts.stats().build.images_waiting == 0 {
            break frame;
        }
        // the small copy stands in: the same colors, not the same pixels
        assert!(frames < 20 && s.pictures_stood_in == 1);
        let limits = Limits { exact: 80, edge_fraction: 0.5, worst: 255 };
        compare_surfaces(&format!("picture-in-parts-{frames}"), &whole, &frame, limits);
    };
    assert_eq!(frames, 7);
    let differ = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| whole.pixel(x, y) != last.pixel(x, y)).count();
    assert_eq!(differ, 0, "the picture made in parts is the picture made at once");
}

/// A small picture in a large box is kept at its own size and stretched
/// by the shader (`Builder::push_stretched_image`), with the filter a
/// scale on the CPU has: the two pictures differ by the rounding of a
/// pixel, at the edges too (the filter finds the edge texels past the
/// edge), and the atlas takes the bytes of the small picture.
#[test]
fn a_stretched_picture_is_the_scaled_picture() {
    let Some(mut gpu) = renderer() else { return };
    let none = FontCollection::new();
    let page = |seed: u32| {
        let (small, wide) = (photo(100, 140, seed, false), photo(160, 60, seed + 1, false));
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 900.0, 1000.0), 0.0, Fill::Solid(0xFF20_2428));
        dl.image(Rect::new(20.4, 10.0, 700.0, 980.0), small.clone());
        dl.image_with_opacity(Rect::new(100.0, 300.0, 760.0, 400.6), wide, 0.9);
        // under a clip with round corners, as a card has
        dl.push_clip(Rect::new(500.0, 40.0, 380.0, 500.0), 40.0);
        dl.image(Rect::new(470.0, 20.0, 440.0, 616.0), small);
        dl.pop_clip();
        dl
    };
    for scale in [1.0f32, 3.0] {
        let (w, h) = ((900.0 * scale) as u32, (1000.0 * scale) as u32);
        gpu.set_stretched_pictures(false);
        let scaled = gpu.render_to_surface(&page(1), &none, w, h, scale, CLEAR).unwrap();
        let bytes = gpu.render_stats().upload_bytes;
        gpu.set_stretched_pictures(true);
        let stretched = gpu.render_to_surface(&page(1), &none, w, h, scale, CLEAR).unwrap();
        let now = gpu.render_stats().upload_bytes;
        assert!(now * 20 < bytes && now <= 2 * (102 * 142 + 162 * 62) * 4, "at {scale}: {bytes} bytes scaled, {now} stretched");
        // (one step of 255 in a channel: the picture is rounded once more
        // when it is scaled first; two steps in a pixel in a hundred thousand)
        let d = compare_surfaces(&format!("stretched-{scale}"), &scaled, &stretched, Limits { exact: 1, edge_fraction: 0.00001, worst: 2 });
        assert!(d.worst <= 2);
    }
}
