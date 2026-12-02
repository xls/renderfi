//! Tests for styled boxes and box shadows in the frame builder (`boxes.rs`)
//! and for a frame with more layers than pool textures. They need no GPU.

use super::tests::fonts;
use super::*;
use crate::effect::Layer;
use crate::styled::{BorderSide, BorderStyle, BoxFill, BoxShadow, Radii, StyledBox};

fn build(dl: &DisplayList) -> (Builder, FontCollection) {
    let (fonts, _) = fonts();
    let mut b = Builder::new(BuilderOptions::default());
    b.build(dl, &fonts, 400, 300, 1.0);
    (b, fonts)
}

fn odd_radii() -> Radii {
    Radii([[12.0, 6.0], [0.0, 0.0], [4.0, 4.0], [0.0, 0.0]])
}

#[test]
fn a_plain_box_is_the_instance_it_always_was() {
    let rect = Rect::new(10.0, 20.0, 100.0, 40.0);
    let mut styled = DisplayList::new();
    let two: crate::Stops = vec![(0.0, 0xFF11_2233), (1.0, 0xFF44_5566)].into();
    styled.styled_box(StyledBox {
        rect,
        radii: Radii::uniform(5.0),
        fill: BoxFill::Linear { from: (60.0, 20.0), to: (60.0, 60.0), stops: two, repeating: false },
        border: [BorderSide::solid(2.0, 0xFFFF_FFFF); 4],
    });
    styled.box_shadow(BoxShadow { rect, radii: Radii::uniform(5.0), blur: 8.0, color: 0xFF00_0000, cut: crate::ShadowCut::None });
    let mut plain = DisplayList::new();
    plain.rect(rect, 5.0, Fill::VerticalGradient(0xFF11_2233, 0xFF44_5566));
    plain.border(rect, 5.0, 2.0, 0xFFFF_FFFF);
    plain.shadow(rect, 5.0, 8.0, 0xFF00_0000);
    assert_eq!(styled, plain, "the helpers make the plain commands");
    let (b, _) = build(&styled);
    let f = b.frame();
    assert_eq!((f.instances.len(), f.clips.len(), f.batches.len(), f.steps.len()), (2, 1, 1, 1));
    assert!(f.batches.iter().all(|b| b.effect == Effect::None));
    assert_eq!(f.instances[0].kind, KIND_RECT);
}

#[test]
fn styled_boxes_share_a_batch_and_plain_ones_go_on_after() {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 400.0, 300.0), 0.0, Fill::Solid(0xFF20_2020));
    for i in 0..5 {
        dl.styled_box(StyledBox { rect: Rect::new(10.0 + i as f32 * 30.0, 10.0, 24.0, 24.0), radii: odd_radii(), fill: BoxFill::Solid(0xFFAA_BBCC), ..StyledBox::default() });
    }
    dl.box_shadow(BoxShadow::inset(Rect::new(10.0, 60.0, 80.0, 40.0), odd_radii(), 0.0, 2.0, 6.0, 0.0, 0xFF00_0000));
    dl.rect(Rect::new(10.0, 120.0, 50.0, 20.0), 0.0, Fill::Solid(0xFFFF_0000));
    dl.styled_box(StyledBox { rect: Rect::new(10.0, 160.0, 50.0, 20.0), radii: odd_radii(), fill: BoxFill::Solid(0xFF00_FF00), ..StyledBox::default() });
    let (b, _) = build(&dl);
    let f = b.frame();
    let batches: Vec<(u32, u32, Effect)> = f.batches.iter().filter(|b| b.count > 0).map(|b| (b.first, b.count, b.effect)).collect();
    assert_eq!(batches, [(0, 1, Effect::None), (1, 6, Effect::Over), (7, 1, Effect::None), (8, 1, Effect::Over)]);
    assert_eq!(f.steps.len(), 1, "boxes are no steps: one pass draws everything");
    assert!(f.batches.iter().any(|b| PipelineKind::of(b) == PipelineKind::Effects), "boxes use the pipeline of effect instances");
    // the quad is the box grown by half a pixel; the shape is in the clip table
    let first = f.instances[1];
    assert_eq!((first.kind, first.rect), (KIND_BOX, [9.5, 9.5, 34.5, 34.5]));
    let entry = f.clips[first.uv[0] as usize];
    assert_eq!((entry.bounds, entry.round, entry.local), ([10.0, 10.0, 34.0, 34.0], [12.0, 0.0, 4.0, 0.0], [6.0, 0.0, 4.0, 0.0]));
    assert_eq!(f.instances[6].kind, KIND_BOX_SHADOW);
    assert_eq!(f.instances[6].uv[1], SHADOW_INSIDE);
    // every instance names a clip entry that is a clip
    assert!(f.instances.iter().all(|i| i.clip == 0));
}

