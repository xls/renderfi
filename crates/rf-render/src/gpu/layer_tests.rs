//! Tests for effect layers in the frame builder (`layers.rs`). They need no GPU.

use super::tests::{fonts, text};
use super::*;
use crate::effect::{BlendMode, ColorMatrix, FilterOp, Layer, filter};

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
    assert_eq!(f.batches, &[Batch { first: 0, count: 6, mask_page: 0, color_page: NO_PAGE, transformed: false, lcd: false, effect: Effect::None }]);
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
    dl.backdrop(Rect::new(20.5, 20.0, 100.0, 60.0), 8.0, filter([FilterOp::Color(ColorMatrix::invert(1.0))]));
    dl.rect(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, Fill::Solid(0xFFFF_FFFF));
    let mut b = Builder::new(BuilderOptions::default());
    let f = b.build(&dl, &FontCollection::new(), 300, 200, 1.0);
    let targets = check_steps(&f);
    // the frame so far into a pool texture, the copy, the frame goes on, the pool texture to the target
    let root = targets[0].expect("the top-level pass moved into a pool texture");
    assert_eq!(targets, [Some(root), Some(root), None]);
    assert_eq!(f.layers[root as usize], LayerTexture { width: 320, height: 256 });
    let Step::Copy { from, to, rect, at } = f.steps[1] else { panic!("{:?}", f.steps) };
    assert_eq!((from, rect, at), (root, [20, 20, 121, 80], [0, 0]));
    let (Step::Draw { clear: first, .. }, Step::Draw { clear: second, first: batch, .. }) = (f.steps[0], f.steps[2]) else { panic!() };
    assert_eq!((first, second), (Clear::Frame, Clear::Load));
    let glass = &f.batches[batch as usize];
    assert_eq!((glass.effect, PageRef::of(glass.color_page), PageRef::of(glass.mask_page)), (Effect::Replace, PageRef::Layer(to as usize), PageRef::Layer(to as usize)));
    let i = f.instances[glass.first as usize];
    assert_eq!((i.rect, i.radius, i.uv[1]), ([20.5, 20.0, 120.5, 80.0], 8.0, FLAG_REPLACE | FLAG_DEVICE | FLAG_CLAMP | FLAG_MATRIX));
    // the last step copies the pool texture to the target with the blend off
    let Step::Draw { first, count, .. } = f.steps[3] else { panic!() };
    assert_eq!((count, f.batches[first as usize].effect, PageRef::of(f.batches[first as usize].color_page)), (1, Effect::Replace, PageRef::Layer(root as usize)));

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
