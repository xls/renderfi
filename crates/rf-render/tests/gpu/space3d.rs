//! 3D transforms (`Cmd::PushTransform3d` with perspective) on a GPU backend
//! against fatmap, and against the matrix itself.
//!
//! fatmap draws what is inside a perspective flat and warps that picture
//! with bilinear reads, so its edges are about one pixel soft. The GPU
//! evaluates every shape per pixel and is sharp. So the two differ on
//! edges, and the limits here are loose there; flat areas must agree. The
//! tests that check positions do it against the matrix, exactly.
//!
//! Shared by the GPU backends, like `compare.rs`.

mod common;

use common::{CLEAR, Limits, compare, cpu, renderer};
use rf_render::effect::{self, FilterOp, Homography, Layer, Matrix3d, filter};
use rf_render::{DisplayList, Fill, GlyphInstance, Image, Radii, Rect, Surface};
use rf_text::{Font, FontCollection, FontId};
use std::sync::Arc;

/// Flat colours inside a perspective. Flat areas agree. Edges differ
/// (fatmap's are soft from its warp, about one pixel to each side): a few
/// percent of the pixels of these small pictures, which are mostly edge.
const WARPED: Limits = Limits { exact: 3, edge_fraction: 0.045, worst: 100 };

/// With text, a shadow, an image or a gradient inside: fatmap reads its flat
/// picture with a filter, the GPU reads sprites or evaluates the shape, so
/// soft content differs a little everywhere it changes.
const WARPED_SOFT: Limits = Limits { exact: 8, edge_fraction: 0.04, worst: 200 };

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

/// `m` applied around the point (cx, cy), seen from `distance` in front of
/// that point (CSS `perspective` with the origin there). 0: no perspective.
fn around(cx: f32, cy: f32, distance: f32, m: &Matrix3d) -> Matrix3d {
    let inner = effect::mul3d(&effect::perspective3d(distance), m);
    effect::mul3d(&effect::translate3d(cx, cy, 0.0), &effect::mul3d(&inner, &effect::translate3d(-cx, -cy, 0.0)))
}

fn rotate_y(degrees: f32) -> Matrix3d {
    effect::rotate3d(0.0, 1.0, 0.0, degrees)
}

fn rotate_x(degrees: f32) -> Matrix3d {
    effect::rotate3d(1.0, 0.0, 0.0, degrees)
}

/// A checkerboard of `cells x cells` squares of `cell` pixels, two opaque colours.
const CHECK: [u32; 2] = [0xFFE0_E0E0, 0xFF20_40A0];
fn checkerboard(cells: u32, cell: u32) -> Arc<Image> {
    let size = cells * cell;
    let pixels = (0..size * size).map(|i| CHECK[(((i % size) / cell + (i / size) / cell) % 2) as usize]).collect();
    Arc::new(Image::new(size, size, pixels))
}

fn draw(dl: &mut DisplayList, matrix: &Matrix3d, flatten: bool, content: impl FnOnce(&mut DisplayList)) {
    dl.push_transform3d(*matrix, flatten, false, false);
    content(dl);
    dl.pop_transform();
}

