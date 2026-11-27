//! Styled boxes and box shadows on a GPU backend against fatmap: a radius
//! per corner, gradients with many stops, a border per side (solid, dashed,
//! dotted), outlines, shadows outside and inside, tiled images, text
//! shadows and clips with a radius per corner.
//!
//! fatmap draws the boxes as paths; the GPU works the shapes out per pixel
//! (`shaders/ui.frag`, `styled_box`). Shadows use the same formula on both
//! sides (`rf_render::styled`). Skipped (with a note) on machines without a
//! GPU for the backend. Shared by the GPU backends, like `compare.rs`.

mod common;

use common::{Limits, compare, renderer};
use rf_render::styled::{BorderSide, BorderStyle, BoxFill, BoxShadow, Radii, ShadowCut, StyledBox};
use rf_render::{DisplayList, Fill, GlyphInstance, Image, Rect, TextRender};
use rf_text::{Font, FontCollection, FontId};
use std::sync::Arc;

/// Flat areas agree within 3: a gradient is worked out in floats on the
/// GPU and in fixed steps by fatmap. The edges of curves and of the joins
/// between border sides are antialiased in two ways (a path's exact area
/// against a distance to the edge), so a few edge pixels differ more.
const SHAPES: Limits = Limits { exact: 3, edge_fraction: 0.012, worst: 40 };

/// Shadows are the same formula on both sides: only rounding differs.
const SHADOWS: Limits = Limits { exact: 2, edge_fraction: 0.0, worst: 2 };

/// A shape through a turn: fatmap draws shadows there as a filtered image.
const TURNED: Limits = Limits { exact: 4, edge_fraction: 0.02, worst: 130 };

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

fn stops(list: &[(f32, u32)]) -> Arc<[(f32, u32)]> {
    list.to_vec().into()
}

/// Corners of four kinds: an ellipse, a circle, a square one, a wide ellipse.
fn mixed_radii() -> Radii {
    Radii([[30.0, 12.0], [10.0, 10.0], [0.0, 0.0], [8.0, 24.0]])
}

/// A light and a dark stripe behind everything, so alpha shows.
fn ground(dl: &mut DisplayList, width: f32, height: f32) {
    dl.rect(Rect::new(0.0, 0.0, width, height), 0.0, Fill::Solid(0xFFE8_E4DC));
    dl.rect(Rect::new(0.0, (height * 0.5).round(), width, (height * 0.5).round()), 0.0, Fill::Solid(0xFF30_3840));
}

#[test]
fn gradients_with_many_stops_at_any_angle() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    let rainbow = stops(&[(0.0, 0xFFE0_3020), (0.2, 0xFFF0_D020), (0.2, 0xFF20_B040), (0.55, 0x0030_50E0), (0.8, 0xFF30_50E0), (1.0, 0xFFFF_FFFF)]);
    for scale in [1.0, 1.5] {
        let mut dl = DisplayList::new();
        ground(&mut dl, 420.0, 300.0);
        // linear at six angles, the last ones with round corners
        for (i, angle) in [0.0f32, 45.0, 90.0, 135.0, 200.0, 300.0].iter().enumerate() {
            let rect = Rect::new(10.0 + (i % 3) as f32 * 136.0, 10.0 + (i / 3) as f32 * 70.0, 126.0, 60.0);
            let radii = if i < 3 { Radii::ZERO } else { mixed_radii() };
            dl.styled_box(StyledBox { rect, radii, fill: BoxFill::linear_css(&rect, *angle, rainbow.clone(), false), ..StyledBox::default() });
        }
        // radial: a circle, an ellipse off the middle, a repeating one; a repeating linear one
        let two = stops(&[(0.1, 0xFFFF_E080), (0.6, 0xFF80_2010), (0.9, 0x8010_1040)]);
        let r = Rect::new(10.0, 152.0, 126.0, 60.0);
        dl.styled_box(StyledBox { rect: r, fill: BoxFill::Radial { center: (73.0, 182.0), radii: (40.0, 40.0), stops: two.clone(), repeating: false }, ..StyledBox::default() });
        let r = Rect::new(146.0, 152.0, 126.0, 60.0);
        dl.styled_box(StyledBox { rect: r, radii: Radii::uniform(14.0), fill: BoxFill::Radial { center: (170.0, 170.0), radii: (90.0, 40.0), stops: rainbow.clone(), repeating: false }, ..StyledBox::default() });
        let r = Rect::new(282.0, 152.0, 126.0, 60.0);
        dl.styled_box(StyledBox { rect: r, fill: BoxFill::Radial { center: (345.0, 182.0), radii: (30.0, 20.0), stops: two.clone(), repeating: true }, ..StyledBox::default() });
        let r = Rect::new(10.0, 224.0, 398.0, 60.0);
        let BoxFill::Linear { from, .. } = BoxFill::linear_css(&r, 110.0, two.clone(), true) else { unreachable!() };
        dl.styled_box(StyledBox { rect: r, radii: Radii::uniform(30.0), fill: BoxFill::Linear { from, to: (from.0 + 37.0, from.1 + 13.0), stops: two, repeating: true }, ..StyledBox::default() });
        let (w, h) = ((420.0 * scale) as u32, (300.0 * scale) as u32);
        // hard stops and the seam of a repeating gradient fall on other
        // pixels by a fraction: such lines count as edges
        compare(&mut gpu, &format!("box-gradients-{scale}"), &dl, &fonts, w, h, scale, Limits { exact: 4, edge_fraction: 0.005, worst: 255 });
    }
}

