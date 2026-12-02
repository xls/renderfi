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
use rf_render::{DisplayList, Fill, GlyphInstance, Image, Rect, Surface, TextRender};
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
        dl.text_shadow(0xFF10_1010, (0.0, 0.0), &glyphs, TextRender::default(), 2.0, 2.0, 0.0);
        dl.glyphs(0xFFF0_C040, glyphs);
        let glyphs = text(&fonts, font, "Glow", 150.0, 120.0, 30.0);
        dl.text_shadow(0xFF30_90FF, (0.0, 0.0), &glyphs, TextRender::default(), 0.0, 0.0, 8.0);
        dl.text_shadow(0xFF10_1010, (0.0, 0.0), &glyphs, TextRender::default(), 1.0, 3.0, 3.0);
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

/// One case of `border_corners_follow_the_css_rules`: a box with circular
/// corners, a fill and a border per side.
struct Corners {
    rect: Rect,
    radius: [f32; 4],
    widths: [f32; 4],
    colors: [u32; 4],
    /// The least blue inside the inner edge (where only the background shows).
    inside: u32,
}

/// The fill of the corner cases: only blue. The borders have no blue and
/// the ground is black, so each channel tells what shows in a pixel.
const CORNER_FILL: u32 = 0xFF00_00FF;

/// The boxes of the corner test. `CORNER_FILL` fills them; the borders are
/// red, green and yellow, all opaque.
fn corner_cases() -> Vec<Corners> {
    let (red, green, yellow) = (0xFFFF_0000, 0xFF00_FF00, 0xFFFF_FF00);
    let case = |x: f32, y: f32, w: f32, h: f32, radius: [f32; 4], widths: [f32; 4], colors: [u32; 4]| Corners { rect: Rect::new(x, y, w, h), radius, widths, colors, inside: 252 };
    vec![
        // one width, one color, thin and wide (the sandbox frame of the showcase)
        case(8.0, 8.0, 70.0, 50.0, [6.0; 4], [1.0; 4], [red; 4]),
        case(90.0, 8.0, 70.0, 50.0, [12.0; 4], [3.0; 4], [red; 4]),
        // widths that differ: the inner corners are ellipses
        case(172.0, 8.0, 70.0, 50.0, [14.0, 10.0, 16.0, 8.0], [2.0, 6.0, 4.0, 1.0], [yellow; 4]),
        // a color per side: they meet on the diagonal of each corner
        case(8.0, 70.0, 70.0, 50.0, [12.0; 4], [4.0, 4.0, 4.0, 4.0], [red, green, yellow, green]),
        case(90.0, 70.0, 70.0, 50.0, [10.0, 0.0, 16.0, 6.0], [2.0, 8.0, 5.0, 3.0], [red, green, red, yellow]),
        // a border wider than the radius: the inner corner is square
        case(172.0, 70.0, 70.0, 50.0, [5.0, 8.0, 5.0, 3.0], [9.0, 7.0, 9.0, 7.0], [green; 4]),
        // radii that do not fit: all are made smaller by one factor
        case(8.0, 132.0, 110.0, 40.0, [40.0, 30.0, 30.0, 40.0], [3.0; 4], [red; 4]),
        case(130.0, 132.0, 112.0, 40.0, [50.0, 10.0, 50.0, 10.0], [5.0, 2.0, 5.0, 2.0], [yellow, green, yellow, green]),
    ]
}

/// The radii as CSS uses them (css-backgrounds 5.5, "overlapping curves"):
/// when two radii do not fit on a side, all are made smaller by the one
/// smallest factor. Worked out here, not with `Radii::clamped`, so the
/// test checks that rule too.
fn css_radii(c: &Corners) -> [f32; 4] {
    let [tl, tr, br, bl] = c.radius;
    let (w, h) = (c.rect.width, c.rect.height);
    let f = [w / (tl + tr), w / (bl + br), h / (tl + bl), h / (tr + br)].into_iter().filter(|f| f.is_finite()).fold(1.0f32, f32::min);
    c.radius.map(|r| r * f)
}

/// Is the point (logical pixels) inside a box with the corners `radii`
/// (across, down per corner: top left, top right, bottom right, bottom left)?
fn inside(x: f32, y: f32, r: [f32; 4], radii: [[f32; 2]; 4]) -> bool {
    let [x0, y0, x1, y1] = r;
    if x < x0 || x > x1 || y < y0 || y > y1 {
        return false;
    }
    let corners = [(x0, y0, 1.0, 1.0), (x1, y0, -1.0, 1.0), (x1, y1, -1.0, -1.0), (x0, y1, 1.0, -1.0)];
    for ((cx, cy, sx, sy), [rx, ry]) in corners.into_iter().zip(radii) {
        if rx <= 0.0 || ry <= 0.0 {
            continue;
        }
        // the center of the corner's ellipse, and the point seen from it
        let (ex, ey) = (cx + sx * rx, cy + sy * ry);
        let (dx, dy) = ((x - ex) * sx, (y - ey) * sy);
        if dx < 0.0 && dy < 0.0 && (dx / rx).powi(2) + (dy / ry).powi(2) > 1.0 {
            return false;
        }
    }
    true
}

/// The part of a device pixel, grown by `grow` device pixels on each side,
/// that is inside the outer edge and inside the inner edge (the CSS inner
/// border edge: each radius less the width of the side next to it; a
/// corner with a radius of 0 or less is square), from 8 x 8 samples.
fn corner_cover(c: &Corners, scale: f32, px: u32, py: u32, grow: f32) -> (f32, f32) {
    let radii = css_radii(c);
    let r = c.rect;
    let outer = [r.x, r.y, r.x + r.width, r.y + r.height];
    let [t, rt, b, l] = c.widths;
    let inner_box = [r.x + l, r.y + t, r.x + r.width - rt, r.y + r.height - b];
    let cut = |rad: f32, x: f32, y: f32| if rad - x > 0.0 && rad - y > 0.0 { [rad - x, rad - y] } else { [0.0, 0.0] };
    let inner_radii = [cut(radii[0], l, t), cut(radii[1], rt, t), cut(radii[2], rt, b), cut(radii[3], l, b)];
    let outer_radii = radii.map(|v| [v, v]);
    let (mut o, mut i) = (0, 0);
    for sy in 0..8 {
        for sx in 0..8 {
            let size = 1.0 + 2.0 * grow;
            let x = (px as f32 - grow + (sx as f32 + 0.5) / 8.0 * size) / scale;
            let y = (py as f32 - grow + (sy as f32 + 0.5) / 8.0 * size) / scale;
            o += inside(x, y, outer, outer_radii) as u32;
            i += inside(x, y, inner_box, inner_radii) as u32;
        }
    }
    (o as f32 / 64.0, i as f32 / 64.0)
}

