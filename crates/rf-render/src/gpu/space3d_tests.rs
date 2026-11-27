//! Tests for 3D transforms in the frame builder (`space3d.rs`). They need no GPU.

use super::tests::{fonts, text};
use super::*;
use crate::effect::{self, Matrix3d};

/// `m` around (cx, cy), seen from `distance` in front of that point.
fn around(cx: f32, cy: f32, distance: f32, m: &Matrix3d) -> Matrix3d {
    let inner = effect::mul3d(&effect::perspective3d(distance), m);
    effect::mul3d(&effect::translate3d(cx, cy, 0.0), &effect::mul3d(&inner, &effect::translate3d(-cx, -cy, 0.0)))
}

fn content(dl: &mut DisplayList, fonts: &FontCollection, font: rf_text::FontId) {
    dl.rect(Rect::new(20.0, 20.0, 100.0, 60.0), 8.0, Fill::Solid(0xFF33_6699));
    dl.push_clip(Rect::new(30.0, 30.0, 80.0, 40.0), 6.0);
    dl.glyphs(0xFFFF_FFFF, text(fonts, font, "3D", 40.0, 60.0, 20.0));
    dl.pop_clip();
}

#[test]
fn a_3d_push_without_perspective_builds_what_the_2d_push_builds() {
    let (fonts, font) = fonts();
    let transforms: [(Transform, bool); 4] = [
        ([1.0, 0.0, 0.0, 1.0, 12.0, 7.0], false),    // only moves: an offset, text stays LCD
        ([0.8, 0.6, -0.6, 0.8, 30.0, -10.0], false), // a turn that stays: sharp sprites
        ([1.5, 0.0, 0.0, 1.5, 0.0, 0.0], false),
        ([0.8, 0.6, -0.6, 0.8, 30.0, -10.0], true), // animating
    ];
    for (t, animating) in transforms {
        let build = |three_d: bool| {
            let mut dl = DisplayList::new();
            if three_d {
                dl.push_transform3d(effect::from_2d(&t), true, false, animating);
            } else {
                dl.push_transform(t, animating);
            }
            content(&mut dl, &fonts, font);
            dl.pop_transform();
            dl.rect(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, Fill::Solid(0xFF00_FF00));
            let mut b = Builder::new(BuilderOptions::default());
            b.set_lcd(true);
            let f = b.build(&dl, &fonts, 200, 150, 1.25);
            (f.instances.to_vec(), f.clips.to_vec(), f.batches.to_vec())
        };
        assert_eq!(build(true), build(false), "transform {t:?}, animating {animating}");
    }
}

#[test]
fn perspective_goes_into_the_clip_entry_and_shapes_stay_local() {
    let (fonts, font) = fonts();
    let m = around(100.0, 75.0, 300.0, &effect::rotate3d(0.0, 1.0, 0.0, 40.0));
    let mut dl = DisplayList::new();
    dl.push_transform3d(m, true, false, false);
    content(&mut dl, &fonts, font);
    dl.pop_transform();
    dl.rect(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, Fill::Solid(0xFF00_FF00));
    let mut b = Builder::new(BuilderOptions::default());
    b.set_lcd(true);
    let f = b.build(&dl, &fonts, 200, 150, 2.0);
    // the group's entry holds the matrix between pixels, with i = 1
    let clip = f.clips[f.instances[0].clip as usize];
    assert_ne!(clip.perspective, [0.0; 2]);
    assert_eq!(clip.transformed, 1.0);
    let h = clip.homography();
    for (x, y) in [(20.0, 20.0), (120.0, 80.0), (60.0, 40.0)] {
        let want = effect::map_point3d(&effect::homography(&m), x, y).unwrap();
        let got = effect::map_point3d(&h, x * 2.0, y * 2.0).unwrap();
        assert!((got.0 - want.0 * 2.0).abs() < 0.01 && (got.1 - want.1 * 2.0).abs() < 0.01, "{got:?} {want:?}");
    }
    // every instance inside is in local pixels; text is gray (a mask), never LCD
    let inside: Vec<&Instance> = f.instances.iter().filter(|i| f.clips[i.clip as usize].perspective != [0.0; 2]).collect();
    assert!(inside.len() >= 3);
    assert!(inside.iter().all(|i| i.kind & KIND_LOCAL != 0 && i.kind & 0xFF != KIND_LCD));
    assert_eq!(inside[0].rect, [40.0, 40.0, 240.0, 160.0]);
    assert!(f.batches.iter().filter(|b| b.transformed).all(|b| !b.lcd));
    // the rounded clip pushed inside is reached from the local pixels
    let glyph = inside.last().unwrap();
    let inner = f.clips[glyph.clip as usize];
    assert_eq!((inner.radius, inner.round, inner.round_space), (-12.0, [60.0, 60.0, 220.0, 140.0], [1.0, 0.0, 0.0, 1.0]));
    assert_eq!(inner.local, [60.0, 60.0, 220.0, 140.0]);
    // what comes after the pop is plain again
    let last = f.instances.last().unwrap();
    assert_eq!((last.kind, f.clips[last.clip as usize].transformed), (KIND_RECT, 0.0));
}

