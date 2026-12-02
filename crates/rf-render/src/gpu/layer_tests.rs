//! Tests for effect layers in the frame builder (`layers.rs`). They need no GPU.

use super::tests::{fonts, text};
use super::*;
use crate::effect::{BlendMode, ColorMatrix, FilterOp, Layer, filter};
use crate::styled::Radii;

fn in_layer(dl: &mut DisplayList, bounds: Rect, set: impl FnOnce(&mut Layer), content: impl FnOnce(&mut DisplayList)) {
    let mut layer = Layer::new(bounds);
    set(&mut layer);
    dl.push_layer(layer);
    content(dl);
    dl.pop_layer();
}

/// Check what must hold for the steps of any frame. Returns the target of
/// each `Step::Draw`.
fn check_steps(f: &Frame) -> Vec<Option<u32>> {
    let mut seen = vec![0u32; f.instances.len()];
    let mut next_batch = 0;
    let mut targets = Vec::new();
    // what was drawn into each pool slot so far: a step may only read those
    let mut drawn = vec![false; f.layers.len()];
    for step in f.steps {
        match *step {
            Step::Draw { target, first, count, size, .. } => {
                assert_eq!(first, next_batch, "the steps use the batches in order");
                next_batch = first + count;
                for b in &f.batches[first as usize..(first + count) as usize] {
                    for i in b.first..b.first + b.count {
                        seen[i as usize] += 1;
                    }
                    for page in [b.mask_page, b.color_page] {
                        if let PageRef::Layer(slot) = PageRef::of(page) {
                            assert!(drawn[slot], "a step reads a pool texture that no earlier step drew");
                            assert_ne!(Some(slot as u32), target, "a step reads the texture it draws into");
                        }
                    }
                    let effect_instances = b.count > 0 && f.instances[b.first as usize..(b.first + b.count) as usize].iter().all(|i| i.kind & 0xFF >= KIND_LAYER);
                    assert_eq!(b.effect != Effect::None, effect_instances, "effect instances have batches of their own");
                }
                if let Some(slot) = target {
                    let t = f.layers[slot as usize];
                    assert_eq!(size, [t.width, t.height]);
                    assert!(t.width > 0 && t.width.is_multiple_of(64) && t.height.is_multiple_of(64));
                    drawn[slot as usize] = true;
                }
                targets.push(target);
            }
            Step::Copy { from, to, rect, .. } => {
                assert!(drawn[from as usize] && from != to);
                let (a, b) = (f.layers[from as usize], f.layers[to as usize]);
                assert!(rect[2] <= a.width && rect[3] <= a.height && rect[2] - rect[0] <= b.width && rect[3] - rect[1] <= b.height);
                drawn[to as usize] = true;
            }
        }
    }
    assert_eq!(next_batch as usize, f.batches.len());
    assert!(seen.iter().all(|n| *n == 1), "every instance is in one batch of one step");
    targets
}

#[test]
fn a_frame_without_effects_is_one_step_with_the_same_batches() {
    let (fonts, font) = fonts();
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(10.0, 20.0, 30.0, 40.0), 4.0, Fill::Solid(0xFF11_2233));
    dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "plain", 10.0, 50.0, 16.0));
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &fonts, 200, 200, 1.0);
    assert_eq!(f.steps, &[Step::Draw { target: None, first: 0, count: 1, clear: Clear::Frame, size: [200, 200] }]);
    assert!(f.layers.is_empty());
    assert_eq!(crate::gpu::tests::unmeasured(f.batches), [Batch { first: 0, count: 6, mask_page: 0, color_page: NO_PAGE, transformed: false, lcd: false, effect: Effect::None, bounds: crate::gpu::NOTHING }]);
    assert_eq!(b.stats().steps, 1);
    // a layer with nothing to show adds nothing
    in_layer(&mut dl, Rect::new(0.0, 0.0, 50.0, 50.0), |l| l.opacity = 0.0, |dl| dl.rect(Rect::new(0.0, 0.0, 5.0, 5.0), 0.0, Fill::Solid(0xFFFF_FFFF)));
    in_layer(&mut dl, Rect::new(500.0, 0.0, 50.0, 50.0), |l| l.opacity = 0.5, |dl| dl.rect(Rect::new(500.0, 0.0, 5.0, 5.0), 0.0, Fill::Solid(0xFFFF_FFFF)));
    let f = b.build(&dl, &fonts, 200, 200, 1.0);
    assert_eq!((f.steps.len(), f.instances.len(), f.batches.len()), (1, 6, 1));
}