/// Check one picture of the corner cases against the CSS shapes, pixel by
/// pixel: nothing outside the outer edge, only the fill inside the inner
/// edge, only border colors on the ring (no gap to the ground), no fill on
/// the pixels of the outer edge (no fringe), and no ground on the pixels of
/// the inner edge (no seam between border and fill). Returns what it found.
/// `fringe`: how much blue a pixel of the outer edge may have. The GPU
/// works out fill and border in one pixel: none. fatmap draws one shape
/// after the other and stops the fill in the middle of the border: on a
/// curve with a border one pixel wide a little of it shows.
fn check_corners(name: &str, cases: &[Corners], s: &Surface, scale: f32, fringe: u32) -> Vec<String> {
    let ch = |p: u32, shift: u32| (p >> shift) & 0xFF;
    let mut found = Vec::new();
    for (n, c) in cases.iter().enumerate() {
        let r = c.rect;
        let (x0, y0) = (((r.x - 2.0) * scale).floor() as u32, ((r.y - 2.0) * scale).floor() as u32);
        let (x1, y1) = (((r.x + r.width + 2.0) * scale).ceil() as u32, ((r.y + r.height + 2.0) * scale).ceil() as u32);
        let mut counts = [0usize; 5];
        for py in y0..y1.min(s.height()) {
            for px in x0..x1.min(s.width()) {
                // with a margin: a pixel is only "outside" or "inside" when
                // it is so by a quarter pixel (the samples miss slivers)
                let (o, i) = corner_cover(c, scale, px, py, 0.25);
                let p = s.pixel(px, py);
                let (red, green, blue) = (ch(p, 16), ch(p, 8), ch(p, 0));
                let at = format!("{name}: box {n}, pixel {px},{py}: {p:08x}");
                if o == 0.0 {
                    assert!(red + green + blue <= 2, "{at}: drawn outside the outer edge");
                    counts[0] += 1;
                } else if i == 1.0 {
                    assert!(red <= 3 && green <= 3 && blue >= c.inside, "{at}: not the background inside the inner edge");
                    counts[1] += 1;
                } else if o == 1.0 && i == 0.0 {
                    assert!(blue <= 3 && red + green >= 250, "{at}: a gap or the fill on the border");
                    counts[2] += 1;
                } else if i == 0.0 {
                    // the outer edge: the border's colors over the ground, no fill
                    assert!(blue <= fringe, "{at}: the fill shows at the outer edge (a fringe)");
                    counts[3] += 1;
                } else if o == 1.0 && c.inside > 0 {
                    // the inner edge: border and background, no ground
                    // (a background that does not reach the border: none)
                    assert!(red + green + blue >= (c.inside * 9 / 10).min(230), "{at}: the ground shows between border and background (a seam)");
                    counts[4] += 1;
                }
            }
        }
        found.push(format!("box {n}: {} outside, {} fill, {} border, {} outer edge, {} inner edge", counts[0], counts[1], counts[2], counts[3], counts[4]));
    }
    found
}

/// The corner cases as a display list, on black.
fn corner_list() -> DisplayList {
    let mut dl = DisplayList::new();
    for c in corner_cases() {
        let border = std::array::from_fn(|i| BorderSide::solid(c.widths[i], c.colors[i]));
        let radii = Radii(c.radius.map(|r| [r, r]));
        dl.styled_box(StyledBox { rect: c.rect, radii, fill: BoxFill::Solid(CORNER_FILL), border });
    }
    dl
}

/// As `SHAPES`, for pure colors on black: an edge pixel that differs a
/// little in coverage differs more in a channel. Where two sides meet on a
/// curve fatmap mixes their colors a little more (`side_region`, `grow`).
const CORNERS: Limits = Limits { exact: 3, edge_fraction: 0.035, worst: 96 };

/// Round corners with borders as CSS draws them, at 1x, 1.25x and 1.5x: on
/// fatmap and on the GPU, which must agree. One width and one color, widths
/// that differ, a color per side, borders wider than the radius and radii
/// that do not fit. fatmap is checked on machines without a GPU too.
#[test]
fn border_corners_follow_the_css_rules() {
    let mut gpu = renderer();
    let fonts = FontCollection::new();
    let dl = corner_list();
    let cases = corner_cases();
    for scale in [1.0, 1.25, 1.5] {
        check_both(&mut gpu, "border-corners", &cases, &dl, &fonts, scale, 3);
    }
    // the same rules for boxes whose background is drawn on its own (the
    // border then is a second command): background layers, an inset shadow,
    // background-clip padding-box and content-box
    let cases = layered_cases();
    let mut ui = layered_ui(&cases);
    let (dl, fonts) = ui.prepare_frame(250.0, 180.0);
    for scale in [1.0, 1.25, 1.5] {
        // (two commands: the GPU blends one over the other, as fatmap)
        check_both(&mut gpu, "border-layers", &cases, dl, fonts, scale, 24);
    }
}

/// Draw `dl` with fatmap and the GPU at `scale`, check both against the
/// rules of `check_corners` (`gpu_fringe`: the GPU's limit) and the GPU
/// against fatmap.
fn check_both(gpu: &mut Option<crate::backend::Gpu>, name: &str, cases: &[Corners], dl: &DisplayList, fonts: &FontCollection, scale: f32, gpu_fringe: u32) {
    let (w, h) = ((250.0 * scale) as u32, (180.0 * scale) as u32);
    let mut cpu = Surface::new(w, h);
    rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, scale, 0xFF00_0000);
    for line in check_corners(&format!("{name} fatmap {scale}x"), cases, &cpu, scale, 24) {
        eprintln!("{name} fatmap {scale}x: {line}");
    }
    if let Some(gpu) = gpu.as_mut() {
        let (_, got) = common::compare_on(gpu, &format!("{name}-{scale}"), dl, fonts, w, h, scale, 0xFF00_0000, CORNERS);
        for line in check_corners(&format!("{name} gpu {scale}x"), cases, &got, scale, gpu_fringe) {
            eprintln!("{name} gpu {scale}x: {line}");
        }
    }
}