#[test]
fn a_radius_per_corner_with_a_border() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    for scale in [1.0, 1.5] {
        let mut dl = DisplayList::new();
        ground(&mut dl, 420.0, 200.0);
        // fill and one border, both partly see-through
        let rect = Rect::new(12.0, 12.0, 180.0, 80.0);
        dl.styled_box(StyledBox { rect, radii: mixed_radii(), fill: BoxFill::Solid(0xC030_80E0), border: [BorderSide::solid(6.0, 0xA0F0_F0F0); 4] });
        // radii larger than the box: made to fit
        let rect = Rect::new(210.0, 12.0, 190.0, 50.0);
        dl.styled_box(StyledBox { rect, radii: Radii([[200.0, 200.0], [40.0, 80.0], [200.0, 200.0], [0.0, 0.0]]), fill: BoxFill::Solid(0xFFE0_9020), border: [BorderSide::solid(2.0, 0xFF10_1010); 4] });
        // a border wider than a radius: the inner corner is square
        let rect = Rect::new(12.0, 108.0, 120.0, 76.0);
        dl.styled_box(StyledBox { rect, radii: Radii([[8.0, 8.0], [30.0, 30.0], [8.0, 20.0], [40.0, 12.0]]), fill: BoxFill::Solid(0xFF20_A060), border: [BorderSide::solid(12.0, 0xFF10_3050); 4] });
        // only a border; an outline around a box
        let rect = Rect::new(150.0, 108.0, 110.0, 76.0);
        dl.styled_box(StyledBox { rect, radii: mixed_radii(), fill: BoxFill::None, border: [BorderSide::solid(3.0, 0xFFE0_3020); 4] });
        let rect = Rect::new(290.0, 118.0, 100.0, 56.0);
        dl.styled_box(StyledBox { rect, radii: mixed_radii(), fill: BoxFill::Solid(0xFFF0_F0F0), ..StyledBox::default() });
        dl.styled_box(StyledBox::outline(rect, mixed_radii(), 2.0, 3.0, BorderStyle::Solid, 0xFF30_90FF));
        let (w, h) = ((420.0 * scale) as u32, (200.0 * scale) as u32);
        compare(&mut gpu, &format!("box-radii-{scale}"), &dl, &fonts, w, h, scale, SHAPES);
    }
}