#[test]
fn a_layer_is_a_step_of_its_own_before_the_frames() {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 200.0, 100.0), 0.0, Fill::Solid(0xFF10_2030));
    in_layer(&mut dl, Rect::new(10.5, 10.5, 100.0, 50.0), |l| l.opacity = 0.5, |dl| {
        dl.rect(Rect::new(10.5, 10.5, 60.0, 30.0), 0.0, Fill::Solid(0xFFFF_0000));
        // a layer inside: its step comes first
        in_layer(dl, Rect::new(40.0, 20.0, 40.0, 30.0), |l| l.opacity = 0.25, |dl| dl.rect(Rect::new(40.0, 20.0, 40.0, 30.0), 0.0, Fill::Solid(0xFF00_FF00)));
    });
    dl.rect(Rect::new(0.0, 80.0, 20.0, 20.0), 0.0, Fill::Solid(0xFF00_00FF));
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 400, 200, 2.0);
    let targets = check_steps(&f);
    assert_eq!(targets.len(), 3);
    assert!(targets[0].is_some() && targets[1].is_some() && targets[0] != targets[1] && targets[2].is_none());
    // the outer layer: 21..221 x 21..121 device pixels, in a 256 x 128 texture
    let outer = targets[1].unwrap() as usize;
    assert_eq!(f.layers[outer], LayerTexture { width: 256, height: 128 });
    // its content is drawn from the texture's corner
    let Step::Draw { first, .. } = f.steps[1] else { panic!() };
    let content = f.instances[f.batches[first as usize].first as usize];
    assert_eq!((content.rect, content.color0), ([0.0, 0.0, 120.0, 60.0], 0xFFFF_0000));
    // the frame: the rect, the layer's picture with the opacity, the rect after it
    let Step::Draw { first, count, clear, .. } = f.steps[2] else { panic!() };
    assert_eq!(clear, Clear::Frame);
    let frame: Vec<&Batch> = f.batches[first as usize..(first + count) as usize].iter().filter(|b| b.count > 0).collect();
    assert_eq!(frame.iter().map(|b| b.effect).collect::<Vec<_>>(), [Effect::None, Effect::Over, Effect::None]);
    let put = f.instances[frame[1].first as usize];
    assert_eq!((put.kind, put.rect, put.color0), (KIND_LAYER, [21.0, 21.0, 221.0, 121.0], 0x80FF_FFFF));
    assert_eq!(PageRef::of(frame[1].color_page), PageRef::Layer(outer));
    assert_eq!(PipelineKind::of(frame[1]), PipelineKind::Effects);
    // its parameters: texel = pixel - (21, 21), and the texels that count
    let p = f.clips[put.uv[0] as usize];
    assert_eq!((p.bounds, p.round), ([1.0, 1.0, -21.0, -21.0], [0.0, 0.0, 200.0, 100.0]));

    // text in a layer is not LCD text, and a transform around the layer puts it through the shader
    let (fonts, font) = fonts();
    let mut dl = DisplayList::new();
    dl.push_transform([0.0, 1.0, -1.0, 0.0, 100.0, 0.0], false);
    in_layer(&mut dl, Rect::new(0.0, 0.0, 80.0, 40.0), |l| l.opacity = 0.5, |dl| dl.glyphs(0xFFFF_FFFF, text(&fonts, font, "gray", 4.0, 30.0, 16.0)));
    dl.pop_transform();
    b.set_lcd(true);
    let f = b.build(&dl, &fonts, 200, 100, 1.0);
    check_steps(&f);
    assert!(f.instances.iter().all(|i| i.kind != KIND_LCD));
    let put = f.instances.last().unwrap();
    assert_eq!((put.kind, put.rect), (KIND_LAYER | KIND_LOCAL, [0.0, 0.0, 80.0, 40.0]));
    assert!(f.batches.iter().any(|b| b.effect == Effect::Over && b.transformed));
}