/// Boxes with CSS backgrounds that are not one fill: their shapes for the
/// checks, and the CSS of each (the border comes from the shape).
fn layered_cases() -> Vec<Corners> {
    let (red, green, yellow) = (0xFFFF_0000, 0xFF00_FF00, 0xFFFF_FF00);
    let case = |x: f32, y: f32, radius: [f32; 4], widths: [f32; 4], colors: [u32; 4], inside: u32| Corners { rect: Rect::new(x, y, 72.0, 48.0), radius, widths, colors, inside };
    vec![
        // a gradient layer over a color
        case(8.0, 8.0, [12.0; 4], [3.0; 4], [red; 4], 0xE0),
        // a picture, tiled, over a color
        case(92.0, 8.0, [14.0, 10.0, 16.0, 8.0], [2.0, 6.0, 4.0, 1.0], [yellow; 4], 0xE0),
        // an inset shadow over the color
        case(176.0, 8.0, [12.0; 4], [4.0; 4], [green; 4], 0xC0),
        // background-clip: padding-box, a color and a gradient
        case(8.0, 68.0, [14.0; 4], [5.0; 4], [red; 4], 0xE0),
        // background-clip: content-box with padding: black between
        case(92.0, 68.0, [10.0; 4], [3.0; 4], [red, green, yellow, green], 0),
        // background-clip: content-box with no padding: the padding box
        case(176.0, 68.0, [8.0; 4], [2.0; 4], [yellow; 4], 0xF0),
        // a gradient layer with a color per side
        case(8.0, 128.0, [16.0, 4.0, 16.0, 4.0], [4.0, 8.0, 4.0, 2.0], [red, green, yellow, green], 0xE0),
    ]
}

/// The CSS backgrounds of `layered_cases`, in the same order.
const LAYERED_CSS: [&str; 7] = [
    "background: linear-gradient(#0000ff, #0000e0), #0000f0",
    "background-color: #0000e0; background-image: url(blue-tile); background-size: 6 6",
    "background-color: #0000ff; box-shadow: inset 0 0 8px #0000c0",
    "background: linear-gradient(#0000ff, #0000e0) padding-box, #0000f0; background-clip: padding-box",
    "background-color: #0000ff; background-clip: content-box; padding: 6",
    "background-color: #0000ff; background-clip: content-box",
    "background-image: linear-gradient(90deg, #0000ff, #0000e0); background-color: #0000f0",
];

/// A UI with the boxes of `layered_cases` on black.
fn layered_ui(cases: &[Corners]) -> renderfi::Ui {
    let hex = |c: u32| format!("#{:06x}", c & 0xFF_FFFF);
    let mut markup = String::from(r#"<box style="width: 250; height: 180; background-color: #000000">"#);
    for (c, css) in cases.iter().zip(LAYERED_CSS) {
        let r = c.rect;
        let [t, rt, b, l] = c.widths;
        let [a, bb, cc, d] = c.radius;
        markup += &format!(
            r#"<box style="position: absolute; left: {}; top: {}; width: {}; height: {}; border-radius: {a} {bb} {cc} {d}; border-width: {t} {rt} {b} {l}; border-color: {}; {css}"/>"#,
            r.x,
            r.y,
            r.width,
            r.height,
            c.colors.map(hex).join(" ")
        );
    }
    markup += "</box>";
    let mut ui = renderfi::Ui::with_threads(1);
    // one blue (fatmap and the GPU filter a scaled picture in two ways: a
    // picture of one color looks the same on both)
    ui.set_image("blue-tile", 6, 6, vec![0xFF00_00F0; 36]);
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui
}

/// Underlines moved by `text-underline-offset`, as thick as
/// `text-decoration-thickness` says (px and a percentage of the font
/// size), and under the descenders: on the CPU the white rows are where
/// the offset and the thickness put them; the GPU draws what the CPU draws.
#[test]
fn underline_offset_and_thickness_on_the_cpu_and_the_gpu() {
    let mut gpu = renderer();
    // black text on black: only the white lines show (whole lines, with no
    // gaps at the descenders: skip_ink_on_the_cpu_and_the_gpu has those)
    let markup = r#"<box style="width: 300; height: 200; background-color: #000000; flex-direction: column; padding: 6; gap: 6; font-size: 20; color: #000000">
      <text id="px" style="text-decoration: underline #ffffff; text-underline-offset: 5px; text-decoration-thickness: 3px; text-decoration-skip-ink: none">gap under</text>
      <text id="pc" style="text-decoration: underline #ffffff; text-underline-offset: 30%; text-decoration-thickness: 20%; text-decoration-skip-ink: none">percent</text>
      <text id="under" style="text-decoration: underline #ffffff; text-underline-position: under; text-decoration-thickness: 2px">quay below</text>
      <text style="text-decoration: underline wavy #ffffff; text-underline-offset: 6px; text-decoration-thickness: 2px">wave</text>
    </box>"#;
    let mut ui = renderfi::Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    // (the left of the text, the top of its box, the baseline in the box) of a text node
    let place = |ui: &renderfi::Ui, id: &str| {
        let l = ui.layout(ui.find(id).unwrap()).unwrap();
        (l.content.x + 2.0, l.content.y, l.text.as_ref().unwrap().lines[0].baseline)
    };
    // (left, baseline, top of the line below the baseline, thickness)
    let want = [(place(&ui, "px"), 5.0, 3.0), (place(&ui, "pc"), 6.0, 4.0)];
    let under = place(&ui, "under");
    let (dl, fonts) = ui.prepare_frame(300.0, 200.0);
    for scale in [1.0, 1.5] {
        let (w, h) = ((300.0 * scale) as u32, (200.0 * scale) as u32);
        let mut cpu = Surface::new(w, h);
        rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, scale, 0xFF00_0000);
        // the white rows of the column at x, from y on (layout pixels)
        let white = |x: f32, from: f32| -> Vec<f32> { (0..30).map(|k| from.floor() + k as f32).filter(|&y| cpu.pixel(((x + 0.5) * scale) as u32, ((y + 0.5) * scale) as u32) & 0xFF > 128).collect() };
        // (the line's top is rounded to a whole pixel of the text box)
        for ((x, y, baseline), offset, thick) in want {
            let top = y + (baseline + offset).round();
            let rows = white(x, y + baseline - 10.0);
            assert_eq!(rows, (0..thick as i32).map(|k| top + k as f32).collect::<Vec<_>>(), "scale {scale}: the line at {top}, {thick} rows");
        }
        // under: below the descenders, lower than the font's own place (about 2 px below the baseline)
        let rows = white(under.0, under.1 + under.2 - 10.0);
        assert_eq!(rows.len(), 2, "scale {scale}: {rows:?}");
        assert!(rows[0] > under.1 + under.2 + 3.0, "scale {scale}: {rows:?} below {}", under.1 + under.2);
        if let Some(gpu) = gpu.as_mut() {
            compare(gpu, &format!("underline-offset-{scale}"), dl, fonts, w, h, scale, SHAPES);
        }
    }
}