/// The straight colour of a pixel as r g b a.
fn rgba(s: &Surface, x: u32, y: u32) -> [i32; 4] {
    let p = s.pixel(x, y);
    [(p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF, p >> 24].map(|v| v as i32)
}

fn close(a: [i32; 4], color: u32, by: i32) -> bool {
    let b = [(color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF, color >> 24].map(|v| v as i32);
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= by)
}

/// The local point a pixel center shows, if it is in front of the eye.
fn local_of(h: &Homography, x: u32, y: u32) -> Option<(f32, f32)> {
    let back = effect::invert_homography(h)?;
    let (qx, qy, qw) = effect::homography_point(&back, x as f32 + 0.5, y as f32 + 0.5);
    let (qx, qy) = (qx / qw, qy / qw);
    // the same side of the eye as the plane's visible part
    (effect::homography_point(h, qx, qy).2 > 1e-4).then_some((qx, qy))
}

#[test]
fn a_card_turned_around_y_with_perspective() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let image = checkerboard(4, 12);
    for (i, (angle, scale)) in [(35.0, 1.0), (-50.0, 1.0), (25.0, 1.5)].into_iter().enumerate() {
        let m = around(200.0, 130.0, 500.0, &rotate_y(angle));
        // plain shapes: tight in flat areas
        let mut dl = DisplayList::new();
        draw(&mut dl, &m, true, |dl| {
            dl.rect(Rect::new(80.0, 50.0, 240.0, 160.0), 18.0, Fill::Solid(0xFF2A_6FB0));
            dl.border(Rect::new(80.0, 50.0, 240.0, 160.0), 18.0, 4.0, 0xFFF0_F0F0);
            dl.rect(Rect::new(110.0, 80.0, 80.0, 60.0), 0.0, Fill::Solid(0xFFE0_A030));
        });
        compare(&mut gpu, &format!("3d-card-y-{i}"), &dl, &fonts, (400.0 * scale) as u32, (260.0 * scale) as u32, scale, WARPED);
        // a shadow, a gradient, text and an image
        let mut dl = DisplayList::new();
        draw(&mut dl, &m, true, |dl| {
            dl.shadow(Rect::new(80.0, 58.0, 240.0, 160.0), 18.0, 16.0, 0xA000_0000);
            dl.rect(Rect::new(80.0, 50.0, 240.0, 160.0), 18.0, Fill::VerticalGradient(0xFF3A_7FC0, 0xFF1A_3F70));
            dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "Card flip", 104.0, 100.0, 28.0));
            dl.image(Rect::new(240.0, 130.0, 48.0, 48.0), image.clone());
        });
        compare(&mut gpu, &format!("3d-card-y-soft-{i}"), &dl, &fonts, (400.0 * scale) as u32, (260.0 * scale) as u32, scale, WARPED_SOFT);
    }
}

#[test]
fn a_card_turned_around_x_is_narrower_at_the_far_edge() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    let m = around(150.0, 100.0, 300.0, &rotate_x(50.0));
    let mut dl = DisplayList::new();
    draw(&mut dl, &m, true, |dl| dl.rect(Rect::new(50.0, 20.0, 200.0, 160.0), 0.0, Fill::Solid(0xFFD0_4040)));
    compare(&mut gpu, "3d-card-x", &dl, &fonts, 300, 200, 1.0, WARPED);
    let got = gpu.render_to_surface(&dl, &fonts, 300, 200, 1.0, CLEAR).unwrap();
    // rotateX(50deg): the top edge goes away from the eye, the bottom edge comes closer
    let width = |y: u32| (0..300).filter(|&x| close(rgba(&got, x, y), 0xFFD0_4040, 3)).count();
    let h = effect::homography(&m);
    let (top, bottom) = (effect::map_point3d(&h, 150.0, 20.0).unwrap().1, effect::map_point3d(&h, 150.0, 180.0).unwrap().1);
    let (near_top, near_bottom) = (width(top as u32 + 3), width(bottom as u32 - 3));
    assert!(near_top + 20 < near_bottom, "top {near_top}, bottom {near_bottom}");
    // each edge is where the matrix puts it
    for (y_local, y_row) in [(20.0f32, top as u32 + 3), (180.0, bottom as u32 - 3)] {
        let (l, r) = (effect::map_point3d(&h, 50.0, y_local).unwrap().0, effect::map_point3d(&h, 250.0, y_local).unwrap().0);
        let want = r - l;
        assert!((width(y_row) as f32 - want).abs() < want * 0.04 + 2.0, "row {y_row}: {} wide, the matrix says {want}", width(y_row));
    }
}