#[test]
fn filter_passes_use_pool_textures_again() {
    let mut dl = DisplayList::new();
    let r = Rect::new(20.0, 20.0, 100.0, 60.0);
    // sigma 20: halved three times, then across and down; then a matrix
    let ops = filter([FilterOp::Blur(20.0), FilterOp::Color(ColorMatrix::saturate(2.0))]);
    in_layer(&mut dl, r, |l| l.filter = Some(ops), |dl| dl.rect(r, 0.0, Fill::Solid(0xFFFF_0000)));
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 400, 300, 1.0);
    let targets = check_steps(&f);
    // content, 3 halvings, 2 blur passes, the frame
    assert_eq!(targets.len(), 7);
    let kind_of = |s: &Step| if let Step::Draw { first, .. } = s { f.instances[f.batches[*first as usize].first as usize].kind } else { 0 };
    assert_eq!(f.steps[1..6].iter().map(kind_of).collect::<Vec<_>>(), [KIND_LAYER, KIND_LAYER, KIND_LAYER, KIND_BLUR, KIND_BLUR]);
    // the matrix at the end is applied by the instance that puts the result into the frame
    let put = f.instances.last().unwrap();
    assert_eq!(put.uv[1], FLAG_MATRIX);
    assert_eq!(f.clips[put.uv[0] as usize + 1].bounds[0], ColorMatrix::saturate(2.0).0[0]);
    // the small picture is read at an eighth of the size
    assert_eq!(f.clips[put.uv[0] as usize].bounds[..2], [0.125, 0.125]);
    // six textures were drawn into, but a texture is free again once it was read
    assert!(f.layers.len() <= 5, "{} pool textures", f.layers.len());
    // the next frames use the same textures: nothing new
    let before = f.layers.to_vec();
    for _ in 0..3 {
        let f = b.build(&dl, &FontCollection::new(), 400, 300, 1.0);
        assert_eq!(f.layers, &before[..]);
    }
    // unused for a while: the textures are given up
    let plain = DisplayList::new();
    for _ in 0..KEEP_FRAMES + 2 {
        b.build(&plain, &FontCollection::new(), 400, 300, 1.0);
    }
    assert!(b.frame().layers.iter().all(|t| t.width == 0));
}

#[test]
fn backdrops_and_blend_modes_cut_the_pass_and_copy_what_is_below() {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 300.0, 200.0), 0.0, Fill::Solid(0xFF10_2030));
    dl.backdrop(Rect::new(20.5, 20.0, 100.0, 60.0), Radii::uniform(8.0), filter([FilterOp::Color(ColorMatrix::invert(1.0))]), None);
    dl.rect(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, Fill::Solid(0xFFFF_FFFF));
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 300, 200, 1.0);
    let targets = check_steps(&f);
    // the frame so far into a pool texture, the copy, then into the target: the pool texture, and the frame goes on
    let root = targets[0].expect("the top-level pass moved into a pool texture");
    assert_eq!(targets, [Some(root), None]);
    assert_eq!(f.layers[root as usize], LayerTexture { width: 320, height: 256 });
    let Step::Copy { from, to, rect, at } = f.steps[1] else { panic!("{:?}", f.steps) };
    assert_eq!((from, rect, at), (root, [20, 20, 121, 80], [0, 0]));
    let (Step::Draw { clear: first, .. }, Step::Draw { clear: second, first: batch, .. }) = (f.steps[0], f.steps[2]) else { panic!() };
    assert_eq!((first, second), (Clear::Frame, Clear::Frame));
    // the first batch copies the pool texture to the target with the blend off
    let copy = &f.batches[batch as usize];
    assert_eq!((copy.count, copy.effect, PageRef::of(copy.color_page)), (1, Effect::Replace, PageRef::Layer(root as usize)));
    let glass = &f.batches[batch as usize + 1];
    assert_eq!((glass.effect, PageRef::of(glass.color_page), PageRef::of(glass.mask_page)), (Effect::Replace, PageRef::Layer(to as usize), PageRef::Layer(to as usize)));
    let i = f.instances[glass.first as usize];
    assert_eq!((i.rect, i.radius, i.uv[1]), ([20.5, 20.0, 120.5, 80.0], 8.0, FLAG_REPLACE | FLAG_DEVICE | FLAG_CLAMP | FLAG_MATRIX));

    // a blend mode: the layer, then the same cut and copy; the mode is in the flags
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 300.0, 200.0), 0.0, Fill::Solid(0xFF10_2030));
    in_layer(&mut dl, Rect::new(10.0, 10.0, 50.0, 50.0), |l| l.blend = BlendMode::Exclusion, |dl| dl.rect(Rect::new(10.0, 10.0, 50.0, 50.0), 0.0, Fill::Solid(0xFFFF_0000)));
    let f = b.build(&dl, &FontCollection::new(), 300, 200, 1.0);
    check_steps(&f);
    assert_eq!(f.steps.iter().filter(|s| matches!(s, Step::Copy { .. })).count(), 1);
    let put = f.instances.iter().find(|i| i.kind == KIND_LAYER && i.uv[1] & FLAG_BACKDROP != 0).expect("the blended picture");
    assert_eq!(put.uv[1] & FLAG_BLEND_MASK, BlendMode::Exclusion as u16);
}

