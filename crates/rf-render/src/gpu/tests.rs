//! Tests for the frame builder. They need no GPU.

use super::*;
use crate::{FillRule, GlyphInstance, IDENTITY, LineCap, LineJoin, Path, PathVerb, Spread, StrokeStyle};
use rf_text::{Font, FontId};
use std::sync::Arc;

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

fn triangle() -> Arc<Path> {
    Arc::new(Path::new(vec![PathVerb::MoveTo(0.0, 0.0), PathVerb::LineTo(20.0, 0.0), PathVerb::LineTo(10.0, 16.0), PathVerb::Close]))
}

fn stroke(width: f32) -> StrokeStyle {
    StrokeStyle { width, cap: LineCap::Round, join: LineJoin::Round, miter_limit: 4.0, dash: Arc::new([]), dash_offset: 0.0 }
}

fn small() -> Builder {
    Builder::new(BuilderOptions { page_size: 64, atlas_budget: 64 * 64 * 4 })
}

#[test]
fn rects_make_one_batch_in_painters_order() {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(10.0, 20.0, 30.0, 40.0), 4.0, Fill::Solid(0xFF11_2233));
    dl.rect(Rect::new(0.0, 0.0, 5.0, 5.0), 0.0, Fill::VerticalGradient(0xFF00_0001, 0xFF00_0002));
    dl.border(Rect::new(50.0, 50.0, 10.0, 10.0), 100.0, 9.0, 0xFF00_0003);
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 200, 200, 2.0);
    assert_eq!(f.batches, &[Batch { first: 0, count: 3, mask_page: NO_PAGE, color_page: NO_PAGE, transformed: false, lcd: false }]);
    let i = f.instances;
    assert_eq!((i[0].rect, i[0].radius, i[0].color0, i[0].color1), ([20.0, 40.0, 80.0, 120.0], 8.0, 0xFF11_2233, 0xFF11_2233));
    assert_eq!((i[1].color0, i[1].color1, i[1].kind), (0xFF00_0001, 0xFF00_0002, KIND_RECT));
    // radius and width are clamped to half the size like fatmap does, then scaled
    assert_eq!((i[2].radius, i[2].border_width, i[2].border_color, i[2].color0), (10.0, 10.0, 0xFF00_0003, 0));
    assert!(b.atlas().pages().is_empty(), "rects need no atlas");
}

#[test]
fn a_border_joins_the_rect_right_before_it() {
    let r = Rect::new(10.0, 10.0, 50.0, 20.0);
    let mut dl = DisplayList::new();
    dl.rect(r, 3.0, Fill::Solid(0xFF00_00AA));
    dl.border(r, 3.0, 1.0, 0xFF00_00BB);
    dl.border(r, 3.0, 2.0, 0xFF00_00CC); // not right after a rect: its own instance
    dl.rect(r, 3.0, Fill::Solid(0xFF00_00DD));
    dl.border(Rect::new(10.0, 10.0, 50.0, 21.0), 3.0, 1.0, 0xFF00_00EE); // another rect: not joined
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 100, 100, 1.0);
    let got: Vec<_> = f.instances.iter().map(|i| (i.color0, i.border_color, i.border_width)).collect();
    assert_eq!(got, [(0xFF00_00AA, 0xFF00_00BB, 1.0), (0, 0xFF00_00CC, 2.0), (0xFF00_00DD, 0, 0.0), (0, 0xFF00_00EE, 1.0)]);
}