/// `display: contents` draws nothing of its own box (its background,
/// border and shadow), `contents-box` draws the box around its children,
/// and list items draw their markers before their start: on the CPU the
/// colors are where the layout puts them; the GPU draws what the CPU draws.
#[test]
fn contents_boxes_and_list_markers_on_the_cpu_and_the_gpu() {
    let mut gpu = renderer();
    let markup = r#"<box style="width: 300; height: 160; background-color: #ffffff; flex-direction: column; padding: 4; gap: 8; color: #000000; font-size: 16">
      <box style="flex-direction: row; gap: 10; height: 30">
        <box style="display: contents; background-color: #ff00ff; border: 4 solid #ff00ff; box-shadow: 0 0 6px #ff00ff; padding: 10">
          <box style="width: 40; height: 30; background-color: #00c000"/><box style="width: 40; height: 30; background-color: #00c000"/>
        </box>
      </box>
      <box style="flex-direction: row; gap: 10; height: 30">
        <box style="display: contents-box; background-color: #0000ff">
          <box style="width: 40; height: 30; background-color: #00c000"/><box style="width: 40; height: 30; background-color: #00c000"/>
        </box>
      </box>
      <box style="display: block; padding-left: 40; list-style-type: square">
        <box style="display: list-item"><text>one</text></box>
        <box style="display: list-item"><text>two</text></box>
      </box>
    </box>"#;
    let mut ui = renderfi::Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 160.0);
    let (dl, fonts) = ui.prepare_frame(300.0, 160.0);
    for scale in [1.0, 1.5] {
        let (w, h) = ((300.0 * scale) as u32, (160.0 * scale) as u32);
        let mut cpu = Surface::new(w, h);
        rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, scale, 0xFF00_0000);
        let at = |x: f32, y: f32| cpu.pixel((x * scale) as u32, (y * scale) as u32) & 0xFF_FFFF;
        let count = |x0: f32, y0: f32, x1: f32, y1: f32, f: &dyn Fn(u32) -> bool| {
            let mut n = 0;
            for y in (y0 * scale) as u32..(y1 * scale) as u32 {
                for x in (x0 * scale) as u32..(x1 * scale) as u32 {
                    n += f(cpu.pixel(x, y) & 0xFF_FFFF) as usize;
                }
            }
            n
        };
        // no magenta anywhere: the contents node draws nothing
        assert_eq!(count(0.0, 0.0, 300.0, 160.0, &|p| p == 0xFF_00FF), 0, "scale {scale}");
        // its children are drawn, with the row's gap between them
        assert_eq!((at(20.0, 20.0), at(49.0, 20.0), at(60.0, 20.0)), (0x00_C000, 0xFF_FFFF, 0x00_C000), "scale {scale}");
        // the box around the children of contents-box is blue in the gap
        assert_eq!(at(49.0, 58.0), 0x00_00FF, "scale {scale}");
        // markers: dark pixels left of each item (x < 44), none right of
        // them in the padding
        let dark = |p: u32| (p & 0xFF) < 100 && ((p >> 8) & 0xFF) < 100;
        assert!(count(10.0, 80.0, 44.0, 100.0, &dark) > 4, "scale {scale}: the first marker");
        assert!(count(10.0, 100.0, 44.0, 122.0, &dark) > 4, "scale {scale}: the second marker");
        if let Some(gpu) = gpu.as_mut() {
            compare(gpu, &format!("contents-and-markers-{scale}"), dl, fonts, w, h, scale, SHAPES);
        }
    }
}

/// Dashed, dotted and double column rules: on the CPU the column of the
/// dashed line has gaps, the double line has a gap in its middle; the GPU
/// draws what the CPU draws.
#[test]
fn column_rule_styles_on_the_cpu_and_the_gpu() {
    let mut gpu = renderer();
    let markup = r#"<box style="width: 300; height: 120; background-color: #ffffff; flex-direction: column">
      <box style="display: block; columns: 2; column-gap: 20; column-rule: 4px dashed #ff0000; width: 300"><box style="height: 50"/><box style="height: 50"/></box>
      <box style="display: block; columns: 2; column-gap: 20; column-rule: 6px double #0000ff; width: 300"><box style="height: 50"/><box style="height: 50"/></box>
    </box>"#;
    let mut ui = renderfi::Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 120.0);
    let (dl, fonts) = ui.prepare_frame(300.0, 120.0);
    for scale in [1.0, 2.0] {
        let (w, h) = ((300.0 * scale) as u32, (120.0 * scale) as u32);
        let mut cpu = Surface::new(w, h);
        rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, scale, 0xFF00_0000);
        let at = |x: f32, y: f32| cpu.pixel((x * scale) as u32, (y * scale) as u32) & 0xFF_FFFF;
        // the middle of the gap is x = 150: red dashes with white between
        let column: Vec<u32> = (0..50).map(|y| at(150.0, y as f32 + 0.5)).collect();
        assert!(column.contains(&0xFF_0000) && column.contains(&0xFF_FFFF), "scale {scale}: {column:x?}");
        // the double line: blue, white, blue across its 6 px
        assert_eq!((at(148.5, 75.0), at(150.0, 75.0), at(151.5, 75.0)), (0x00_00FF, 0xFF_FFFF, 0x00_00FF), "scale {scale}");
        if let Some(gpu) = gpu.as_mut() {
            compare(gpu, &format!("column-rules-{scale}"), dl, fonts, w, h, scale, SHAPES);
        }
    }
}

/// `overflow-x: clip` with `overflow-y: visible` cuts along x only, and
/// `overflow-clip-margin` draws that far outside the box: on the CPU the
/// green child shows below the first box but not right of it, and 6 px
/// around the second; the GPU draws what the CPU draws.
#[test]
fn axis_clips_and_clip_margins_on_the_cpu_and_the_gpu() {
    let mut gpu = renderer();
    let markup = r#"<box style="width: 300; height: 200; background-color: #ffffff; padding: 20; gap: 60">
      <box style="width: 60; height: 40; overflow-x: clip; overflow-y: visible"><box style="width: 120; height: 120; flex-shrink: 0; background-color: #00c000"/></box>
      <box style="width: 60; height: 40; overflow: clip; overflow-clip-margin: 6px"><box style="width: 120; height: 120; flex-shrink: 0; background-color: #00c000"/></box>
    </box>"#;
    let mut ui = renderfi::Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let (dl, fonts) = ui.prepare_frame(300.0, 200.0);
    for scale in [1.0, 1.5] {
        let (w, h) = ((300.0 * scale) as u32, (200.0 * scale) as u32);
        let mut cpu = Surface::new(w, h);
        rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, scale, 0xFF00_0000);
        let at = |x: f32, y: f32| cpu.pixel((x * scale) as u32, (y * scale) as u32) & 0xFF_FFFF;
        // first box: 20..80 x 20..60; below it the child shows, right of it not
        assert_eq!((at(50.0, 100.0), at(90.0, 30.0)), (0x00_C000, 0xFF_FFFF), "scale {scale}");
        // second box: 140..200 x 20..60, with 6 px more around it
        assert_eq!((at(203.0, 30.0), at(209.0, 30.0), at(170.0, 63.0), at(170.0, 69.0)), (0x00_C000, 0xFF_FFFF, 0x00_C000, 0xFF_FFFF), "scale {scale}");
        if let Some(gpu) = gpu.as_mut() {
            compare(gpu, &format!("axis-clips-{scale}"), dl, fonts, w, h, scale, SHAPES);
        }
    }
}

