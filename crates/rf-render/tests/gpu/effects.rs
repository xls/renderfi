//! Effect layers on a GPU backend against fatmap: group opacity, filters,
//! backdrop filters, blend modes and masks. The CPU picture is the
//! definition (`rf_render::effect_cpu`); the GPU does the same steps.
//! Skipped (with a note) on machines without a GPU for the backend.
//!
//! Shared by the GPU backends, like `compare.rs`.

mod common;

use common::{CLEAR, Limits, compare, compare_on, renderer};
use rf_render::effect::{BlendMode, ColorMatrix, FilterOp, Layer, filter};
use rf_render::{DisplayList, Fill, FillRule, GlyphInstance, IDENTITY, Paint, Path, PathVerb, Radii, Rect, Spread};
use rf_text::{Font, FontCollection, FontId};
use std::sync::Arc;

/// Flat areas must match almost exactly. Every pass rounds to 8 bits on
/// both sides, in the same order, so the two pictures differ by rounding
/// only (the GPU works in 32 bit floats, fatmap blends in integers).
const EXACT: Limits = Limits { exact: 2, edge_fraction: 0.0, worst: 2 };

/// A filter with several passes: each pass can round one step apart, and
/// a colour matrix can make that larger (contrast 1.5 times).
const PASSES: Limits = Limits { exact: 3, edge_fraction: 0.002, worst: 5 };

/// With text or antialiased shapes inside: as loose as `compare.rs` is for
/// the same shapes without a layer.
const SHAPES: Limits = Limits { exact: 2, edge_fraction: 0.03, worst: 40 };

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

/// Stripes of many colours, some of them not opaque: something to see a
/// filter or a blend mode on.
fn stripes(dl: &mut DisplayList, r: Rect) {
    let colors = [0xFFE0_3020, 0xFF20_B040, 0xFF30_50E0, 0xFFF0_D020, 0xC0FF_FFFF, 0xFF10_1010, 0x8040_C0F0, 0xFFB0_40C0];
    let w = r.width / colors.len() as f32;
    for (i, c) in colors.iter().enumerate() {
        dl.rect(Rect::new(r.x + (i as f32 * w).round(), r.y, w.ceil(), r.height), 0.0, Fill::Solid(*c));
    }
    dl.rect(Rect::new(r.x, r.y + (r.height * 0.5).round(), r.width, (r.height * 0.25).round()), 0.0, Fill::VerticalGradient(0xFFFF_FFFF, 0x0000_0000));
}

fn layer(dl: &mut DisplayList, bounds: Rect, set: impl FnOnce(&mut Layer), content: impl FnOnce(&mut DisplayList)) {
    let mut l = Layer::new(bounds);
    set(&mut l);
    dl.push_layer(l);
    content(dl);
    dl.pop_layer();
}

#[test]
fn group_opacity_fades_overlapping_shapes_as_one_picture() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let mut dl = DisplayList::new();
    stripes(&mut dl, Rect::new(0.0, 0.0, 240.0, 160.0));
    layer(&mut dl, Rect::new(20.0, 20.0, 200.0, 120.0), |l| l.opacity = 0.5, |dl| {
        dl.rect(Rect::new(20.0, 20.0, 120.0, 80.0), 0.0, Fill::Solid(0xFFCC_3311));
        dl.rect(Rect::new(80.0, 60.0, 140.0, 80.0), 0.0, Fill::Solid(0xFF11_44CC));
    });
    compare(&mut gpu, "fx-group-opacity", &dl, &fonts, 240, 160, 1.0, EXACT);
    // one step for the layer's content, one for the frame
    assert_eq!(gpu.stats().build.steps, 2);

    // rounded shapes and text inside, at a scale that is not whole
    let mut dl = DisplayList::new();
    layer(&mut dl, Rect::new(10.3, 10.6, 200.0, 100.0), |l| l.opacity = 0.7, |dl| {
        dl.rect(Rect::new(10.3, 10.6, 150.0, 70.0), 12.0, Fill::Solid(0xFF22_8855));
        dl.rect(Rect::new(60.0, 40.0, 150.0, 70.0), 20.0, Fill::Solid(0xC0EE_AA22));
        dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "Group opacity", 24.0, 60.0, 18.0));
    });
    compare(&mut gpu, "fx-group-opacity-shapes", &dl, &fonts, 300, 180, 1.25, SHAPES);
}

#[test]
fn colour_filters_match() {
    let Some(mut gpu) = renderer() else { return };
    let matrices = [
        ColorMatrix::brightness(1.4),
        ColorMatrix::brightness(0.5),
        ColorMatrix::contrast(1.5),
        ColorMatrix::grayscale(1.0),
        ColorMatrix::sepia(0.8),
        ColorMatrix::saturate(2.5),
        ColorMatrix::hue_rotate(90.0),
        ColorMatrix::invert(1.0),
        ColorMatrix::opacity(0.4),
        ColorMatrix::grayscale(0.5).then(&ColorMatrix::contrast(0.7)),
    ];
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 400.0, 250.0), 0.0, Fill::VerticalGradient(0xFF30_3840, 0xFF80_7060));
    for (i, m) in matrices.iter().enumerate() {
        let r = Rect::new(8.0 + (i % 5) as f32 * 78.0, 8.0 + (i / 5) as f32 * 120.0, 70.0, 110.0);
        layer(&mut dl, r, |l| l.filter = Some(filter([FilterOp::Color(*m)])), |dl| stripes(dl, r));
    }
    compare(&mut gpu, "fx-colour-filters", &dl, &FontCollection::new(), 400, 250, 1.0, PASSES);
}

#[test]
fn blurs_match_at_small_and_large_radius() {
    let Some(mut gpu) = renderer() else { return };
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 520.0, 200.0), 0.0, Fill::Solid(0xFF18_1C20));
    // 1.5 and 4: the Gaussian at full size. 9, 20 and 40: halved 2, 3 and 4 times first.
    for (i, sigma) in [1.5, 4.0, 9.0, 20.0, 40.0].into_iter().enumerate() {
        let r = Rect::new(20.0 + i as f32 * 100.0, 50.0, 60.0, 100.0);
        layer(&mut dl, r, |l| l.filter = Some(filter([FilterOp::Blur(sigma)])), |dl| stripes(dl, r));
    }
    compare(&mut gpu, "fx-blur", &dl, &FontCollection::new(), 520, 200, 1.0, PASSES);

    // device pixels are smaller than logical ones: the radius grows with the scale
    let mut dl = DisplayList::new();
    let r = Rect::new(31.0, 27.0, 90.0, 60.0);
    layer(&mut dl, r, |l| l.filter = Some(filter([FilterOp::Blur(5.0)])), |dl| stripes(dl, r));
    compare(&mut gpu, "fx-blur-scaled", &dl, &FontCollection::new(), 300, 220, 2.0, PASSES);

    // cut by a clip: what shows inside the clip is the same as without the cut
    let mut dl = DisplayList::new();
    dl.push_clip(Rect::new(40.0, 20.0, 70.0, 70.0), 0.0);
    let r = Rect::new(10.0, 10.0, 180.0, 100.0);
    layer(&mut dl, r, |l| l.filter = Some(filter([FilterOp::Blur(11.0)])), |dl| stripes(dl, r));
    dl.pop_clip();
    compare(&mut gpu, "fx-blur-clipped", &dl, &FontCollection::new(), 200, 120, 1.0, PASSES);
}

#[test]
fn filter_chains_and_drop_shadows_match() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 420.0, 220.0), 0.0, Fill::Solid(0xFFE8_E4DC));
    let shadow = |dx: f32, dy: f32, blur: f32, color: u32| FilterOp::DropShadow { dx, dy, blur, color };
    let chains = [
        filter([shadow(6.0, 8.0, 5.0, 0xA000_0000)]),
        filter([shadow(-10.0, 4.0, 0.0, 0xFF20_60C0)]),
        // a matrix before a blur needs a pass of its own; the one at the end does not
        filter([FilterOp::Color(ColorMatrix::saturate(0.2)), FilterOp::Blur(6.0), FilterOp::Color(ColorMatrix::brightness(1.2))]),
        filter([FilterOp::Blur(7.0), shadow(4.0, 4.0, 10.0, 0xC0A0_2020), FilterOp::Color(ColorMatrix::opacity(0.8))]),
    ];
    for (i, chain) in chains.iter().enumerate() {
        let x = 20.0 + i as f32 * 100.0;
        layer(&mut dl, Rect::new(x, 30.0, 70.0, 90.0), |l| l.filter = Some(chain.clone()), |dl| {
            dl.rect(Rect::new(x, 30.0, 70.0, 60.0), 14.0, Fill::Solid(0xFF30_90D0));
            dl.rect(Rect::new(x + 20.0, 70.0, 40.0, 50.0), 0.0, Fill::Solid(0xD0F0_B030));
        });
    }
    layer(&mut dl, Rect::new(20.0, 150.0, 300.0, 50.0), |l| l.filter = Some(filter([shadow(2.0, 3.0, 2.0, 0xFF00_0000)])), |dl| {
        dl.glyphs(0xFFF8_F8F8, text(&fonts, font, "A shadow under text", 24.0, 185.0, 26.0));
    });
    compare(&mut gpu, "fx-filter-chains", &dl, &fonts, 420, 220, 1.0, Limits { exact: 3, edge_fraction: 0.03, worst: 40 });
}

#[test]
fn backdrop_filters_match() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let mut dl = DisplayList::new();
    stripes(&mut dl, Rect::new(0.0, 0.0, 380.0, 240.0));
    dl.glyphs(0xFF00_0000, text(&fonts, font, "Behind the glass, behind the glass", 10.0, 70.0, 22.0));
    // the glass effect: blur and more colour under a rounded box
    let glass = filter([FilterOp::Blur(8.0), FilterOp::Color(ColorMatrix::saturate(1.8))]);
    dl.backdrop(Rect::new(30.0, 30.0, 160.0, 100.0), Radii::uniform(18.0), glass.clone(), None);
    dl.rect(Rect::new(30.0, 30.0, 160.0, 100.0), 18.0, Fill::Solid(0x40FF_FFFF));
    // edges inside pixels, only a colour matrix, and one over the other
    dl.backdrop(Rect::new(150.4, 100.7, 120.2, 90.5), Radii::uniform(0.0), filter([FilterOp::Color(ColorMatrix::invert(1.0))]), None);
    dl.backdrop(Rect::new(220.0, 20.0, 150.0, 150.0), Radii::uniform(75.0), filter([FilterOp::Blur(20.0)]), None);
    // partly outside the target, and cut by a clip
    dl.backdrop(Rect::new(-30.0, 200.0, 120.0, 100.0), Radii::uniform(10.0), glass.clone(), None);
    dl.push_clip(Rect::new(300.0, 190.0, 60.0, 50.0), 12.0);
    dl.backdrop(Rect::new(250.0, 180.0, 200.0, 100.0), Radii::uniform(30.0), filter([FilterOp::Blur(3.0), FilterOp::Color(ColorMatrix::brightness(0.6))]), None);
    dl.pop_clip();
    // The stripes have hard edges and a blur spreads rounding differences
    // of the edge pixels: one step more than a plain filter.
    let limits = Limits { exact: 3, edge_fraction: 0.03, worst: 40 };
    compare(&mut gpu, "fx-backdrop", &dl, &fonts, 400, 260, 1.0, limits);
    // on a target that is not opaque the filtered pixels replace what was there
    let (_, got) = compare_on(&mut gpu, "fx-backdrop-clear", &dl, &fonts, 400, 260, 1.0, 0x0000_0000, limits);
    assert_eq!(got.pixel(390, 250), 0, "outside the stripes nothing is drawn");
}

#[test]
fn backdrops_with_a_radius_per_corner_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut dl = DisplayList::new();
    stripes(&mut dl, Rect::new(0.0, 0.0, 380.0, 240.0));
    let invert = filter([FilterOp::Color(ColorMatrix::invert(1.0))]);
    // circles, ellipses and square corners in one box; radii too large for the box
    dl.backdrop(Rect::new(20.0, 20.0, 160.0, 90.0), Radii([[40.0, 40.0], [0.0, 0.0], [60.0, 20.0], [12.0, 30.0]]), invert.clone(), None);
    dl.backdrop(Rect::new(200.5, 20.25, 150.0, 60.0), Radii([[200.0, 200.0], [10.0, 10.0], [200.0, 100.0], [0.0, 5.0]]), filter([FilterOp::Blur(4.0)]), None);
    // inside a transform that turns, and cut by a round clip
    dl.push_transform(around(120.0, 170.0, 12.0, 1.1), false);
    dl.backdrop(Rect::new(40.0, 130.0, 160.0, 70.0), Radii([[35.0, 20.0], [8.0, 8.0], [0.0, 0.0], [50.0, 35.0]]), invert.clone(), None);
    dl.pop_transform();
    dl.push_clip(Rect::new(240.0, 110.0, 110.0, 100.0), 20.0);
    dl.backdrop(Rect::new(220.0, 100.0, 120.0, 120.0), Radii([[60.0, 30.0], [30.0, 60.0], [10.0, 10.0], [0.0, 0.0]]), invert, None);
    dl.pop_clip();
    let limits = Limits { exact: 3, edge_fraction: 0.03, worst: 40 };
    compare(&mut gpu, "fx-backdrop-radii", &dl, &FontCollection::new(), 400, 260, 1.0, limits);
    compare(&mut gpu, "fx-backdrop-radii-1.5", &dl, &FontCollection::new(), 600, 390, 1.5, limits);
}

/// A scene with two kept backdrops (keys 1 and 2; the second sits over a
/// part of the first). The colors are of a rect under the first one, a
/// rect far from both, and a rect drawn over the first one.
fn kept_glass(under: u32, far: u32, over: u32, sigma: f32) -> DisplayList {
    let mut dl = DisplayList::new();
    stripes(&mut dl, Rect::new(0.0, 0.0, 380.0, 240.0));
    dl.rect(Rect::new(40.0, 40.0, 50.0, 50.0), 8.0, Fill::Solid(under));
    dl.rect(Rect::new(330.0, 200.0, 40.0, 30.0), 0.0, Fill::Solid(far));
    dl.backdrop(Rect::new(20.0, 20.0, 180.0, 110.0), Radii([[30.0, 30.0], [6.0, 6.0], [40.0, 20.0], [0.0, 0.0]]), filter([FilterOp::Blur(sigma), FilterOp::Color(ColorMatrix::saturate(1.8))]), Some(1));
    dl.rect(Rect::new(20.0, 20.0, 180.0, 110.0), 0.0, Fill::Solid(0x30FF_FFFF));
    dl.rect(Rect::new(120.0, 100.0, 60.0, 20.0), 4.0, Fill::Solid(over));
    dl.backdrop(Rect::new(150.0, 90.0, 120.0, 100.0), Radii::uniform(16.0), filter([FilterOp::Blur(3.0)]), Some(2));
    dl
}