#[test]
fn clips_intersect_and_keep_the_innermost_round_one() {
    let mut dl = DisplayList::new();
    let big = Rect::new(0.0, 0.0, 100.0, 100.0);
    dl.rect(big, 0.0, Fill::Solid(0xFF00_0001)); // clip 0: the viewport
    dl.push_clip(Rect::new(10.0, 10.0, 60.0, 60.0), 8.0);
    dl.rect(big, 0.0, Fill::Solid(0xFF00_0002)); // clip 1
    dl.push_clip(Rect::new(40.0, 0.0, 100.0, 50.0), 0.0);
    dl.rect(big, 0.0, Fill::Solid(0xFF00_0003)); // clip 2
    dl.rect(Rect::new(0.0, 0.0, 30.0, 30.0), 0.0, Fill::Solid(0xFF00_0004)); // outside clip 2: culled
    dl.push_clip(Rect::new(0.0, 80.0, 10.0, 10.0), 0.0);
    dl.rect(big, 0.0, Fill::Solid(0xFF00_0005)); // empty clip: culled
    dl.pop_clip();
    dl.pop_clip();
    dl.rect(big, 0.0, Fill::Solid(0xFF00_0006)); // back in clip 1
    dl.pop_clip();
    dl.pop_clip(); // one pop too many is ignored
    dl.rect(big, 0.0, Fill::Solid(0xFF00_0007)); // clip 0
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 80, 90, 1.0);

    let got: Vec<_> = f.instances.iter().map(|i| (i.color0 & 0xFF, i.clip)).collect();
    assert_eq!(got, [(1, 0), (2, 1), (3, 2), (6, 1), (7, 0)]);
    assert_eq!(f.clips.len(), 4);
    assert_eq!(f.clips[0].bounds, [0.0, 0.0, 80.0, 90.0]);
    assert_eq!((f.clips[1].bounds, f.clips[1].round, f.clips[1].radius), ([10.0, 10.0, 70.0, 70.0], [10.0, 10.0, 70.0, 70.0], 8.0));
    // the inner plain clip cuts the bounds and keeps the outer round corners
    assert_eq!((f.clips[2].bounds, f.clips[2].round, f.clips[2].radius), ([40.0, 10.0, 70.0, 50.0], [10.0, 10.0, 70.0, 70.0], 8.0));
    let e = f.clips[3].bounds;
    assert!(e[2] <= e[0] || e[3] <= e[1], "empty intersection: {e:?}");
}

#[test]
fn glyphs_are_cached_and_snapped() {
    let (fonts, font) = fonts();
    let mut dl = DisplayList::new();
    dl.glyphs(0xFFAA_BBCC, text(&fonts, font, "aab a", 10.0, 30.4, 16.0));
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &fonts, 200, 100, 1.0);
    // the space has no outline: 4 quads
    assert_eq!(f.instances.len(), 4);
    assert_eq!(f.batches, &[Batch { first: 0, count: 4, mask_page: 0, color_page: NO_PAGE, transformed: false, lcd: false }]);
    for i in f.instances {
        assert_eq!((i.kind, i.color0), (KIND_MASK, 0xFFAA_BBCC));
        assert!(i.rect.iter().all(|v| v.fract() == 0.0), "quads sit on whole pixels: {:?}", i.rect);
        assert!(i.rect[3] <= 31.0 && i.rect[3] >= 29.0, "bottom is near the snapped baseline 30: {:?}", i.rect);
    }
    let first = b.stats();
    assert!(first.sprites_drawn >= 2 && first.sprites_drawn <= 4, "a (per subpixel step) and b: {first:?}");
    assert!(b.atlas().pages()[0].dirty().is_some());
    b.uploads_done();

    // the same list again: nothing drawn, nothing to upload
    let again: Vec<Instance> = b.build(&dl, &fonts, 200, 100, 1.0).instances.to_vec();
    assert_eq!(b.stats().sprites_drawn, 0);
    assert!(b.atlas().pages().iter().all(|p| p.dirty().is_none()));

    // moved by whole pixels: the same sprites
    let mut moved = DisplayList::new();
    moved.glyphs(0xFFAA_BBCC, text(&fonts, font, "aab a", 13.0, 40.4, 16.0));
    let f = b.build(&moved, &fonts, 200, 100, 1.0);
    for (m, a) in f.instances.iter().zip(&again) {
        assert_eq!((m.uv, m.rect[0], m.rect[1]), (a.uv, a.rect[0] + 3.0, a.rect[1] + 10.0));
    }
    assert_eq!(b.stats().sprites_drawn, 0);

    // another size: new sprites
    let mut bigger = DisplayList::new();
    bigger.glyphs(0xFFAA_BBCC, text(&fonts, font, "a", 10.0, 30.0, 16.0));
    b.build(&bigger, &fonts, 200, 100, 2.0);
    assert_eq!(b.stats().sprites_drawn, 1);
}