#[test]
fn flat_children_of_a_parent_with_perspective() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    // CSS: the parent has `perspective`, each child its own rotateY
    let parent = around(200.0, 100.0, 400.0, &effect::IDENTITY3D);
    let child = |cx: f32, angle: f32| {
        let turn = rotate_y(angle);
        effect::mul3d(&effect::translate3d(cx, 100.0, 0.0), &effect::mul3d(&turn, &effect::translate3d(-cx, -100.0, 0.0)))
    };
    let mut dl = DisplayList::new();
    dl.push_transform3d(parent, true, false, false);
    for (cx, angle, color) in [(110.0, 40.0, 0xFF30_A060), (290.0, -40.0, 0xFFA0_6030)] {
        // `flatten: false`: the child is in the parent's 3D space
        draw(&mut dl, &child(cx, angle), false, |dl| {
            dl.rect(Rect::new(cx - 70.0, 30.0, 140.0, 140.0), 10.0, Fill::Solid(color));
            dl.border(Rect::new(cx - 70.0, 30.0, 140.0, 140.0), 10.0, 3.0, 0xFFFF_FFFF);
        });
    }
    dl.pop_transform();
    compare(&mut gpu, "3d-two-children", &dl, &fonts, 400, 200, 1.0, WARPED);

    // The same with the matrices multiplied by hand: the same picture.
    let shared = gpu.render_to_surface(&dl, &fonts, 400, 200, 1.0, CLEAR).unwrap();
    let mut by_hand = DisplayList::new();
    for (cx, angle, color) in [(110.0, 40.0, 0xFF30_A060), (290.0, -40.0, 0xFFA0_6030)] {
        draw(&mut by_hand, &effect::mul3d(&parent, &child(cx, angle)), true, |dl| {
            dl.rect(Rect::new(cx - 70.0, 30.0, 140.0, 140.0), 10.0, Fill::Solid(color));
            dl.border(Rect::new(cx - 70.0, 30.0, 140.0, 140.0), 10.0, 3.0, 0xFFFF_FFFF);
        });
    }
    let multiplied = gpu.render_to_surface(&by_hand, &fonts, 400, 200, 1.0, CLEAR).unwrap();
    common::compare_surfaces("3d-two-children-by-hand", &multiplied, &shared, Limits { exact: 1, edge_fraction: 0.0005, worst: 8 });

    // A child that is made flat first (`flatten: true`) does not tilt with
    // a tilted parent's depth: it differs from the shared space.
    let tilted = around(200.0, 100.0, 400.0, &rotate_x(40.0));
    let picture = |gpu: &mut crate::backend::Gpu, flatten: bool| {
        let mut dl = DisplayList::new();
        dl.push_transform3d(tilted, true, false, false);
        draw(&mut dl, &child(200.0, 60.0), flatten, |dl| dl.rect(Rect::new(130.0, 30.0, 140.0, 140.0), 0.0, Fill::Solid(0xFF30_A060)));
        dl.pop_transform();
        compare(gpu, if flatten { "3d-flat-child" } else { "3d-kept-child" }, &dl, &fonts, 400, 200, 1.0, WARPED);
        gpu.render_to_surface(&dl, &fonts, 400, 200, 1.0, CLEAR).unwrap()
    };
    let (kept, flat) = (picture(&mut gpu, false), picture(&mut gpu, true));
    let differ = kept.rows().flatten().zip(flat.rows().flatten()).filter(|(a, b)| a != b).count();
    assert!(differ > 500, "flat and kept 3D give the same picture ({differ} pixels differ)");
}

#[test]
fn a_chain_that_keeps_3d_is_the_multiplied_matrix() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    let a = around(160.0, 110.0, 350.0, &rotate_y(30.0));
    let b = effect::mul3d(&effect::translate3d(0.0, 0.0, 40.0), &rotate_x(25.0));
    let c = effect::mul3d(&effect::translate3d(160.0, 110.0, 0.0), &effect::mul3d(&rotate_y(-20.0), &effect::translate3d(-160.0, -110.0, 0.0)));
    let content = |dl: &mut DisplayList| {
        dl.rect(Rect::new(70.0, 40.0, 180.0, 140.0), 14.0, Fill::Solid(0xFF80_50C0));
        dl.rect(Rect::new(100.0, 70.0, 60.0, 40.0), 0.0, Fill::Solid(0xFFF0_E040));
    };
    let mut chain = DisplayList::new();
    chain.push_transform3d(a, true, false, false);
    chain.push_transform3d(b, false, false, false);
    chain.push_transform3d(c, false, false, false);
    content(&mut chain);
    (0..3).for_each(|_| chain.pop_transform());
    let mut one = DisplayList::new();
    draw(&mut one, &effect::mul3d(&a, &effect::mul3d(&b, &c)), true, content);
    compare(&mut gpu, "3d-chain", &chain, &fonts, 320, 220, 1.0, WARPED);
    let (chain, one) = (gpu.render_to_surface(&chain, &fonts, 320, 220, 1.0, CLEAR).unwrap(), gpu.render_to_surface(&one, &fonts, 320, 220, 1.0, CLEAR).unwrap());
    common::compare_surfaces("3d-chain-one-matrix", &one, &chain, Limits { exact: 1, edge_fraction: 0.0005, worst: 8 });

    // Turns that undo each other leave a plain 2D picture: sharp, as without 3D.
    let mut undone = DisplayList::new();
    undone.push_transform3d(rotate_y(40.0), true, false, false);
    undone.push_transform3d(rotate_y(-40.0), false, false, false);
    content(&mut undone);
    (0..2).for_each(|_| undone.pop_transform());
    let mut plain = DisplayList::new();
    content(&mut plain);
    let (undone, plain) = (gpu.render_to_surface(&undone, &fonts, 320, 220, 1.0, CLEAR).unwrap(), gpu.render_to_surface(&plain, &fonts, 320, 220, 1.0, CLEAR).unwrap());
    common::compare_surfaces("3d-undone", &plain, &undone, Limits { exact: 1, edge_fraction: 0.002, worst: 40 });
}