#[test]
fn a_border_per_side_solid_dashed_and_dotted() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    let side = |width: f32, color: u32, style: BorderStyle| BorderSide { width, color, style };
    for scale in [1.0, 2.0] {
        let mut dl = DisplayList::new();
        ground(&mut dl, 420.0, 220.0);
        // four widths and colors: the joins run from corner to corner
        let rect = Rect::new(12.0, 12.0, 120.0, 80.0);
        let border = [side(4.0, 0xFFE0_3020, BorderStyle::Solid), side(16.0, 0xFF20_B040, BorderStyle::Solid), side(10.0, 0xFF30_50E0, BorderStyle::Solid), side(24.0, 0xFFF0_D020, BorderStyle::Solid)];
        dl.styled_box(StyledBox { rect, radii: Radii::ZERO, fill: BoxFill::Solid(0xFFFF_FFFF), border });
        // the same with round corners, and one side missing
        let rect = Rect::new(150.0, 12.0, 120.0, 80.0);
        let border = [side(4.0, 0xFFE0_3020, BorderStyle::Solid), side(16.0, 0x8020_B040, BorderStyle::Solid), BorderSide::NONE, side(24.0, 0xFFF0_D020, BorderStyle::Solid)];
        dl.styled_box(StyledBox { rect, radii: mixed_radii(), fill: BoxFill::Solid(0xFF40_4860), border });
        // one color, two widths (a tab): no join shows
        let rect = Rect::new(288.0, 12.0, 120.0, 80.0);
        let border = [side(6.0, 0xFF10_1010, BorderStyle::Solid), side(1.0, 0xFF10_1010, BorderStyle::Solid), side(1.0, 0xFF10_1010, BorderStyle::Solid), side(1.0, 0xFF10_1010, BorderStyle::Solid)];
        dl.styled_box(StyledBox { rect, radii: Radii([[8.0, 8.0], [8.0, 8.0], [0.0, 0.0], [0.0, 0.0]]), fill: BoxFill::Solid(0xFFD0_D8E0), border });
        // dashed and dotted, on straight boxes
        let rect = Rect::new(12.0, 110.0, 120.0, 90.0);
        dl.styled_box(StyledBox { rect, radii: Radii::ZERO, fill: BoxFill::Solid(0xFFFF_FFFF), border: [side(4.0, 0xFF20_4080, BorderStyle::Dashed); 4] });
        let rect = Rect::new(150.0, 110.0, 120.0, 90.0);
        dl.styled_box(StyledBox { rect, radii: Radii::ZERO, fill: BoxFill::None, border: [side(6.0, 0xFFE0_6020, BorderStyle::Dotted); 4] });
        // one of each on one box
        let rect = Rect::new(288.0, 110.0, 120.0, 90.0);
        let border = [side(8.0, 0xFFE0_3020, BorderStyle::Dotted), side(3.0, 0xFF20_B040, BorderStyle::Dashed), side(8.0, 0xFF30_50E0, BorderStyle::Solid), side(5.0, 0xFF10_1010, BorderStyle::Dashed)];
        dl.styled_box(StyledBox { rect, radii: Radii::uniform(10.0), fill: BoxFill::Solid(0xFFF4_F0E8), border });
        let (w, h) = ((420.0 * scale) as u32, (220.0 * scale) as u32);
// Round dots are all edge. Where two sides of different colors meet,
        // fatmap cuts each with a soft clip and the fill shows through the
        // join a little; the GPU blends the two colors there.
        compare(&mut gpu, &format!("box-sides-{scale}"), &dl, &fonts, w, h, scale, Limits { exact: 3, edge_fraction: 0.02, worst: 130 });
    }
}

#[test]
fn box_shadows_outside_and_inside() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    for scale in [1.0, 1.5] {
        let mut dl = DisplayList::new();
        ground(&mut dl, 420.0, 220.0);
        let panel = |dl: &mut DisplayList, rect: Rect, radii: Radii| dl.styled_box(StyledBox { rect, radii, fill: BoxFill::Solid(0x80F4_F0E8), ..StyledBox::default() });
        // outer, blurred, offset and spread, not drawn under the (see-through) box
        let rect = Rect::new(24.0, 20.0, 110.0, 70.0);
        dl.box_shadow(BoxShadow::outer(rect, mixed_radii(), 4.0, 6.0, 12.0, 2.0, 0xC000_0000));
        panel(&mut dl, rect, mixed_radii());
        // two outer shadows, the second one sharp (a ring)
        let rect = Rect::new(160.0, 20.0, 110.0, 70.0);
        dl.box_shadow(BoxShadow::outer(rect, Radii::uniform(12.0), 0.0, 8.0, 24.0, -4.0, 0xA020_40C0));
        dl.box_shadow(BoxShadow::outer(rect, Radii::uniform(12.0), 0.0, 0.0, 0.0, 3.0, 0xFFE0_9020));
        panel(&mut dl, rect, Radii::uniform(12.0));
        // an outer shadow that is not cut
        let rect = Rect::new(296.0, 20.0, 100.0, 70.0);
        dl.box_shadow(BoxShadow { rect, radii: mixed_radii(), blur: 10.0, color: 0xFF80_1010, cut: ShadowCut::None });
        // inset: blurred with an offset; a sharp line of light on top; a spread
        let rect = Rect::new(24.0, 124.0, 110.0, 70.0);
        panel(&mut dl, rect, mixed_radii());
        dl.box_shadow(BoxShadow::inset(rect, mixed_radii(), 3.0, 5.0, 10.0, 0.0, 0xE000_0000));
        let rect = Rect::new(160.0, 124.0, 110.0, 70.0);
        panel(&mut dl, rect, Radii::uniform(10.0));
        dl.box_shadow(BoxShadow::inset(rect, Radii::uniform(10.0), 0.0, 1.0, 0.0, 0.0, 0xFFFF_FFFF));
        dl.box_shadow(BoxShadow::inset(rect, Radii::uniform(10.0), 0.0, -2.0, 6.0, 0.0, 0x8000_0000));
        let rect = Rect::new(296.0, 124.0, 100.0, 70.0);
        panel(&mut dl, rect, Radii::ZERO);
        dl.box_shadow(BoxShadow::inset(rect, Radii::ZERO, 0.0, 0.0, 16.0, 6.0, 0xFF20_60E0));
        let (w, h) = ((420.0 * scale) as u32, (220.0 * scale) as u32);
        // the panels are paths in fatmap: their curved edges are the only edges here
        compare(&mut gpu, &format!("box-shadows-{scale}"), &dl, &fonts, w, h, scale, Limits { edge_fraction: 0.002, worst: 12, ..SHADOWS });
    }
}