#[test]
fn the_numbers_of_a_box_in_the_clip_table() {
    let rect = Rect::new(10.0, 10.0, 100.0, 50.0);
    let stops: crate::Stops = (0..7).map(|i| (i as f32 / 6.0, 0xFF00_0000 | (i * 30))).collect();
    let side = |width: f32, color: u32, style: BorderStyle| BorderSide { width, color, style };
    let mut dl = DisplayList::new();
    dl.styled_box(StyledBox {
        rect,
        radii: odd_radii(),
        fill: BoxFill::Radial { center: (60.0, 35.0), radii: (50.0, 25.0), stops, repeating: true },
        border: [side(1.0, 0xFFFF_0000, BorderStyle::Solid), side(2.0, 0x8000_FF00, BorderStyle::Dashed), BorderSide::NONE, side(4.0, 0xFF00_00FF, BorderStyle::Dotted)],
    });
    // at scale 2 everything doubles
    let (fonts, _) = fonts();
    let mut b = Builder::new(BuilderOptions::default());
    b.build(&dl, &fonts, 400, 300, 2.0);
    let f = b.frame();
    assert_eq!(f.instances.len(), 1);
    let i = f.instances[0];
    assert_eq!(i.uv[1], 2 | BOX_REPEAT | BOX_SIDE_COLORS | BOX_PATTERN | BOX_BORDER);
    let at = i.uv[0] as usize;
    // the first entry, the side colors, two entries of stops
    assert_eq!(f.clips.len(), at + 4);
    let e = f.clips[at];
    assert_eq!((e.bounds, e.transform, e.round_space), ([20.0, 20.0, 220.0, 120.0], [2.0, 4.0, 0.0, 8.0], [0.0, 1.0, 0.0, 2.0]));
    assert_eq!((e.offset, e.radius, e.transformed, e.round_offset[0]), ([120.0, 70.0], 100.0, 50.0, 7.0));
    let colors = f.clips[at + 1];
    assert_eq!((colors.bounds, colors.local), ([1.0, 0.0, 0.0, 1.0], [0.0; 4]));
    assert!((colors.round[1] - 128.0 / 255.0).abs() < 1e-6 && (colors.round[3] - 128.0 / 255.0).abs() < 1e-6, "premultiplied");
    let (first, second) = (f.clips[at + 2], f.clips[at + 3]);
    assert_eq!((first.offset[0], first.round_offset[0], second.offset, second.radius), (0.0, 4.0 / 6.0, [5.0 / 6.0, 1.0], 0.0));
    assert!((second.round[2] - 180.0 / 255.0).abs() < 1e-6);
}