#[test]
fn kept_backdrops_match() {
    let Some(mut gpu) = renderer() else { return };
    let none = FontCollection::new();
    let limits = Limits { exact: 3, edge_fraction: 0.03, worst: 40 };
    let (a, b) = (0xFFE0_E0E0, 0xFF20_3040);
    // the name of a frame, the frame, and the copies of what is behind a
    // backdrop it needs: each frame is compared with the CPU's picture
    let frames = [
        ("first", kept_glass(a, a, a, 5.0), 2),
        ("same", kept_glass(a, a, a, 5.0), 0),
        ("far", kept_glass(a, b, a, 5.0), 0),
        // drawn over the first, under the second
        ("over", kept_glass(a, b, b, 5.0), 1),
        ("under", kept_glass(b, b, b, 5.0), 2),
        ("same-2", kept_glass(b, b, b, 5.0), 0),
        ("filter", kept_glass(b, b, b, 2.0), 2),
        ("same-3", kept_glass(b, b, b, 2.0), 0),
    ];
    for (name, list, copies) in &frames {
        compare(&mut gpu, &format!("fx-kept-{name}"), list, &none, 400, 260, 1.0, limits);
        let steps = gpu.stats().build.steps;
        // no copy: the one step of a frame without effects
        assert_eq!(steps == 1, *copies == 0, "{name}: {steps} steps");
    }
    // the kept frame and the frame that filtered are the same picture
    let first = gpu.render_to_surface(&kept_glass(a, a, a, 4.0), &none, 400, 260, 1.0, CLEAR).unwrap();
    assert!(gpu.stats().build.steps > 1);
    let second = gpu.render_to_surface(&kept_glass(a, a, a, 4.0), &none, 400, 260, 1.0, CLEAR).unwrap();
    assert_eq!(gpu.stats().build.steps, 1);
    assert!(first.rows().zip(second.rows()).all(|(x, y)| x == y), "a kept backdrop shows other pixels");
}

/// Prints what a frame with a blurred backdrop costs when the backdrop is
/// filtered in every frame, and when its picture is kept.
#[test]
fn a_kept_backdrop_costs_less() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let median = |mut v: Vec<u128>| {
        v.sort_unstable();
        v[v.len() / 2]
    };
    for (width, height, scale) in [(1600u32, 1000u32, 1.0f32), (3200, 2000, 2.0)] {
        // an app window: a background, rows of text, and a glass panel over a third of it
        let scene = |key: Option<u64>| {
            let mut dl = DisplayList::new();
            dl.rect(Rect::new(0.0, 0.0, 1600.0, 1000.0), 0.0, Fill::VerticalGradient(0xFF20_2838, 0xFF38_2030));
            stripes(&mut dl, Rect::new(100.0, 100.0, 1400.0, 800.0));
            for row in 0..40 {
                dl.glyphs(0xFFE8_E8E8, text(&fonts, font, "Rows of text behind and beside the glass panel, forty of them", 120.0, 60.0 + row as f32 * 22.0, 14.0));
            }
            dl.backdrop(Rect::new(400.0, 200.0, 800.0, 600.0), Radii::uniform(16.0), filter([FilterOp::Blur(12.0), FilterOp::Color(ColorMatrix::saturate(1.8))]), key);
            dl.rect(Rect::new(400.0, 200.0, 800.0, 600.0), 16.0, Fill::Solid(0x30FF_FFFF));
            dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "On the glass", 440.0, 260.0, 24.0));
            dl
        };
        let mut time = |key: Option<u64>| {
            let list = scene(key);
            let (mut build, mut gpu_time, mut whole, mut steps) = (Vec::new(), Vec::new(), Vec::new(), 0);
            for i in 0..60 {
                let t0 = rf_util::time::Instant::now();
                gpu.draw_offscreen(&list, &fonts, width, height, scale, CLEAR, false).unwrap();
                let s = gpu.stats();
                // the first frames make textures and pipelines
                if i >= 10 {
                    whole.push(t0.elapsed().as_micros());
                    build.push(s.build.micros);
                    gpu_time.push(s.gpu_micros);
                    steps = s.build.steps;
                }
            }
            (median(build), median(gpu_time), median(whole), steps)
        };
        let again = time(None);
        let kept = time(Some(1));
        assert_eq!(kept.3, 1, "the kept backdrop needs no pass of its own");
        assert!(again.3 > 1);
        eprintln!(
            "blur backdrop 800x600 of {width}x{height} (scale {scale}), nothing changes, median of 50 frames:\n\
             \x20 filtered in every frame: {} steps | CPU batching {} us | submit + GPU until done {} us | whole frame {} us\n\
             \x20 kept:                    {} step  | CPU batching {} us | submit + GPU until done {} us | whole frame {} us",
            again.3, again.0, again.1, again.2, kept.3, kept.0, kept.1, kept.2
        );
    }
}

const MODES: [BlendMode; 19] = [
    BlendMode::Multiply,
    BlendMode::Screen,
    BlendMode::Overlay,
    BlendMode::Darken,
    BlendMode::Lighten,
    BlendMode::ColorDodge,
    BlendMode::ColorBurn,
    BlendMode::HardLight,
    BlendMode::SoftLight,
    BlendMode::Difference,
    BlendMode::Exclusion,
    BlendMode::Hue,
    BlendMode::Saturation,
    BlendMode::Color,
    BlendMode::Luminosity,
    BlendMode::PlusLighter,
    BlendMode::SourceIn,
    BlendMode::SourceOut,
    BlendMode::Xor,
];

fn blend_modes() -> DisplayList {
    let mut dl = DisplayList::new();
    for (i, mode) in MODES.into_iter().enumerate() {
        let (x, y) = (6.0 + (i % 6) as f32 * 80.0, 6.0 + (i / 6) as f32 * 100.0);
        stripes(&mut dl, Rect::new(x, y, 72.0, 88.0));
        layer(&mut dl, Rect::new(x + 6.0, y + 10.0, 60.0, 70.0), |l| l.blend = mode, |dl| {
            dl.rect(Rect::new(x + 6.0, y + 10.0, 60.0, 30.0), 0.0, Fill::VerticalGradient(0xFFE0_8020, 0xFF20_60E0));
            dl.rect(Rect::new(x + 6.0, y + 40.0, 60.0, 40.0), 0.0, Fill::VerticalGradient(0xFFFF_FFFF, 0x6000_0000));
        });
    }
    dl
}

#[test]
fn every_blend_mode_matches() {
    let Some(mut gpu) = renderer() else { return };
    // fatmap's own blend operators are within 2 of the W3C formulas (a
    // test in rf-render checks that) and the shader is the formula: 2 + 2.
    // Color-dodge and color-burn divide by a colour: where that is nearly
    // zero, one step of rounding becomes several (a few pixels).
    let limits = Limits { exact: 4, edge_fraction: 0.001, worst: 10 };
    compare(&mut gpu, "fx-blend-modes", &blend_modes(), &FontCollection::new(), 490, 410, 1.0, limits);
    // onto a target that is not opaque: the alpha of the result counts too
    compare_on(&mut gpu, "fx-blend-modes-clear", &blend_modes(), &FontCollection::new(), 490, 410, 1.0, 0x0000_0000, limits);

    // with opacity, and with a rounded clip around it
    let mut dl = DisplayList::new();
    stripes(&mut dl, Rect::new(0.0, 0.0, 200.0, 120.0));
    dl.push_clip(Rect::new(20.0, 10.0, 160.0, 100.0), 30.0);
    layer(
        &mut dl,
        Rect::new(0.0, 0.0, 200.0, 120.0),
        |l| (l.blend, l.opacity) = (BlendMode::Multiply, 0.6),
        |dl| dl.rect(Rect::new(0.0, 0.0, 200.0, 120.0), 0.0, Fill::VerticalGradient(0xFFFF_C040, 0xFF40_C0FF)),
    );
    dl.pop_clip();
    compare(&mut gpu, "fx-blend-clipped", &dl, &FontCollection::new(), 200, 120, 1.0, Limits { exact: 4, edge_fraction: 0.02, worst: 40 });
}

fn star(cx: f32, cy: f32, r: f32) -> Arc<Path> {
    let mut verbs = Vec::new();
    for i in 0..10 {
        let a = std::f32::consts::PI * (i as f32 / 5.0 - 0.5);
        let k = if i % 2 == 0 { r } else { r * 0.45 };
        let (x, y) = (cx + k * a.cos(), cy + k * a.sin());
        verbs.push(if i == 0 { PathVerb::MoveTo(x, y) } else { PathVerb::LineTo(x, y) });
    }
    verbs.push(PathVerb::Close);
    Arc::new(Path::new(verbs))
}

fn box_path(r: Rect) -> Arc<Path> {
    let (x1, y1) = (r.x + r.width, r.y + r.height);
    Arc::new(Path::new(vec![PathVerb::MoveTo(r.x, r.y), PathVerb::LineTo(x1, r.y), PathVerb::LineTo(x1, y1), PathVerb::LineTo(r.x, y1), PathVerb::Close]))
}

#[test]
fn masks_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 420.0, 150.0), 0.0, Fill::Solid(0xFF20_2830));
    // a linear gradient: opaque on the left, gone on the right
    let r = Rect::new(10.0, 10.0, 120.0, 130.0);
    let stops: Arc<[(f32, u32)]> = Arc::new([(0.0, 0xFF00_0000), (0.6, 0x8000_0000), (1.0, 0x0000_0000)]);
    let mut mask = DisplayList::new();
    mask.path(box_path(r), IDENTITY, Some((Paint::Linear { x1: 10.0, y1: 0.0, x2: 130.0, y2: 0.0, stops: stops.clone(), spread: Spread::Pad, transform: IDENTITY }, FillRule::NonZero)), None);
    layer(&mut dl, r, |l| l.mask = Some(Arc::new(mask)), |dl| stripes(dl, r));
    // a radial gradient, with opacity
    let r = Rect::new(145.0, 10.0, 120.0, 130.0);
    let mut mask = DisplayList::new();
    mask.path(box_path(r), IDENTITY, Some((Paint::Radial { cx: 205.0, cy: 75.0, r: 70.0, fx: 205.0, fy: 75.0, stops, spread: Spread::Pad, transform: IDENTITY }, FillRule::NonZero)), None);
    layer(&mut dl, r, |l| (l.mask, l.opacity) = (Some(Arc::new(mask)), 0.8), |dl| stripes(dl, r));
    // a shape (clip-path: polygon), with a filter: the mask is not blurred
    let r = Rect::new(280.0, 10.0, 130.0, 130.0);
    let mut mask = DisplayList::new();
    mask.path(star(345.0, 78.0, 62.0), IDENTITY, Some((Paint::Solid(0xFFFF_FFFF), FillRule::NonZero)), None);
    layer(&mut dl, r, |l| (l.mask, l.filter) = (Some(Arc::new(mask)), Some(filter([FilterOp::Blur(3.0)]))), |dl| stripes(dl, r));
    compare(&mut gpu, "fx-masks", &dl, &FontCollection::new(), 420, 150, 1.0, PASSES);

    // a mask and a blend mode together
    let mut dl = DisplayList::new();
    stripes(&mut dl, Rect::new(0.0, 0.0, 150.0, 150.0));
    let r = Rect::new(10.0, 10.0, 130.0, 130.0);
    let mut mask = DisplayList::new();
    mask.path(star(75.0, 78.0, 62.0), IDENTITY, Some((Paint::Solid(0xFFFF_FFFF), FillRule::NonZero)), None);
    layer(&mut dl, r, |l| (l.mask, l.blend) = (Some(Arc::new(mask)), BlendMode::Difference), |dl| dl.rect(r, 0.0, Fill::VerticalGradient(0xFFFF_FFFF, 0xFF40_80C0)));
    compare(&mut gpu, "fx-mask-blend", &dl, &FontCollection::new(), 150, 150, 1.0, Limits { exact: 4, edge_fraction: 0.01, worst: 6 });
}