/// Spans with a background, padding and a rounded border, one broken
/// across two lines: on the CPU the red box shows behind the span's
/// letters and its padding, and the GPU draws what the CPU draws.
#[test]
fn span_boxes_across_lines_on_the_cpu_and_the_gpu() {
    let mut gpu = renderer();
    let markup = r#"<box style="width: 300; height: 120; background-color: #ffffff; padding: 10; color: #000000; font-size: 16">
      <text style="width: 160">a <span style="background-color: #ff0000; padding: 2px 6px">red words that break</span> and <span style="border: 2px solid #0000ff; border-radius: 6px; padding: 0 4px">box</span></text>
    </box>"#;
    let mut ui = renderfi::Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 120.0);
    let (dl, fonts) = ui.prepare_frame(300.0, 120.0);
    for scale in [1.0, 1.5] {
        let (w, h) = ((300.0 * scale) as u32, (120.0 * scale) as u32);
        let mut cpu = Surface::new(w, h);
        rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, scale, 0xFF00_0000);
        let mut red_rows = 0;
        for y in 0..h {
            if (0..w).any(|x| cpu.pixel(x, y) & 0xFF_FFFF == 0xFF_0000) {
                red_rows += 1;
            }
        }
        // two lines of red, each taller than the letters
        assert!(red_rows as f32 > 2.0 * 18.0 * scale, "scale {scale}: {red_rows} rows");
        let blue = (0..w * h).filter(|&i| cpu.pixel(i % w, i / w) & 0xFF_FFFF == 0x00_00FF).count();
        assert!(blue > 20, "scale {scale}: the border of the second span");
        if let Some(gpu) = gpu.as_mut() {
            compare(gpu, &format!("span-boxes-{scale}"), dl, fonts, w, h, scale, SHAPES);
        }
    }
}

/// Text turned by a writing mode: drawn from other glyph pictures than
/// upright text, so the edges of the letters differ a little more.
const TURNED_TEXT: Limits = Limits { exact: 8, edge_fraction: 0.02, worst: 200 };

/// Vertical writing modes from the UI to the picture: blocks that stack
/// from the right (`vertical-rl`) and from the left (`vertical-lr`), and
/// text turned clockwise and counter-clockwise (`sideways-lr`). fatmap's
/// picture is checked, then the GPU's is compared with it.
#[test]
fn vertical_writing_modes_on_the_cpu_and_the_gpu() {
    let markup = r#"<box style="display: block; width: 320px; height: 200px; background-color: #000000">
      <box id="rl" style="display: block; position: absolute; left: 10px; top: 10px; writing-mode: vertical-rl; width: 90px; height: 80px">
        <box style="display: block; inline-size: 60px; block-size: 20px; background-color: #ff0000"/>
        <box style="display: block; inline-size: 40px; block-size: 20px; background-color: #00ff00"/>
      </box>
      <box id="lr" style="display: block; position: absolute; left: 110px; top: 10px; writing-mode: vertical-lr; width: 90px; height: 80px">
        <box style="display: block; inline-size: 60px; block-size: 20px; background-color: #ff0000; margin-inline-start: 10px"/>
        <box style="display: block; inline-size: 40px; block-size: 20px; background-color: #0000ff; border-block-start: 4px solid #ffffff"/>
      </box>
      <text id="down" style="position: absolute; left: 220px; top: 10px; height: 180px; writing-mode: vertical-rl; color: #ffffff; font-size: 20px">Turned text</text>
      <text id="up" style="position: absolute; left: 270px; top: 10px; height: 180px; writing-mode: sideways-lr; color: #ffffff; font-size: 20px">Turned text</text>
    </box>"#;
    let mut ui = renderfi::Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(320.0, 200.0);
    // the text boxes (the rects of the layout, before the frame borrows the UI)
    let rect = |ui: &renderfi::Ui, id: &str| ui.layout(ui.find(id).unwrap()).unwrap().rect;
    let (down, up) = (rect(&ui, "down"), rect(&ui, "up"));
    let (dl, fonts) = ui.prepare_frame(320.0, 200.0);
    let mut cpu = Surface::new(320, 200);
    rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, 1.0, 0xFF00_0000);
    let rgb = |x: u32, y: u32| cpu.pixel(x, y) & 0x00FF_FFFF;
    // vertical-rl: the first block is at the right edge (x 80..100), the
    // second left of it; each is as high as its inline size
    assert_eq!(rgb(90, 15), 0xFF_0000);
    assert_eq!(rgb(90, 75), 0x00_0000, "the red block is 60 px high");
    assert_eq!(rgb(70, 15), 0x00_FF00);
    assert_eq!(rgb(70, 55), 0x00_0000, "the green block is 40 px high");
    // vertical-lr: from the left; margin-inline-start moves down, the
    // block-start border is on the left side
    assert_eq!(rgb(120, 15), 0x00_0000, "10 px of margin above the red block");
    assert_eq!(rgb(120, 25), 0xFF_0000);
    assert_eq!(rgb(131, 15), 0xFF_FFFF, "the border is at the left of the blue block");
    assert_eq!(rgb(140, 15), 0x00_00FF);
    // the text: a tall, narrow column of white ink in each text box
    let ink = |r: Rect| {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in r.y as u32..(r.y + r.height).min(199.0) as u32 {
            for x in r.x as u32..(r.x + r.width).min(319.0) as u32 {
                if cpu.pixel(x, y) & 0xFF > 128 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
        (x0, y0, x1, y1)
    };
    for (id, r) in [("down", down), ("up", up)] {
        let (x0, y0, x1, y1) = ink(r);
        assert!(y1 > y0 + 60 && x1 - x0 < 30, "{id} in {r:?}: ink from ({x0}, {y0}) to ({x1}, {y1})");
    }
    // clockwise text starts at the top, counter-clockwise text at the bottom
    let (_, down_top, _, _) = ink(down);
    let (_, _, _, up_bottom) = ink(up);
    assert!(down_top < 20 && up_bottom > 180, "{down_top} {up_bottom}");
    if let Some(mut gpu) = renderer() {
        compare(&mut gpu, "writing-modes", dl, fonts, 320, 200, 1.0, TURNED_TEXT);
    }
}

/// `text-decoration-skip-ink`: on the CPU the underline (white on black,
/// black text) has a gap under the descender of the g with `auto` and none
/// with `none`; the GPU draws what the CPU draws.
#[test]
fn skip_ink_on_the_cpu_and_the_gpu() {
    let mut gpu = renderer();
    let markup = r#"<box style="width: 300; height: 120; background-color: #000000; flex-direction: column; padding: 6; gap: 10; font-size: 30; color: #000000">
      <text id="auto" style="text-decoration: underline #ffffff; text-decoration-thickness: 2px">ogo</text>
      <text id="none" style="text-decoration: underline #ffffff; text-decoration-thickness: 2px; text-decoration-skip-ink: none">ogo</text>
    </box>"#;
    let mut ui = renderfi::Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 120.0);
    // (the x of the middle of the first o, of the middle of the g, the top of the text and its baseline) of a text node
    let place = |ui: &renderfi::Ui, id: &str| {
        let l = ui.layout(ui.find(id).unwrap()).unwrap();
        let tl = l.text.clone().unwrap();
        let (o, g) = (tl.glyphs[0], tl.glyphs[1]);
        (l.content.x + o.x + o.size * 0.27, l.content.x + g.x + g.size * 0.27, l.content.y, tl.lines[0].baseline)
    };
    let (auto, none) = (place(&ui, "auto"), place(&ui, "none"));
    let (dl, fonts) = ui.prepare_frame(300.0, 120.0);
    for scale in [1.0, 1.5] {
        let (w, h) = ((300.0 * scale) as u32, (120.0 * scale) as u32);
        let mut cpu = Surface::new(w, h);
        rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, scale, 0xFF00_0000);
        let at = |x: f32, y: f32| cpu.pixel((x * scale) as u32, (y * scale) as u32) & 0xFF;
        for (name, (ox, gx, top, baseline), gap) in [("auto", auto, true), ("none", none, false)] {
            // the underline: the white rows under the o, below the baseline
            let rows: Vec<f32> = (0..12).map(|k| (top + baseline).floor() + k as f32 + 0.5).filter(|&y| at(ox, y) > 192).collect();
            assert!(!rows.is_empty(), "scale {scale}, {name}: an underline under the o");
            let under_g = rows.iter().any(|&y| at(gx, y) > 192);
            assert_eq!(!under_g, gap, "scale {scale}, {name}: a gap under the g");
        }
        if let Some(gpu) = gpu.as_mut() {
            compare(gpu, &format!("skip-ink-{scale}"), dl, fonts, w, h, scale, SHAPES);
        }
    }
}