#[test]
fn a_cached_layer_skips_its_content() {
    let frame = |opacity: f32, version: u64, sigma: f32, x: f32| {
        let mut dl = DisplayList::new();
        let r = Rect::new(x, 20.0, 100.0, 60.0);
        in_layer(&mut dl, r, |l| (l.opacity, l.cache, l.filter) = (opacity, Some((1, version)), Some(filter([FilterOp::Blur(sigma)]))), |dl| {
            for i in 0..50 {
                dl.rect(Rect::new(x + i as f32, 20.0, 1.0, 60.0), 0.0, Fill::Solid(0xFFFF_0000));
            }
        });
        dl
    };
    let none = FontCollection::new();
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&frame(1.0, 1, 2.0, 120.0), &none, 400, 300, 1.0);
    assert_eq!((check_steps(&f).len(), f.instances.len()), (4, 50 + 3));
    // nothing changed but the opacity: one instance, one step
    let f = b.build(&frame(0.5, 1, 2.0, 120.0), &none, 400, 300, 1.0);
    assert_eq!((f.steps.len(), f.instances.len(), f.instances[0].color0), (1, 1, 0x80FF_FFFF));
    // moved by whole pixels: still the same picture
    let f = b.build(&frame(0.5, 1, 2.0, 147.0), &none, 400, 300, 1.0);
    assert_eq!((f.steps.len(), f.instances.len()), (1, 1));
    // another radius: blurred again from the kept content (two passes)
    let f = b.build(&frame(0.5, 1, 3.5, 147.0), &none, 400, 300, 1.0);
    assert_eq!((f.steps.len(), f.instances.len()), (3, 3));
    // a new version, or lost textures: everything again
    let f = b.build(&frame(0.5, 2, 3.5, 147.0), &none, 400, 300, 1.0);
    assert_eq!(f.instances.len(), 53);
    b.textures_lost();
    let f = b.build(&frame(0.5, 2, 3.5, 147.0), &none, 400, 300, 1.0);
    assert_eq!(f.instances.len(), 53);
    // not shown for a while: forgotten
    for _ in 0..40 {
        b.build(&DisplayList::new(), &none, 400, 300, 1.0);
    }
    let f = b.build(&frame(0.5, 2, 3.5, 147.0), &none, 400, 300, 1.0);
    assert_eq!(f.instances.len(), 53);
}