#[test]
fn the_origin_behind_the_eye_and_hidden_faces() {
    let (fonts, _) = fonts();
    let build = |m: Matrix3d, backface_hidden: bool| {
        let mut dl = DisplayList::new();
        dl.push_transform3d(m, true, backface_hidden, false);
        dl.rect(Rect::new(250.0, 100.0, 100.0, 100.0), 0.0, Fill::Solid(0xFF33_6699));
        dl.pop_transform();
        let mut b = Builder::new(BuilderOptions::default());
        let f = b.build(&dl, &fonts, 600, 300, 1.0);
        f.instances.first().map(|i| f.clips[i.clip as usize])
    };
    // The card turns around (300, 150), far from the corner (0, 0), which
    // ends up behind the eye: i is -1, and the card is still drawn.
    let turned = around(300.0, 150.0, 120.0, &effect::rotate3d(0.0, 1.0, 0.0, 70.0));
    assert!(effect::homography(&turned)[8] < 0.0);
    let clip = build(turned, false).expect("drawn");
    assert_eq!(clip.transformed, -1.0);
    assert!(effect::map_point3d(&clip.homography(), 300.0, 150.0).is_some());
    // a face turned away: drawn, unless its back is hidden
    let away = around(300.0, 150.0, 400.0, &effect::rotate3d(0.0, 1.0, 0.0, 160.0));
    assert!(build(away, false).is_some());
    assert!(build(away, true).is_none());
    // squashed into a line: nothing
    assert!(build(effect::rotate3d(0.0, 1.0, 0.0, 90.0), false).is_none());
    assert!(build(effect::scale3d(0.0, 1.0, 1.0), false).is_none());
}

#[test]
fn children_share_the_3d_space_only_directly_inside_their_parent() {
    let (fonts, _) = fonts();
    let parent = around(100.0, 75.0, 300.0, &effect::rotate3d(1.0, 0.0, 0.0, 30.0));
    let child = effect::mul3d(&effect::translate3d(0.0, 0.0, 50.0), &effect::rotate3d(0.0, 1.0, 0.0, 20.0));
    let build = |dl: &DisplayList| {
        let mut b = Builder::new(BuilderOptions::default());
        let f = b.build(dl, &fonts, 200, 150, 1.0);
        f.clips[f.instances[0].clip as usize].homography()
    };
    let near = |a: &effect::Homography, b: &effect::Homography| {
        // the same matrix up to its scale (i is made 1)
        a.iter().zip(b).all(|(x, y)| (x / a[8] - y / b[8]).abs() < 1e-3 * (1.0 + (y / b[8]).abs()))
    };
    let rect = |dl: &mut DisplayList| dl.rect(Rect::new(50.0, 40.0, 100.0, 70.0), 0.0, Fill::Solid(0xFF33_6699));
    let mut dl = DisplayList::new();
    dl.push_transform3d(parent, true, false, false);
    dl.push_transform3d(child, false, false, false);
    rect(&mut dl);
    dl.pop_transform();
    dl.pop_transform();
    let shared = effect::homography(&effect::mul3d(&parent, &child));
    let flat = effect::homography(&effect::mul3d(&effect::flatten3d(&parent), &child));
    assert!(!near(&shared, &flat));
    assert!(near(&build(&dl), &shared), "kept 3D: the two matrices multiplied");
    // made flat first
    let mut dl = DisplayList::new();
    dl.push_transform3d(parent, true, false, false);
    dl.push_transform3d(child, true, false, false);
    rect(&mut dl);
    dl.pop_transform();
    dl.pop_transform();
    assert!(near(&build(&dl), &flat), "flatten: the parent's plane first");
    // a clip between them makes the parent flat, as the CPU renderer does
    let mut dl = DisplayList::new();
    dl.push_transform3d(parent, true, false, false);
    dl.push_clip(Rect::new(0.0, 0.0, 200.0, 150.0), 0.0);
    dl.push_transform3d(child, false, false, false);
    rect(&mut dl);
    dl.pop_transform();
    dl.pop_clip();
    dl.pop_transform();
    assert!(near(&build(&dl), &flat));
    // a second child after the first one closed still shares the space
    let mut dl = DisplayList::new();
    dl.push_transform3d(parent, true, false, false);
    dl.push_transform3d(effect::IDENTITY3D, false, false, false);
    dl.pop_transform();
    dl.push_transform3d(child, false, false, false);
    rect(&mut dl);
    dl.pop_transform();
    dl.pop_transform();
    assert!(near(&build(&dl), &shared));
}