#[test]
fn boxes_inside_transforms_and_clips() {
    let mut dl = DisplayList::new();
    dl.push_clip(Rect::new(0.0, 0.0, 50.0, 50.0), 0.0);
    // wholly outside the clip: culled, and its numbers are not added
    dl.styled_box(StyledBox { rect: Rect::new(100.0, 100.0, 20.0, 20.0), radii: odd_radii(), fill: BoxFill::Solid(0xFFFF_FFFF), ..StyledBox::default() });
    dl.pop_clip();
    dl.push_transform([0.0, 1.0, -1.0, 0.0, 200.0, 100.0], false);
    dl.styled_box(StyledBox { rect: Rect::new(0.0, 0.0, 40.0, 20.0), radii: odd_radii(), fill: BoxFill::Solid(0xFFFF_FFFF), ..StyledBox::default() });
    dl.box_shadow(BoxShadow::outer(Rect::new(0.0, 0.0, 40.0, 20.0), odd_radii(), 0.0, 0.0, 4.0, 0.0, 0xFF00_0000));
    dl.pop_transform();
    dl.push_transform([0.0; 6], false);
    dl.styled_box(StyledBox { rect: Rect::new(0.0, 0.0, 40.0, 20.0), radii: odd_radii(), fill: BoxFill::Solid(0xFFFF_FFFF), ..StyledBox::default() });
    dl.pop_transform();
    let (b, _) = build(&dl);
    let f = b.frame();
    assert_eq!(f.instances.len(), 2, "one culled, one inside a transform that shows nothing");
    // inside a transform: local pixels, the quad is not grown (the vertex shader does it)
    assert_eq!((f.instances[0].kind, f.instances[0].rect), (KIND_BOX | KIND_LOCAL, [0.0, 0.0, 40.0, 20.0]));
    assert_eq!(f.instances[1].kind, KIND_BOX_SHADOW | KIND_LOCAL);
    assert!(f.batches.iter().any(|b| b.effect == Effect::Over && b.transformed && b.count == 2));
    assert_eq!(f.clips[f.instances[0].clip as usize].transformed, 1.0);
}

#[test]
fn more_layers_than_pool_textures_are_drawn_without_the_effect() {
    let mut dl = DisplayList::new();
    let many = MAX_LAYER_TEXTURES as usize + 40;
    for i in 0..many {
        let (x, y) = ((i % 30) as f32 * 12.0, (i / 30) as f32 * 12.0);
        let mut layer = Layer::new(Rect::new(x, y, 10.0, 10.0));
        layer.opacity = 0.5;
        dl.push_layer(layer);
        dl.rect(Rect::new(x, y, 8.0, 8.0), 0.0, Fill::Solid(0xFFFF_0000));
        dl.rect(Rect::new(x + 2.0, y + 2.0, 8.0, 8.0), 0.0, Fill::Solid(0xFF00_00FF));
        dl.pop_layer();
    }
    // (with a texture for each layer: small layers share sheets otherwise)
    let (fonts, _) = fonts();
    let mut b = Builder::new(BuilderOptions::default());
    b.set_layer_sheets(false);
    b.build(&dl, &fonts, 400, 300, 1.0);
    let f = b.frame();
    assert_eq!(b.stats().layer_overflow, 40);
    // each layer shows: as a picture (one instance in the last step), or as its two rectangles
    let rects = f.instances.iter().filter(|i| i.kind == KIND_RECT).count();
    let pictures = f.instances.iter().filter(|i| i.kind == KIND_LAYER).count();
    assert_eq!((rects, pictures), (many * 2, MAX_LAYER_TEXTURES as usize));
    // the ones without a texture have the opacity on their colors
    let faded = f.instances.iter().filter(|i| i.kind == KIND_RECT && i.color0 >> 24 == 0x80).count();
    assert_eq!(faded, 80);
    // the next frame has textures again for the first ones: nothing sticks
    let mut few = DisplayList::new();
    few.cmds.extend_from_slice(&dl.cmds[..8]);
    b.build(&few, &fonts, 400, 300, 1.0);
    assert_eq!(b.stats().layer_overflow, 0);
    // in a sheet all of them have room: one step before the frame's
    b.set_layer_sheets(true);
    let f = b.build(&dl, &fonts, 400, 300, 1.0);
    let (steps, pictures) = (f.steps.len(), f.instances.iter().filter(|i| i.kind == KIND_LAYER).count());
    assert_eq!((b.stats().layer_overflow, b.stats().layers_in_sheets, steps, pictures), (0, many, 2, many));
}