#[test]
fn boxes_and_shadows_in_a_turn_and_under_clips() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    let mut dl = DisplayList::new();
    ground(&mut dl, 420.0, 240.0);
    let rainbow = stops(&[(0.0, 0xFFE0_3020), (0.5, 0xFFF0_D020), (1.0, 0xFF30_50E0)]);
    let side = |width: f32, color: u32, style: BorderStyle| BorderSide { width, color, style };
    let rect = Rect::new(-70.0, -40.0, 140.0, 80.0);
    let card = |dl: &mut DisplayList| {
        dl.box_shadow(BoxShadow::outer(rect, mixed_radii(), 0.0, 6.0, 14.0, 0.0, 0xA000_0000));
        let border = [side(3.0, 0xFF10_1010, BorderStyle::Solid), side(8.0, 0xFF20_B040, BorderStyle::Solid), side(3.0, 0xFF10_1010, BorderStyle::Dashed), side(8.0, 0xFFE0_3020, BorderStyle::Solid)];
        dl.styled_box(StyledBox { rect, radii: mixed_radii(), fill: BoxFill::linear_css(&rect, 60.0, rainbow.clone(), false), border });
        dl.box_shadow(BoxShadow::inset(Rect::new(-62.0, -37.0, 124.0, 74.0), mixed_radii().inset([3.0, 8.0, 3.0, 8.0]), 0.0, 3.0, 8.0, 0.0, 0xC000_0000));
    };
    // turned by 20 degrees and made larger
    let (sin, cos) = 20f32.to_radians().sin_cos();
    dl.push_transform([cos * 1.2, sin * 1.2, -sin * 1.2, cos * 1.2, 110.0, 120.0], false);
    card(&mut dl);
    dl.pop_transform();
    // an animating transform, under a round clip that cuts it
    dl.push_clip(Rect::new(230.0, 30.0, 170.0, 180.0), 40.0);
    dl.push_transform([cos, -sin, sin, cos, 320.0, 110.0], true);
    card(&mut dl);
    dl.pop_transform();
    dl.pop_clip();
    compare(&mut gpu, "box-turned", &dl, &fonts, 420, 240, 1.0, TURNED);
}