#[test]
fn glyph_pixels_match_fatmap() {
    // both backends take a glyph's pixels from `crate::glyph`: with no
    // contrast (plain coverage) the atlas sprite is what fatmap draws
    let (fonts, font) = fonts();
    let mut dl = DisplayList::new();
    dl.glyphs_with(0xFFFF_FFFF, text(&fonts, font, "g", 5.3, 20.0, 18.0), crate::TextRender { contrast: 0.0, ..Default::default() });
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &fonts, 32, 32, 1.0);
    let i = f.instances[0];
    let page = &b.atlas().pages()[0];

    let mut want = Surface::new(32, 32);
    crate::FatmapRenderer::new(1).render(&dl, &fonts, &mut want, 1.0, 0);
    let (mut ink, mut worst) = (0, 0);
    for y in 0..32u32 {
        for x in 0..32u32 {
            let inside = (x as f32) >= i.rect[0] && (x as f32) < i.rect[2] && (y as f32) >= i.rect[1] && (y as f32) < i.rect[3];
            let got = if inside {
                let (u, v) = (i.uv[0] as u32 + x - i.rect[0] as u32, i.uv[1] as u32 + y - i.rect[1] as u32);
                page.row(v, u, u + 1)[0] as i32
            } else {
                0
            };
            let alpha = (want.pixel(x, y) >> 24) as i32;
            ink += (alpha > 0) as i32;
            worst = worst.max((alpha - got).abs());
        }
    }
    assert!(ink > 30, "fatmap drew the glyph");
    assert!(worst <= 1, "sprite differs from fatmap by {worst}");
}

#[test]
fn solid_paths_use_masks_and_gradients_use_color() {
    let path = triangle();
    let grad = Paint::Linear {
        x1: 0.0,
        y1: 0.0,
        x2: 20.0,
        y2: 0.0,
        stops: Arc::new([(0.0, 0xFFFF_0000), (1.0, 0xFF00_00FF)]),
        spread: Spread::Pad,
        transform: IDENTITY,
    };
    let at = |x: f32| [1.0, 0.0, 0.0, 1.0, x, 5.0];
    let mut dl = DisplayList::new();
    dl.path(path.clone(), at(5.0), Some((Paint::Solid(0xFF00_FF00), FillRule::NonZero)), Some((Paint::Solid(0xFF00_0011), stroke(2.0))));
    dl.path(path.clone(), at(40.0), Some((grad, FillRule::NonZero)), Some((Paint::Solid(0xFF00_0011), stroke(2.0))));
    dl.path(path.clone(), at(75.0), Some((Paint::Solid(0xFFFF_0000), FillRule::NonZero)), None);
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 120, 40, 1.0);
    let got: Vec<_> = f.instances.iter().map(|i| (i.kind, i.color0)).collect();
    assert_eq!(got, [(KIND_MASK, 0xFF00_FF00), (KIND_MASK, 0xFF00_0011), (KIND_COLOR, 0), (KIND_MASK, 0xFFFF_0000)]);
    // the fill mask is shared by the first and the last path; the stroke is wider
    assert_eq!(f.instances[0].uv, f.instances[3].uv);
    assert_eq!(f.instances[0].rect, [5.0, 5.0, 25.0, 21.0]);
    assert!(f.instances[1].rect[0] < 5.0 && f.instances[1].rect[2] > 25.0);
    assert_eq!(f.batches, &[Batch { first: 0, count: 4, mask_page: 0, color_page: 1, transformed: false, lcd: false }]);
    assert_eq!(b.stats().sprites_drawn, 3);
    assert_eq!((b.atlas().pages()[0].format(), b.atlas().pages()[1].format()), (PageFormat::A8, PageFormat::Bgra8));

    // a new scale is a new sprite; the same again is cached
    b.build(&dl, &FontCollection::new(), 240, 80, 2.0);
    assert_eq!(b.stats().sprites_drawn, 3);
    b.build(&dl, &FontCollection::new(), 240, 80, 2.0);
    assert_eq!(b.stats().sprites_drawn, 0);
}