/// `::first-line` and `::first-letter`: on the CPU the first line is
/// white and the others are not drawn (black on black), the letter has
/// its green background; the GPU draws what the CPU draws.
#[test]
fn first_line_and_first_letter_on_the_cpu_and_the_gpu() {
    let mut gpu = renderer();
    let markup = r#"<box style="width: 300; height: 200; background-color: #000000; flex-direction: column; padding: 6; font-size: 20; color: #000000">
      <text id="t" class="p" style="width: 200px">one two three four five six seven eight nine</text>
    </box>"#;
    let mut ui = renderfi::Ui::with_threads(1);
    ui.set_stylesheet("main", ".p::first-line { color: #ffffff; font-size: 24px } .p::first-letter { background-color: #00ff00 }").unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let l = ui.layout(ui.find("t").unwrap()).unwrap();
    let (c, tl) = (l.content, l.text.clone().unwrap());
    assert!(tl.lines.len() >= 2);
    let (first, second) = (tl.lines[0], tl.lines[1]);
    let (dl, fonts) = ui.prepare_frame(300.0, 200.0);
    for scale in [1.0, 1.5] {
        let (w, h) = ((300.0 * scale) as u32, (200.0 * scale) as u32);
        let mut cpu = Surface::new(w, h);
        rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, scale, 0xFF00_0000);
        // the white pixels of a band of rows (layout pixels), right of the letter
        let lit = |top: f32, height: f32| -> usize {
            let (y0, y1) = (((c.y + top) * scale) as u32, ((c.y + top + height) * scale) as u32);
            let (x0, x1) = (((c.x + 20.0) * scale) as u32, ((c.x + 190.0) * scale) as u32);
            (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| {
                let p = cpu.pixel(x, y);
                p & 0xFF > 128 && (p >> 16) & 0xFF > 128
            }).count()
        };
        assert!(lit(first.top, first.height) > 50, "scale {scale}: the first line is white");
        assert_eq!(lit(second.top, second.height), 0, "scale {scale}: the next line is black");
        // the letter's background: green at the left of the first line
        let g = cpu.pixel(((c.x + 1.0) * scale) as u32, ((c.y + first.top + 2.0) * scale) as u32);
        assert_eq!(g & 0x00FF_FFFF, 0x00_FF00, "scale {scale}: {g:08x}");
        if let Some(gpu) = gpu.as_mut() {
            compare(gpu, &format!("first-line-{scale}"), dl, fonts, w, h, scale, SHAPES);
        }
    }
}

/// SVG pictures styled by CSS (`fill`, `stroke`, `stroke-width`,
/// `stroke-dasharray`, inherited and on the svg node) and a
/// `transform-box: content-box`: on the CPU the strokes take the CSS
/// colours; the GPU draws what the CPU draws.
#[test]
fn svg_css_paint_on_the_cpu_and_the_gpu() {
    let mut gpu = renderer();
    let icon = r##"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M2 12 L22 12"/><circle cx="12" cy="12" r="8"/></svg>"##;
    let markup = format!(
        r##"<box style="width: 200; height: 60; background-color: #000000; align-items: flex-start; gap: 8; padding: 6; color: #ff0000; fill: #0000ff">
      <svg id="own" style="width: 48; height: 48; stroke: #00ff00; stroke-width: 4" src='{icon}'/>
      <svg id="dash" style="width: 48; height: 48; stroke-dasharray: 3 2; stroke-linecap: round" src='{icon}'/>
      <svg id="fill" style="width: 48; height: 48; fill: #ffff00; padding: 2; transform: rotate(45deg); transform-box: content-box" src='{icon}'/>
    </box>"##
    );
    let mut ui = renderfi::Ui::with_threads(1);
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 60.0);
    assert!(ui.take_warnings().is_empty());
    let own = ui.layout(ui.find("own").unwrap()).unwrap().rect;
    let (dl, fonts) = ui.prepare_frame(200.0, 60.0);
    for scale in [1.0, 1.5] {
        let (w, h) = ((200.0 * scale) as u32, (60.0 * scale) as u32);
        let mut cpu = Surface::new(w, h);
        rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, scale, 0xFF00_0000);
        // the line across the middle of the first icon is green (CSS on the node)
        let mid = cpu.pixel(((own.x + own.width / 2.0) * scale) as u32, ((own.y + own.height / 2.0) * scale) as u32);
        assert_eq!(mid, 0xff00_ff00, "scale {scale}");
        if let Some(gpu) = gpu.as_mut() {
            compare(gpu, &format!("svg-css-{scale}"), dl, fonts, w, h, scale, TURNED);
        }
    }
}