#[test]
fn tiled_images_text_shadows_and_clips_with_radii() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    // 24 x 16: a soft blob on a see-through ground with a frame, so the
    // tiles and their edges show (a scaled image is filtered a little
    // differently by fatmap and by the GPU's sprites; soft content keeps
    // that small)
    let pixels: Vec<u32> = (0..24 * 16)
        .map(|i| {
            let (x, y) = (i % 24, i / 24);
            if x == 0 || y == 0 {
                return 0xFF20_4080;
            }
            let d = (((x as f32 - 12.0) / 12.0).powi(2) + ((y as f32 - 8.0) / 8.0).powi(2)).min(1.0);
            let v = (255.0 * (1.0 - d)) as u32;
            // premultiplied
            v << 24 | v << 16 | (v * 6 / 10) << 8 | (v / 8)
        })
        .collect();
    let image = Arc::new(Image::new(24, 16, pixels));
    for scale in [1.0, 1.5] {
        let mut dl = DisplayList::new();
        ground(&mut dl, 420.0, 220.0);
        // tiles at their own size, cut by the area on all sides
        dl.image_tiled(Rect::new(10.0, 10.0, 130.0, 60.0), Rect::new(16.0, 14.0, 24.0, 16.0), image.clone(), 1.0, true, true, scale);
        // tiles of a size that is no whole number of pixels, across only, faded
        dl.image_tiled(Rect::new(150.0, 10.0, 130.0, 60.0), Rect::new(150.0, 20.0, 37.3, 25.5), image.clone(), 0.7, true, false, scale);
        // one tile, placed and cut
        dl.image_tiled(Rect::new(290.0, 10.0, 120.0, 60.0), Rect::new(330.0, 30.0, 96.0, 64.0), image.clone(), 1.0, false, false, scale);
        // text shadows: sharp, blurred, and two under one text
        let glyphs = text(&fonts, font, "Shadow", 16.0, 120.0, 30.0);
        dl.text_shadow(0xFF10_1010, &glyphs, TextRender::default(), 2.0, 2.0, 0.0);
        dl.glyphs(0xFFF0_C040, glyphs);
        let glyphs = text(&fonts, font, "Glow", 150.0, 120.0, 30.0);
        dl.text_shadow(0xFF30_90FF, &glyphs, TextRender::default(), 0.0, 0.0, 8.0);
        dl.text_shadow(0xFF10_1010, &glyphs, TextRender::default(), 1.0, 3.0, 3.0);
        dl.glyphs(0xFFFF_FFFF, glyphs);
        // a clip with a radius per corner: what is inside is cut to the shape
        let rect = Rect::new(280.0, 90.0, 120.0, 110.0);
        let layered = dl.push_clip_radii(rect, &mixed_radii());
        assert!(layered, "four different corners need a mask");
        dl.rect(Rect::new(270.0, 80.0, 80.0, 140.0), 0.0, Fill::Solid(0xFFE0_3020));
        dl.rect(Rect::new(350.0, 80.0, 80.0, 140.0), 0.0, Fill::VerticalGradient(0xFF20_B040, 0xFF30_50E0));
        dl.pop_clip_radii(layered);
        // one circular radius stays a plain clip
        let plain = dl.push_clip_radii(Rect::new(16.0, 150.0, 200.0, 50.0), &Radii::uniform(12.0));
        assert!(!plain);
        dl.rect(Rect::new(0.0, 140.0, 240.0, 80.0), 0.0, Fill::Solid(0xFFB0_40C0));
        dl.pop_clip_radii(plain);
        let (w, h) = ((420.0 * scale) as u32, (220.0 * scale) as u32);
        // A masked layer and a blurred one are several passes, each rounded to
        // 8 bits (as in effects.rs). A scaled image is filtered by fatmap in
        // two ways (straight into the frame, or into a sprite of whole pixels).
        compare(&mut gpu, &format!("box-extras-{scale}"), &dl, &fonts, w, h, scale, Limits { exact: 5, edge_fraction: 0.003, worst: 30 });
    }
}

#[test]
fn boxes_share_batches_and_leave_plain_frames_alone() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    let stats = |gpu: &mut crate::backend::Gpu, dl: &DisplayList| {
        gpu.render_to_surface(dl, &fonts, 200, 100, 1.0, 0xFF00_0000).unwrap();
        gpu.stats()
    };
    // a box that needs nothing special is the plain rectangle: one draw call
    let mut dl = DisplayList::new();
    let rect = Rect::new(10.0, 10.0, 80.0, 40.0);
    dl.styled_box(StyledBox { rect, radii: Radii::uniform(6.0), fill: BoxFill::Solid(0xFF30_80E0), border: [BorderSide::solid(2.0, 0xFFFF_FFFF); 4] });
    let mut same = DisplayList::new();
    same.rect(rect, 6.0, Fill::Solid(0xFF30_80E0));
    same.border(rect, 6.0, 2.0, 0xFFFF_FFFF);
    assert_eq!(dl, same);
    let plain = stats(&mut gpu, &dl);
    assert_eq!((plain.draws, plain.build.instances, plain.build.clips), (1, 1, 1));
    // twenty styled boxes in a row are one more draw call
    for i in 0..20 {
        let rect = Rect::new(10.0 + i as f32 * 8.0, 60.0, 6.0, 30.0);
        dl.styled_box(StyledBox { rect, radii: Radii([[3.0, 6.0], [0.0, 0.0], [3.0, 3.0], [0.0, 0.0]]), fill: BoxFill::Solid(0xFFE0_9020), ..StyledBox::default() });
    }
    let boxes = stats(&mut gpu, &dl);
    assert_eq!((boxes.draws, boxes.build.instances), (2, 21));
}