#[test]
fn a_page_change_splits_the_batch() {
    let path = triangle();
    let mut dl = DisplayList::new();
    // 40x32 sprites in 64x64 pages: one per page
    for i in 0..3 {
        dl.rect(Rect::new(0.0, 0.0, 4.0, 4.0), 0.0, Fill::Solid(0xFF00_0000));
        dl.path(path.clone(), [2.0, 0.0, 0.0, 2.0 + i as f32 * 0.01, 0.0, 0.0], Some((Paint::Solid(0xFFFF_FFFF), FillRule::NonZero)), None);
    }
    let mut b = Builder::new(BuilderOptions { page_size: 64, atlas_budget: usize::MAX });
    let f = b.build(&dl, &FontCollection::new(), 100, 100, 1.0);
    assert_eq!(
        f.batches,
        &[
            Batch { first: 0, count: 3, mask_page: 0, color_page: NO_PAGE, transformed: false, lcd: false },
            Batch { first: 3, count: 2, mask_page: 1, color_page: NO_PAGE, transformed: false, lcd: false },
            Batch { first: 5, count: 1, mask_page: 2, color_page: NO_PAGE, transformed: false, lcd: false },
        ]
    );
    assert_eq!(f.batches.iter().map(|b| b.count).sum::<u32>() as usize, f.instances.len());
}

#[test]
fn an_atlas_over_budget_is_dropped_and_drawn_again() {
    let (fonts, font) = fonts();
    let mut b = small(); // budget: one 64x64 color page = four A8 pages
    let frame = |b: &mut Builder, s: &str, size: f32| {
        let mut dl = DisplayList::new();
        dl.glyphs(0xFFFF_FFFF, text(&fonts, font, s, 2.0, 40.0, size));
        b.build(&dl, &fonts, 2000, 64, 1.0);
        b.stats()
    };
    // each frame adds new sprites until the pages pass the budget
    let mut size = 30.0;
    while b.atlas().bytes() <= 64 * 64 * 4 {
        assert_eq!(b.stats().atlas_resets, 0);
        frame(&mut b, "ABCDEFGH", size);
        size += 1.0;
    }
    let pages = b.atlas().pages().len();
    assert!(pages > 4);
    // the next frame starts over and draws only what it needs
    let s = frame(&mut b, "AB", 30.0);
    assert_eq!((s.atlas_resets, s.sprites_drawn, s.instances), (1, 2, 2));
    assert_eq!(b.atlas().pages().len(), 1);
    assert_eq!(b.atlas().pages()[0].dirty().map(|d| (d[0], d[1])), Some((0, 0)), "the new page is uploaded");
    let s = frame(&mut b, "AB", 30.0);
    assert_eq!((s.atlas_resets, s.sprites_drawn), (1, 0));
}

#[test]
fn a_huge_path_is_cut_to_the_clip_and_tiled() {
    let path = triangle();
    let mut dl = DisplayList::new();
    dl.push_clip(Rect::new(10.0, 10.0, 100.0, 50.0), 0.0);
    // 2000 x 1600 device pixels, far larger than a 64 pixel page
    dl.path(path, [100.0, 0.0, 0.0, 100.0, -500.0, -300.0], Some((Paint::Solid(0xFFFF_FFFF), FillRule::NonZero)), None);
    dl.pop_clip();
    let mut b = Builder::new(BuilderOptions { page_size: 64, atlas_budget: usize::MAX });
    let f = b.build(&dl, &FontCollection::new(), 300, 300, 1.0);
    // the clip is 100 x 50: 2 x 1 tiles of at most 64
    let rects: Vec<_> = f.instances.iter().map(|i| i.rect).collect();
    assert_eq!(rects, [[10.0, 10.0, 74.0, 60.0], [74.0, 10.0, 110.0, 60.0]]);
    let pages = b.atlas().pages().len();
    // not cached, but the pages are reused: no growth over frames
    for _ in 0..5 {
        b.build(&dl, &FontCollection::new(), 300, 300, 1.0);
        assert_eq!(b.stats().sprites_drawn, 2);
    }
    assert_eq!(b.atlas().pages().len(), pages);
}