#[test]
fn a_hidden_back_face_shows_nothing() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    let picture = |gpu: &mut crate::backend::Gpu, angle: f32, hidden: bool, name: &str| {
        let mut dl = DisplayList::new();
        dl.push_transform3d(around(100.0, 80.0, 300.0, &rotate_y(angle)), true, hidden, false);
        dl.rect(Rect::new(30.0, 20.0, 140.0, 120.0), 8.0, Fill::Solid(0xFF40_C080));
        dl.pop_transform();
        compare(gpu, name, &dl, &fonts, 200, 160, 1.0, WARPED);
        gpu.render_to_surface(&dl, &fonts, 200, 160, 1.0, CLEAR).unwrap()
    };
    let drawn = |s: &Surface| s.rows().flatten().filter(|&&p| p != CLEAR).count();
    // turned away: nothing when the back is hidden, the mirrored card when not
    assert_eq!(drawn(&picture(&mut gpu, 150.0, true, "3d-back-hidden")), 0);
    assert!(drawn(&picture(&mut gpu, 150.0, false, "3d-back-shown")) > 5000);
    // facing the eye: drawn either way
    assert!(drawn(&picture(&mut gpu, 30.0, true, "3d-front")) > 5000);
    // a 2D mirror shows the back too
    let mut dl = DisplayList::new();
    dl.push_transform3d(effect::from_2d(&[-1.0, 0.0, 0.0, 1.0, 200.0, 0.0]), true, true, false);
    dl.rect(Rect::new(30.0, 20.0, 140.0, 120.0), 8.0, Fill::Solid(0xFF40_C080));
    dl.pop_transform();
    assert_eq!(drawn(&gpu.render_to_surface(&dl, &fonts, 200, 160, 1.0, CLEAR).unwrap()), 0);
}

#[test]
fn a_card_partly_behind_the_eye_is_cut_there() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    // The eye is 120 in front of the middle. The card is 600 wide and turns
    // 70 degrees: its near end is far behind the eye. The corner (0, 0) of
    // the local pixels is behind the eye too (i of the matrix is negative).
    for (i, angle) in [70.0f32, -70.0, 85.0].into_iter().enumerate() {
        let m = around(300.0, 150.0, 120.0, &rotate_y(angle));
        let h = effect::homography(&m);
        let card = Rect::new(0.0, 60.0, 600.0, 180.0);
        let mut dl = DisplayList::new();
        draw(&mut dl, &m, true, |dl| dl.rect(card, 0.0, Fill::Solid(0xFF30_90E0)));
        compare(&mut gpu, &format!("3d-behind-eye-{i}"), &dl, &fonts, 600, 300, 1.0, Limits { edge_fraction: 0.004, ..WARPED });
        let got = gpu.render_to_surface(&dl, &fonts, 600, 300, 1.0, CLEAR).unwrap();
        // every pixel is the card exactly where the matrix says the card is
        let (mut inside, mut outside) = (0, 0);
        for y in (2..300).step_by(7) {
            for x in (2..600).step_by(7) {
                let on_card = local_of(&h, x, y).map(|(qx, qy)| {
                    let d = (qx - card.x).min(card.x + card.width - qx).min(qy - card.y).min(card.y + card.height - qy);
                    // how many local pixels one screen pixel is here, at least
                    d
                });
                let color = rgba(&got, x, y);
                match on_card {
                    // well inside the card (the local pixels are large near the eye)
                    Some(d) if d > 40.0 => {
                        inside += 1;
                        assert!(close(color, 0xFF30_90E0, 2), "pixel {x},{y} should be the card, is {color:?} (angle {angle})");
                    }
                    Some(d) if d > -40.0 => {}
                    _ => {
                        outside += 1;
                        assert!(close(color, CLEAR, 2), "pixel {x},{y} should be empty, is {color:?} (angle {angle})");
                    }
                }
            }
        }
        assert!(inside > 100 && outside > 100, "{inside} inside, {outside} outside");
    }
}