/// Page rules for the shapes inside a picture (`.i circle`, `svg .bar`):
/// the CPU draws the colors the rules give, the GPU draws what the CPU
/// draws.
#[test]
fn svg_shape_rules_on_the_cpu_and_the_gpu() {
    let mut gpu = renderer();
    let icon = r##"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path class="bar" d="M2 12 L22 12"/><circle cx="12" cy="12" r="8"/></svg>"##;
    let markup = format!(
        r##"<box style="width: 120; height: 60; background-color: #000000; align-items: flex-start; gap: 8; padding: 6; color: #ff0000">
      <svg id="a" class="i" style="width: 48; height: 48" src='{icon}'/>
      <svg id="b" style="width: 48; height: 48" src='{icon}'/>
    </box>"##
    );
    let mut ui = renderfi::Ui::with_threads(1);
    ui.set_stylesheet("t", ".i circle { stroke: #0000ff; stroke-width: 3 } svg .bar { stroke: #00ff00; stroke-width: 4 }").unwrap();
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(120.0, 60.0);
    assert!(ui.take_warnings().is_empty());
    let a = ui.layout(ui.find("a").unwrap()).unwrap().rect;
    let b = ui.layout(ui.find("b").unwrap()).unwrap().rect;
    let (dl, fonts) = ui.prepare_frame(120.0, 60.0);
    for scale in [1.0, 1.5] {
        let (w, h) = ((120.0 * scale) as u32, (60.0 * scale) as u32);
        let mut cpu = Surface::new(w, h);
        rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, scale, 0xFF00_0000);
        let at = |r: &rf_render::Rect, x: f32, y: f32| cpu.pixel(((r.x + x * r.width / 24.0) * scale) as u32, ((r.y + y * r.height / 24.0) * scale) as u32);
        // the bar of both icons is green; the ring is blue only on the first
        assert_eq!((at(&a, 12.0, 12.0), at(&b, 12.0, 12.0)), (0xff00_ff00, 0xff00_ff00), "scale {scale}");
        assert_eq!((at(&a, 12.0, 4.0), at(&b, 12.0, 4.0)), (0xff00_00ff, 0xffff_0000), "scale {scale}");
        if let Some(gpu) = gpu.as_mut() {
            compare(gpu, &format!("svg-shapes-{scale}"), dl, fonts, w, h, scale, TURNED);
        }
    }
}

/// `hyphens: auto` and `text-box: trim-both cap alphabetic`: on the CPU
/// the hyphen at the end of the first line is drawn (white pixels right
/// of the last letter, at the middle of the small letters), and the
/// trimmed H fills its box from the top to the bottom; the GPU draws what
/// the CPU draws.
#[test]
fn hyphens_and_text_box_on_the_cpu_and_the_gpu() {
    let mut gpu = renderer();
    let markup = r#"<box style="width: 300; height: 160; background-color: #000000; flex-direction: column; align-items: flex-start; padding: 6; gap: 10; font-size: 20; color: #ffffff">
      <text id="h" style="width: 110px; overflow-wrap: normal; hyphens: auto">hyphenation typography</text>
      <text id="t" style="text-box: trim-both cap alphabetic">Hx</text>
    </box>"#;
    let mut ui = renderfi::Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 160.0);
    let h = ui.layout(ui.find("h").unwrap()).unwrap();
    let tl = h.text.clone().unwrap();
    let line = tl.lines[0];
    assert!(line.end < 11, "the first word is broken: {:?}", tl.lines);
    // (the middle of the hyphen: the last glyph of the line)
    let hy = tl.glyphs[line.glyph_end - 1];
    let (hx, hy_y) = (h.content.x + hy.x + 3.0, h.content.y + line.baseline - 6.0);
    let t = ui.layout(ui.find("t").unwrap()).unwrap();
    let (tx, ttop, tbottom) = (t.content.x + 3.0, t.content.y, t.content.y + t.content.height);
    let (dl, fonts) = ui.prepare_frame(300.0, 160.0);
    for scale in [1.0, 1.5] {
        let (w, hgt) = ((300.0 * scale) as u32, (160.0 * scale) as u32);
        let mut cpu = Surface::new(w, hgt);
        rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, scale, 0xFF00_0000);
        let at = |x: f32, y: f32| cpu.pixel((x * scale) as u32, (y * scale) as u32) & 0xFF;
        let near = |x: f32, y: f32| (-2..=2).any(|d| at(x, y + d as f32 * 0.5) > 128);
        assert!(near(hx, hy_y), "scale {scale}: the hyphen");
        // the stem of the H fills the trimmed box from top to bottom
        let row = |y: f32| (0..12).any(|k| at(tx - 3.0 + k as f32 * 0.5, y) > 128);
        assert!(row(ttop + 1.5) && row(tbottom - 1.5), "scale {scale}: the H in its box");
        // and nothing of it above the box (the space above was cut, not the letter)
        assert!(!row(ttop - 2.5), "scale {scale}: no ink above the box");
        if let Some(gpu) = gpu.as_mut() {
            compare(gpu, &format!("hyphens-{scale}"), dl, fonts, w, hgt, scale, SHAPES);
        }
    }
}