#[test]
fn transforms_make_local_instances_and_a_clip_entry() {
    let (fonts, font) = fonts();
    let turn = [0.0, 1.0, -1.0, 0.0, 100.0, 0.0]; // 90 degrees, then 100 to the right
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, Fill::Solid(0xFF00_0001));
    dl.push_transform(turn, false);
    dl.rect(Rect::new(10.0, 20.0, 30.0, 5.0), 2.0, Fill::Solid(0xFF00_0002));
    dl.glyphs(0xFF00_0003, text(&fonts, font, "a", 10.0, 20.0, 12.0));
    dl.push_clip(Rect::new(10.0, 20.0, 30.0, 40.0), 0.0);
    dl.rect(Rect::new(0.0, 0.0, 100.0, 100.0), 0.0, Fill::Solid(0xFF00_0004));
    dl.pop_clip();
    dl.pop_transform();
    dl.push_transform(turn, true);
    dl.glyphs(0xFF00_0005, text(&fonts, font, "a", 10.0, 20.0, 12.0));
    dl.pop_transform();
    dl.push_transform([0.0; 6], false); // squashed to a point: nothing shows
    dl.rect(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, Fill::Solid(0xFF00_0006));
    dl.pop_transform();
    dl.rect(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, Fill::Solid(0xFF00_0007));

    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &fonts, 200, 200, 2.0);
    let got: Vec<_> = f.instances.iter().map(|i| (i.color0 & 0xFF, i.kind, i.clip)).collect();
    assert_eq!(got, [(1, KIND_RECT, 0), (2, KIND_RECT | KIND_LOCAL, 1), (3, KIND_MASK, 1), (4, KIND_RECT | KIND_LOCAL, 2), (5, KIND_MASK | KIND_LOCAL, 3), (7, KIND_RECT, 0)]);
    // the shape keeps its own numbers (times the scale); the clip entry has the transform
    assert_eq!((f.instances[1].rect, f.instances[1].radius), ([20.0, 40.0, 80.0, 50.0], 4.0));
    let c = f.clips[1];
    assert_eq!((c.transform, c.offset, c.transformed), ([0.0, 1.0, -1.0, 0.0], [200.0, 0.0], 1.0));
    assert_eq!((f.clips[0].transform, f.clips[0].transformed), ([1.0, 0.0, 0.0, 1.0], 0.0));
    // the clip inside is exact in local pixels, and its bounding box cuts in device pixels
    assert_eq!(f.clips[2].local, [20.0, 40.0, 80.0, 120.0]);
    assert_eq!(f.clips[2].bounds, [80.0, 20.0, 160.0, 80.0]);
    // a fixed transform has its own sharp glyph; an animating one uses the plain glyph
    let (fixed, plain) = (f.instances[2], f.instances[4]);
    let (fw, fh) = (fixed.rect[2] - fixed.rect[0], fixed.rect[3] - fixed.rect[1]);
    let (pw, ph) = (plain.rect[2] - plain.rect[0], plain.rect[3] - plain.rect[1]);
    assert_eq!((fw, fh), (ph, pw), "the fixed glyph is drawn turned");
    assert!(f.batches.iter().all(|b| b.transformed), "the batch needs the transform shader");
    assert_eq!(b.stats().sprites_drawn, 2);

    // no transform: the same instances as ever
    let mut plain_list = DisplayList::new();
    plain_list.rect(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, Fill::Solid(0xFF00_0001));
    plain_list.push_transform(crate::IDENTITY, false);
    plain_list.rect(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, Fill::Solid(0xFF00_0001));
    plain_list.pop_transform();
    let f = b.build(&plain_list, &fonts, 200, 200, 1.0);
    assert_eq!(f.clips.len(), 1);
    assert_eq!(f.instances[0], f.instances[1]);
    assert!(f.batches.iter().all(|b| !b.transformed));
}