#[test]
fn an_image_is_read_with_correct_perspective() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, _) = fonts();
    let (cells, cell) = (8u32, 24u32);
    let image = checkerboard(cells, cell);
    let side = (cells * cell) as f32;
    for (i, m) in [around(160.0, 140.0, 260.0, &rotate_y(55.0)), around(160.0, 140.0, 220.0, &effect::mul3d(&rotate_x(-40.0), &rotate_y(30.0)))].into_iter().enumerate() {
        let h = effect::homography(&m);
        let at = (64.0, 44.0);
        let mut dl = DisplayList::new();
        draw(&mut dl, &m, true, |dl| dl.image(Rect::new(at.0, at.1, side, side), image.clone()));
        compare(&mut gpu, &format!("3d-checkerboard-{i}"), &dl, &fonts, 320, 280, 1.0, WARPED_SOFT);
        let got = gpu.render_to_surface(&dl, &fonts, 320, 280, 1.0, CLEAR).unwrap();
        // Each pixel that is well inside a square has that square's colour.
        // Texture coordinates interpolated without the division by w would
        // put the squares in the wrong places.
        let mut checked = [0, 0];
        for y in 1..280 {
            for x in 1..320 {
                let Some((qx, qy)) = local_of(&h, x, y) else { continue };
                let (u, v) = (qx - at.0, qy - at.1);
                if u < 0.0 || v < 0.0 || u >= side || v >= side {
                    continue;
                }
                // far enough from the square's edges for the filter (squares get small far away)
                let edge = |t: f32| (t % cell as f32).min(cell as f32 - t % cell as f32);
                if edge(u) < 5.0 || edge(v) < 5.0 {
                    continue;
                }
                let which = ((u as u32 / cell + v as u32 / cell) % 2) as usize;
                checked[which] += 1;
                let color = rgba(&got, x, y);
                assert!(close(color, CHECK[which], 3), "pixel {x},{y} shows {color:?}, square {which} at local {u},{v} (matrix {i})");
            }
        }
        assert!(checked[0] > 1500 && checked[1] > 1500, "{checked:?}");
    }
}

#[test]
fn layers_clips_and_transforms_inside_perspective() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let m = around(180.0, 120.0, 420.0, &rotate_y(-38.0));
    // group opacity: two shapes that overlap fade as one picture
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 100.0, 360.0, 40.0), 0.0, Fill::Solid(0xFFC0_C0C0));
    draw(&mut dl, &m, true, |dl| {
        let mut layer = Layer::new(Rect::new(60.0, 40.0, 240.0, 160.0));
        layer.opacity = 0.6;
        dl.push_layer(layer);
        dl.rect(Rect::new(60.0, 40.0, 160.0, 110.0), 0.0, Fill::Solid(0xFFD0_3030));
        dl.rect(Rect::new(140.0, 90.0, 160.0, 110.0), 0.0, Fill::Solid(0xFF30_30D0));
        dl.pop_layer();
    });
    compare(&mut gpu, "3d-layer-opacity", &dl, &fonts, 360, 240, 1.0, WARPED_SOFT);

    // a blurred layer and a backdrop filter under the tilted box
    let mut dl = DisplayList::new();
    for i in 0..9 {
        dl.rect(Rect::new(i as f32 * 40.0, 0.0, 20.0, 240.0), 0.0, Fill::Solid(0xFFE0_B040));
    }
    draw(&mut dl, &m, true, |dl| {
        dl.backdrop(Rect::new(60.0, 40.0, 240.0, 70.0), Radii::uniform(12.0), filter([FilterOp::Blur(4.0)]), None);
        let mut layer = Layer::new(Rect::new(60.0, 130.0, 240.0, 70.0));
        layer.filter = Some(filter([FilterOp::Blur(3.0)]));
        dl.push_layer(layer);
        dl.rect(Rect::new(80.0, 145.0, 200.0, 40.0), 8.0, Fill::Solid(0xFF30_C0A0));
        dl.pop_layer();
    });
    compare(&mut gpu, "3d-layer-blur-backdrop", &dl, &fonts, 360, 240, 1.0, Limits { exact: 10, edge_fraction: 0.002, worst: 20 });

    // a rounded clip pushed inside the perspective, with a 2D turn inside it
    let mut dl = DisplayList::new();
    draw(&mut dl, &m, true, |dl| {
        dl.push_clip(Rect::new(70.0, 40.0, 220.0, 160.0), 40.0);
        dl.rect(Rect::new(40.0, 20.0, 280.0, 200.0), 0.0, Fill::Solid(0xFF40_70B0));
        dl.push_transform([0.966, 0.259, -0.259, 0.966, 60.0, -40.0], false);
        dl.rect(Rect::new(60.0, 90.0, 260.0, 50.0), 0.0, Fill::Solid(0xFFE0_D050));
        dl.glyphs(0xFF10_1010, text(&fonts, font, "Clipped", 110.0, 125.0, 26.0));
        dl.pop_transform();
        dl.pop_clip();
    });
    compare(&mut gpu, "3d-rounded-clip", &dl, &fonts, 360, 240, 1.0, WARPED_SOFT);
    let got = gpu.render_to_surface(&dl, &fonts, 360, 240, 1.0, CLEAR).unwrap();
    // the clip's corners are round: the corner of its box is empty, a point inside the arc is not
    let h = effect::homography(&m);
    let pixel = |x: f32, y: f32| {
        let (px, py) = effect::map_point3d(&h, x, y).unwrap();
        rgba(&got, px as u32, py as u32)
    };
    assert!(close(pixel(74.0, 44.0), CLEAR, 2), "the corner of the clip's box is cut off: {:?}", pixel(74.0, 44.0));
    assert!(close(pixel(90.0, 60.0), 0xFF40_70B0, 2), "inside the round corner: {:?}", pixel(90.0, 60.0));
    assert!(close(pixel(180.0, 44.0), 0xFF40_70B0, 2), "the straight edge: {:?}", pixel(180.0, 44.0));

    // a rounded clip from outside stays round around the tilted content
    let mut dl = DisplayList::new();
    dl.push_clip(Rect::new(60.0, 30.0, 240.0, 180.0), 50.0);
    draw(&mut dl, &m, true, |dl| dl.rect(Rect::new(0.0, 0.0, 360.0, 240.0), 0.0, Fill::Solid(0xFF90_50A0)));
    dl.pop_clip();
    compare(&mut gpu, "3d-clip-outside", &dl, &fonts, 360, 240, 1.0, WARPED);
}