/// The showcase's mask demo as a small UI: a list whose lines fade out
/// at its bottom (`mask-image` on the list, so its text fades too), and a
/// title with a moving shine (`mask-size` and an animated `mask-position`).
const MASKED_UI: &str = "
    .root { width: 360; height: 300; padding: 10; gap: 10; flex-direction: column; background-color: #000 }
    .list { flex-direction: column; width: 300; height: 180; overflow: hidden; border-radius: 8; background-color: #3050a0;
            mask-image: linear-gradient(to bottom, black 60%, transparent) }
    .line { height: 30; padding: 0 12; align-items: center; flex-shrink: 0; color: #fff }
    .shine { font-size: 32; font-weight: bold; color: #fff; align-self: flex-start;
             mask-image: linear-gradient(90deg, rgba(0, 0, 0, 0.4) 30%, black 50%, rgba(0, 0, 0, 0.4) 70%);
             mask-size: 200% 100%; animation: sweep 2s linear infinite }
    @keyframes sweep { from { mask-position: 100% 0 } to { mask-position: -100% 0 } }";

const MASKED_MARKUP: &str = r#"<box class="root"><box class="list">
    <box class="line"><text>WWWWWWWWWWWW</text></box><box class="line"><text>WWWWWWWWWWWW</text></box>
    <box class="line"><text>WWWWWWWWWWWW</text></box><box class="line"><text>WWWWWWWWWWWW</text></box>
    <box class="line"><text>WWWWWWWWWWWW</text></box><box class="line"><text>WWWWWWWWWWWW</text></box>
    </box><text class="shine">WWWWWWWW</text></box>"#;

/// Three lists with styled bars (a red thumb, a thin yellow one, none)
/// and a backdrop styled with `::backdrop` (kept out of the top layer, so
/// it stays in its place in the row).
const BARS_UI: &str = "
    .root { flex-direction: row; width: 240; height: 160; background-color: #202020 }
    .list { width: 100; height: 160; overflow: scroll; flex-direction: column; flex-shrink: 0; scrollbar-color: #ff0000 #00ff00 }
    .thin { width: 20; scrollbar-width: thin; scrollbar-color: #ffff00 #00ff00 }
    .none { width: 20; scrollbar-width: none }
    .row { height: 40; flex-shrink: 0 }
    .back { top-layer: false; position: relative; left: auto; top: auto; width: 100; height: 160 }
    .dlg { width: 40; height: 40; background-color: #ffffff }
    .dlg::backdrop { background-color: #0000ff }";

const BARS_MARKUP: &str = r#"<box class="root"><box class="list">
    <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/></box>
    <box class="list thin"><box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/></box>
    <box class="list none"><box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/></box>
    <backdrop class="back"><box class="dlg"/></backdrop></box>"#;

/// `scrollbar-color` and `scrollbar-width` on the built-in bars, and a
/// backdrop styled with `::backdrop`: the GPU and fatmap agree, and both
/// show the colors of the CSS.
#[test]
fn styled_scroll_bars_and_a_backdrop_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut ui = renderfi::Ui::with_threads(0);
    ui.set_stylesheet("bars", BARS_UI).unwrap();
    let root = ui.load_markup(BARS_MARKUP).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    let (list, fonts) = ui.prepare_frame(240.0, 160.0);
    let (_, got) = compare_on(&mut gpu, "fx-styled-bars", list, fonts, 240, 160, 1.0, CLEAR, SHAPES);
    let mut want = rf_render::Surface::new(240, 160);
    rf_render::FatmapRenderer::new(0).render(list, fonts, &mut want, 1.0, CLEAR);
    for (who, s) in [("fatmap", &want), ("gpu", &got)] {
        // the thumb of the first list (5 px wide, 3 px from the edge): red
        assert_eq!(s.pixel(94, 12) & 0xFF_FFFF, 0xFF_0000, "{who}: the thumb has the scrollbar-color");
        // the thin thumb (3 px) of the second list (x 100 to 120): yellow, and thin
        assert_eq!(s.pixel(115, 12) & 0xFF_FFFF, 0xFF_FF00, "{who}: the thin thumb");
        assert_eq!(s.pixel(112, 12) & 0xFF_FFFF, 0x20_2020, "{who}: the thin thumb is thin");
        // the third list (x 120 to 140) has no bar
        assert_eq!(s.pixel(135, 12) & 0xFF_FFFF, 0x20_2020, "{who}: scrollbar-width: none");
        // the backdrop (x 140 to 240) is blue, the dialog at its middle white
        assert_eq!(s.pixel(145, 150) & 0xFF_FFFF, 0x00_00FF, "{who}: the ::backdrop color");
        assert_eq!(s.pixel(190, 80) & 0xFF_FFFF, 0xFF_FFFF, "{who}: the dialog");
    }
}

/// Mask layers put together with `mask-composite`, a `luminance` mask,
/// `mask-clip` and `mask-origin`, from CSS: the GPU and fatmap agree, and
/// both show what each layer does.
#[test]
fn mask_layers_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut ui = renderfi::Ui::with_threads(0);
    let css = "
        .root { width: 400; height: 100; flex-direction: row; gap: 0; background-color: #000 }
        .m { width: 80; height: 100; flex-shrink: 0; background-color: #fff; border: 10px solid #fff; padding: 10px }
        .add { mask: linear-gradient(black, black) left / 50% 100% no-repeat, linear-gradient(black, black) top / 100% 50% no-repeat }
        .sub { mask: linear-gradient(black, black) left / 50% 100% no-repeat subtract, linear-gradient(black, black) top / 100% 50% no-repeat }
        .int { mask: linear-gradient(black, black) left / 50% 100% no-repeat intersect, linear-gradient(black, black) top / 100% 50% no-repeat }
        .exc { mask: linear-gradient(black, black) left / 50% 100% no-repeat exclude, linear-gradient(black, black) top / 100% 50% no-repeat }
        .lum { mask: linear-gradient(to right, black, white) luminance content-box }";
    ui.set_stylesheet("masks", css).unwrap();
    let root = ui.load_markup(r#"<box class="root"><box class="m add"/><box class="m sub"/><box class="m int"/><box class="m exc"/><box class="m lum"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let (list, fonts) = ui.prepare_frame(400.0, 100.0);
    let (_, got) = compare_on(&mut gpu, "fx-mask-layers", list, fonts, 400, 100, 1.0, CLEAR, PASSES);
    let mut want = rf_render::Surface::new(400, 100);
    rf_render::FatmapRenderer::new(0).render(list, fonts, &mut want, 1.0, CLEAR);
    for (who, s) in [("fatmap", &want), ("gpu", &got)] {
        let lit = |x: u32, y: u32| s.pixel(x, y) & 0xFF > 0x80;
        // each box is 80 x 100; the quarters: top left (both layers), top
        // right (the top layer only), bottom left (the left layer only),
        // bottom right (none)
        let quarters = |i: u32| [lit(i * 80 + 20, 25), lit(i * 80 + 60, 25), lit(i * 80 + 20, 75), lit(i * 80 + 60, 75)];
        assert_eq!(quarters(0), [true, true, true, false], "{who}: add");
        assert_eq!(quarters(1), [false, false, true, false], "{who}: subtract");
        assert_eq!(quarters(2), [true, false, false, false], "{who}: intersect");
        assert_eq!(quarters(3), [false, true, true, false], "{who}: exclude");
        // luminance from black (hidden) to white (shown), cut to the content box (20 px in)
        let v = |x: u32| s.pixel(x, 50) & 0xFF;
        let (a, b, c, d, e) = (v(322), v(341), v(360), v(378), v(385));
        assert!(a < 0x08 && b < 0x20 && (0x60..0xA0).contains(&c) && d > 0xD0 && e < 0x08, "{who}: luminance {a:x} {b:x} {c:x} {d:x} {e:x}");
        assert!(s.pixel(350, 5) & 0xFF < 0x08, "{who}: mask-clip: content-box hides the border");
    }
}

/// Edge fades as the segmented control has them: two gradient layers put
/// together by each `mask-composite` operator (also with the `-webkit-`
/// names), and three layers with their own size and place. The GPU and
/// fatmap agree, and both give what CSS gives: intersect is the product of
/// the two alphas, add is a + b - ab, subtract is a(1 - b), exclude is
/// a(1 - b) + b(1 - a) (a the upper layer, b what is below).
#[test]
fn gradient_mask_layers_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut ui = renderfi::Ui::with_threads(0);
    let fades = "linear-gradient(to right, transparent, black 24px), linear-gradient(to left, transparent, black 24px)";
    let css = format!(
        "
        .root {{ width: 200; height: 240; flex-direction: column; background-color: #000 }}
        .m {{ width: 200; height: 30; flex-shrink: 0; background-color: #fff }}
        .int {{ mask-image: {fades}; mask-composite: intersect }}
        .wk {{ -webkit-mask-image: {fades}; -webkit-mask-composite: source-in }}
        .add {{ mask-image: {fades}; mask-composite: add }}
        .sub {{ mask-image: {fades}; mask-composite: subtract }}
        .exc {{ mask-image: {fades}; mask-composite: exclude }}
        .three {{ mask-image: linear-gradient(to right, transparent, black), linear-gradient(black, black), linear-gradient(to left, transparent, black 24px);
                  mask-size: 50% 100%, 60px 20px, 100% 100%; mask-position: right, 20px 5px, 0 0; mask-repeat: no-repeat;
                  mask-composite: add, intersect }}
        .three2 {{ mask-image: linear-gradient(black, black), linear-gradient(to right, transparent, black 40px), linear-gradient(to left, transparent, black 40px);
                  mask-size: 100px 100%, 100% 100%, 100% 100%; mask-position: 50px 0, 0 0, 0 0; mask-repeat: no-repeat;
                  mask-composite: exclude, intersect }}"
    );
    ui.set_stylesheet("masks", &css).unwrap();
    let markup = r#"<box class="root"><box class="m int"/><box class="m wk"/><box class="m add"/><box class="m sub"/>
        <box class="m exc"/><box class="m three"/><box class="m three2"/></box>"#;
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    let (list, fonts) = ui.prepare_frame(200.0, 240.0);
    let (_, got) = compare_on(&mut gpu, "fx-mask-gradient-layers", list, fonts, 200, 240, 1.0, CLEAR, PASSES);
    // the same layers without their keys: a layer that changes in every
    // frame (a control that scrolls) is not kept, and a small one is drawn
    // in a sheet with other small layers
    let mut loose = list.flatten();
    for c in &mut loose.cmds {
        if let rf_render::Cmd::PushLayer(layer) = c {
            layer.cache = None;
        }
    }
    let (_, got_loose) = compare_on(&mut gpu, "fx-mask-gradient-layers-loose", &loose, fonts, 200, 240, 1.0, CLEAR, PASSES);
    let mut want = rf_render::Surface::new(200, 240);
    rf_render::FatmapRenderer::new(0).render(list, fonts, &mut want, 1.0, CLEAR);
    for (who, s) in [("fatmap", &want), ("gpu", &got), ("gpu, not kept", &got_loose)] {
        let v = |x: u32, row: u32| (s.pixel(x, row * 30 + 15) & 0xFF) as i32;
        let near = |got: i32, want: f32, what: &str| {
            let want = (want * 255.0).round() as i32;
            assert!((got - want).abs() <= 4, "{who}: {what}: {got:x}, want {want:x}");
        };
        // a pixel's centre is at x + 0.5: the right fade a = min(1, (x + 0.5) / 24), the left fade b the same from the right
        let fade = |x: u32| ((x as f32 + 0.5) / 24.0).min(1.0);
        for (x, label) in [(6u32, "left edge"), (100, "middle"), (193, "right edge")] {
            let (a, b) = (fade(x), fade(199 - x));
            near(v(x, 0), a * b, &format!("intersect at the {label}"));
            near(v(x, 1), a * b, &format!("-webkit- source-in at the {label}"));
            near(v(x, 2), a + b - a * b, &format!("add at the {label}"));
            near(v(x, 3), a * (1.0 - b), &format!("subtract at the {label}"));
            near(v(x, 4), a * (1.0 - b) + b * (1.0 - a), &format!("exclude at the {label}"));
        }
        // three layers: (a ramp on the right half) add ((a 60 x 20 box at 20,5) intersect (the left fade))
        let (l, r, mid) = (v(30, 5), v(150, 5), v(90, 5));
        assert!(l > 0xF8 && r > 0x60 && mid < 0x04, "{who}: three layers {l:x} {r:x} {mid:x}");
        // ((a box in the middle) exclude (the right fade)) intersect (the left fade): the middle is hidden, the sides show
        let (l, r, mid) = (v(30, 6), v(170, 6), v(100, 6));
        assert!(mid < 0x04 && l > 0x90 && r > 0x90, "{who}: three layers with exclude {l:x} {r:x} {mid:x}");
    }
}

/// The gradient border of many web pages (`border-radius: 18px; padding:
/// 4px; mask: linear-gradient(#000 0 0) content-box exclude,
/// linear-gradient(#000 0 0)`): the content box that is taken away has the
/// curves of the box made smaller (14 px), so a ring of 4 px stays in the
/// corners too, with smooth edges inside and out. The GPU and fatmap agree.
#[test]
fn a_gradient_border_ring_is_round_on_both_sides() {
    let Some(mut gpu) = renderer() else { return };
    let mut ui = renderfi::Ui::with_threads(0);
    let css = "
        .root { width: 100; height: 100; padding: 10; background-color: #000 }
        .ring { width: 80; height: 80; padding: 4px; border-radius: 18px; background-color: #fff;
            mask: linear-gradient(#000 0 0) content-box exclude, linear-gradient(#000 0 0) }";
    ui.set_stylesheet("ring", css).unwrap();
    let root = ui.load_markup(r#"<box class="root"><box class="ring"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let (list, fonts) = ui.prepare_frame(100.0, 100.0);
    // (the curves of the box and of the hole: the GPU's coverage of a round
    // edge and fatmap's differ a little, as for every shape)
    let limits = Limits { exact: 3, edge_fraction: 0.03, worst: 48 };
    let (_, got) = compare_on(&mut gpu, "fx-mask-ring", list, fonts, 100, 100, 1.0, CLEAR, limits);
    let mut want = rf_render::Surface::new(100, 100);
    rf_render::FatmapRenderer::new(0).render(list, fonts, &mut want, 1.0, CLEAR);
    for (who, s) in [("fatmap", &want), ("gpu", &got)] {
        let v = |x: u32, y: u32| s.pixel(x, y) & 0xFF;
        // the corner, on the diagonal: the ring from 5.3 to 8.1 px in
        assert!(v(16, 16) > 0xF0, "{who}: the ring is 4 px wide in the corner ({:x})", v(16, 16));
        assert!(v(19, 19) < 0x08 && v(14, 14) < 0x08, "{who}: the hole and the outside");
        // both curves of the corner are smooth: pixels in between
        let part = (10..30).flat_map(|y| (10..30).map(move |x| (x, y))).filter(|&(x, y)| (0x10..0xF0).contains(&v(x, y))).count();
        assert!(part > 16, "{who}: {part} pixels of part coverage in the corner");
    }
}

/// `clip-path` of every kind from CSS (a path with a hole, `shape()`, a
/// box, an SVG `clipPath`, corners that differ): the GPU and fatmap agree.
#[test]
fn clip_paths_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut ui = renderfi::Ui::with_threads(0);
    ui.add_svg("clips", r#"<svg xmlns="http://www.w3.org/2000/svg"><clipPath id="half"><rect x="0" y="40" width="80" height="40"/></clipPath></svg>"#).unwrap();
    let css = "
        .root { width: 400; height: 80; flex-direction: row; background-color: #102030 }
        .c { width: 80; height: 80; flex-shrink: 0; background-image: linear-gradient(90deg, #ff8000, #2060ff); border: 8px solid #ffffff; padding: 8px }
        .p { clip-path: path(evenodd, 'M 0 0 H 80 V 80 H 0 Z M 20 20 H 60 V 60 H 20 Z') }
        .s { clip-path: shape(from 0 100%, line to 20% 0, hline to 80%, line to 100% 100%, close) }
        .b { clip-path: padding-box; border-radius: 20px }
        .u { clip-path: url(#half) }
        .r { clip-path: inset(4px round 30px 0 10px 0) }";
    ui.set_stylesheet("clips", css).unwrap();
    let root = ui.load_markup(r#"<box class="root"><box class="c p"/><box class="c s"/><box class="c b"/><box class="c u"/><box class="c r"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let (list, fonts) = ui.prepare_frame(400.0, 80.0);
    let (_, got) = compare_on(&mut gpu, "fx-clip-paths", list, fonts, 400, 80, 1.0, CLEAR, SHAPES);
    let mut want = rf_render::Surface::new(400, 80);
    rf_render::FatmapRenderer::new(0).render(list, fonts, &mut want, 1.0, CLEAR);
    for (who, s) in [("fatmap", &want), ("gpu", &got)] {
        let bg = |x: u32, y: u32| s.pixel(x, y) & 0xFF_FFFF == 0x10_2030;
        assert!(!bg(10, 10) && bg(40, 40), "{who}: the hole of the path");
        assert!(bg(81, 20) && !bg(120, 40), "{who}: shape()");
        assert!(bg(162, 4) && !bg(200, 40), "{who}: padding-box");
        assert!(bg(280, 20) && !bg(280, 60), "{who}: url()");
        assert!(bg(326, 6) && !bg(394, 6), "{who}: one round corner");
    }
}

/// `border-image` with a picture (stretch, round, space, fill, outset) and
/// with a gradient, and `mask-border`: the GPU and fatmap agree.
#[test]
fn border_images_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut ui = renderfi::Ui::with_threads(0);
    // nine squares of 10 px: red corners, green edges, a blue middle
    let px: Vec<u32> = (0..900u32).map(|i| match ((i % 30) / 10 == 1, (i / 30) / 10 == 1) {
        (true, true) => 0xFF00_00FF,
        (false, false) => 0xFFFF_0000,
        _ => 0xFF00_FF00,
    }).collect();
    ui.set_image("nine", 30, 30, px);
    let css = "
        .root { width: 400; height: 120; flex-direction: row; gap: 16; padding: 12; background-color: #202020 }
        .b { width: 70; height: 90; flex-shrink: 0; border: 12px solid #ffffff; background-color: #405060 }
        .s { border-image: url(nine) 10 fill stretch }
        .r { border-image: url(nine) 10 / 1 / 4px round }
        .p { border-image: url(nine) 10 space }
        .g { border-image: linear-gradient(45deg, #ff6a00, #2060ff) 20 }
        .m { mask-border: url(nine) 10 / 12px }";
    ui.set_stylesheet("bi", css).unwrap();
    let root = ui.load_markup(r#"<box class="root"><box class="b s"/><box class="b r"/><box class="b p"/><box class="b g"/><box class="b m"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let (list, fonts) = ui.prepare_frame(400.0, 120.0);
    // Each piece is the whole picture under a clip: where a piece ends on
    // a part of a pixel, the GPU and fatmap filter the picture there a
    // little differently (a seam of one pixel between two colours).
    compare_on(&mut gpu, "fx-border-images", list, fonts, 400, 120, 1.0, CLEAR, Limits { exact: 2, edge_fraction: 0.03, worst: 96 });
}

/// The brightest green channel in the rows `y0..y1` and columns `x0..x1`.
fn brightest(s: &rf_render::Surface, x0: u32, x1: u32, y0: u32, y1: u32) -> u32 {
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| (s.pixel(x, y) >> 8) & 0xFF).max().unwrap_or(0)
}

/// What the masked UI must show: the list's top line at full strength,
/// its last line nearly gone (text and background), and the bright part
/// of the title (`title`) at `shine`, a part of its width.
fn check_masked(name: &str, s: &rf_render::Surface, title: Rect, shine: f32) {
    // the list is at 10,10 300 x 180: lines of 30 px
    let top = brightest(s, 10, 310, 15, 35);
    let last = brightest(s, 10, 310, 165, 188);
    assert!(top > 200, "{name}: the first line shows ({top})");
    assert!(last * 3 < top, "{name}: the last line fades out: {last} of {top}");
    let panel = |y: u32| s.pixel(300, y) & 0xFF;
    assert!(panel(20) > 0x90 && panel(186) < 0x20, "{name}: the background fades too: {:x} -> {:x}", panel(20), panel(186));
    // the title in 8 columns: the brightest one is where the mask's middle is
    let step = title.width / 8.0;
    let column = |i: usize| {
        let x = title.x + step * i as f32;
        brightest(s, x as u32, (x + step) as u32, title.y as u32, (title.y + title.height) as u32)
    };
    let columns: Vec<u32> = (0..8).map(column).collect();
    let (best, _) = columns.iter().enumerate().max_by_key(|(_, v)| **v).unwrap();
    let want = (shine * 8.0) as usize;
    assert!(best.abs_diff(want) <= 1, "{name}: the shine is near column {want}, not {best}: {columns:?}");
    let dim = *columns.iter().min().unwrap();
    assert!(dim * 2 < columns[best], "{name}: away from the shine the title is dim: {columns:?}");
}

/// `mask-image` on a box masks its whole subtree (children and text),
/// and `mask-size` with an animated `mask-position` moves the mask: the
/// GPU and fatmap agree, and both show it.
#[test]
fn a_masked_subtree_fades_its_children_and_text() {
    let Some(mut gpu) = renderer() else { return };
    let mut ui = renderfi::Ui::with_threads(0);
    ui.set_stylesheet("masked", MASKED_UI).unwrap();
    let root = ui.load_markup(MASKED_MARKUP).unwrap();
    ui.set_root(root).unwrap();
    // the animation starts at 0
    ui.set_time(0.0);
    ui.prepare_frame(360.0, 300.0);
    let title = ui.screen_rect(ui.select(".shine").unwrap()[0]).unwrap();
    // (time, where the shine is across the title: the mask is twice as
    // wide as the title, and its middle moves by two widths in 2 s)
    for (at, shine) in [(0.25, 0.25), (0.5, 0.5), (0.75, 0.75)] {
        ui.set_time(at);
        let (list, fonts) = ui.prepare_frame(360.0, 300.0);
        let name = format!("fx-masked-ui-{at}");
        let (_, got) = compare_on(&mut gpu, &name, list, fonts, 360, 300, 1.0, CLEAR, SHAPES);
        let mut want = rf_render::Surface::new(360, 300);
        rf_render::FatmapRenderer::new(0).render(list, fonts, &mut want, 1.0, CLEAR);
        check_masked(&format!("{name} fatmap"), &want, title, shine);
        check_masked(&format!("{name} gpu"), &got, title, shine);
    }
}

#[test]
fn nested_layers_match() {
    let Some(mut gpu) = renderer() else { return };
    let mut dl = DisplayList::new();
    stripes(&mut dl, Rect::new(0.0, 0.0, 300.0, 200.0));
    layer(&mut dl, Rect::new(20.0, 20.0, 260.0, 160.0), |l| l.opacity = 0.8, |dl| {
        dl.rect(Rect::new(20.0, 20.0, 260.0, 160.0), 16.0, Fill::Solid(0xFF28_3848));
        // a blurred layer and a blended one inside the faded one
        layer(dl, Rect::new(40.0, 40.0, 100.0, 120.0), |l| l.filter = Some(filter([FilterOp::Blur(4.0)])), |dl| stripes(dl, Rect::new(40.0, 40.0, 100.0, 120.0)));
        layer(dl, Rect::new(120.0, 60.0, 140.0, 100.0), |l| (l.blend, l.opacity) = (BlendMode::Screen, 0.9), |dl| {
            dl.rect(Rect::new(120.0, 60.0, 140.0, 100.0), 0.0, Fill::VerticalGradient(0xFFD0_4030, 0xFF30_40D0));
            layer(dl, Rect::new(150.0, 80.0, 80.0, 60.0), |l| l.opacity = 0.5, |dl| {
                dl.rect(Rect::new(150.0, 80.0, 60.0, 40.0), 0.0, Fill::Solid(0xFFFF_FFFF));
                dl.rect(Rect::new(170.0, 100.0, 60.0, 40.0), 0.0, Fill::Solid(0xFF00_FF00));
            });
        });
        // glass inside a layer: it reads the layer's picture, not the frame
        dl.backdrop(Rect::new(60.0, 130.0, 180.0, 40.0), Radii::uniform(8.0), filter([FilterOp::Blur(5.0)]), None);
    });
    compare(&mut gpu, "fx-nested", &dl, &FontCollection::new(), 300, 200, 1.0, Limits { exact: 4, edge_fraction: 0.03, worst: 40 });
}

/// Rotate by `degrees` around (cx, cy).
fn around(cx: f32, cy: f32, degrees: f32, scale: f32) -> rf_render::Transform {
    let (s, c) = degrees.to_radians().sin_cos();
    let (a, b, cc, d) = (c * scale, s * scale, -s * scale, c * scale);
    [a, b, cc, d, cx - a * cx - cc * cy, cy - b * cx - d * cy]
}

#[test]
fn layers_inside_transforms_match() {
    let Some(mut gpu) = renderer() else { return };
    // The layer's picture is drawn upright and put through the transform
    // with bilinear filtering on both sides. fatmap filters the turned
    // picture with its own code, so edges and fine detail differ a little.
    let limits = Limits { exact: 6, edge_fraction: 0.08, worst: 90 };
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 300.0, 220.0), 0.0, Fill::Solid(0xFF20_2428));
    dl.push_transform(around(150.0, 110.0, 20.0, 1.0), false);
    layer(&mut dl, Rect::new(60.0, 50.0, 180.0, 120.0), |l| l.opacity = 0.6, |dl| {
        dl.rect(Rect::new(60.0, 50.0, 120.0, 80.0), 0.0, Fill::Solid(0xFFCC_3311));
        dl.rect(Rect::new(120.0, 90.0, 120.0, 80.0), 0.0, Fill::Solid(0xFF11_44CC));
    });
    dl.pop_transform();
    compare(&mut gpu, "fx-layer-rotated", &dl, &FontCollection::new(), 300, 220, 1.0, limits);

    // scaled up for good: the picture is drawn at the larger size, so it stays sharp
    let mut dl = DisplayList::new();
    dl.push_transform([2.0, 0.0, 0.0, 2.0, 10.0, 10.0], false);
    layer(&mut dl, Rect::new(10.0, 10.0, 100.0, 60.0), |l| l.filter = Some(filter([FilterOp::Blur(3.0)])), |dl| {
        dl.rect(Rect::new(20.0, 20.0, 60.0, 30.0), 6.0, Fill::Solid(0xFF30_C080));
    });
    dl.pop_transform();
    compare(&mut gpu, "fx-layer-scaled", &dl, &FontCollection::new(), 260, 170, 1.0, limits);

    // a transform inside a layer is drawn as without the layer
    let mut dl = DisplayList::new();
    layer(&mut dl, Rect::new(0.0, 0.0, 200.0, 200.0), |l| l.opacity = 0.5, |dl| {
        dl.push_transform(around(100.0, 100.0, 30.0, 1.0), false);
        dl.rect(Rect::new(50.0, 50.0, 100.0, 100.0), 10.0, Fill::Solid(0xFFE0_A020));
        dl.pop_transform();
        dl.rect(Rect::new(80.0, 80.0, 40.0, 40.0), 0.0, Fill::Solid(0xFF20_60E0));
    });
    compare(&mut gpu, "fx-transform-in-layer", &dl, &FontCollection::new(), 200, 200, 1.0, Limits { exact: 2, edge_fraction: 0.02, worst: 40 });
}

#[test]
fn a_cached_layer_is_not_drawn_again() {
    let Some(mut gpu) = renderer() else { return };
    let frame = |opacity: f32, version: u64, blur: f32| {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 240.0, 160.0), 0.0, Fill::Solid(0xFF30_3438));
        let r = Rect::new(20.0, 20.0, 200.0, 120.0);
        layer(&mut dl, r, |l| (l.opacity, l.cache, l.filter) = (opacity, Some((7, version)), Some(filter([FilterOp::Blur(blur)]))), |dl| stripes(dl, r));
        dl
    };
    let none = FontCollection::new();
    compare(&mut gpu, "fx-cached-1", &frame(1.0, 1, 6.0), &none, 240, 160, 1.0, PASSES);
    let first = gpu.stats();
    // content, halve, blur across, blur down, the frame
    assert_eq!(first.build.steps, 5);
    // the same content with another opacity: only the frame's step is left
    compare(&mut gpu, "fx-cached-2", &frame(0.5, 1, 6.0), &none, 240, 160, 1.0, PASSES);
    let second = gpu.stats();
    assert_eq!(second.build.steps, 1, "neither the content nor the blur is drawn again");
    assert!(second.build.instances < first.build.instances);
    // another blur: the kept content is blurred again, but not drawn again
    compare(&mut gpu, "fx-cached-3", &frame(0.5, 1, 3.0), &none, 240, 160, 1.0, PASSES);
    assert_eq!(gpu.stats().build.steps, 3);
    // a new version: everything again
    compare(&mut gpu, "fx-cached-4", &frame(0.5, 2, 3.0), &none, 240, 160, 1.0, PASSES);
    assert_eq!(gpu.stats().build.steps, 4);
    assert_eq!(CLEAR >> 24, 0xFF);
}

#[test]
fn many_frames_with_effects_reuse_the_pool() {
    let Some(mut gpu) = renderer() else { return };
    let none = FontCollection::new();
    // sizes change from frame to frame, with and without effects in between
    for i in 0..12u32 {
        let mut dl = blend_modes();
        let r = Rect::new(10.0 + i as f32 * 7.0, 20.0, 100.0 + i as f32 * 13.0, 90.0);
        layer(&mut dl, r, |l| l.filter = Some(filter([FilterOp::Blur(2.0 + i as f32 * 3.0)])), |dl| stripes(dl, r));
        dl.backdrop(Rect::new(200.0, 60.0, 90.0 + i as f32 * 5.0, 80.0), Radii::uniform(10.0), filter([FilterOp::Blur(6.0)]), None);
        let (w, h) = (490 + (i % 3) * 30, 210 + (i % 2) * 20);
        compare(&mut gpu, "fx-pool", &dl, &none, w, h, 1.0, Limits { exact: 4, edge_fraction: 0.03, worst: 40 });
        if i % 4 == 3 {
            let mut plain = DisplayList::new();
            stripes(&mut plain, Rect::new(0.0, 0.0, 200.0, 100.0));
            compare(&mut gpu, "fx-pool-plain", &plain, &none, 200, 100, 1.0, EXACT);
            assert_eq!(gpu.stats().build.steps, 1);
        }
    }
}

/// Round shapes in every kind of layer: a circle and a rounded box in a
/// faded group, over a backdrop filter, in a layer with a blend mode and
/// under a round clip, at 1, 1.25 and 2 pixels per point. They match
/// fatmap's picture, and each circle has a soft rim: about one pixel of
/// values between the circle and the page all around it, and no pixel
/// lighter or darker than both (no fringe).
#[test]
fn round_shapes_in_layers_have_soft_edges() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    let page = 0xFF40_2060;
    let shapes = |dl: &mut DisplayList, x: f32, y: f32| {
        dl.rect(Rect::new(x, y, 38.0, 38.0), 19.0, Fill::Solid(0xFFFF_FFFF));
        dl.rect(Rect::new(x + 46.0, y + 4.0, 60.0, 30.0), 9.0, Fill::Solid(0xFFF0_F0F0));
    };
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 480.0, 120.0), 0.0, Fill::Solid(page));
    // (something for the backdrops to blur, away from the circles)
    stripes(&mut dl, Rect::new(0.0, 50.0, 480.0, 10.0));
    // in a faded group
    layer(&mut dl, Rect::new(0.0, 0.0, 120.0, 50.0), |l| l.opacity = 0.8, |dl| shapes(dl, 6.0, 6.0));
    // over a frosted backdrop
    dl.backdrop(Rect::new(120.0, 0.0, 120.0, 60.0), Radii::uniform(14.0), filter([FilterOp::Blur(8.0)]), None);
    shapes(&mut dl, 126.0, 6.0);
    // in a layer with a blend mode
    layer(&mut dl, Rect::new(240.0, 0.0, 120.0, 50.0), |l| l.blend = BlendMode::Screen, |dl| shapes(dl, 246.0, 6.0));
    // under a round clip that cuts them
    let clipped = dl.push_clip_radii(Rect::new(366.0, 10.0, 100.0, 30.0), &Radii::uniform(15.0));
    shapes(&mut dl, 360.0, 6.0);
    dl.pop_clip_radii(clipped);
    // over a backdrop's glass, at a place off the pixel grid
    dl.backdrop(Rect::new(10.3, 62.6, 200.0, 54.0), Radii::uniform(20.0), filter([FilterOp::Blur(20.0)]), None);
    shapes(&mut dl, 20.3, 70.6);
    for scale in [1.0f32, 1.25, 2.0] {
        let (w, h) = ((480.0 * scale) as u32, (120.0 * scale) as u32);
        let (_, got) = compare_on(&mut gpu, &format!("fx-round-in-layers-{scale}"), &dl, &fonts, w, h, scale, CLEAR, SHAPES);
        for (x, y) in [(6.0f32, 6.0f32), (126.0, 6.0), (246.0, 6.0), (20.3, 70.6)] {
            // how far a pixel is from the page (by its green, which the
            // page and the circle have most apart)
            let g = |p: u32| ((p >> 8) & 0xFF) as i32;
            let (cx, cy, r) = ((x + 19.0) * scale, (y + 19.0) * scale, 19.0 * scale);
            let (inside, outside) = (g(got.pixel(cx as u32, cy as u32)), g(got.pixel((cx - r - 3.0) as u32, cy as u32)));
            let (lo, hi) = (inside.min(outside), inside.max(outside));
            let (mut soft, mut fringe) = (0, Vec::new());
            for py in (cy - r - 2.0) as u32..(cy + r + 2.0) as u32 {
                for px in (cx - r - 2.0) as u32..(cx + r + 2.0) as u32 {
                    let d = ((px as f32 + 0.5 - cx).powi(2) + (py as f32 + 0.5 - cy).powi(2)).sqrt();
                    if (d - r).abs() > 1.5 {
                        continue;
                    }
                    let v = g(got.pixel(px, py));
                    soft += usize::from(v > lo + 8 && v < hi - 8);
                    if v < lo - 8 || v > hi + 8 {
                        fringe.push((px, py, v));
                    }
                }
            }
            // (a pixel wide ring has about as many pixels as the circle is long)
            let around = std::f32::consts::TAU * r;
            assert!(soft as f32 > around * 0.5, "scale {scale}: the circle at {x}, {y} has a hard rim: {soft} soft pixels of about {around}");
            assert!(fringe.is_empty(), "scale {scale}: the circle at {x}, {y} has a fringe ({lo} to {hi}): {fringe:?}");
        }
    }
}

/// A kind of layer: its name and how it is set.
type Kind = (&'static str, fn(&mut Layer));

/// A rounded clip (a parent with `border-radius` and `overflow: hidden`)
/// cuts what a layer inside it draws, as it cuts other shapes: a faded
/// group, a filter, a blend mode, a mask (`clip-path`), a kept layer, a
/// backdrop and a rounded clip of its own. The child is a square larger than the clip: its corners
/// must not stick out past the round corners. The clip's edge is soft,
/// and the GPU matches fatmap, at 1, 1.25 and 2 pixels per point.
#[test]
fn a_rounded_clip_cuts_the_layers_inside_it() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    let page = 0xFF20_2428;
    let kinds: [Kind; 8] = [
        ("opacity", |l| l.opacity = 0.7),
        ("filter", |l| l.filter = Some(filter([FilterOp::Color(ColorMatrix::invert(1.0))]))),
        ("blur", |l| l.filter = Some(filter([FilterOp::Blur(2.0)]))),
        ("blend", |l| l.blend = BlendMode::Screen),
        ("mask", |l| {
            let mut m = DisplayList::new();
            m.rect(l.bounds, 0.0, Fill::Solid(0xFFFF_FFFF));
            l.mask = Some(Arc::new(m));
        }),
        ("kept", |l| l.cache = Some((7, 1))),
        ("backdrop", |_| {}),
        // a rounded clip of its own (a round clip-path): a clip has one
        // rounded box, so this one must not drop the outer one's corners
        ("round clip", |_| {}),
    ];
    for (name, set) in kinds {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 160.0, 120.0), 0.0, Fill::Solid(page));
        let clip = Rect::new(20.0, 20.0, 120.0, 80.0);
        dl.push_clip(clip, 24.0);
        let child = Rect::new(10.0, 10.0, 140.0, 100.0);
        if name == "round clip" {
            dl.push_clip(child, 4.0);
            dl.rect(child, 0.0, Fill::Solid(0xFFF0_C040));
            dl.pop_clip();
        } else if name == "backdrop" {
            dl.backdrop(child, Radii::uniform(0.0), filter([FilterOp::Color(ColorMatrix::invert(1.0))]), None);
            dl.rect(child, 0.0, Fill::Solid(0x80F0_C040));
        } else {
            layer(&mut dl, child, set, |dl| dl.rect(child, 0.0, Fill::Solid(0xFFF0_C040)));
        }
        dl.pop_clip();
        for scale in [1.0f32, 1.25, 2.0] {
            let (w, h) = ((160.0 * scale) as u32, (120.0 * scale) as u32);
            // the same list twice: a kept layer is used again the second time
            for round in 0..2 {
                let (_, got) = compare_on(&mut gpu, &format!("fx-clip-{name}-{scale}"), &dl, &fonts, w, h, scale, page, SHAPES);
                // just inside the box of the clip, out of its round corners
                for (x, y) in [(22.0f32, 22.0f32), (137.0, 22.0), (137.0, 97.0), (22.0, 97.0)] {
                    let p = got.pixel((x * scale) as u32, (y * scale) as u32);
                    assert_eq!(p, page, "{name} at {scale} (round {round}): the layer shows past the round corner at {x}, {y}: {p:08x}");
                }
                // outside the clip nothing shows
                let p = got.pixel((15.0 * scale) as u32, (60.0 * scale) as u32);
                assert_eq!(p, page, "{name} at {scale}: the layer shows outside the clip: {p:08x}");
            }
        }
    }
}

/// Passes that can be one are one (`rf-render/src/gpu/layers.rs`): what a
/// page draws after its last backdrop goes straight into the frame, and
/// two backdrops that do not touch share one cut of the page. The picture
/// is the same to the bit as with a pass for each, and the frame has
/// fewer passes.
#[test]
fn merged_passes_are_the_same_picture() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let (w, h) = (300.0f32, 400.0f32);
    let blur = || filter([FilterOp::Blur(5.0)]);
    let content = |dl: &mut DisplayList| {
        dl.rect(Rect::new(0.0, 0.0, w, h), 0.0, Fill::Solid(0xFF18_2030));
        for i in 0..24 {
            let (x, y) = ((i % 4) as f32 * 76.0 + 4.5, (i / 4) as f32 * 68.0 + 3.0);
            dl.rect(Rect::new(x, y, 64.0, 56.0), 9.0, Fill::Solid(0xFF00_0000 | (i * 0x0B_2545 + 0x40_80C0) & 0xFF_FFFF));
        }
    };
    let bar = |dl: &mut DisplayList, y: f32, label: &str| {
        let r = Rect::new(0.0, y, w, 48.0);
        dl.backdrop(r, Radii::ZERO, blur(), None);
        dl.rect(r, 0.0, Fill::Solid(0x6020_2830));
        dl.glyphs(0xFFFF_FFFF, text(&fonts, font, label, 12.0, y + 30.0, 18.0));
    };
    // (the list, the passes a pass for each has more than the merged frame)
    let mut cases: Vec<(&str, DisplayList, usize)> = Vec::new();
    // two bars that do not touch, with text on them: one cut for both, and
    // the second bar and its text go into the frame
    let mut dl = DisplayList::new();
    content(&mut dl);
    bar(&mut dl, 0.0, "Top");
    bar(&mut dl, h - 48.0, "Bottom");
    cases.push(("two bars", dl, 2));
    // the second bar lies on the first: it needs the first bar's pixels
    let mut dl = DisplayList::new();
    content(&mut dl);
    bar(&mut dl, 0.0, "Top");
    bar(&mut dl, 30.0, "Over it");
    dl.rect(Rect::new(100.0, 150.0, 90.0, 90.0), 20.0, Fill::Solid(0xC0FF_FFFF));
    cases.push(("bars that touch", dl, 1));
    // a blend mode after a backdrop, away from it, and shapes after both
    let mut dl = DisplayList::new();
    content(&mut dl);
    bar(&mut dl, 0.0, "Top");
    dl.push_layer(Layer { blend: BlendMode::Multiply, ..Layer::new(Rect::new(40.0, 200.0, 200.0, 120.0)) });
    dl.rect(Rect::new(40.0, 200.0, 200.0, 120.0), 30.0, Fill::Solid(0xFFFF_C040));
    dl.pop_layer();
    dl.rect(Rect::new(10.0, 340.0, 280.0, 40.0), 8.0, Fill::Solid(0x80FF_FFFF));
    cases.push(("a backdrop and a blend mode", dl, 2));
    for (name, dl, fewer) in &cases {
        for scale in [1.0f32, 2.0] {
            let (pw, ph) = ((w * scale) as u32, (h * scale) as u32);
            gpu.set_merge_passes(false);
            let apart = gpu.render_to_surface(dl, &fonts, pw, ph, scale, CLEAR).unwrap();
            let passes = gpu.render_stats().render_passes;
            gpu.set_merge_passes(true);
            let merged = gpu.render_to_surface(dl, &fonts, pw, ph, scale, CLEAR).unwrap();
            assert_eq!(gpu.render_stats().render_passes + fewer, passes, "{name} at {scale}");
            let differ = (0..ph).flat_map(|y| (0..pw).map(move |x| (x, y))).filter(|&(x, y)| apart.pixel(x, y) != merged.pixel(x, y)).count();
            assert_eq!(differ, 0, "{name} at {scale}: pixels differ between merged passes and a pass for each");
        }
    }
}

/// A face as a web app draws it: each eye is a clip path around the
/// pupil, and a white of the eye under a luminance mask with a hole for
/// the pupil. Small layers in layers (see `sheets_are_the_same_picture`).
fn face() -> rf_render::svg::Picture {
    let eye = |n: u32, x: f32| {
        format!(
            r##"<clipPath id="a{n}"><circle cx="{x}" cy="40" r="16"/></clipPath>
            <mask id="m{n}" maskUnits="userSpaceOnUse" x="-10" y="-10" width="120" height="120"><rect x="-10" y="-10" width="120" height="120" fill="#fff"/><circle cx="{p}" cy="43" r="7" fill="#000"/><rect x="{q}" y="30" width="6" height="5" fill="#000"/></mask>
            <g clip-path="url(#a{n})"><circle cx="{p}" cy="43" r="7" fill="#124"/><rect x="{q}" y="30" width="6" height="5" fill="#124"/></g>
            <g clip-path="url(#a{n})" mask="url(#m{n})"><ellipse cx="{x}" cy="40" rx="16" ry="13" fill="#fff"/></g>"##,
            p = x + 3.0,
            q = x - 9.0
        )
    };
    let src = format!(r##"<svg viewBox="0 0 100 100"><path d="M5 5H95V60L45 95V70H5Z" fill="#e8a020"/>{}{}</svg>"##, eye(0, 32.0), eye(1, 68.0));
    rf_render::svg::Picture::parse(&src).unwrap()
}

/// Small layers that are not kept share sheets (`rf-render/src/gpu/
/// layers.rs`, "Sheets"): one pass for all layers of one depth. The
/// picture is the same to the bit as with a texture and a pass for each
/// layer, and the frame has far fewer passes.
#[test]
fn sheets_are_the_same_picture() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let (w, h) = (360.0f32, 300.0f32);
    let picture = face();
    let env = rf_render::svg::DrawEnv::plain(0xFF20_2020, 1.0);
    // (the list, the fewest passes that sheets must save at every scale)
    let mut cases: Vec<(&str, DisplayList, usize)> = Vec::new();

    // a page of faces, each at another place inside the pixel and of another size
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, w, h), 0.0, Fill::Solid(0xFF2A_3038));
    for i in 0..30 {
        let (x, y) = ((i % 6) as f32 * 58.3 + 4.2, (i / 6) as f32 * 57.7 + 3.4);
        picture.draw(&mut dl, Rect::new(x, y, 40.0 + (i % 5) as f32 * 3.5, 40.0 + (i % 5) as f32 * 3.5), &env);
    }
    cases.push(("faces", dl, 100));

    // small layers of every kind: opacity over shapes that overlap, a
    // colour matrix, text, a mask, layers in layers, a layer under a clip
    let mut dl = DisplayList::new();
    stripes(&mut dl, Rect::new(0.0, 0.0, w, h));
    for i in 0..12 {
        let (x, y) = ((i % 4) as f32 * 88.0 + 6.5, (i / 4) as f32 * 96.0 + 5.25);
        let r = Rect::new(x, y, 76.0, 84.0);
        layer(&mut dl, r, |l| l.opacity = 0.55 + 0.03 * i as f32, |dl| {
            dl.rect(Rect::new(x, y, 50.0, 60.0), 9.0, Fill::Solid(0xFFCC_3311));
            dl.rect(Rect::new(x + 24.0, y + 20.0, 50.0, 60.0), 9.0, Fill::Solid(0xFF11_44CC));
            dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "Sheet", x + 6.0, y + 44.0, 15.0));
            let inner = Rect::new(x + 10.0, y + 8.0, 56.0, 30.0);
            let mut mask = DisplayList::new();
            mask.rect(inner, 15.0, Fill::VerticalGradient(0xFFFF_FFFF, 0x20FF_FFFF));
            layer(dl, inner, |l| (l.mask, l.filter) = (Some(Arc::new(mask)), Some(filter([FilterOp::Color(ColorMatrix::saturate(0.2))]))), |dl| {
                stripes(dl, inner);
                layer(dl, Rect::new(x + 20.0, y + 12.0, 30.0, 20.0), |l| l.opacity = 0.5, |dl| {
                    dl.rect(Rect::new(x + 20.0, y + 12.0, 20.0, 14.0), 0.0, Fill::Solid(0xFFFF_FFFF));
                    dl.rect(Rect::new(x + 30.0, y + 18.0, 20.0, 14.0), 3.0, Fill::Solid(0xFF00_FF00));
                });
            });
        });
    }
    dl.push_clip(Rect::new(40.0, 250.0, 200.0, 30.0), 12.0);
    layer(&mut dl, Rect::new(20.0, 240.0, 240.0, 50.0), |l| l.opacity = 0.7, |dl| {
        dl.rect(Rect::new(20.0, 240.0, 240.0, 50.0), 0.0, Fill::VerticalGradient(0xFFF0_D020, 0xFF30_50E0));
        dl.rect(Rect::new(60.0, 245.0, 100.0, 40.0), 10.0, Fill::Solid(0xC010_1010));
    });
    dl.pop_clip();
    cases.push(("kinds of small layers", dl, 30));

    // inside transforms (one that stays, one that animates), around a
    // backdrop of the page, and with a blend mode and a backdrop inside a
    // small layer: these read what their pass drew so far
    let mut dl = DisplayList::new();
    stripes(&mut dl, Rect::new(0.0, 0.0, w, h));
    for (i, animating) in [false, true].into_iter().enumerate() {
        dl.push_transform(around(90.0 + 180.0 * i as f32, 70.0, 17.0 + 9.0 * i as f32, 1.2), animating);
        picture.draw(&mut dl, Rect::new(50.0 + 180.0 * i as f32, 30.0, 80.0, 80.0), &env);
        dl.pop_transform();
    }
    picture.draw(&mut dl, Rect::new(10.3, 150.6, 70.0, 70.0), &env);
    dl.backdrop(Rect::new(0.0, 140.0, w, 50.0), Radii::ZERO, filter([FilterOp::Blur(4.0)]), None);
    dl.rect(Rect::new(0.0, 140.0, w, 50.0), 0.0, Fill::Solid(0x4020_2830));
    picture.draw(&mut dl, Rect::new(100.7, 160.2, 70.0, 70.0), &env);
    let r = Rect::new(200.0, 200.0, 120.0, 80.0);
    layer(&mut dl, r, |l| l.opacity = 0.9, |dl| {
        stripes(dl, r);
        layer(dl, Rect::new(210.0, 210.0, 40.0, 30.0), |l| l.opacity = 0.5, |dl| dl.rect(Rect::new(210.0, 210.0, 40.0, 30.0), 8.0, Fill::Solid(0xFFFF_FFFF)));
        layer(dl, Rect::new(230.0, 220.0, 70.0, 50.0), |l| l.blend = BlendMode::Multiply, |dl| dl.rect(Rect::new(230.0, 220.0, 70.0, 50.0), 12.0, Fill::Solid(0xFFFF_C040)));
        dl.backdrop(Rect::new(205.0, 250.0, 100.0, 24.0), Radii::uniform(6.0), filter([FilterOp::Blur(3.0)]), None);
        layer(dl, Rect::new(260.0, 205.0, 50.0, 30.0), |l| l.opacity = 0.6, |dl| dl.rect(Rect::new(260.0, 205.0, 50.0, 30.0), 0.0, Fill::Solid(0xFF10_1010)));
    });
    cases.push(("transforms, backdrops and blend modes", dl, 20));

    // more layers than one sheet holds
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, w, h), 0.0, Fill::Solid(0xFF18_2030));
    for i in 0..48 {
        let (x, y) = ((i % 8) as f32 * 14.0 + 2.5, (i / 8) as f32 * 12.0 + 1.5);
        let r = Rect::new(x, y, 240.0, 220.0);
        layer(&mut dl, r, |l| l.opacity = 0.2, |dl| {
            dl.rect(Rect::new(x, y, 200.0, 160.0), 30.0, Fill::Solid(0xFF00_0000 | (i * 0x0B_2545 + 0x40_80C0) & 0xFF_FFFF));
            dl.rect(Rect::new(x + 40.0, y + 60.0, 200.0, 160.0), 30.0, Fill::Solid(0xFFFF_FFFF));
        });
    }
    cases.push(("many layers", dl, 40));

    for (name, dl, fewer) in &cases {
        for scale in [1.0f32, 2.0, 3.0] {
            // (the last case at a scale where its layers are too large for a sheet: nothing changes)
            let small = *name != "many layers" || scale < 3.0;
            let (pw, ph) = ((w * scale) as u32, (h * scale) as u32);
            gpu.set_layer_sheets(false);
            let apart = gpu.render_to_surface(dl, &fonts, pw, ph, scale, CLEAR).unwrap();
            let passes = gpu.render_stats().render_passes;
            gpu.set_layer_sheets(true);
            let sheets = gpu.render_to_surface(dl, &fonts, pw, ph, scale, CLEAR).unwrap();
            let now = gpu.render_stats().render_passes;
            if small {
                assert!(now + fewer <= passes, "{name} at {scale}: {passes} passes with a pass for each layer, {now} with sheets");
            } else {
                assert_eq!(now, passes, "{name} at {scale}");
            }
            let differ = (0..ph).flat_map(|y| (0..pw).map(move |x| (x, y))).filter(|&(x, y)| apart.pixel(x, y) != sheets.pixel(x, y)).count();
            assert_eq!(differ, 0, "{name} at {scale}: pixels differ between sheets and a texture for each layer ({passes} and {now} passes)");
        }
    }
    // the first case against fatmap too
    compare(&mut gpu, "fx-sheets-faces", &cases[0].1, &fonts, w as u32 * 2, h as u32 * 2, 2.0, Limits { exact: 4, edge_fraction: 0.06, worst: 96 });
}

/// Of a layer much larger than the target, inside a transform, only the
/// part that can show is drawn (`rf-render/src/gpu/layers.rs`, "Parts of
/// large layers"). The picture is the same to the bit as with the whole
/// layer drawn, and the texture is far smaller.
#[test]
fn a_part_of_a_large_layer_is_the_same_picture() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let (w, h) = (300.0f32, 240.0f32);
    // a layer of 1500 x 1300 logical pixels around the target
    let bounds = Rect::new(-620.3, -510.6, 1500.0, 1300.0);
    let content = |dl: &mut DisplayList| {
        dl.rect(bounds, 90.0, Fill::VerticalGradient(0xFF30_50E0, 0xFFE0_3020));
        for i in 0..40 {
            let (x, y) = (bounds.x + (i % 8) as f32 * 190.0 + 11.5, bounds.y + (i / 8) as f32 * 260.0 + 7.25);
            dl.rect(Rect::new(x, y, 150.0, 200.0), 24.0, Fill::Solid(0xFF00_0000 | (i * 0x0B_2545 + 0x40_80C0) & 0xFF_FFFF));
            dl.path(star(x + 75.0, y + 100.0, 60.0), IDENTITY, Some((Paint::Solid(0xD0FF_FFFF), FillRule::NonZero)), None);
            dl.glyphs(0xFF10_1010, text(&fonts, font, "Part of it", x + 12.0, y + 180.0, 22.0));
            // a small layer inside (a part of a sheet)
            layer(dl, Rect::new(x + 20.0, y + 20.0, 60.0, 40.0), |l| l.opacity = 0.5, |dl| {
                dl.rect(Rect::new(x + 20.0, y + 20.0, 40.0, 30.0), 6.0, Fill::Solid(0xFFFF_FFFF));
                dl.rect(Rect::new(x + 40.0, y + 30.0, 40.0, 30.0), 6.0, Fill::Solid(0xFF10_1010));
            });
        }
    };
    let mut mask = DisplayList::new();
    mask.rect(Rect::new(bounds.x + 100.0, bounds.y + 100.0, 1300.0, 1100.0), 300.0, Fill::VerticalGradient(0xFFFF_FFFF, 0x60FF_FFFF));
    let mask = Arc::new(mask);
    let mut cases: Vec<(String, DisplayList)> = Vec::new();
    for (name, animating, degrees, zoom) in [("turns", true, 23.0, 1.0), ("turned for good", false, -41.0, 1.3), ("larger", true, 0.0, 2.5), ("smaller", false, 8.0, 0.45)] {
        for (kind, opacity, masked, matrix) in [("opacity", 0.8, false, false), ("mask", 1.0, true, false), ("colours", 0.9, true, true)] {
            let mut dl = DisplayList::new();
            dl.rect(Rect::new(0.0, 0.0, w, h), 0.0, Fill::Solid(0xFF20_2428));
            dl.push_transform(around(w * 0.5, h * 0.5, degrees, zoom), animating);
            layer(
                &mut dl,
                bounds,
                |l| {
                    l.opacity = opacity;
                    l.mask = masked.then(|| mask.clone());
                    l.filter = matrix.then(|| filter([FilterOp::Color(ColorMatrix::saturate(0.3))]));
                },
                content,
            );
            dl.pop_transform();
            cases.push((format!("{name}, {kind}"), dl));
        }
    }
    for (name, dl) in &cases {
        for scale in [1.0f32, 2.0] {
            let (pw, ph) = ((w * scale) as u32, (h * scale) as u32);
            gpu.set_layer_parts(false);
            let whole = gpu.render_to_surface(dl, &fonts, pw, ph, scale, CLEAR).unwrap();
            gpu.set_layer_parts(true);
            let part = gpu.render_to_surface(dl, &fonts, pw, ph, scale, CLEAR).unwrap();
            let differ = (0..ph).flat_map(|y| (0..pw).map(move |x| (x, y))).filter(|&(x, y)| whole.pixel(x, y) != part.pixel(x, y)).count();
            assert_eq!(differ, 0, "{name} at {scale}: pixels differ between the part of the layer and the whole layer");
        }
    }
    // and against fatmap: a filtered picture, as in `layers_inside_transforms_match`;
    // the thin strokes of the text and the tips of the stars differ more
    compare(&mut gpu, "fx-layer-part", &cases[0].1, &fonts, w as u32 * 2, h as u32 * 2, 2.0, Limits { exact: 6, edge_fraction: 0.08, worst: 150 });
}

// ---- the glass material (`Cmd::Glass`, rf_render::glass) ----------------------

fn shape(x: f32, y: f32, w: f32, h: f32, radius: f32) -> rf_render::GlassShape {
    rf_render::GlassShape { rect: Rect::new(x, y, w, h), radii: [radius; 4] }
}

/// A scene with every kind of glass over stripes and text. `gap`: how far
/// the two round buttons of the group are apart. `light`: where the light
/// comes from, in degrees.
fn glass_scene(fonts: &FontCollection, font: FontId, gap: f32, light: f32, key: Option<u64>) -> DisplayList {
    use rf_render::{Glass, GlassProfile};
    let mut dl = DisplayList::new();
    stripes(&mut dl, Rect::new(0.0, 0.0, 380.0, 240.0));
    dl.glyphs(0xFF00_0000, text(fonts, font, "Behind the glass, behind the glass", 10.0, 70.0, 22.0));
    dl.glyphs(0xFFFF_FFFF, text(fonts, font, "Behind the glass, behind the glass", 10.0, 190.0, 22.0));
    let frost = filter([FilterOp::Blur(6.0), FilterOp::Color(ColorMatrix::saturate(1.6))]);
    // a bar: blurred, tinted light, lit
    // (and a touch glows in it, near its left end)
    let touch = rf_render::GlassGlow { at: [60.0, 40.0], radius: 120.0, strength: 1.0 };
    dl.glass(Glass { shapes: vec![shape(20.0, 20.0, 200.0, 56.0, 28.0)], filter: frost.clone(), tint: 0x30FF_FFFF, adapt: 0.5, light, cache: key, glow: Some(touch), ..Glass::default() });
    // two round buttons and a pill that flow together: no blur, so the
    // refraction and the dispersion show what is behind, bent
    let group = vec![shape(40.0, 110.0, 60.0, 60.0, 30.0), shape(100.0 + gap, 110.0, 60.0, 60.0, 30.0), shape(60.0, 176.0, 120.0, 36.0, 18.0)];
    dl.glass(Glass { shapes: group, merge: 28.0, refraction: 0.8, edge: Some(16.0), profile: GlassProfile::Circle, dispersion: 0.3, light, elevation: 30.0, cache: key.map(|k| k + 1), ..Glass::default() });
    // corners that differ, edges inside pixels, a dark tint, a lip
    let odd = rf_render::GlassShape { rect: Rect::new(240.4, 30.7, 110.2, 80.5), radii: [0.0, 12.0, 40.0, 6.0] };
    // (and only partly there)
    dl.glass(Glass { shapes: vec![odd], filter: filter([FilterOp::Blur(3.0)]), tint: 0x5010_1418, adapt: 0.4, highlight: 1.0, shade: 0.5, light, profile: GlassProfile::Lip, thickness: Some(10.0), presence: 0.6, ..Glass::default() });
    // turned and larger, with a filter that is only a colour matrix
    dl.push_transform(around(300.0, 170.0, 20.0, 1.2), false);
    // (a glow that reaches from one shape into the other)
    let touch = rf_render::GlassGlow { at: [280.0, 180.0], radius: 50.0, strength: 0.8 };
    dl.glass(Glass { shapes: vec![shape(250.0, 140.0, 100.0, 50.0, 14.0), shape(262.0, 196.0, 40.0, 24.0, 12.0)], merge: 12.0, filter: filter([FilterOp::Color(ColorMatrix::saturate(2.0))]), light, glow: Some(touch), ..Glass::default() });
    dl.pop_transform();
    // partly outside the target, and cut by a round clip
    dl.glass(Glass { shapes: vec![shape(-30.0, 210.0, 120.0, 80.0, 20.0)], filter: frost.clone(), light, profile: GlassProfile::Concave, elevation: 70.0, ..Glass::default() });
    dl.push_clip(Rect::new(200.0, 215.0, 70.0, 40.0), 12.0);
    dl.glass(Glass { shapes: vec![shape(180.0, 205.0, 160.0, 70.0, 30.0)], filter: frost, refraction: 1.0, light, presence: 0.3, ..Glass::default() });
    dl.pop_clip();
    dl
}

/// The GPU's glass against the CPU's (`rf_render::glass::render`): the
/// same steps for each pixel, so the channels are within 3 of 255. Up to
/// 0.2% of the pixels (hard edges of the stripes and the text seen
/// through the bent rim, where the two read a filtered texel a little
/// apart) may differ more, none by more than 16. (Measured on Vulkan:
/// none differ by more than 3, the worst by 3. The colour of the light
/// once came from the backdrop divided by its alpha: over a nearly
/// transparent backdrop the two rounded it apart, by up to 37.)
const GLASS: Limits = Limits { exact: 3, edge_fraction: 0.002, worst: 16 };

#[test]
fn glass_matches() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let dl = glass_scene(&fonts, font, 8.0, -45.0, None);
    compare(&mut gpu, "fx-glass", &dl, &fonts, 400, 260, 1.0, GLASS);
    assert_eq!(gpu.stats().build.glass, 6, "one instance for each glass, also the group of three shapes");
    compare(&mut gpu, "fx-glass-1.5", &dl, &fonts, 600, 390, 1.5, GLASS);
    // the group flows together and parts; the light turns
    for (name, gap, light) in [("fx-glass-touch", 0.0, 120.0), ("fx-glass-apart", 40.0, 200.0)] {
        compare(&mut gpu, name, &glass_scene(&fonts, font, gap, light, None), &fonts, 400, 260, 1.0, GLASS);
    }
    // on a target that is not opaque the glass replaces what was there
    let (_, got) = compare_on(&mut gpu, "fx-glass-clear", &dl, &fonts, 400, 260, 1.0, 0x0000_0000, GLASS);
    assert_eq!(got.pixel(390, 250), 0, "outside the stripes nothing is drawn");
}

/// The edge of a glass is as smooth as the edge of a plain rounded box of
/// the same shape, on the CPU and on the GPU, at the scales of desktops.
/// A white glass (a full white tint, no lights, no shade) covers each
/// pixel as much as the box does. A lit glass over a plain grey has no
/// stairs on its edge: an edge pixel is near the edge pixels next to it
/// that the shape covers as much (within a tenth). (The steep rim of the
/// squircle in the outermost pixel once made it bright or dark by where
/// the pixel's center fell: steps of 130 of 255. See also
/// `glass_edges_at_1x_are_as_smooth_as_a_supersampled_picture`.)
#[test]
fn glass_edges_are_as_smooth_as_a_rounded_box() {
    use rf_render::{FatmapRenderer, Glass, Surface};
    let mut gpu = renderer();
    // a segmented control, a switch, a round button: off the pixel grid
    let shapes = [shape(10.3, 8.6, 118.2, 24.0, 12.0), shape(12.7, 50.2, 42.0, 22.0, 11.0), shape(150.45, 10.15, 60.0, 60.0, 30.0)];
    const GREY: u32 = 0x80;
    let (w, h) = (220.0, 80.0);
    let scene = |box_only: bool, white: bool| {
        let mut dl = DisplayList::new();
        let back = if box_only || white { 0xFF00_0000 } else { 0xFF00_0000 | (GREY * 0x01_0101) };
        dl.rect(Rect::new(0.0, 0.0, w, h), 0.0, Fill::Solid(back));
        for s in shapes {
            if box_only {
                dl.rect(s.rect, s.radii[0], Fill::Solid(0xFFFF_FFFF));
            } else if white {
                dl.glass(Glass { shapes: vec![s], tint: 0xFFFF_FFFF, highlight: 0.0, shade: 0.0, ..Glass::default() });
            } else {
                // stronger lights than the default: stairs show more
                dl.glass(Glass { shapes: vec![s], highlight: 1.0, shade: 0.5, ..Glass::default() });
            }
        }
        dl
    };
    let none = FontCollection::new();
    for scale in [1.0f32, 1.5, 2.0] {
        let size = ((w * scale) as u32, (h * scale) as u32);
        let mut draw = |dl: &DisplayList, on_gpu: bool| -> Option<Surface> {
            if on_gpu {
                Some(gpu.as_mut()?.render_to_surface(dl, &none, size.0, size.1, scale, CLEAR).expect("the GPU renders"))
            } else {
                let mut s = Surface::new(size.0, size.1);
                FatmapRenderer::new(0).render(dl, &none, &mut s, scale, CLEAR);
                Some(s)
            }
        };
        for on_gpu in [false, true] {
            let what = format!("{} at {scale}", if on_gpu { "the GPU" } else { "the CPU" });
            let (Some(cover), Some(white), Some(lit)) = (draw(&scene(true, false), on_gpu), draw(&scene(false, true), on_gpu), draw(&scene(false, false), on_gpu)) else { continue };
            let channel = |s: &Surface, x: u32, y: u32, c: u32| ((s.pixel(x, y) >> (c * 8)) & 0xFF) as f32;
            // the coverage of the white glass is the box's
            let mut worst = (0.0f32, 0, 0);
            for y in 0..size.1 {
                for x in 0..size.0 {
                    let d = (channel(&white, x, y, 1) - channel(&cover, x, y, 1)).abs();
                    if d > worst.0 {
                        worst = (d, x, y);
                    }
                }
            }
            // (the glass takes the part of a pixel inside the tangent of the
            // edge; a rounded box of fatmap counts samples: on a curve the
            // two differ by up to a tenth of a pixel)
            eprintln!("{what}: the white glass and the box differ by {} at most", worst.0);
            assert!(worst.0 <= 32.0, "{what}: the white glass covers ({}, {}) {} of 255 more or less than the box", worst.1, worst.2, worst.0);
            // the lit glass: each edge pixel next to its neighbours on the
            // edge that the shape covers as much (the coverage is the white
            // glass's: the lit one has the same; the bloom of the rim out of
            // the shape lightens the grey of both alike)
            let edge = |x: u32, y: u32| {
                let c = channel(&white, x, y, 1) / 255.0;
                (0.05..0.97).contains(&c).then(|| ([0, 1, 2].map(|i| channel(&lit, x, y, i)), c))
            };
            let mut worst = (0.0f32, 0, 0);
            let mut pixels = 0;
            for y in 1..size.1 - 1 {
                for x in 1..size.0 - 1 {
                    let Some((v, c)) = edge(x, y) else { continue };
                    pixels += 1;
                    for (dx, dy) in [(1i32, 0i32), (0, 1), (1, 1), (1, -1)] {
                        let Some((u, cu)) = edge((x as i32 + dx) as u32, (y as i32 + dy) as u32) else { continue };
                        if (c - cu).abs() > 0.1 {
                            continue;
                        }
                        // (less what the coverage that differs explains)
                        let d = (0..3).map(|i| (v[i] - u[i]).abs()).fold(0.0, f32::max) - 255.0 * (c - cu).abs();
                        if d > worst.0 {
                            worst = (d, x, y);
                        }
                    }
                }
            }
            eprintln!("{what}: {pixels} edge pixels, the largest step between two of them {} at ({}, {})", worst.0, worst.1, worst.2);
            assert!(pixels > 100, "{what}: only {pixels} edge pixels");
            assert!(worst.0 <= 12.0, "{what}: the edge of the glass has a step of {} of 255 at ({}, {})", worst.0, worst.1, worst.2);
        }
    }
}

#[test]
fn a_frame_of_kept_glass_is_one_step() {
    let Some(mut gpu) = renderer() else { return };
    let none = FontCollection::new();
    let scene = |light: f32, elevation: f32, under: u32, glow: f32, presence: f32| {
        let mut dl = DisplayList::new();
        stripes(&mut dl, Rect::new(0.0, 0.0, 380.0, 240.0));
        dl.rect(Rect::new(60.0, 60.0, 40.0, 40.0), 0.0, Fill::Solid(under));
        let glow = (glow > 0.0).then_some(rf_render::GlassGlow { at: [200.0, 80.0], radius: 40.0 + glow * 100.0, strength: glow });
        dl.glass(rf_render::Glass { shapes: vec![shape(30.0, 30.0, 200.0, 100.0, 30.0), shape(240.0, 40.0, 80.0, 80.0, 40.0)], merge: 30.0, filter: filter([FilterOp::Blur(8.0)]), light, elevation, cache: Some(9), glow, presence, ..Default::default() });
        dl
    };
    let mut glowing = |light: f32, elevation: f32, under: u32, glow: f32, presence: f32| {
        compare(&mut gpu, "fx-glass-step", &scene(light, elevation, under, glow, presence), &none, 400, 260, 1.0, GLASS);
        (gpu.stats().build.steps, gpu.stats().build.effect_passes)
    };
    let mut steps = |light: f32, elevation: f32, under: u32| glowing(light, elevation, under, 0.0, 1.0);
    let first = steps(-45.0, 45.0, 0xFFFF_FFFF);
    assert!(first.0 > 1 && first.1 >= 2, "{first:?}");
    // nothing changed, and only the light changed (around, and up): the
    // kept backdrop, no cut of the pass, no copy, no blur
    for (light, elevation) in [(-45.0, 45.0), (60.0, 45.0), (200.0, 45.0), (200.0, 15.0), (200.0, 80.0)] {
        assert_eq!(steps(light, elevation, 0xFFFF_FFFF), (1, 0), "light {light} {elevation}");
    }
    // something under the glass changed: filtered again, once
    assert!(steps(200.0, 45.0, 0xFF00_0000).0 > 1);
    assert_eq!(steps(200.0, 45.0, 0xFF00_0000), (1, 0));
    // a glow that grows and fades: the kept backdrop in every frame
    for glow in [0.2, 0.6, 1.0, 0.5, 0.0] {
        assert_eq!(glowing(200.0, 45.0, 0xFF00_0000, glow, 1.0), (1, 0), "glow {glow}");
    }
    // a glass that comes and goes: the plain and the kept filtered copy
    // mixed, never filtered again
    for presence in [0.1, 0.4, 0.8, 1.0, 0.5, 0.05] {
        assert_eq!(glowing(200.0, 45.0, 0xFF00_0000, 0.0, presence), (1, 0), "presence {presence}");
    }
}

/// Prints what a frame with a glass costs next to the same frame with a
/// plain blurred backdrop: filtered in every frame, kept, kept while the
/// light turns in every frame, and a group of eight shapes.
#[test]
fn what_a_glass_costs() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let median = |mut v: Vec<u128>| {
        v.sort_unstable();
        v[v.len() / 2]
    };
    let frost = filter([FilterOp::Blur(12.0), FilterOp::Color(ColorMatrix::saturate(1.8))]);
    for (width, height, scale) in [(1600u32, 1000u32, 1.0f32), (3200, 2000, 2.0)] {
        // an app window: a background, rows of text, and a glass panel over a third of it
        let scene = |kind: &str, key: Option<u64>, frame: usize| {
            let mut dl = DisplayList::new();
            dl.rect(Rect::new(0.0, 0.0, 1600.0, 1000.0), 0.0, Fill::VerticalGradient(0xFF20_2838, 0xFF38_2030));
            stripes(&mut dl, Rect::new(100.0, 100.0, 1400.0, 800.0));
            for row in 0..40 {
                dl.glyphs(0xFFE8_E8E8, text(&fonts, font, "Rows of text behind and beside the glass panel, forty of them", 120.0, 60.0 + row as f32 * 22.0, 14.0));
            }
            let panel = Rect::new(400.0, 200.0, 800.0, 600.0);
            let glass = rf_render::Glass { filter: frost.clone(), tint: 0x30FF_FFFF, adapt: 0.5, cache: key, ..Default::default() };
            match kind {
                "backdrop" => dl.backdrop(panel, Radii::uniform(16.0), frost.clone(), key),
                "glass" => dl.glass(rf_render::Glass { shapes: vec![shape(400.0, 200.0, 800.0, 600.0, 16.0)], ..glass }),
                "light" => dl.glass(rf_render::Glass { shapes: vec![shape(400.0, 200.0, 800.0, 600.0, 16.0)], light: frame as f32 * 3.0, ..glass }),
                // eight pills that flow together, in the same box
                _ => dl.glass(rf_render::Glass { shapes: (0..8).map(|i| shape(400.0 + (i % 4) as f32 * 204.0, 200.0 + (i / 4) as f32 * 310.0, 190.0, 290.0, 60.0)).collect(), merge: 20.0, ..glass }),
            }
            dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "On the glass", 440.0, 260.0, 24.0));
            dl
        };
        let mut time = |kind: &str, key: Option<u64>| {
            let (mut build, mut gpu_time, mut whole, mut steps) = (Vec::new(), Vec::new(), Vec::new(), 0);
            for i in 0..60 {
                let list = scene(kind, key, i);
                let t0 = rf_util::time::Instant::now();
                gpu.draw_offscreen(&list, &fonts, width, height, scale, CLEAR, false).unwrap();
                let s = gpu.stats();
                // the first frames make textures and pipelines
                if i >= 10 {
                    whole.push(t0.elapsed().as_micros());
                    build.push(s.build.micros);
                    gpu_time.push(s.gpu_micros);
                    steps = s.build.steps;
                }
            }
            (steps, median(build), median(gpu_time), median(whole))
        };
        eprintln!("glass 800x600 of {width}x{height} (scale {scale}), median of 50 frames: steps | CPU batching us | submit + GPU until done us | whole frame us");
        for (name, kind, key) in [
            ("backdrop-filter, filtered in every frame", "backdrop", None),
            ("backdrop-filter, kept", "backdrop", Some(1)),
            ("glass, filtered in every frame", "glass", None),
            ("glass, kept", "glass", Some(2)),
            ("glass, kept, the light turns in every frame", "light", Some(3)),
            ("glass group of 8 shapes, filtered in every frame", "group", None),
            ("glass group of 8 shapes, kept", "group", Some(4)),
        ] {
            let t = time(kind, key);
            eprintln!("  {name:50} {:>2} | {:>5} | {:>6} | {:>6}", t.0, t.1, t.2, t.3);
            // a kept glass adds no step, also while its light turns
            assert_eq!(t.0 == 1, key.is_some(), "{name}: {} steps", t.0);
        }
    }
}

/// What is behind each glass, in numbers (`Glass::stats`): the GPU
/// measures the filtered backdrop in one small pass and reads one texel
/// per glass back; the numbers are the CPU's (`rf_render::glass::stats`)
/// within the 8 bits they are stored in. A glass over text varies more
/// than one over a plain white page. A frame whose backdrops did not
/// change measures nothing.
#[test]
fn the_gpu_measures_the_backdrop_of_glass_as_the_cpu_does() {
    use rf_render::{FatmapRenderer, Glass, GlassStats};
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let frost = filter([FilterOp::Blur(4.0), FilterOp::Color(ColorMatrix::saturate(1.4))]);
    let scene = || {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 200.0, 200.0), 0.0, Fill::Solid(0xFFFF_FFFF));
        dl.rect(Rect::new(200.0, 0.0, 200.0, 200.0), 0.0, Fill::Solid(0xFF00_0000));
        for line in 0..4 {
            dl.glyphs(0xFF00_0000, text(&fonts, font, "Text behind the glass", 10.0, 120.0 + line as f32 * 18.0, 16.0));
        }
        let glass = |x: f32, y: f32, key: u64| Glass { shapes: vec![shape(x, y, 120.0, 40.0, 20.0)], filter: frost.clone(), cache: Some(key), stats: true, ..Glass::default() };
        dl.glass(glass(20.0, 20.0, 1)); // plain white
        dl.glass(glass(240.0, 20.0, 2)); // plain black
        dl.glass(glass(20.0, 112.0, 3)); // text
        // not asked for: not measured
        dl.glass(Glass { stats: false, ..glass(240.0, 112.0, 4) });
        dl
    };
    let dl = scene();
    let mut cpu = FatmapRenderer::new(0);
    let mut want = rf_render::Surface::new(400, 200);
    cpu.render(&dl, &fonts, &mut want, 1.0, CLEAR);
    let mut want: Vec<GlassStats> = cpu.take_glass_stats();
    let _ = gpu.render_to_surface(&dl, &fonts, 400, 200, 1.0, CLEAR).expect("the GPU renders");
    let mut got = gpu.take_glass_stats();
    want.sort_by_key(|s| s.key);
    got.sort_by_key(|s| s.key);
    assert_eq!(want.iter().map(|s| s.key).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(got.iter().map(|s| s.key).collect::<Vec<_>>(), vec![1, 2, 3], "{got:?}");
    for (w, g) in want.iter().zip(&got) {
        assert!((w.luminance - g.luminance).abs() <= 1.5 / 255.0 && (w.contrast - g.contrast).abs() <= 1.5 / 255.0, "{w:?} {g:?}");
    }
    assert!(want[0].luminance > 0.95 && want[0].contrast < 0.01, "{:?}", want[0]);
    assert!(want[1].luminance < 0.05, "{:?}", want[1]);
    assert!(want[2].contrast > 0.05 && want[2].contrast > want[0].contrast + 0.04, "{:?}", want[2]);
    // nothing behind changed: the backdrops are kept, nothing is measured
    let _ = gpu.render_to_surface(&scene(), &fonts, 400, 200, 1.0, CLEAR).expect("the GPU renders");
    assert!(gpu.take_glass_stats().is_empty());
    assert!(!gpu.glass_stats_pending());
}

/// The colour next to a large glass spills onto its rim (`Glass::spill`,
/// `rf_render::glass::spill_weight`): the GPU draws it as the CPU does,
/// measures the colour around the glass for its shadow as the CPU does
/// (`rf_render::glass::spill_stats`), and keeps its backdrop: the spill
/// reads the filtered backdrop the glass has, a little larger.
#[test]
fn the_colour_next_to_a_glass_spills_as_on_the_cpu() {
    use rf_render::{FatmapRenderer, Glass, GlassStats};
    let Some(mut gpu) = renderer() else { return };
    let none = FontCollection::new();
    let scene = |red: u32| {
        let mut dl = DisplayList::new();
        stripes(&mut dl, Rect::new(0.0, 0.0, 400.0, 260.0));
        dl.rect(Rect::new(10.0, 30.0, 40.0, 200.0), 0.0, Fill::Solid(red));
        dl.rect(Rect::new(330.0, 40.0, 50.0, 60.0), 0.0, Fill::Solid(0xFF00_60FF));
        // a sidebar (auto: it spills), a strong spill, and a small button
        // next to the blue block (auto: it does not)
        dl.glass(Glass { shapes: vec![shape(60.0, 20.0, 150.0, 220.0, 18.0)], filter: filter([FilterOp::Blur(8.0)]), tint: 0x30FF_FFFF, cache: Some(11), stats: true, ..Glass::default() });
        dl.glass(Glass { shapes: vec![shape(220.0, 110.0, 100.0, 120.0, 24.0)], filter: filter([FilterOp::Blur(4.0), FilterOp::Color(ColorMatrix::saturate(1.5))]), spill: Some(0.8), cache: Some(12), stats: true, ..Glass::default() });
        dl.glass(Glass { shapes: vec![shape(270.0, 40.0, 50.0, 50.0, 25.0)], filter: filter([FilterOp::Blur(4.0)]), cache: Some(13), ..Glass::default() });
        dl
    };
    let dl = scene(0xFFFF_2020);
    compare(&mut gpu, "fx-glass-spill", &dl, &none, 400, 260, 1.0, GLASS);
    compare(&mut gpu, "fx-glass-spill-1.5", &dl, &none, 600, 390, 1.5, GLASS);
    // the numbers for the shadows
    let mut cpu = FatmapRenderer::new(0);
    let mut surface = rf_render::Surface::new(400, 260);
    cpu.render(&dl, &none, &mut surface, 1.0, CLEAR);
    let mut want: Vec<GlassStats> = cpu.take_glass_stats();
    let _ = gpu.take_glass_stats();
    let _ = gpu.render_to_surface(&scene(0xFFFF_2020), &none, 400, 260, 1.0, CLEAR).expect("the GPU renders");
    let mut got: Vec<GlassStats> = gpu.take_glass_stats();
    got.dedup_by_key(|s| s.key);
    want.sort_by_key(|s| s.key);
    got.sort_by_key(|s| s.key);
    assert_eq!(want.iter().map(|s| s.key).collect::<Vec<_>>(), vec![11, 12]);
    assert_eq!(got.iter().map(|s| s.key).collect::<Vec<_>>(), vec![11, 12], "{got:?}");
    for (w, g) in want.iter().zip(&got) {
        // (the colour is stored times its chroma in 8 bits)
        let room = 2.0 / 255.0 / w.spill[3].max(0.05);
        assert!((0..3).all(|i| (w.spill[i] - g.spill[i]).abs() <= room) && (w.spill[3] - g.spill[3]).abs() <= 1.5 / 255.0, "{w:?} {g:?}");
    }
    assert!(want[0].spill[0] > want[0].spill[1] + 0.2 && want[0].spill[0] > want[0].spill[2] + 0.2 && want[0].spill[3] > 0.1, "the red block left of the sidebar (over stripes): {:?}", want[0]);
    // nothing changes: the kept backdrops, one step
    let _ = gpu.render_to_surface(&dl, &none, 400, 260, 1.0, CLEAR).expect("the GPU renders");
    assert_eq!((gpu.stats().build.steps, gpu.stats().build.effect_passes), (1, 0));
    // the red block changes: it is in the part the sidebar reads, so its
    // backdrop is filtered again
    let _ = gpu.render_to_surface(&scene(0xFF20_FF20), &none, 400, 260, 1.0, CLEAR).expect("the GPU renders");
    assert!(gpu.stats().build.steps > 1);
}

/// The glass of a dark skin over dark pages at the scale of a desktop
/// (1, 1.25, 1.5) is as smooth as the same picture drawn 4 times as large
/// and made small again (the mean of each 4 x 4 block: a picture with no
/// aliasing). A round button, a tab bar and a segmented control, with a
/// light rim and its bloom, over black, over near black and over a hard
/// edge of colour (pressed into the rim by the lens), on the CPU and on
/// the GPU. Stairs on a curved edge (a rim line that a pixel gets or not
/// by where its center falls, a hard edge of the backdrop read at one
/// point) differ from the smooth picture by much; a smooth edge differs
/// by little. At 1x the bright rim is on purpose a little wider than in
/// the large picture (`BLOOM_DEVICE`, `LIGHT_FOOTPRINT`: a soft band, not
/// a line of one pixel), which the limits leave room for. (Measured on the
/// CPU and on Vulkan: the worst pixel differs by 46 of 255, where the lens
/// presses the hard orange edge into the rim, the 99th percentile by 12.
/// With one sample per pixel and the thin rim the CPU differed by 65, the
/// 99th percentile by 21.) `RF_GPU_KEEP=1` keeps the pictures in out/gpu.
#[test]
fn glass_edges_at_1x_are_as_smooth_as_a_supersampled_picture() {
    use rf_render::{FatmapRenderer, Glass, GlassProfile, Surface};
    let mut gpu = renderer();
    let (w, h) = (300.0f32, 120.0f32);
    let scene = || {
        let mut dl = DisplayList::new();
        // black, near black, and a hard orange block
        dl.rect(Rect::new(0.0, 0.0, 150.0, h), 0.0, Fill::Solid(0xFF00_0000));
        dl.rect(Rect::new(150.0, 0.0, 150.0, h), 0.0, Fill::Solid(0xFF10_1012));
        dl.rect(Rect::new(40.0, 0.0, 70.0, 40.3), 14.0, Fill::Solid(0xFFE8_7A2C));
        let dark = |shapes, profile| Glass { shapes, profile, tint: 0x401C_1C1E, adapt: 0.5, highlight: 0.7, shade: 0.25, dispersion: 0.12, refraction: 0.85, filter: filter([FilterOp::Blur(0.6), FilterOp::Color(ColorMatrix::saturate(1.9))]), ..Glass::default() };
        // a round button and a tab bar, off the pixel grid
        dl.glass(dark(vec![shape(10.3, 30.6, 44.0, 44.0, 22.0)], GlassProfile::Circle));
        dl.glass(dark(vec![shape(64.7, 28.2, 220.0, 56.0, 28.0)], GlassProfile::Circle));
        // a segmented control: the squircle
        dl.glass(dark(vec![shape(160.4, 92.3, 120.0, 24.0, 12.0)], GlassProfile::Squircle));
        dl
    };
    let none = FontCollection::new();
    let dl = scene();
    let mut worst_all = 0.0f32;
    for scale in [1.0f32, 1.25, 1.5] {
        let size = ((w * scale).round() as u32, (h * scale).round() as u32);
        let big = (size.0 * 4, size.1 * 4);
        for on_gpu in [false, true] {
            let what = format!("{} at {scale}", if on_gpu { "the GPU" } else { "the CPU" });
            let mut draw = |s: f32, (pw, ph): (u32, u32)| -> Option<Surface> {
                if on_gpu {
                    Some(gpu.as_mut()?.render_to_surface(&dl, &none, pw, ph, s, CLEAR).expect("the GPU renders"))
                } else {
                    let mut out = Surface::new(pw, ph);
                    FatmapRenderer::new(0).render(&dl, &none, &mut out, s, CLEAR);
                    Some(out)
                }
            };
            let (Some(small), Some(large)) = (draw(scale, size), draw(scale * 4.0, big)) else { continue };
            let channel = |p: u32, c: u32| ((p >> (c * 8)) & 0xFF) as f32;
            let mut diffs = Vec::new();
            for y in 0..size.1 {
                for x in 0..size.0 {
                    let mut mean = [0.0f32; 4];
                    for j in 0..4 {
                        for i in 0..4 {
                            let p = large.pixel(x * 4 + i, y * 4 + j);
                            for (c, m) in mean.iter_mut().enumerate() {
                                *m += channel(p, c as u32) / 16.0;
                            }
                        }
                    }
                    let p = small.pixel(x, y);
                    diffs.push(((0..4).map(|c| (channel(p, c) - mean[c as usize]).abs()).fold(0.0, f32::max), x, y));
                }
            }
            if rf_util::env::on("RF_GPU_KEEP") {
                let dir = common::out_dir();
                std::fs::create_dir_all(&dir).unwrap();
                let tag = format!("edge-1x-{}-{scale}", if on_gpu { "gpu" } else { "fatmap" });
                small.save(&dir.join(format!("{tag}.png"))).unwrap();
                large.save(&dir.join(format!("{tag}-4x.png"))).unwrap();
            }
            diffs.sort_by(|a, b| b.0.total_cmp(&a.0));
            let (worst, p99) = (diffs[0], diffs[diffs.len() / 100].0);
            eprintln!("{what}: the worst pixel differs by {} at ({}, {}), the 99th percentile by {p99}", worst.0, worst.1, worst.2);
            worst_all = worst_all.max(worst.0);
            assert!(worst.0 <= WORST_1X && p99 <= P99_1X, "{what}: the glass differs from the supersampled picture by {} at ({}, {}), 99th percentile {p99}", worst.0, worst.1, worst.2);
        }
    }
    eprintln!("worst of all: {worst_all}");
}

/// The limits of `glass_edges_at_1x_are_as_smooth_as_a_supersampled_picture`.
const WORST_1X: f32 = 52.0;
const P99_1X: f32 = 15.0;