#[test]
fn a_cached_layer_through_a_transform_moves_by_parts_of_a_pixel() {
    // inside an animating perspective the box and the matrix move
    // together, as when a page scrolls above it
    let frame = |dy: f32, animating: bool| {
        let mut dl = DisplayList::new();
        use crate::effect::{mul3d, perspective3d, rotate3d, translate3d};
        let (cx, cy) = (100.0, 50.0 - dy);
        let m = mul3d(&translate3d(cx, cy, 0.0), &mul3d(&mul3d(&perspective3d(400.0), &rotate3d(0.0, 1.0, 0.0, 20.0)), &translate3d(-cx, -cy, 0.0)));
        dl.push_transform3d(m, true, false, animating);
        in_layer(&mut dl, Rect::new(20.0, 20.0 - dy, 160.0, 60.0), |l| (l.cache, l.filter) = (Some((1, 1)), Some(filter([FilterOp::Blur(2.0)]))), |dl| {
            for i in 0..20 {
                dl.rect(Rect::new(20.0 + i as f32 * 8.0, 20.0 - dy, 4.0, 60.0), 0.0, Fill::Solid(0xFFFF_0000));
            }
        });
        dl.pop_transform();
        dl
    };
    let none = FontCollection::new();
    for animating in [true, false] {
        let mut b = Builder::new(BuilderOptions::default());
        b.build(&frame(0.0, animating), &none, 400, 300, 1.0);
        assert_eq!((b.stats().layers_drawn, b.stats().layers_reused), (1, 0));
        for dy in [0.4, 0.9, 3.25, -7.6] {
            let f = b.build(&frame(dy, animating), &none, 400, 300, 1.0);
            assert_eq!((f.steps.len(), f.instances.len()), (1, 1), "animating {animating}, moved by {dy}: one instance puts the kept picture");
            assert_eq!((b.stats().layers_drawn, b.stats().layers_reused, b.stats().effect_passes), (0, 1, 0));
        }
    }
    // without a transform the picture is on the pixel grid: a move by part
    // of a pixel draws it again, a move by whole pixels does not
    let flat = |dy: f32| {
        let mut dl = DisplayList::new();
        in_layer(&mut dl, Rect::new(20.0, 20.0 + dy, 160.0, 60.0), |l| (l.cache, l.filter) = (Some((1, 1)), Some(filter([FilterOp::Blur(2.0)]))), |dl| {
            dl.rect(Rect::new(20.0, 20.0 + dy, 160.0, 60.0), 0.0, Fill::Solid(0xFFFF_0000));
        });
        dl
    };
    let mut b = Builder::new(BuilderOptions::default());
    b.build(&flat(0.0), &none, 400, 300, 1.0);
    b.build(&flat(0.5), &none, 400, 300, 1.0);
    assert_eq!(b.stats().layers_drawn, 1);
    b.build(&flat(3.5), &none, 400, 300, 1.0);
    assert_eq!((b.stats().layers_drawn, b.stats().layers_reused), (0, 1));
}

/// The frames of the tests for kept backdrops: a rect under the box, one
/// far from it, the backdrop (key 7), and a rect drawn over it.
fn glass_frame(under: u32, far: u32, over: u32, sigma: f32, key: Option<u64>) -> DisplayList {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 400.0, 300.0), 0.0, Fill::Solid(0xFF10_2030));
    dl.rect(Rect::new(40.0, 40.0, 60.0, 60.0), 0.0, Fill::Solid(under));
    dl.rect(Rect::new(300.0, 200.0, 50.0, 50.0), 0.0, Fill::Solid(far));
    dl.backdrop(Rect::new(20.0, 20.0, 200.0, 120.0), Radii::uniform(8.0), filter([FilterOp::Blur(sigma)]), key);
    dl.rect(Rect::new(30.0, 30.0, 100.0, 20.0), 0.0, Fill::Solid(over));
    dl
}

/// (copies, filter passes: draws into a pool texture with one effect instance, all steps).
fn work(f: &Frame) -> (usize, usize, usize) {
    let copies = f.steps.iter().filter(|s| matches!(s, Step::Copy { .. })).count();
    let passes = f.steps.iter().filter(|s| matches!(s, Step::Draw { target: Some(_), first, count: 1, .. } if f.instances[f.batches[*first as usize].first as usize].kind & 0xFF >= KIND_LAYER)).count();
    (copies, passes, f.steps.len())
}