#[test]
fn an_animating_perspective_keeps_its_sprites() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    let mut sprites = Vec::new();
    for angle in [10.0, 25.0, 40.0] {
        let mut dl = DisplayList::new();
        dl.push_transform3d(around(150.0, 60.0, 300.0, &rotate_y(angle)), true, false, true);
        dl.rect(Rect::new(30.0, 20.0, 240.0, 80.0), 6.0, Fill::Solid(0xFF30_3840));
        dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "Turning text", 50.0, 70.0, 24.0));
        dl.pop_transform();
        compare(&mut gpu, &format!("3d-animating-{angle}"), &dl, &fonts, 300, 120, 1.0, WARPED_SOFT);
        sprites.push(gpu.stats().build.sprites_drawn);
    }
    // the glyphs are drawn once, upright, and read through every matrix
    assert_eq!(sprites[1..], [0, 0], "sprites drawn per frame: {sprites:?}");
}

/// A kept, blurred layer in an animating perspective, scrolled by parts
/// of a pixel (as the UI does: the box and the matrix both move). The
/// picture is drawn once and only put at the new place, and every frame
/// still looks as fatmap draws it.
#[test]
fn a_kept_layer_in_perspective_moves_by_parts_of_a_pixel() {
    let Some(mut gpu) = renderer() else { return };
    let (fonts, font) = fonts();
    for (i, dy) in [0.0, 0.3, 0.75, 2.5, -1.4].into_iter().enumerate() {
        let mut dl = DisplayList::new();
        dl.push_transform3d(around(150.0, 60.0 - dy, 300.0, &rotate_y(25.0)), true, false, true);
        let mut layer = Layer::new(Rect::new(30.0, 20.0 - dy, 240.0, 80.0));
        (layer.filter, layer.cache) = (Some(filter([FilterOp::Blur(2.0)])), Some((7, 1)));
        dl.push_layer(layer);
        dl.rect(Rect::new(40.0, 30.0 - dy, 220.0, 60.0), 6.0, Fill::Solid(0xFF30_6080));
        dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "Soft text", 60.0, 70.0 - dy, 24.0));
        dl.pop_layer();
        dl.pop_transform();
        compare(&mut gpu, &format!("3d-kept-layer-{i}"), &dl, &fonts, 300, 120, 1.0, WARPED_SOFT);
        let b = gpu.stats().build;
        if i > 0 {
            assert_eq!((b.layers_drawn, b.layers_reused, b.effect_passes), (0, 1, 0), "frame {i} (moved by {dy}): the kept picture, moved");
        }
    }
}