/// A list with every kind of command, and a frame that shows it nested:
/// at an offset, under a clip, twice in a list that is nested itself, and
/// inside transforms.
pub(crate) fn nested_lists(fonts: &FontCollection, font: FontId) -> DisplayList {
    let mut inner = DisplayList::new();
    inner.shadow(Rect::new(4.0, 4.0, 40.0, 24.0), 4.0, 6.0, 0x8000_0000);
    inner.rect(Rect::new(4.0, 4.0, 40.0, 24.0), 4.0, Fill::VerticalGradient(0xFF30_60C0, 0xFF10_2040));
    inner.border(Rect::new(4.0, 4.0, 40.0, 24.0), 4.0, 1.0, 0xFFFF_FFFF);
    inner.push_clip(Rect::new(8.0, 0.0, 30.0, 20.0), 5.0);
    inner.glyphs(0xFFFF_FFFF, text(fonts, font, "Nested", 6.5, 20.25, 13.0));
    inner.pop_clip();
    inner.path(triangle(), [1.0, 0.0, 0.0, 1.0, 50.0, 6.0], Some((Paint::Solid(0xFFFF_C040), FillRule::NonZero)), Some((Paint::Solid(0xFF00_0000), stroke(1.5))));
    inner.push_transform([0.8, 0.6, -0.6, 0.8, 30.0, 40.0], false);
    inner.rect(Rect::new(0.0, 0.0, 30.0, 10.0), 2.0, Fill::Solid(0xFF40_C060));
    inner.glyphs(0xFF00_0000, text(fonts, font, "turn", 2.0, 8.0, 9.0));
    inner.pop_transform();
    let inner = Arc::new(inner);

    let mut middle = DisplayList::new();
    middle.rect(Rect::new(0.0, 0.0, 150.0, 70.0), 0.0, Fill::Solid(0xFF28_2C34));
    middle.list(inner.clone(), (2.0, 3.0));
    middle.list(inner.clone(), (75.5, 3.25));
    let middle = Arc::new(middle);

    let mut dl = DisplayList::new();
    dl.list(inner.clone(), (10.0, 5.0));
    dl.push_clip(Rect::new(100.0, 10.0, 120.0, 50.0), 8.0);
    dl.list(middle.clone(), (90.0, 0.0));
    dl.pop_clip();
    // inside transforms an offset is in the transform's coordinates
    dl.push_transform([1.5, 0.0, 0.0, 1.5, 10.0, 90.0], false);
    dl.list(inner.clone(), (20.0, 4.0));
    dl.push_transform([0.0, 1.0, -1.0, 0.0, 200.0, 0.0], true);
    dl.list(middle, (5.0, 10.0));
    dl.pop_transform();
    dl.pop_transform();
    // a transform that only moves, then a nested list in it
    dl.push_transform([1.0, 0.0, 0.0, 1.0, 0.0, 180.0], false);
    dl.list(inner, (240.0, 0.0));
    dl.pop_transform();
    dl
}

#[test]
fn nested_lists_build_the_same_frame_as_their_commands_copied_and_moved() {
    let (fonts, font) = fonts();
    let dl = nested_lists(&fonts, font);
    let flat = dl.flatten();
    assert!(dl.cmds.iter().any(|c| matches!(c, Cmd::List { .. })) && !flat.cmds.iter().any(|c| matches!(c, Cmd::List { .. })));
    for scale in [1.0, 1.5] {
        let mut a = Builder::new(BuilderOptions::default());
        let mut b = Builder::new(BuilderOptions::default());
        a.set_lcd(true);
        b.set_lcd(true);
        let nested = a.build(&dl, &fonts, 400, 300, scale);
        let copied = b.build(&flat, &fonts, 400, 300, scale);
        assert!(nested.instances.len() > 60);
        assert_eq!(nested.instances, copied.instances, "scale {scale}");
        assert_eq!(nested.clips, copied.clips);
        assert_eq!(nested.batches, copied.batches);
    }
}

#[test]
fn a_nested_list_is_not_copied_and_an_offset_moves_everything() {
    let mut inner = DisplayList::new();
    inner.push_clip(Rect::new(0.0, 0.0, 50.0, 50.0), 0.0);
    inner.rect(Rect::new(10.0, 20.0, 30.0, 40.0), 0.0, Fill::Solid(0xFF11_2233));
    inner.pop_clip();
    let inner = Arc::new(inner);
    let mut dl = DisplayList::new();
    dl.list(inner.clone(), (100.0, 200.0));
    dl.list(Arc::new(DisplayList::new()), (1.0, 1.0)); // nothing to draw: no command
    assert_eq!((dl.len(), dl.total_len(), Arc::strong_count(&inner)), (1, 3, 2));
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 600, 600, 2.0);
    assert_eq!(f.instances.len(), 1);
    assert_eq!(f.instances[0].rect, [220.0, 440.0, 280.0, 520.0]);
    assert_eq!(f.clips[f.instances[0].clip as usize].bounds, [200.0, 400.0, 300.0, 500.0], "the clip moved with it");
}