/// A shadow under an opaque box is drawn as four strips around a hole
/// (`rf-render/src/gpu/boxes.rs`, `push_shadow`), and a shadow that is cut
/// out under its box too. The picture is the same to the bit as with the
/// whole quad: at places between pixels, with an offset, with round
/// corners, with borders, and when the box does not hide the shadow.
#[test]
fn a_shadow_drawn_around_its_box_is_the_same_picture() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 900.0, 700.0), 0.0, Fill::Solid(0xFFE8_E4DA));
    let mut at = 0;
    let mut place = |w: f32, h: f32| {
        let (x, y) = (20.3 + (at % 3) as f32 * 295.7, 24.6 + (at / 3) as f32 * 222.2);
        at += 1;
        Rect::new(x, y, w, h)
    };
    // plain shadows under opaque boxes: no offset, an offset, a large blur
    for (radius, dx, dy, blur, fill) in [
        (0.0, 0.0, 0.0, 12.0, Fill::Solid(0xFF20_4060)),
        (18.0, 6.0, 9.0, 8.0, Fill::Solid(0xFFFF_FFFF)),
        (40.0, -30.0, 14.0, 30.0, Fill::VerticalGradient(0xFF80_2020, 0xFF20_2080)),
        // the box can be seen through: the whole shadow shows
        (12.0, 4.0, 4.0, 10.0, Fill::Solid(0x8020_4060)),
    ] {
        let r = place(250.0, 170.0);
        dl.shadow(Rect::new(r.x + dx, r.y + dy, r.width, r.height), radius, blur, 0xC000_0000);
        dl.rect(r, radius, fill);
    }
    // two shadows under one box, and a border on it
    let r = place(250.0, 170.0);
    dl.shadow(Rect::new(r.x, r.y + 12.0, r.width, r.height), 16.0, 24.0, 0x8000_0080);
    dl.shadow(Rect::new(r.x, r.y + 2.0, r.width, r.height), 16.0, 3.0, 0xA000_0000);
    dl.rect(r, 16.0, Fill::Solid(0xFFF8_F8F8));
    dl.border(r, 16.0, 3.0, 0x80FF_0000);
    // under a styled box with a radius per corner and a border
    let r = place(250.0, 170.0);
    dl.shadow(Rect::new(r.x + 3.0, r.y + 5.0, r.width, r.height), 10.0, 14.0, 0xB000_0000);
    dl.styled_box(StyledBox { radii: mixed_radii(), fill: BoxFill::Solid(0xFF30_7050), border: [BorderSide { width: 4.0, color: 0xFF10_1010, style: BorderStyle::Solid }; 4], ..StyledBox::new(r) });
    // cut out under its box (the box is see-through), with a spread and an offset
    let r = place(250.0, 170.0);
    dl.box_shadow(BoxShadow::outer(r, mixed_radii(), 5.0, 8.0, 16.0, 4.0, 0xC000_0000));
    dl.rect(r, 0.0, Fill::Solid(0x4000_80FF));
    let r = place(250.0, 170.0);
    dl.box_shadow(BoxShadow::outer(r, Radii::uniform(24.0), 0.0, 0.0, 20.0, 0.0, 0xFF00_0000));
    // inside a clip that cuts the shadow and the box
    let r = place(250.0, 170.0);
    dl.push_clip(Rect::new(r.x + 40.0, r.y - 20.0, 150.0, 120.0), 20.0);
    dl.shadow(r, 8.0, 10.0, 0xC000_0000);
    dl.rect(r, 8.0, Fill::Solid(0xFFFF_E0A0));
    dl.pop_clip();
    for scale in [1.0, 1.5, 3.0] {
        let (w, h) = ((900.0 * scale) as u32, (700.0 * scale) as u32);
        gpu.set_shadow_holes(false);
        let whole = gpu.render_to_surface(&dl, &fonts, w, h, scale, 0xFF00_0000).unwrap();
        let (quads, before) = (gpu.stats().build.instances, gpu.coverage().frame_pixels);
        gpu.set_shadow_holes(true);
        let strips = gpu.render_to_surface(&dl, &fonts, w, h, scale, 0xFF00_0000).unwrap();
        assert!(gpu.stats().build.instances > quads, "scale {scale}: no shadow was drawn as strips");
        assert!(gpu.coverage().frame_pixels < before, "scale {scale}: the strips cover fewer pixels");
        let differ: Vec<(u32, u32)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| whole.pixel(x, y) != strips.pixel(x, y)).collect();
        assert!(differ.is_empty(), "scale {scale}: {} pixels differ between a shadow as one quad and as strips, the first at {:?}, the last at {:?}", differ.len(), differ[0], differ[differ.len() - 1]);
    }
}

/// A frame that starts with an opaque rectangle over all of its target is
/// cleared to that color, and the rectangle is not drawn
/// (`rf-render/src/gpu/background.rs`). The picture is the same to the
/// bit: alone, under a backdrop filter (the page is drawn into a texture
/// first), and in a frame that draws only what changed.
#[test]
fn a_background_as_the_clear_color_is_the_same_picture() {
    use rf_render::effect::{FilterOp, filter};
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    let (w, h) = (320u32, 240u32);
    let page = |background: u32, glass: bool, moved: f32| {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, w as f32, h as f32), 0.0, Fill::Solid(background));
        dl.rect(Rect::new(20.5 + moved, 30.0, 120.0, 80.0), 12.0, Fill::Solid(0x80FF_4020));
        dl.shadow(Rect::new(180.0, 40.0, 100.0, 60.0), 6.0, 8.0, 0xA000_0000);
        dl.rect(Rect::new(180.0, 140.0, 100.0, 60.0), 0.0, Fill::VerticalGradient(0xFF20_60FF, 0x0020_60FF));
        if glass {
            dl.backdrop(Rect::new(0.0, 0.0, w as f32, 50.0), Radii::ZERO, filter([FilterOp::Blur(4.0)]), None);
        }
        dl
    };
    let same = |a: &Surface, b: &Surface, what: &str| {
        let differ = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| a.pixel(x, y) != b.pixel(x, y)).count();
        assert_eq!(differ, 0, "{what}: pixels differ between a background that is drawn and one that is the clear color");
    };
    // the clear color differs from the background: the frame clears to the background
    for (background, glass) in [(0xFF30_5070, false), (0xFF30_5070, true), (0xFF00_0000, false)] {
        let dl = page(background, glass, 0.0);
        gpu.set_background_clears(false);
        let drawn = gpu.render_to_surface(&dl, &fonts, w, h, 1.0, 0xFF00_0000).unwrap();
        let before = gpu.coverage().frame_pixels;
        gpu.set_background_clears(true);
        let cleared = gpu.render_to_surface(&dl, &fonts, w, h, 1.0, 0xFF00_0000).unwrap();
        same(&drawn, &cleared, "a whole frame");
        assert_eq!(gpu.coverage().frame_pixels, before, "the rectangle stays in the frame's list");
        // the next frame moves one box: only its pixels are drawn, on the same background
        let next = page(background, glass, 7.0);
        let part = gpu.render_to_surface(&next, &fonts, w, h, 1.0, 0xFF00_0000).unwrap();
        assert!(glass || gpu.render_stats().drawn_pixels < (w * h) as u64 / 2, "only the damage is drawn: {:?}", gpu.render_stats());
        gpu.set_background_clears(false);
        let whole = gpu.render_to_surface(&next, &fonts, w, h, 1.0, 0xFF00_0000).unwrap();
        same(&whole, &part, "a frame of damage");
    }
    // a background that is not opaque, or does not cover the target, is drawn
    for dl in [page(0x8030_5070, false, 0.0), {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, w as f32 - 1.0, h as f32), 0.0, Fill::Solid(0xFF30_5070));
        dl
    }] {
        gpu.set_background_clears(false);
        let drawn = gpu.render_to_surface(&dl, &fonts, w, h, 1.0, 0xFFFF_FFFF).unwrap();
        let calls = gpu.render_stats().draw_calls;
        gpu.set_background_clears(true);
        let cleared = gpu.render_to_surface(&dl, &fonts, w, h, 1.0, 0xFFFF_FFFF).unwrap();
        same(&drawn, &cleared, "no background");
        assert_eq!(gpu.render_stats().draw_calls, calls);
    }
}
