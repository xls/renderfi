//! Tests for the frame builder. They need no GPU.

use super::*;
use crate::{FillRule, GlyphInstance, IDENTITY, LineCap, LineJoin, Path, PathVerb, Spread, StrokeStyle};
use rf_text::{Font, FontId};
use std::sync::Arc;

pub(super) fn fonts() -> (FontCollection, FontId) {
    let mut fonts = FontCollection::new();
    let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSans-Regular.ttf")).unwrap();
    let id = fonts.add(Font::from_bytes(data).unwrap());
    (fonts, id)
}

pub(super) fn text(fonts: &FontCollection, font: FontId, s: &str, x: f32, y: f32, size: f32) -> Vec<GlyphInstance> {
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

/// The batches without their bounds, to compare with ones written by hand.
pub(crate) fn unmeasured(batches: &[Batch]) -> Vec<Batch> {
    batches.iter().map(|b| Batch { bounds: crate::gpu::NOTHING, ..*b }).collect()
}

fn triangle() -> Arc<Path> {
    Arc::new(Path::new(vec![PathVerb::MoveTo(0.0, 0.0), PathVerb::LineTo(20.0, 0.0), PathVerb::LineTo(10.0, 16.0), PathVerb::Close]))
}

fn stroke(width: f32) -> StrokeStyle {
    StrokeStyle { width, cap: LineCap::Round, join: LineJoin::Round, miter_limit: 4.0, dash: Arc::new([]), dash_offset: 0.0 }
}

fn small() -> Builder {
    Builder::new(BuilderOptions { page_size: 64, atlas_budget: Some(64 * 64 * 4), ..Default::default() })
}

#[test]
fn rects_make_one_batch_in_painters_order() {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(10.0, 20.0, 30.0, 40.0), 4.0, Fill::Solid(0xFF11_2233));
    dl.rect(Rect::new(0.0, 0.0, 5.0, 5.0), 0.0, Fill::VerticalGradient(0xFF00_0001, 0xFF00_0002));
    dl.border(Rect::new(50.0, 50.0, 10.0, 10.0), 100.0, 9.0, 0xFF00_0003);
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 200, 200, 2.0);
    assert_eq!(crate::gpu::tests::unmeasured(f.batches), [Batch { first: 0, count: 3, mask_page: NO_PAGE, color_page: NO_PAGE, transformed: false, lcd: false, effect: Effect::None, bounds: crate::gpu::NOTHING }]);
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
    assert_eq!(crate::gpu::tests::unmeasured(f.batches), [Batch { first: 0, count: 4, mask_page: 0, color_page: NO_PAGE, transformed: false, lcd: false, effect: Effect::None, bounds: crate::gpu::NOTHING }]);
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