// ---- planes of one 3D space that cross (rf_render::bsp) ---------------------------

/// One opaque box in a 3D space: its matrix, the box and its colour.
type Plane = (Matrix3d, Rect, u32);

/// A display list for boxes in one 3D space. The planes are painted in
/// the order of `rf_render::bsp::paint_order`. A part of a plane is drawn
/// the way the UI does it: the plane inside a push with the part's cut
/// and no transform of its own.
fn space_list(planes: &[Plane]) -> (DisplayList, rf_render::bsp::Order) {
    use rf_render::bsp::{Quad, paint_order};
    let quads: Vec<Quad> = planes.iter().map(|(m, r, _)| Quad { matrix: *m, rect: [r.x, r.y, r.width, r.height] }).collect();
    let order = paint_order(&quads, effect::MAX_CUT);
    let mut dl = DisplayList::new();
    for part in &order.parts {
        let (m, r, color) = &planes[part.plane as usize];
        if part.cut.is_some() {
            dl.cmds.push(rf_render::Cmd::PushTransform3d { matrix: effect::IDENTITY3D, flatten: true, backface_hidden: false, animating: false, cut: part.cut.clone() });
        }
        draw(&mut dl, m, part.cut.is_none(), |dl| dl.rect(*r, 0.0, Fill::Solid(*color)));
        if part.cut.is_some() {
            dl.pop_transform();
        }
    }
    (dl, order)
}

/// The plane that is nearest to the eye at the middle of the pixel (x, y).
/// `None`: the pixel is on an edge or on a line where two planes meet
/// (another plane, or none, is the nearest less than `room` pixels away).
fn nearest_plane(planes: &[Plane], x: u32, y: u32, room: f32) -> Option<Option<usize>> {
    let at = |x: f32, y: f32| {
        let mut best: Option<(f32, usize)> = None;
        for (i, (m, r, _)) in planes.iter().enumerate() {
            if let Some((depth, (lx, ly))) = rf_render::bsp::depth_under(m, x, y)
                && lx > r.x
                && ly > r.y
                && lx < r.x + r.width
                && ly < r.y + r.height
                && best.is_none_or(|b| depth > b.0)
            {
                best = Some((depth, i));
            }
        }
        best.map(|b| b.1)
    };
    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
    let here = at(cx, cy);
    let steps = [-room, 0.0, room];
    steps.iter().all(|dx| steps.iter().all(|dy| at(cx + dx, cy + dy) == here)).then_some(here)
}

/// Every pixel of `picture` that is clear of edges shows the plane that is
/// nearest to the eye there. Returns how many pixels showed each plane.
fn shows_the_nearest(name: &str, picture: &Surface, planes: &[Plane]) -> Vec<usize> {
    let mut shown = vec![0; planes.len()];
    for y in 0..picture.height() {
        for x in 0..picture.width() {
            let Some(nearest) = nearest_plane(planes, x, y, 2.5) else { continue };
            let want = nearest.map_or(CLEAR, |i| planes[i].2);
            assert!(close(rgba(picture, x, y), want, 3), "{name}: pixel {x} {y} is {:?}, the nearest plane there is {nearest:?}", rgba(picture, x, y));
            if let Some(i) = nearest {
                shown[i] += 1;
            }
        }
    }
    shown
}

/// Hard edges on the lines where planes meet: the two renderers may put a
/// pixel on different sides there, and fatmap's outer edges are soft.
const CROSSING: Limits = Limits { exact: 3, edge_fraction: 0.05, worst: 255 };