#[test]
fn a_kept_backdrop_is_filtered_again_only_when_something_behind_it_changed() {
    let none = FontCollection::new();
    let (a, b) = (0xFFD0_3020, 0xFF20_D030);
    let mut builder = Builder::new(BuilderOptions::default());
    // sigma 6: the picture is halved once, blurred across and down
    // (the page, the copy, three passes of the filter, the step into the target)
    let again = (1, 3, 6);
    let kept = (0, 0, 1);
    let mut build = |list: &DisplayList| {
        let f = builder.build(list, &none, 400, 300, 1.0);
        (work(&f), f.instances.len())
    };
    // four rects, the halved picture, two blur passes, the result, the pool texture to the target
    assert_eq!(build(&glass_frame(a, a, a, 6.0, Some(7))), (again, 4 + 3 + 1 + 1));
    // the same frame: no cut, no copy, no blur; the four rects and the one instance
    assert_eq!(build(&glass_frame(a, a, a, 6.0, Some(7))), (kept, 5));
    assert_eq!(build(&glass_frame(a, a, a, 6.0, Some(7))), (kept, 5));
    // a change behind the box
    assert_eq!(build(&glass_frame(b, a, a, 6.0, Some(7))).0, again);
    assert_eq!(build(&glass_frame(b, a, a, 6.0, Some(7))).0, kept);
    // a change that is not under the box
    assert_eq!(build(&glass_frame(b, b, a, 6.0, Some(7))).0, kept);
    // a change of what is drawn over the backdrop
    assert_eq!(build(&glass_frame(b, b, b, 6.0, Some(7))).0, kept);
    // a change of the filter
    assert_eq!(build(&glass_frame(b, b, b, 3.0, Some(7))).0, (1, 2, 5));
    assert_eq!(build(&glass_frame(b, b, b, 3.0, Some(7))).0, kept);
    // without a key it is filtered in every frame
    assert_eq!(build(&glass_frame(b, b, b, 3.0, None)).0, (1, 2, 5));
    assert_eq!(build(&glass_frame(b, b, b, 3.0, None)).0, (1, 2, 5));
    // a frame without the backdrop in between: the picture is not good any more
    assert_eq!(build(&glass_frame(b, b, b, 3.0, Some(7))).0, (1, 2, 5));
    assert_eq!(build(&DisplayList::new()).0, kept);
    assert_eq!(build(&glass_frame(b, b, b, 3.0, Some(7))).0, (1, 2, 5));
    assert_eq!(build(&glass_frame(b, b, b, 3.0, Some(7))).0, kept);
}

#[test]
fn a_kept_backdrop_draws_from_the_textures_of_the_frame_that_filtered_it() {
    let none = FontCollection::new();
    let a = 0xFFD0_3020;
    let mut b = Builder::new(BuilderOptions::default());
    let list = glass_frame(a, a, a, 6.0, Some(7));
    let glass = |f: &Frame| {
        let batch = f.batches.iter().find(|b| b.effect == Effect::Replace && PageRef::of(b.mask_page) != PageRef::None).expect("the backdrop");
        (f.instances[batch.first as usize], batch.color_page, batch.mask_page)
    };
    let f = b.build(&list, &none, 400, 300, 1.0);
    check_steps(&f);
    let first = glass(&f);
    let f = b.build(&list, &none, 400, 300, 1.0);
    assert_eq!(f.steps, &[Step::Draw { target: None, first: 0, count: f.batches.len() as u32, clear: Clear::Frame, size: [400, 300] }]);
    let second = glass(&f);
    assert_eq!((first.0.rect, first.0.uv[1], first.1, first.2), (second.0.rect, second.0.uv[1], second.1, second.2));
    // the kept textures are not given to anything else
    let (PageRef::Layer(result), PageRef::Layer(behind)) = (PageRef::of(second.1), PageRef::of(second.2)) else { panic!() };
    let mut busy = glass_frame(a, a, a, 6.0, Some(7));
    in_layer(&mut busy, Rect::new(250.0, 20.0, 100.0, 100.0), |l| l.filter = Some(filter([FilterOp::Blur(6.0)])), |dl| dl.rect(Rect::new(250.0, 20.0, 100.0, 100.0), 0.0, Fill::Solid(0xFFFF_FFFF)));
    let f = b.build(&busy, &none, 400, 300, 1.0);
    assert_eq!(work(&f).0, 0, "a layer that is not under the box: the backdrop is kept");
    for step in f.steps {
        if let Step::Draw { target: Some(slot), .. } = *step {
            assert!(slot as usize != result && slot as usize != behind, "a step draws into a kept texture");
        }
    }
    // other sizes, another clear color, LCD text or lost textures: again
    assert_eq!(work(&b.build(&list, &none, 400, 300, 1.0)), (0, 0, 1));
    assert_eq!(work(&b.build(&list, &none, 400, 300, 2.0)).0, 1);
    assert_eq!(work(&b.build(&list, &none, 400, 300, 2.0)).0, 0);
    b.set_clear(0xFF12_3456);
    assert_eq!(work(&b.build(&list, &none, 400, 300, 2.0)).0, 1);
    b.set_clear(0xFF12_3456);
    assert_eq!(work(&b.build(&list, &none, 400, 300, 2.0)).0, 0);
    b.set_lcd(true);
    assert_eq!(work(&b.build(&list, &none, 400, 300, 2.0)).0, 1);
    assert_eq!(work(&b.build(&list, &none, 400, 300, 2.0)).0, 0);
    b.textures_lost();
    assert_eq!(work(&b.build(&list, &none, 400, 300, 2.0)).0, 1);
    // gone: its textures are free again, and given up after a while
    for _ in 0..KEEP_FRAMES + 3 {
        b.build(&DisplayList::new(), &none, 400, 300, 1.0);
    }
    assert!(b.frame().layers.iter().all(|t| t.width == 0));
}