/// A volatile path that is not drawn as line pieces (a fill) goes to the
/// pages of one frame, and is drawn again in each frame. When the same
/// path comes in the next frame (a canvas drawing set again in which
/// this path did not change) it is kept like any other path.
#[test]
fn a_volatile_path_that_comes_again_is_kept() {
    let mut path = Path::new(vec![PathVerb::MoveTo(0.0, 0.0), PathVerb::LineTo(20.0, 0.0), PathVerb::LineTo(10.0, 16.0), PathVerb::Close]);
    path.set_volatile(true);
    let path = Arc::new(path);
    let list = |p: &Arc<Path>| {
        let mut dl = DisplayList::new();
        dl.path(p.clone(), [1.0, 0.0, 0.0, 1.0, 5.0, 5.0], Some((Paint::Solid(0xFF00_FF00), FillRule::NonZero)), None);
        dl
    };
    let mut b = Builder::new(BuilderOptions::default());
    let fonts = FontCollection::new();
    b.build(&list(&path), &fonts, 40, 40, 1.0);
    assert_eq!(b.stats().sprites_drawn, 1, "the first frame draws it for this frame");
    b.build(&list(&path), &fonts, 40, 40, 1.0);
    assert_eq!(b.stats().sprites_drawn, 1, "it came again: drawn once more, to keep");
    for _ in 0..3 {
        b.build(&list(&path), &fonts, 40, 40, 1.0);
        assert_eq!(b.stats().sprites_drawn, 0, "kept");
    }
    // a path that changes in each frame stays a sprite of one frame
    for k in 0..3 {
        let mut other = Path::new(vec![PathVerb::MoveTo(0.0, 0.0), PathVerb::LineTo(20.0 + k as f32, 0.0), PathVerb::LineTo(10.0, 16.0), PathVerb::Close]);
        other.set_volatile(true);
        b.build(&list(&Arc::new(other)), &fonts, 40, 40, 1.0);
        assert_eq!(b.stats().sprites_drawn, 1);
    }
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
    assert_eq!(got, [(KIND_MASK, 0xFF00_FF00), (KIND_MASK, 0xFF00_0011), (KIND_COLOR, 0xFFFF_FFFF), (KIND_MASK, 0xFFFF_0000)]);
    // the fill mask is shared by the first and the last path; the stroke is wider
    assert_eq!(f.instances[0].uv, f.instances[3].uv);
    assert_eq!(f.instances[0].rect, [5.0, 5.0, 25.0, 21.0]);
    assert!(f.instances[1].rect[0] < 5.0 && f.instances[1].rect[2] > 25.0);
    assert_eq!(crate::gpu::tests::unmeasured(f.batches), [Batch { first: 0, count: 4, mask_page: 0, color_page: 1, transformed: false, lcd: false, effect: Effect::None, bounds: crate::gpu::NOTHING }]);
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
    let mut b = Builder::new(BuilderOptions { page_size: 64, atlas_budget: Some(usize::MAX), ..Default::default() });
    let f = b.build(&dl, &FontCollection::new(), 100, 100, 1.0);
    assert_eq!(
        unmeasured(f.batches),
        [
            Batch { first: 0, count: 3, mask_page: 0, color_page: NO_PAGE, transformed: false, lcd: false, effect: Effect::None, bounds: crate::gpu::NOTHING },
            Batch { first: 3, count: 2, mask_page: 1, color_page: NO_PAGE, transformed: false, lcd: false, effect: Effect::None, bounds: crate::gpu::NOTHING },
            Batch { first: 5, count: 1, mask_page: 2, color_page: NO_PAGE, transformed: false, lcd: false, effect: Effect::None, bounds: crate::gpu::NOTHING },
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
    // (the first page grew to twice its side, all of the budget; then a second page came)
    let pages = b.atlas().pages();
    assert!(pages.len() >= 2 && pages[0].size() == 128 && pages[1].size() == 64, "{} pages", pages.len());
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
    let mut b = Builder::new(BuilderOptions { page_size: 64, atlas_budget: Some(usize::MAX), ..Default::default() });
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

#[test]
fn a_transform_that_only_moves_is_an_offset_and_keeps_lcd_text() {
    let (fonts, font) = fonts();
    let lcd = TextRender { smoothing: Smoothing::Lcd(crate::SubpixelOrder::Rgb), ..TextRender::default() };
    let content = |dl: &mut DisplayList| {
        dl.rect(Rect::new(1.0, 2.0, 30.0, 10.0), 3.0, Fill::Solid(0xFF00_0001));
        dl.push_clip(Rect::new(0.0, 0.0, 100.0, 40.0), 6.0);
        dl.glyphs_with(0xFFFF_FFFF, text(&fonts, font, "ab", 4.0, 12.0, 13.0), lcd);
        dl.pop_clip();
    };
    // moved by transforms (one inside the other), and the same commands at their final place
    let mut moved = DisplayList::new();
    moved.push_transform([1.0, 0.0, 0.0, 1.0, 20.0, 10.5], false);
    moved.push_transform([1.0, 0.0, 0.0, 1.0, 5.25, 7.0], false);
    content(&mut moved);
    moved.pop_transform();
    moved.pop_transform();
    moved.rect(Rect::new(0.0, 0.0, 5.0, 5.0), 0.0, Fill::Solid(0xFF00_0002)); // the offset is gone again
    let mut inner = DisplayList::new();
    content(&mut inner);
    let mut placed = DisplayList::new();
    placed.list(Arc::new(inner), (25.25, 17.5));
    placed.rect(Rect::new(0.0, 0.0, 5.0, 5.0), 0.0, Fill::Solid(0xFF00_0002));

    let mut b = Builder::new(BuilderOptions::default());
    b.set_lcd(true);
    let f = b.build(&moved, &fonts, 200, 100, 1.5);
    let (instances, clips, batches) = (f.instances.to_vec(), f.clips.to_vec(), f.batches.to_vec());
    assert!(instances.iter().any(|i| i.kind == KIND_LCD), "the text is still LCD text");
    assert!(instances.iter().all(|i| i.kind & KIND_LOCAL == 0) && clips.iter().all(|c| c.transformed == 0.0), "no transform reaches the shaders");
    assert!(batches.iter().all(|b| !b.transformed));
    assert_eq!(instances.last().unwrap().rect, [0.0, 0.0, 7.5, 7.5]);
    let f = b.build(&placed, &fonts, 200, 100, 1.5);
    assert_eq!((f.instances, f.clips, f.batches), (&instances[..], &clips[..], &batches[..]));

    // a move that animates, or one inside a turn, is a real transform: gray text
    for list in [
        {
            let mut dl = DisplayList::new();
            dl.push_transform([1.0, 0.0, 0.0, 1.0, 20.0, 10.5], true);
            content(&mut dl);
            dl.pop_transform();
            dl
        },
        {
            let mut dl = DisplayList::new();
            dl.push_transform([0.0, 1.0, -1.0, 0.0, 100.0, 0.0], false);
            dl.push_transform([1.0, 0.0, 0.0, 1.0, 20.0, 10.5], false);
            content(&mut dl);
            dl.pop_transform();
            dl.pop_transform();
            dl
        },
    ] {
        let f = b.build(&list, &fonts, 200, 100, 1.5);
        assert!(f.instances.iter().all(|i| i.kind != KIND_LCD) && f.batches.iter().all(|b| b.transformed));
    }
}

#[test]
fn a_rounded_clip_stays_in_the_pixels_it_was_pushed_in() {
    let turn = [0.0, 1.0, -1.0, 0.0, 100.0, 0.0]; // 90 degrees, then 100 to the right
    let list = |outer_radius: f32| {
        let mut dl = DisplayList::new();
        dl.push_clip(Rect::new(10.0, 10.0, 60.0, 40.0), outer_radius); // clip 1: in device pixels
        dl.push_transform(turn, false); // clip 2
        dl.rect(Rect::new(0.0, 0.0, 100.0, 100.0), 0.0, Fill::Solid(0xFF00_0001));
        dl.push_clip(Rect::new(20.0, 20.0, 30.0, 30.0), 5.0); // clip 3: in the turned pixels
        dl.push_transform([2.0, 0.0, 0.0, 2.0, 0.0, 0.0], false); // clip 4
        dl.rect(Rect::new(0.0, 0.0, 100.0, 100.0), 0.0, Fill::Solid(0xFF00_0002));
        dl.pop_transform();
        dl.pop_clip();
        dl.pop_transform();
        dl.pop_clip();
        dl
    };
    let mut b = Builder::new(BuilderOptions::default());
    // through the turn the outer clip is what it was: a rounded rectangle in device pixels
    let f = b.build(&list(8.0), &FontCollection::new(), 200, 200, 2.0);
    let c = f.clips[2];
    assert_eq!((c.round, c.radius, c.round_space, c.round_offset), ([20.0, 20.0, 140.0, 100.0], 16.0, [1.0, 0.0, 0.0, 1.0], [0.0, 0.0]));
    assert_eq!(c.transformed, 1.0);
    // a clip has one rounded box: the inner rounded clip is a layer with its
    // shape as the mask, and the layer's picture is cut by the outer clip
    assert!(f.instances.iter().any(|i| i.kind & 0xFF == KIND_LAYER && i.clip == 2), "{:?}", f.instances.iter().map(|i| (i.kind, i.clip)).collect::<Vec<_>>());

    // with a square outer clip the inner one is a clip of its own
    let f = b.build(&list(0.0), &FontCollection::new(), 200, 200, 2.0);
    assert_eq!(f.instances.iter().map(|i| i.clip).collect::<Vec<_>>(), [2, 4]);
    // the inner clip is in the turned pixels, also seen through the scale after it
    for c in [f.clips[3], f.clips[4]] {
        assert_eq!((c.round, c.radius), ([40.0, 40.0, 100.0, 100.0], 10.0));
        // device to turned pixels: a quarter turn back, after moving 200 to the left
        let back = [c.round_space[0], c.round_space[1], c.round_space[2], c.round_space[3], c.round_offset[0], c.round_offset[1]];
        let (x, y) = map_point(&back, 150.0, 40.0);
        assert!((x - 40.0).abs() < 1e-4 && (y - 50.0).abs() < 1e-4, "{x} {y}");
    }
}

/// A rounded clip inside a rounded clip that it fits in, or under no
/// rounded clip, is a clip; one that reaches past the outer corners is a
/// layer (see `round_inside`).
#[test]
fn a_rounded_clip_in_a_rounded_clip_keeps_both_corners() {
    assert!(round_inside(&[10.0, 10.0, 50.0, 30.0], 4.0, &[0.0, 0.0, 60.0, 40.0], 10.0));
    assert!(round_inside(&[0.0, 0.0, 60.0, 40.0], 10.0, &[0.0, 0.0, 60.0, 40.0], 10.0));
    assert!(!round_inside(&[0.0, 0.0, 60.0, 40.0], 4.0, &[0.0, 0.0, 60.0, 40.0], 10.0));
    assert!(!round_inside(&[-5.0, 0.0, 60.0, 40.0], 20.0, &[0.0, 0.0, 60.0, 40.0], 10.0));
    let mut b = Builder::new(BuilderOptions::default());
    let layers = |b: &mut Builder, outer: f32, inner: f32| {
        let mut dl = DisplayList::new();
        dl.push_clip(Rect::new(10.0, 10.0, 60.0, 40.0), outer);
        dl.push_clip(Rect::new(0.0, 0.0, 80.0, 60.0), inner);
        dl.rect(Rect::new(0.0, 0.0, 100.0, 100.0), 0.0, Fill::Solid(0xFF00_0001));
        dl.pop_clip();
        dl.pop_clip();
        b.build(&dl, &FontCollection::new(), 100, 100, 1.0).instances.iter().filter(|i| i.kind & 0xFF == KIND_LAYER).count()
    };
    assert_eq!(layers(&mut b, 12.0, 4.0), 1);
    assert_eq!(layers(&mut b, 0.0, 4.0), 0);
    assert_eq!(layers(&mut b, 12.0, 0.0), 0);
}

#[test]
fn images_carry_their_opacity_and_large_ones_join_their_tiles() {
    let image = Arc::new(crate::Image::new(100, 40, vec![0xFF10_2030; 4000]));
    let mut dl = DisplayList::new();
    dl.image_with_opacity(Rect::new(0.0, 0.0, 100.0, 40.0), image.clone(), 0.5);
    dl.push_transform([0.0, 1.0, -1.0, 0.0, 150.0, 0.0], true);
    dl.image(Rect::new(0.0, 0.0, 100.0, 40.0), image.clone());
    dl.pop_transform();
    dl.image_with_opacity(Rect::new(0.0, 0.0, 100.0, 40.0), image.clone(), 0.0); // not seen: no command
    assert_eq!(dl.len(), 4);
    // pages of 64: tiles of 62 with one texel of the next tile
    let mut b = Builder::new(BuilderOptions { page_size: 64, atlas_budget: Some(usize::MAX), ..Default::default() });
    let f = b.build(&dl, &FontCollection::new(), 200, 200, 1.0);
    let got: Vec<_> = f.instances.iter().map(|i| (i.kind, i.color0, i.rect)).collect();
    assert_eq!(
        got,
        [
            // texel for pixel: nothing to join
            (KIND_COLOR, 0x80FF_FFFF, [0.0, 0.0, 62.0, 40.0]),
            (KIND_COLOR, 0x80FF_FFFF, [62.0, 0.0, 100.0, 40.0]),
            // filtered through the turn: the tiles say which edge they share
            (KIND_COLOR | KIND_LOCAL | KIND_JOIN_RIGHT, 0xFFFF_FFFF, [0.0, 0.0, 62.0, 40.0]),
            (KIND_COLOR | KIND_LOCAL | KIND_JOIN_LEFT, 0xFFFF_FFFF, [62.0, 0.0, 100.0, 40.0]),
        ]
    );
    // the second tile starts one texel into its region: the texel before it is the first tile's last
    let (second, batch) = (f.instances[1], f.batches.iter().find(|b| b.first == 1).expect("the second tile is in another page"));
    let (u, v, page) = (second.uv[0] as u32, second.uv[1] as u32, batch.color_page as usize);
    assert_eq!(u, 1, "one texel into its region");
    let texel = |x: u32| u32::from_le_bytes(b.atlas().pages()[page].row(v, x, x + 1).try_into().unwrap());
    assert_eq!((texel(u), texel(u - 1)), (0xFF10_2030, 0xFF10_2030));
    // drawn once, reused by both commands and by the next frame
    assert_eq!(b.stats().sprites_drawn, 1);
    b.build(&dl, &FontCollection::new(), 200, 200, 1.0);
    assert_eq!(b.stats().sprites_drawn, 0);
}

#[test]
fn an_image_shown_smaller_is_scaled_from_a_smaller_copy() {
    // stripes one pixel wide: read directly at a fifth of the size, most are skipped
    let pixels: Vec<u32> = (0..200 * 200).map(|i| if i % 2 == 0 { 0xFFFF_FFFF } else { 0xFF00_0000 }).collect();
    let image = Arc::new(crate::Image::new(200, 200, pixels));
    let mut dl = DisplayList::new();
    dl.image(Rect::new(0.0, 0.0, 40.0, 40.0), image);
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 64, 64, 1.0);
    let i = f.instances[0];
    let page = &b.atlas().pages()[0];
    for y in 0..40 {
        for x in 0..40 {
            let p = page.row(i.uv[1] as u32 + y, i.uv[0] as u32 + x, i.uv[0] as u32 + x + 1);
            assert!((p[0] as i32 - 128).abs() <= 2 && p[3] == 255, "every pixel is the mean gray: {p:?} at {x},{y}");
        }
    }
}

#[test]
fn a_target_shown_smaller_asks_for_its_mipmaps() {
    let (big, same) = (Arc::new(crate::Image::target("big", 200, 100)), Arc::new(crate::Image::target("same", 50, 50)));
    let mut dl = DisplayList::new();
    dl.image_with_opacity(Rect::new(0.0, 0.0, 50.0, 50.0), same.clone(), 0.25);
    dl.image(Rect::new(0.0, 60.0, 100.0, 50.0), big.clone());
    // scaled to a quarter by an animating transform: smaller on screen
    dl.push_transform([0.2, 0.15, -0.15, 0.2, 100.0, 0.0], true);
    dl.image(Rect::new(0.0, 0.0, 50.0, 50.0), same.clone());
    dl.pop_transform();
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 200, 200, 1.0);
    let got: Vec<_> = f.instances.iter().map(|i| (i.kind, i.radius, i.color0)).collect();
    assert_eq!(got, [(KIND_TARGET, 0.0, 0x40FF_FFFF), (KIND_TARGET, 1.0, 0xFFFF_FFFF), (KIND_TARGET | KIND_LOCAL, 1.0, 0xFFFF_FFFF)]);
    assert_eq!(b.targets().iter().map(|t| &**t.target_name().unwrap()).collect::<Vec<_>>(), ["same", "big"]);
    assert_eq!(b.targets_minified(), [true, true]);
    // at their size (also at a scale of 2, when the image says device pixels): no mipmaps
    let mut dl = DisplayList::new();
    dl.image(Rect::new(0.0, 0.0, 100.0, 50.0), big);
    dl.image(Rect::new(0.0, 60.0, 80.0, 80.0), same); // shown larger
    let f = b.build(&dl, &FontCollection::new(), 400, 400, 2.0);
    assert!(f.instances.iter().all(|i| i.radius == 0.0));
    assert_eq!(b.targets_minified(), [false, false]);
}

#[test]
fn a_target_of_its_shown_size_is_drawn_one_to_one_at_every_scale() {
    // a 3D view at a place that is not a whole number of device pixels
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
        for (x, y, w, h) in [(0.0, 0.0, 640.0, 400.0), (13.3, 7.5, 201.0, 99.9), (250.6, 33.1, 333.3, 187.4)] {
            let (tw, th) = shown_size(x, y, w, h, scale);
            let target = Arc::new(crate::Image::target("view", tw, th));
            let mut dl = DisplayList::new();
            dl.image(Rect::new(x, y, w, h), target);
            let mut b = Builder::new(BuilderOptions::default());
            let f = b.build(&dl, &FontCollection::new(), 2000, 2000, scale);
            let r = f.instances[0].rect;
            assert_eq!(((r[2] - r[0]) as u32, (r[3] - r[1]) as u32), (tw, th), "at {scale}: the box {x},{y} {w}x{h}");
            assert!(r.iter().all(|v| v.fract() == 0.0), "on whole pixels: {r:?}");
            assert_eq!(b.targets_minified(), [false]);
        }
    }
    // the box times the scale, rounded, is not always the size shown:
    // at x = 0.6 and 125 % a box 10 wide covers 12 device pixels, not 13
    assert_eq!(shown_size(0.6, 0.0, 10.0, 10.0, 1.25), (12, 13));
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

#[test]
fn photos_scrolled_through_reuse_the_least_recently_drawn_pages() {
    // 64 x 64 pages: pictures may take 4 of them
    let mut b = Builder::new(BuilderOptions { page_size: 64, picture_budget: Some(4 * 64 * 64 * 4), ..Default::default() });
    let photo = |n: u32| Arc::new(crate::Image::new(30, 30, vec![0xFF00_0000 | n; 900]));
    let photos: Vec<Arc<crate::Image>> = (0..80).map(photo).collect();
    // each frame shows four photos (one page), then the next four
    for first in (0..80).step_by(4) {
        let mut dl = DisplayList::new();
        for (i, p) in photos[first..first + 4].iter().enumerate() {
            dl.image(Rect::new(i as f32 * 32.0, 0.0, 30.0, 30.0), p.clone());
        }
        b.build(&dl, &FontCollection::new(), 200, 40, 1.0);
        assert_eq!(b.stats().atlas_resets, 0, "no full reset");
        assert!(b.atlas().pages().len() <= 5, "frame {first}: {} pages", b.atlas().pages().len());
    }
    // the photos of the last frame are kept: drawing them again draws nothing new
    let mut dl = DisplayList::new();
    for (i, p) in photos[76..80].iter().enumerate() {
        dl.image(Rect::new(i as f32 * 32.0, 0.0, 30.0, 30.0), p.clone());
    }
    b.build(&dl, &FontCollection::new(), 200, 40, 1.0);
    assert_eq!(b.stats().sprites_drawn, 0);
}

/// The first texel of each picture tile the last frame draws, and the
/// instance's box (as the GPU reads it from the atlas).
fn pictures_shown(b: &Builder) -> Vec<(u32, [f32; 4])> {
    let frame = b.frame();
    let mut out = Vec::new();
    for batch in frame.batches {
        for i in &frame.instances[batch.first as usize..(batch.first + batch.count) as usize] {
            if i.kind & 0xFF != KIND_COLOR {
                continue;
            }
            let page = &b.atlas().pages()[batch.color_page as usize];
            let px = page.row(i.uv[1] as u32, i.uv[0] as u32, i.uv[0] as u32 + 1);
            out.push((u32::from_le_bytes([px[0], px[1], px[2], px[3]]), i.rect));
        }
    }
    out
}

/// Pictures that replace others under the upload budget: no frame shows
/// an empty place between the old picture and the new one.
#[test]
fn a_picture_that_replaces_another_never_leaves_its_place_empty() {
    let mut b = Builder::new(BuilderOptions { upload_budget: Some(std::time::Duration::ZERO), ..Default::default() });
    let picture = |c: u32, w: u32| Arc::new(crate::Image::new(w, w, vec![0xFF00_0000 | c; (w * w) as usize]));
    // (picture, place, size), drawn in this order
    let frame = |b: &mut Builder, pictures: &[(Arc<crate::Image>, usize, f32)]| {
        let mut dl = DisplayList::new();
        for (p, place, size) in pictures {
            dl.image(Rect::new(*place as f32 * 50.0, 0.0, *size, *size), p.clone());
        }
        b.build(&dl, &FontCollection::new(), 200, 50, 1.0);
        pictures_shown(b).iter().map(|s| s.0 & 0xFF_FFFF).collect::<Vec<_>>()
    };
    let (a, other) = (picture(0xA, 30), picture(0x0E, 30));
    assert_eq!(frame(&mut b, &[(a.clone(), 0, 30.0)]), [0xA]);
    // a new `src` at place 0: the new picture comes at once, also after
    // another new one took the frame's time (at place 1); a third new one
    // at a new place waits
    let (n, n2) = (picture(0xB, 30), picture(0xC, 30));
    assert_eq!(frame(&mut b, &[(other.clone(), 1, 30.0), (n.clone(), 0, 30.0), (n2.clone(), 2, 30.0)]), [0x0E, 0xB]);
    assert_eq!(b.stats().images_waiting, 1);
    // the box grows: the same picture at a new size waits, its copy at the
    // old size stands in, scaled to the box
    let big = picture(0xD, 30);
    assert_eq!(frame(&mut b, &[(big.clone(), 3, 30.0)]), [0xD]);
    assert_eq!(frame(&mut b, &[(other.clone(), 1, 40.0), (big.clone(), 3, 40.0)]), [0x0E, 0xD]);
    assert_eq!(pictures_shown(&b)[1].1, [0.0, 0.0, 30.0, 30.0], "the stand-in, in local pixels of a transform that scales it to 40 x 40");
    assert_eq!(b.stats().images_waiting, 1);
    // the next frame has time for it
    assert_eq!(frame(&mut b, &[(other.clone(), 1, 40.0), (big.clone(), 3, 40.0)]), [0x0E, 0xD]);
    assert_eq!(b.stats().images_waiting, 0);
    assert_eq!(pictures_shown(&b)[1].1, [150.0, 0.0, 190.0, 40.0]);
}

/// The atlas loses its pictures: every picture that was on screen is
/// drawn again in that same frame, none waits. (Nothing takes the copy of
/// a picture on screen any more: this is the rule for the case that
/// something does.)
#[test]
fn pictures_drawn_again_after_an_atlas_reset_do_not_wait() {
    let mut b = Builder::new(BuilderOptions { page_size: 64, upload_budget: Some(std::time::Duration::ZERO), ..Default::default() });
    let pictures: Vec<Arc<crate::Image>> = (0..3).map(|i| Arc::new(crate::Image::new(30, 30, vec![0xFF00_0000 | i; 900]))).collect();
    let mut dl = DisplayList::new();
    for (i, p) in pictures.iter().enumerate() {
        dl.image(Rect::new(i as f32 * 32.0, 0.0, 30.0, 30.0), p.clone());
    }
    // new places: one picture more per frame
    let shown: Vec<usize> = (0..3).map(|_| {
        b.build(&dl, &FontCollection::new(), 200, 40, 1.0);
        pictures_shown(&b).len()
    }).collect();
    assert_eq!(shown, [1, 2, 3]);
    // now each frame starts over
    for _ in 0..3 {
        b.sprites.reset();
        b.build(&dl, &FontCollection::new(), 200, 40, 1.0);
        assert_eq!(pictures_shown(&b).len(), 3, "all three in every frame");
        assert_eq!((b.stats().sprites_drawn, b.stats().images_waiting), (3, 0));
    }
    assert_eq!(b.stats().pictures.made_again, 9, "the counter that shows it");
    // the same pictures at other places (a scroll), in a moved order
    b.sprites.reset();
    let mut moved = DisplayList::new();
    for (i, p) in pictures.iter().rev().enumerate() {
        moved.image(Rect::new(i as f32 * 32.0 + 7.0, 3.0, 30.0, 30.0), p.clone());
    }
    b.build(&moved, &FontCollection::new(), 200, 40, 1.0);
    assert_eq!((pictures_shown(&b).len(), b.stats().images_waiting), (3, 0), "a picture counts, not its place");
    // a second after their last frame they are new pictures again: they take turns
    for _ in 0..70 {
        b.build(&DisplayList::new(), &FontCollection::new(), 200, 40, 1.0);
    }
    b.sprites.reset();
    b.build(&dl, &FontCollection::new(), 200, 40, 1.0);
    assert_eq!((pictures_shown(&b).len(), b.stats().images_waiting), (1, 2));
}

/// A glyph atlas over its budget is made new. The pictures stay.
#[test]
fn a_reset_of_glyphs_and_paths_keeps_the_pictures() {
    let (fonts, font) = fonts();
    // one page of 64 x 64 for glyphs: the second glyph page is over the budget
    let mut b = Builder::new(BuilderOptions { page_size: 64, atlas_budget: Some(64 * 64), ..Default::default() });
    let picture = Arc::new(crate::Image::new(30, 30, vec![0xFF12_3456; 900]));
    let frame = |b: &mut Builder, word: &str| {
        let mut dl = DisplayList::new();
        dl.image(Rect::new(0.0, 0.0, 30.0, 30.0), picture.clone());
        dl.glyphs(0xFFFF_FFFF, text(&fonts, font, word, 40.0, 30.0, 24.0));
        b.build(&dl, &fonts, 400, 60, 1.0);
    };
    frame(&mut b, "abcdefghijklmnopqrstuvwxyz");
    assert!(b.atlas().bytes() > 64 * 64 * 4 + 64 * 64, "glyphs over their budget: {}", b.atlas().bytes());
    let resets = b.stats().atlas_resets;
    frame(&mut b, "ab");
    assert_eq!(b.stats().atlas_resets, resets + 1, "the glyphs were made new");
    assert_eq!((b.stats().sprites_drawn, b.stats().pictures.made), (2, 1), "two glyphs, and the picture was not made again");
    assert_eq!(pictures_shown(&b).len(), 1);
    assert_eq!(pictures_shown(&b)[0].0, 0xFF12_3456);
}

#[test]
fn new_pictures_over_the_upload_budget_wait_for_later_frames() {
    // no time for new pictures: one comes per frame, the others wait
    let mut b = Builder::new(BuilderOptions { upload_budget: Some(std::time::Duration::ZERO), ..Default::default() });
    let mut dl = DisplayList::new();
    for i in 0..4u32 {
        let image = Arc::new(crate::Image::new(30, 20, vec![0xFF00_0000 | i; 600]));
        dl.image(Rect::new(i as f32 * 40.0, 0.0, 30.0, 20.0), image);
    }
    let mut shown = Vec::new();
    for _ in 0..5 {
        b.build(&dl, &FontCollection::new(), 200, 50, 1.0);
        let s = b.stats();
        shown.push((s.instances, s.sprites_drawn, s.images_waiting));
    }
    // (instances, new sprites, waiting) per frame
    assert_eq!(shown, [(1, 1, 3), (2, 1, 2), (3, 1, 1), (4, 1, 0), (4, 0, 0)]);
    // without a budget (the default) all come at once
    let mut b = Builder::new(BuilderOptions::default());
    b.build(&dl, &FontCollection::new(), 200, 50, 1.0);
    assert_eq!((b.stats().instances, b.stats().images_waiting), (4, 0));
}

/// A path squashed to nothing (an icon animated to scale 0, as in the
/// showcase morph demo) draws nothing and does not panic.
#[test]
fn a_path_squashed_to_nothing_draws_nothing() {
    let mut sprites = Sprites::new(256);
    let mut out = Vec::new();
    let visible = [0.0, 0.0, 800.0, 600.0];
    for device in [[0.0, 0.0, 0.0, 0.0, 10.0, 10.0], [1.0, 0.0, 0.0, 0.0, 10.0, 10.0], [0.0, 0.0, 0.0, 1.0, 10.0, 10.0]] {
        for part in [PathPart::Fill(FillRule::NonZero), PathPart::Stroke(stroke(2.0))] {
            sprites.path(&triangle(), &device, part, &visible, &mut out);
        }
    }
    assert!(out.iter().all(|(r, _)| r.width > 0 && r.height > 0), "only real sprites are drawn: {out:?}");
}

/// The glyphs of a page of text stay in one atlas page when the first one
/// is full (it grows): the text is one batch. With glyphs in two pages
/// every change from one page to the other starts a batch.
#[test]
fn text_past_one_atlas_page_is_still_one_batch() {
    let (fonts, font) = fonts();
    let page = |b: &mut Builder| {
        let mut dl = DisplayList::new();
        // glyphs of two sizes, the sizes mixed in every line
        for line in 0..6 {
            for (i, ch) in "ABCDEFGHIJKL".chars().enumerate() {
                let size = 16.0 + ((i + line) % 2) as f32 * 4.0;
                dl.glyphs(0xFFFF_FFFF, text(&fonts, font, &ch.to_string(), 4.0 + i as f32 * 40.0, 40.0 + line as f32 * 44.0, size));
            }
        }
        let f = b.build(&dl, &fonts, 500, 300, 1.0);
        (f.batches.iter().filter(|b| b.count > 0).count(), f.instances.len())
    };
    // pages of 64 x 64: the 24 glyphs need more than one
    let mut grows = Builder::new(BuilderOptions { page_size: 64, atlas_budget: Some(1 << 20), ..Default::default() });
    let (batches, instances) = page(&mut grows);
    let pages = grows.atlas().pages();
    assert_eq!((pages.len(), pages[0].size(), batches), (1, 128, 1));
    // (a budget that lets no page grow: as before)
    let mut plain = Builder::new(BuilderOptions { page_size: 64, atlas_budget: Some(64 * 64), ..Default::default() });
    let (before, same) = page(&mut plain);
    assert_eq!(instances, same);
    assert!(plain.atlas().pages().len() >= 2 && before >= 5, "{before} batches with pages of one size");
}

/// Glyphs of old screens fill the page of coverage; when it cannot grow
/// any more a second page is made, and the text of a screen is then in two
/// pages. The glyphs and paths are started over for that (not more often
/// than every 600 frames, and not when one screen needs two pages).
#[test]
fn glyphs_in_two_pages_are_started_over() {
    let (fonts, font) = fonts();
    let screen = |b: &mut Builder, s: &str, size: f32| {
        let mut dl = DisplayList::new();
        dl.glyphs(0xFFFF_FFFF, text(&fonts, font, s, 2.0, 60.0, size));
        b.build(&dl, &fonts, 2000, 80, 1.0);
        (b.stats().atlas_resets, b.atlas().kept_pages())
    };
    // (a budget that never makes the atlas start over by itself)
    let mut b = Builder::new(BuilderOptions { page_size: 64, atlas_budget: Some(1 << 20), ..Default::default() });
    assert_eq!(screen(&mut b, "AB", 20.0), (0, 1));
    // other screens: more glyphs than the page holds at twice its side
    let mut size = 21.0;
    while b.atlas().kept_pages() < 2 {
        screen(&mut b, "ABCDEFGH", size);
        size += 1.0;
    }
    // not right away: the last start (the first frame) is less than 600 frames ago
    for _ in 0..590 - b.sprites.frame() {
        assert_eq!(screen(&mut b, "AB", 20.0), (0, 2));
    }
    while b.sprites.frame() < 600 {
        screen(&mut b, "AB", 20.0);
    }
    assert_eq!(screen(&mut b, "AB", 20.0), (1, 1), "started over: the screen's glyphs are in one page");
    assert_eq!(screen(&mut b, "AB", 20.0), (1, 1));
    // a screen that needs two pages by itself: a new start gains nothing
    let mut b = Builder::new(BuilderOptions { page_size: 64, atlas_budget: Some(1 << 20), ..Default::default() });
    let many = |b: &mut Builder| {
        let mut dl = DisplayList::new();
        for (i, size) in [30.0, 34.0, 38.0, 42.0, 46.0, 50.0].into_iter().enumerate() {
            dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "ABCDEFGHIJ", 2.0, 60.0 + i as f32, size));
        }
        b.build(&dl, &fonts, 2000, 80, 1.0);
        (b.stats().atlas_resets, b.atlas().kept_pages())
    };
    let first = many(&mut b);
    assert!(first.1 >= 2, "{first:?}");
    for _ in 0..620 {
        assert_eq!(many(&mut b), first);
    }
}