#[test]
fn planes_that_cross_are_drawn_in_parts_from_back_to_front() {
    let (red, blue, green) = (0xFFD0_3030, 0xFF30_50D0, 0xFF30_B050);
    let card = Rect::new(60.0, 40.0, 120.0, 120.0);
    let turn = |eye: f32, m: Matrix3d| around(120.0, 100.0, eye, &m);
    // two planes at several angles, with and without perspective, around
    // both axes, and three planes at once
    let mut cases: Vec<(String, Vec<Plane>)> = Vec::new();
    for (a, b) in [(20.0, -20.0), (45.0, -45.0), (70.0, -70.0), (10.0, -60.0), (35.0, 0.0)] {
        for eye in [400.0, 0.0] {
            cases.push((format!("cross-y-{a}-{b}-eye{eye}"), vec![(turn(eye, rotate_y(a)), card, red), (turn(eye, rotate_y(b)), card, blue)]));
        }
    }
    cases.push(("cross-x".into(), vec![(turn(500.0, rotate_x(40.0)), card, red), (turn(500.0, rotate_x(-25.0)), card, blue)]));
    cases.push(("cross-xy".into(), vec![(turn(500.0, rotate_x(50.0)), card, red), (turn(500.0, rotate_y(-50.0)), card, blue)]));
    let tilted = effect::mul3d(&effect::translate3d(15.0, 10.0, 0.0), &effect::rotate3d(1.0, 0.4, 0.0, 55.0));
    cases.push(("cross-three".into(), vec![(turn(500.0, rotate_y(40.0)), card, red), (turn(500.0, rotate_y(-40.0)), card, blue), (turn(500.0, tilted), card, green)]));
    let mut gpu = renderer();
    for (name, planes) in &cases {
        let (list, order) = space_list(planes);
        assert!(order.crossing && order.parts.len() > planes.len(), "{name}: {:?}", order.parts);
        // the CPU: each side of every line shows the plane that is nearer
        let want = cpu(&list, 240, 200);
        let shown = shows_the_nearest(&format!("{name} (cpu)"), &want, planes);
        assert!(shown.iter().all(|n| *n > 150), "{name}: every plane shows: {shown:?}");
        // the GPU: the same, and close to the CPU's picture
        let Some(gpu) = gpu.as_mut() else { continue };
        let got = gpu.render_to_surface(&list, &FontCollection::new(), 240, 200, 1.0, CLEAR).expect("the GPU renders");
        assert_eq!(shows_the_nearest(&format!("{name} (gpu)"), &got, planes), shown);
        common::compare_surfaces(name, &want, &got, CROSSING);
    }
}

#[test]
fn the_parts_of_a_plane_meet_with_no_gap() {
    // A plane that lets the ground show through is cut in two by a plane
    // that draws nothing. Every pixel of the cut plane is drawn once, so
    // the picture is the one of the plane alone. A gap, or a pixel drawn
    // twice, would show as a line.
    let card = Rect::new(60.0, 40.0, 120.0, 120.0);
    let half = 0x8030_50D0;
    let mut gpu = renderer();
    for (i, (a, b)) in [(33.0, -41.0), (12.0, -67.0), (58.0, 3.0)].into_iter().enumerate() {
        let (plane, knife) = (around(120.0, 100.0, 450.0, &rotate_y(a)), around(120.0, 100.0, 450.0, &effect::mul3d(&rotate_x(20.0), &rotate_y(b))));
        // (of two planes that cut each other, the first one stays whole)
        let planes = [(knife, card, 0x0000_0000), (plane, card, half)];
        let (list, order) = space_list(&planes);
        assert_eq!(order.parts.iter().filter(|p| p.plane == 1).count(), 2, "the plane is in two parts: {:?}", order.parts);
        // the plane alone, drawn the same way, with a cut that keeps all of it
        let mut alone = DisplayList::new();
        let all = Box::new([[1.0, 0.0, 1.0e6], effect::NO_CUT, effect::NO_CUT, effect::NO_CUT]);
        alone.cmds.push(rf_render::Cmd::PushTransform3d { matrix: effect::IDENTITY3D, flatten: true, backface_hidden: false, animating: false, cut: Some(all) });
        draw(&mut alone, &plane, false, |dl| dl.rect(card, 0.0, Fill::Solid(half)));
        alone.pop_transform();
        let (cut, whole) = (cpu(&list, 240, 200), cpu(&alone, 240, 200));
        assert!(cut.rows().zip(whole.rows()).all(|(a, b)| a == b), "case {i}: the CPU draws every pixel of the two parts once");
        let Some(gpu) = gpu.as_mut() else { continue };
        let mut render = |list: &DisplayList| gpu.render_to_surface(list, &FontCollection::new(), 240, 200, 1.0, CLEAR).expect("the GPU renders");
        let (cut, whole) = (render(&list), render(&alone));
        assert!(cut.rows().zip(whole.rows()).all(|(a, b)| a == b), "case {i}: the GPU draws every pixel of the two parts once");
    }
}