#[test]
fn backdrops_that_cannot_be_kept_are_filtered_in_every_frame() {
    let none = FontCollection::new();
    let glass = |dl: &mut DisplayList, key: u64| dl.backdrop(Rect::new(20.0, 20.0, 100.0, 60.0), Radii::uniform(8.0), filter([FilterOp::Blur(2.0)]), Some(key));
    let back = |dl: &mut DisplayList| dl.rect(Rect::new(0.0, 0.0, 300.0, 200.0), 0.0, Fill::Solid(0xFF10_2030));
    let copies = |b: &mut Builder, list: &DisplayList| {
        b.build(list, &none, 300, 200, 1.0);
        work(&b.build(list, &none, 300, 200, 1.0)).0
    };
    // inside a layer: it reads the layer's picture
    let mut dl = DisplayList::new();
    in_layer(&mut dl, Rect::new(0.0, 0.0, 300.0, 200.0), |l| l.opacity = 0.5, |dl| {
        back(dl);
        glass(dl, 1);
    });
    assert_eq!(copies(&mut Builder::new(BuilderOptions::default()), &dl), 1);
    // inside a 3D transform
    let mut dl = DisplayList::new();
    back(&mut dl);
    dl.push_transform3d(crate::effect::translate3d(5.0, 5.0, 0.0), true, false, false);
    glass(&mut dl, 1);
    dl.pop_transform();
    assert_eq!(copies(&mut Builder::new(BuilderOptions::default()), &dl), 1);
    // over a render target: it gets new pixels without a new display list
    let mut dl = DisplayList::new();
    back(&mut dl);
    dl.image(Rect::new(10.0, 10.0, 64.0, 64.0), std::sync::Arc::new(crate::Image::target("view", 64, 64)));
    glass(&mut dl, 1);
    assert_eq!(copies(&mut Builder::new(BuilderOptions::default()), &dl), 1);
    // the same key twice: the first one is kept
    let mut dl = DisplayList::new();
    back(&mut dl);
    glass(&mut dl, 1);
    dl.backdrop(Rect::new(150.0, 100.0, 100.0, 60.0), Radii::uniform(8.0), filter([FilterOp::Blur(2.0)]), Some(1));
    assert_eq!(copies(&mut Builder::new(BuilderOptions::default()), &dl), 1);
    // inside a clip and a transform that only moves it: kept
    let mut dl = DisplayList::new();
    back(&mut dl);
    dl.push_clip(Rect::new(10.0, 10.0, 200.0, 150.0), 12.0);
    dl.push_transform([1.0, 0.0, 0.0, 1.0, 7.0, 3.0], false);
    glass(&mut dl, 1);
    dl.pop_transform();
    dl.pop_clip();
    dl.push_transform([0.9, 0.2, -0.2, 0.9, 150.0, 60.0], false);
    glass(&mut dl, 2);
    dl.pop_transform();
    assert_eq!(copies(&mut Builder::new(BuilderOptions::default()), &dl), 0);
}

#[test]
fn a_backdrop_with_a_radius_per_corner_has_its_radii_in_the_parameters() {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 300.0, 200.0), 0.0, Fill::Solid(0xFF10_2030));
    let radii = Radii([[30.0, 10.0], [0.0, 0.0], [200.0, 200.0], [4.0, 8.0]]);
    dl.backdrop(Rect::new(20.0, 20.0, 100.0, 60.0), radii, filter([FilterOp::Color(ColorMatrix::invert(1.0))]), None);
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 300, 200, 2.0);
    check_steps(&f);
    let i = f.instances.iter().find(|i| i.kind == KIND_LAYER && i.uv[1] & FLAG_REPLACE != 0 && i.uv[1] & FLAG_DEVICE != 0).expect("the backdrop");
    assert_eq!((i.rect, i.radius, i.uv[1]), ([40.0, 40.0, 240.0, 160.0], 0.0, FLAG_REPLACE | FLAG_DEVICE | FLAG_CLAMP | FLAG_MATRIX | FLAG_RADII));
    // device pixels, made to fit the box as CSS does
    let (rx, ry) = radii.scaled(2.0).clamped(200.0, 120.0).split();
    let e = f.clips[i.uv[0] as usize];
    assert_eq!(([e.offset[0], e.offset[1], e.radius, e.transformed], e.round_space), (rx, ry));
    assert!(rx[2] < 400.0 && rx[0] > 0.0);
}

/// A frame with `count` kept layers of 100 x 100 pixels (one pool texture
/// of 128 x 128 each), the ones in `shown`.
fn kept_layers(shown: &[u64]) -> DisplayList {
    let mut dl = DisplayList::new();
    for &key in shown {
        let at = Rect::new(10.0 + 110.0 * key as f32, 10.0, 100.0, 100.0);
        dl.push_layer(Layer { opacity: 0.5, cache: Some((key, 1)), ..Layer::new(at) });
        dl.rect(at, 0.0, Fill::Solid(0xFF20_60C0));
        dl.rect(Rect::new(at.x + 10.0, at.y + 10.0, 30.0, 30.0), 0.0, Fill::Solid(0xFFC0_6020));
        dl.pop_layer();
    }
    dl
}

#[test]
fn kept_layers_stay_inside_the_budget_and_the_least_recently_shown_go_first() {
    let none = FontCollection::new();
    let texture = 128 * 128 * 4;
    // room for two pictures
    let mut b = Builder::new(BuilderOptions { layer_budget: Some(2 * texture + 100), ..Default::default() });
    // passes that draw a layer's content again
    let drawn = |f: &Frame| f.steps.iter().filter(|s| matches!(s, Step::Draw { target: Some(_), .. })).count();
    let mut build = |shown: &[u64]| {
        let f = b.build(&kept_layers(shown), &none, 800, 200, 1.0);
        let stats = (drawn(&f), b.stats().layers_kept, b.stats().layer_bytes);
        assert!(stats.2 <= 2 * texture + 100, "{} bytes are kept, the budget is {}", stats.2, 2 * texture + 100);
        stats
    };
    // two layers: both drawn once, then kept
    assert_eq!(build(&[0, 1]), (2, 2, 2 * texture));
    assert_eq!(build(&[0, 1]), (0, 2, 2 * texture));
    // only layer 1 is shown for a while: layer 0 is the one shown least recently
    assert_eq!(build(&[1]), (0, 2, 2 * texture));
    // a third layer needs room: layer 0 goes, layer 1 stays
    assert_eq!(build(&[1, 2]), (1, 2, 2 * texture));
    assert_eq!(build(&[1, 2]), (0, 2, 2 * texture));
    // Three layers shown, room for two. In the first frame each new one
    // takes the room of one that this frame has not shown yet. From then
    // on the first two are kept, and the third is drawn in every frame.
    assert_eq!(build(&[0, 1, 2]), (3, 2, 2 * texture));
    assert_eq!(build(&[0, 1, 2]), (1, 2, 2 * texture));
    assert_eq!(build(&[0, 1, 2]), (1, 2, 2 * texture));
    // a budget that fits no picture: nothing is kept, every frame draws
    let mut none_kept = Builder::new(BuilderOptions { layer_budget: Some(texture - 1), ..Default::default() });
    for _ in 0..3 {
        let f = none_kept.build(&kept_layers(&[0, 1]), &none, 800, 200, 1.0);
        assert_eq!((drawn(&f), none_kept.stats().layers_kept, none_kept.stats().layer_bytes), (2, 0, 0));
    }
}
