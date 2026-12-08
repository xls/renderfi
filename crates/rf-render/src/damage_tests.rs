//! Drawing only the changes against drawing everything.
//!
//! A scene of random commands of every kind (whole-pixel and odd
//! rectangles, round ones, borders, shadows, paths with gradients and
//! strokes, text, images, clips, transforms, nested lists) changes a
//! little from frame to frame. One renderer draws only the damage into a
//! surface it keeps (`render_changes`). Another one draws every frame in
//! full into a new surface. Every pixel must be the same, at each scale,
//! on one thread and on all.
//!
//! A third render leaves no clip out (`skip_clips` off): clips that are
//! left out because nothing inside needs them must not change a pixel.

use crate::damage::PixelRect;
use crate::effect::{self, BlendMode, ColorMatrix, FilterOp, Layer, Matrix3d, filter};
use crate::styled::Radii;
use crate::{Cmd, DisplayList, FatmapRenderer, Fill, FillRule, GlyphInstance, Image, LineCap, LineJoin, Paint, Path, PathVerb, Rect, Smoothing, Spread, StrokeStyle, SubpixelOrder, Surface, TextRender};
use rf_text::{FontCollection, FontId};
use rf_util::Rng;
use std::sync::Arc;

const W: f32 = 360.0;
const H: f32 = 240.0;

struct Parts {
    fonts: FontCollection,
    font: FontId,
    paths: Vec<Arc<Path>>,
    images: Vec<Arc<Image>>,
    /// Scenes have layers, 3D transforms (1) and backdrop filters (2) too.
    effects: u8,
}

fn parts() -> Parts {
    let mut fonts = FontCollection::new();
    let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSans-Regular.ttf")).unwrap();
    let font = fonts.add(rf_text::Font::from_bytes(data).unwrap());
    let star = (0..10).map(|i| {
        let a = i as f32 * std::f32::consts::TAU / 10.0;
        let r = if i % 2 == 0 { 20.0 } else { 9.0 };
        let (x, y) = (20.0 + r * a.sin(), 20.0 - r * a.cos());
        if i == 0 { PathVerb::MoveTo(x, y) } else { PathVerb::LineTo(x, y) }
    });
    let paths = vec![
        Arc::new(Path::new(star.chain([PathVerb::Close]).collect())),
        Arc::new(Path::new(vec![PathVerb::MoveTo(0.0, 30.0), PathVerb::CubicTo(10.0, -20.0, 40.0, 60.0, 60.0, 5.0), PathVerb::QuadTo(70.0, 30.0, 40.0, 34.0), PathVerb::Close])),
        Arc::new(Path::new(vec![PathVerb::MoveTo(2.0, 2.0), PathVerb::LineTo(50.0, 8.0), PathVerb::LineTo(12.0, 28.0)])),
    ];
    let image = |w: u32, h: u32, seed: u32| {
        let pixels = (0..w * h).map(|i| {
            let (x, y) = (i % w, i / w);
            let a = if (x / 4 + y / 4 + seed).is_multiple_of(5) { 0x80 } else { 0xFF };
            let ch = |v: u32| (v % 256) * a / 255;
            a << 24 | ch(x * 9 + seed * 40) << 16 | ch(y * 7) << 8 | ch(x + y + seed)
        });
        Arc::new(Image::new(w, h, pixels.collect()))
    };
    Parts { fonts, font, paths, images: vec![image(40, 30, 1), image(64, 64, 2), image(17, 9, 3)], effects: 0 }
}

fn text(p: &Parts, s: &str, x: f32, y: f32, size: f32) -> Vec<GlyphInstance> {
    let f = p.fonts.get(p.font).unwrap();
    let k = size / f.metrics().units_per_em as f32;
    let mut pen = x;
    s.chars()
        .filter_map(|ch| {
            let glyph = f.glyph_id(ch)?;
            let g = GlyphInstance { font: p.font, glyph, x: pen, y, size };
            pen += f.advance(glyph) * k;
            Some(g)
        })
        .collect()
}

fn color(rng: &mut Rng) -> u32 {
    let alpha = *rng.pick(&[0xFF, 0xFF, 0xFF, 0xC0, 0x60]);
    alpha << 24 | (rng.bits() as u32 & 0x00FF_FFFF)
}

/// A place on whole logical pixels, on half ones or anywhere: whole device
/// pixels at some scales only.
fn coord(rng: &mut Rng, most: f32) -> f32 {
    let v = rng.below(most as usize) as f32;
    match rng.below(4) {
        0 => v + 0.5,
        1 => v + rng.below(100) as f32 / 100.0,
        _ => v,
    }
}

fn paint(rng: &mut Rng) -> Paint {
    let stops: Arc<[(f32, u32)]> = Arc::new([(0.0, color(rng)), (0.6, color(rng)), (1.0, color(rng))]);
    let spread = *rng.pick(&[Spread::Pad, Spread::Reflect, Spread::Repeat]);
    match rng.below(4) {
        0 => Paint::Linear { x1: 0.0, y1: 0.0, x2: 30.0, y2: 12.0, stops, spread, transform: crate::IDENTITY },
        1 => Paint::Radial { cx: 20.0, cy: 20.0, r: 22.0, fx: 14.0, fy: 16.0, stops, spread, transform: crate::IDENTITY },
        _ => Paint::Solid(color(rng)),
    }
}

/// One random drawing command.
fn command(rng: &mut Rng, p: &Parts) -> Cmd {
    let rect = |rng: &mut Rng| Rect::new(coord(rng, W - 40.0), coord(rng, H - 30.0), 4.0 + coord(rng, 120.0), 3.0 + coord(rng, 70.0));
    match rng.below(14) {
        12 => {
            use crate::styled::{BorderSide, BorderStyle, BoxFill, Radii, StyledBox};
            let rect = rect(rng);
            let stops: Arc<[(f32, u32)]> = Arc::new([(0.0, color(rng)), (0.4, color(rng)), (1.0, color(rng))]);
            let fill = match rng.below(4) {
                0 => BoxFill::None,
                1 => BoxFill::Solid(color(rng)),
                2 => BoxFill::linear_css(&rect, rng.below(360) as f32, stops, rng.one_in(3)),
                _ => BoxFill::Radial { center: (rect.x + rect.width * 0.3, rect.y + rect.height * 0.6), radii: (rect.width * 0.5, rect.height * 0.4), stops, repeating: rng.one_in(3) },
            };
            let side = |rng: &mut Rng| BorderSide { width: rng.below(7) as f32 * 0.5, color: color(rng), style: *rng.pick(&[BorderStyle::Solid, BorderStyle::Solid, BorderStyle::Dashed, BorderStyle::Dotted, BorderStyle::None]) };
            let border = if rng.one_in(2) { [side(rng); 4] } else { [side(rng), side(rng), side(rng), side(rng)] };
            let corner = |rng: &mut Rng| [rng.below(20) as f32, rng.below(20) as f32];
            Cmd::StyledBox(Box::new(StyledBox { rect, radii: Radii([corner(rng), corner(rng), corner(rng), corner(rng)]), fill, border }))
        }
        13 => {
            use crate::styled::{BoxShadow, Radii, ShadowCut};
            let rect = rect(rng);
            let radii = Radii([[rng.below(12) as f32, rng.below(12) as f32], [4.0, 4.0], [0.0, 0.0], [rng.below(9) as f32, 3.0]]);
            let (dx, dy, blur, spread) = (rng.below(7) as f32 - 3.0, rng.below(7) as f32 - 3.0, rng.below(10) as f32, rng.below(5) as f32 - 2.0);
            Cmd::BoxShadow(Box::new(match rng.below(3) {
                0 => BoxShadow::inset(rect, radii, dx, dy, blur, spread, color(rng)),
                1 => BoxShadow::outer(rect, radii, dx, dy, blur, spread, color(rng)),
                _ => BoxShadow { rect, radii, blur, color: color(rng), cut: ShadowCut::None },
            }))
        }
        0 | 1 => Cmd::Rect { rect: rect(rng), radius: 0.0, fill: Fill::Solid(color(rng)) },
        2 => Cmd::Rect { rect: rect(rng), radius: 0.0, fill: Fill::VerticalGradient(color(rng), color(rng)) },
        3 => Cmd::Rect { rect: rect(rng), radius: 2.0 + rng.below(12) as f32, fill: if rng.one_in(2) { Fill::Solid(color(rng)) } else { Fill::VerticalGradient(color(rng), color(rng)) } },
        4 => Cmd::Border { rect: rect(rng), radius: rng.below(9) as f32, width: 1.0 + rng.below(3) as f32 * 0.5, color: color(rng) },
        5 => Cmd::Shadow { rect: rect(rng), radius: rng.below(8) as f32, blur: rng.below(12) as f32, color: color(rng) },
        6 | 7 => {
            let words = ["damage", "Hello, world", "fi ffl 0123", "WAVE Type", "a\nb"];
            let smoothing = *rng.pick(&[Smoothing::Gray, Smoothing::Gray, Smoothing::Lcd(SubpixelOrder::Rgb), Smoothing::None]);
            let render = TextRender { smoothing, hint: rng.one_in(2), snap: rng.one_in(2), contrast: 0.5 };
            let size = *rng.pick(&[9.0, 12.0, 13.5, 22.0]);
            Cmd::Glyphs { color: color(rng), origin: (0.0, 0.0), glyphs: text(p, rng.pick(&words), coord(rng, W - 60.0), 10.0 + coord(rng, H - 20.0), size), render }
        }
        8 | 9 => {
            let k = *rng.pick(&[1.0, 1.0, 0.5, 1.7]);
            let transform = [k, 0.0, 0.0, k, coord(rng, W - 60.0), coord(rng, H - 40.0)];
            let fill = (!rng.one_in(4)).then(|| (paint(rng), *rng.pick(&[FillRule::NonZero, FillRule::EvenOdd])));
            let dash: Arc<[f32]> = if rng.one_in(3) { Arc::new([4.0, 2.0]) } else { Arc::new([]) };
            let style = StrokeStyle { width: 1.0 + rng.below(4) as f32, cap: *rng.pick(&[LineCap::Butt, LineCap::Round, LineCap::Square]), join: *rng.pick(&[LineJoin::Miter, LineJoin::Round, LineJoin::Bevel]), miter_limit: 4.0, dash, dash_offset: 0.0 };
            let stroke = (fill.is_none() || rng.one_in(2)).then(|| (paint(rng), style));
            Cmd::Path { path: rng.pick(&p.paths).clone(), transform, fill, stroke }
        }
        _ => {
            let image = rng.pick(&p.images).clone();
            // its own size on whole pixels (a copy), or scaled
            let (w, h) = if rng.one_in(2) { (image.width as f32, image.height as f32) } else { (10.0 + coord(rng, 80.0), 8.0 + coord(rng, 60.0)) };
            Cmd::Image { rect: Rect::new(coord(rng, W - 60.0), coord(rng, H - 40.0), w, h), image, opacity: *rng.pick(&[1.0, 1.0, 0.5]), sampling: crate::Sampling::Smooth, key: 0 }
        }
    }
}

/// A group of commands: plain, in a clip (sharp or round), in a transform
/// or as a nested list.
#[derive(Clone)]
enum Group {
    Plain(Vec<Cmd>),
    Clip(Rect, f32, Vec<Group>),
    Transform([f32; 6], bool, Vec<Group>),
    List(Arc<DisplayList>, (f32, f32)),
    Layer(Box<Layer>, Vec<Group>),
    Space3d(Matrix3d, Vec<Group>),
}

fn group(rng: &mut Rng, p: &Parts, depth: u32) -> Group {
    let cmds = |rng: &mut Rng| (0..1 + rng.below(4)).map(|_| command(rng, p)).collect::<Vec<_>>();
    let inner = |rng: &mut Rng| (0..1 + rng.below(3)).map(|_| group(rng, p, depth + 1)).collect::<Vec<_>>();
    if p.effects > 0 && depth < 3 && rng.one_in(4) {
        let inside = inner(rng);
        return effect_group(rng, p, inside);
    }
    match rng.below(if depth >= 3 { 1 } else { 9 }) {
        0..=3 => Group::Plain(cmds(rng)),
        4 | 5 => {
            let r = Rect::new(coord(rng, W / 2.0), coord(rng, H / 2.0), 30.0 + coord(rng, W / 2.0), 20.0 + coord(rng, H / 2.0));
            let mut inside = inner(rng);
            // often something fills the whole clip: a background or a picture
            // on whole pixels (a round clip is then drawn without a mask)
            let whole = Rect::new(r.x.floor() - 2.0, r.y.floor() - 1.0, r.width.ceil() + 6.0, r.height.ceil() + 4.0);
            match rng.below(4) {
                0 => inside.insert(0, Group::Plain(vec![Cmd::Rect { rect: whole, radius: 0.0, fill: if rng.one_in(2) { Fill::Solid(color(rng)) } else { Fill::VerticalGradient(color(rng), color(rng)) } }])),
                1 => {
                    let image = Arc::new(Image::new(whole.width as u32, whole.height as u32, (0..whole.width as u32 * whole.height as u32).map(|i| 0xFF00_0000 | i.wrapping_mul(2_654_435_761) >> 8).collect()));
                    inside.insert(0, Group::Plain(vec![Cmd::Image { rect: whole, image, opacity: *rng.pick(&[1.0, 0.6]), sampling: crate::Sampling::Smooth, key: 0 }]));
                }
                _ => {}
            }
            Group::Clip(r, if rng.one_in(2) { 0.0 } else { 3.0 + rng.below(20) as f32 }, inside)
        }
        6 => {
            let t = match rng.below(3) {
                0 => [1.0, 0.0, 0.0, 1.0, rng.below(40) as f32, coord(rng, 30.0)],
                1 => [0.9, 0.2, -0.2, 0.9, 20.0, 10.0],
                _ => [1.5, 0.0, 0.0, 0.75, 10.0, 5.0],
            };
            Group::Transform(t, rng.one_in(4), inner(rng))
        }
        _ => {
            let mut list = DisplayList::new();
            inner(rng).iter().for_each(|g| emit(g, &mut list));
            Group::List(Arc::new(list), (coord(rng, 60.0), coord(rng, 40.0)))
        }
    }
}

/// A group inside a layer (opacity, filter, blend mode, mask), inside a 3D
/// transform (flat or with perspective), or a backdrop filter.
fn effect_group(rng: &mut Rng, p: &Parts, inside: Vec<Group>) -> Group {
    let r = Rect::new(coord(rng, W / 2.0), coord(rng, H / 2.0), 40.0 + coord(rng, W / 2.0), 30.0 + coord(rng, H / 2.0));
    match rng.below(if p.effects > 1 { 8 } else { 7 }) {
        0..=4 => {
            let mut layer = Layer::new(Rect::new(-40.0, -40.0, W + 80.0, H + 80.0));
            match rng.below(5) {
                0 => layer.opacity = 0.5,
                1 => layer.filter = Some(filter(vec![FilterOp::Blur(*rng.pick(&[1.5, 6.0])), FilterOp::Color(ColorMatrix::saturate(1.6))])),
                2 => layer.filter = Some(filter(vec![FilterOp::DropShadow { dx: 3.0, dy: 4.0, blur: 2.0, color: 0xC000_0000 }])),
                3 => layer.blend = *rng.pick(&[BlendMode::Multiply, BlendMode::Screen, BlendMode::Difference]),
                _ => {
                    let mut mask = DisplayList::new();
                    mask.rect(r, 12.0, Fill::VerticalGradient(0xFFFF_FFFF, 0x20FF_FFFF));
                    layer.mask = Some(Arc::new(mask));
                }
            }
            Group::Layer(Box::new(layer), inside)
        }
        5 => Group::Space3d(effect::mul3d(&effect::translate3d(r.x, r.y, 0.0), &effect::rotate3d(0.0, 0.0, 1.0, 12.0)), inside),
        6 => {
            let turn = effect::mul3d(&effect::perspective3d(400.0), &effect::rotate3d(0.0, 1.0, 0.0, 35.0));
            let (cx, cy) = (W / 2.0, H / 2.0);
            Group::Space3d(effect::mul3d(&effect::translate3d(cx, cy, 0.0), &effect::mul3d(&turn, &effect::translate3d(-cx, -cy, 0.0))), inside)
        }
        _ => {
            // large or small, with one radius or one per corner
            let rect = if rng.one_in(2) { r } else { Rect::new(coord(rng, W - 60.0), coord(rng, H - 50.0), 20.0 + coord(rng, 50.0), 16.0 + coord(rng, 40.0)) };
            let corner = |rng: &mut Rng| [rng.below(24) as f32, rng.below(24) as f32];
            let radii = if rng.one_in(2) { Radii::uniform(10.0) } else { Radii([corner(rng), corner(rng), corner(rng), corner(rng)]) };
            let ops = match rng.below(3) {
                0 => vec![FilterOp::Blur(4.0)],
                1 => vec![FilterOp::Color(ColorMatrix::invert(1.0))],
                _ => vec![FilterOp::Blur(1.5), FilterOp::Color(ColorMatrix::saturate(1.8))],
            };
            Group::Plain(vec![Cmd::Backdrop { rect, radii, filter: filter(ops), cache: None }])
        }
    }
}

fn emit(g: &Group, out: &mut DisplayList) {
    match g {
        Group::Plain(cmds) => out.cmds.extend(cmds.iter().cloned()),
        Group::Clip(r, radius, inner) => {
            out.push_clip(*r, *radius);
            inner.iter().for_each(|g| emit(g, out));
            out.pop_clip();
        }
        Group::Transform(t, animating, inner) => {
            out.push_transform(*t, *animating);
            inner.iter().for_each(|g| emit(g, out));
            out.pop_transform();
        }
        Group::List(list, offset) => out.list(list.clone(), *offset),
        Group::Layer(layer, inner) => {
            out.push_layer((**layer).clone());
            inner.iter().for_each(|g| emit(g, out));
            out.pop_layer();
        }
        Group::Space3d(matrix, inner) => {
            out.push_transform3d(*matrix, true, false, false);
            inner.iter().for_each(|g| emit(g, out));
            out.pop_transform();
        }
    }
}

/// Change the scene a little, as a UI does between two frames.
fn change(rng: &mut Rng, p: &Parts, scene: &mut Vec<Group>) {
    for _ in 0..1 + rng.below(3) {
        let n = scene.len();
        match rng.below(10) {
            // a group comes, goes or is made again
            0 if n < 40 => scene.insert(rng.below(n + 1), group(rng, p, 0)),
            1 if n > 4 => drop(scene.remove(rng.below(n))),
            2 => scene[rng.below(n)] = group(rng, p, 0),
            // two groups change places (the order of drawing changes)
            3 => scene.swap(rng.below(n), rng.below(n)),
            // one command in a group changes
            _ => {
                let i = rng.below(n);
                match &mut scene[i] {
                    Group::Plain(cmds) => {
                        let at = rng.below(cmds.len());
                        cmds[at] = command(rng, p);
                    }
                    // a clip or a transform moves a little; a list scrolls
                    Group::Clip(r, _, _) => r.x += 1.0,
                    Group::Transform(t, _, _) => t[5] += 0.5,
                    Group::List(_, offset) => offset.1 += 3.0,
                    // a layer fades; what is inside a layer or a 3D transform changes
                    Group::Layer(layer, inner) => {
                        if rng.one_in(2) {
                            layer.opacity = if layer.opacity > 0.7 { 0.6 } else { 0.8 };
                        } else {
                            inner[0] = group(rng, p, 3);
                        }
                    }
                    Group::Space3d(_, inner) => inner[0] = group(rng, p, 3),
                }
            }
        }
    }
}

fn same(a: &Surface, b: &Surface) -> Option<(u32, u32)> {
    for (y, (ra, rb)) in a.rows().zip(b.rows()).enumerate() {
        if let Some(x) = ra.iter().zip(rb).position(|(p, q)| p != q) {
            return Some((x as u32, y as u32));
        }
    }
    None
}

fn run(seed: u64, scale: f32, threads: u32, frames: usize, effects: u8) {
    let mut p = parts();
    p.effects = effects;
    let mut rng = Rng::new(seed);
    let mut scene: Vec<Group> = (0..12).map(|_| group(&mut rng, &p, 0)).collect();
    let size = ((W * scale) as u32, (H * scale) as u32);
    let clear = 0xFF18_1C24;
    let mut kept = Surface::new(size.0, size.1);
    let mut changes = FatmapRenderer::new(threads);
    let mut full = FatmapRenderer::new(threads);
    let mut every_clip = FatmapRenderer::new(1);
    every_clip.skip_clips = false;
    let (mut partial, mut drawn) = (0, 0u64);
    for frame in 0..frames {
        let mut list = DisplayList::new();
        list.rect(Rect::new(0.0, 0.0, W, H), 0.0, Fill::Solid(0xFF20_2630));
        scene.iter().for_each(|g| emit(g, &mut list));
        let damage: Vec<PixelRect> = changes.render_changes(&list, &p.fonts, &mut kept, scale, clear).to_vec();
        let mut want = Surface::new(size.0, size.1);
        full.render(&list, &p.fonts, &mut want, scale, clear);
        if let Some((x, y)) = same(&kept, &want) {
            panic!("seed {seed}, scale {scale}, threads {threads}, frame {frame}: pixel ({x}, {y}) is {:08X}, a full render gives {:08X}; damage {damage:?}", kept.pixel(x, y), want.pixel(x, y));
        }
        if frame % 8 == 0 {
            let mut clipped = Surface::new(size.0, size.1);
            every_clip.render(&list, &p.fonts, &mut clipped, scale, clear);
            if let Some((x, y)) = same(&clipped, &want) {
                panic!("seed {seed}, scale {scale}, frame {frame}: pixel ({x}, {y}) is {:08X} with every clip, {:08X} with the clips that are needed", clipped.pixel(x, y), want.pixel(x, y));
            }
        }
        let area: u64 = damage.iter().map(PixelRect::area).sum();
        if frame > 0 && area < size.0 as u64 * size.1 as u64 {
            partial += 1;
        }
        drawn += area;
        // every few frames nothing changes: no damage
        if frame % 7 == 3 {
            assert!(changes.render_changes(&list, &p.fonts, &mut kept, scale, clear).is_empty(), "the same frame again");
        } else {
            change(&mut rng, &p, &mut scene);
        }
    }
    // the test is worth something only when most frames were drawn in part
    // (damage that touches a backdrop filter takes in all of its box)
    if effects == 0 {
        assert!(partial * 2 > frames, "seed {seed}: only {partial} of {frames} frames were drawn in part");
        assert!(drawn < frames as u64 * size.0 as u64 * size.1 as u64 * 9 / 10);
    } else {
        assert!(partial * 8 > frames, "seed {seed}: only {partial} of {frames} frames were drawn in part");
    }
}

#[test]
fn drawing_the_changes_equals_drawing_everything() {
    for (seed, scale, threads) in [(1, 1.0, 1), (2, 1.5, 1), (3, 2.0, 1), (4, 1.0, 0), (5, 1.5, 0), (6, 1.25, 0)] {
        run(seed, scale, threads, 160, 0);
    }
}

/// The same with layers and 3D transforms in the scene (each is one record
/// of the tracker), and then with backdrop filters too.
#[test]
fn drawing_the_changes_equals_drawing_everything_with_effects() {
    for (seed, scale, threads, effects) in [(11, 1.0, 1, 1), (12, 1.5, 0, 1), (13, 2.0, 1, 1), (14, 1.0, 0, 2), (15, 1.25, 1, 2)] {
        run(seed, scale, threads, 80, effects);
    }
}

/// Many more scenes: `cargo test --release -p rf-render damage -- --ignored`.
#[test]
#[ignore = "slow: thousands of frames"]
fn drawing_the_changes_equals_drawing_everything_for_long() {
    for seed in 100..160 {
        run(seed, *Rng::new(seed).pick(&[1.0, 1.25, 1.5, 2.0, 3.0]), (seed % 2) as u32, 400, (seed % 3) as u8);
    }
}

/// A frame with backdrop filters is drawn in part: damage that touches the
/// box of a backdrop takes in all of the box (and so on, for a backdrop
/// over a backdrop); a backdrop that no damage touches keeps its pixels.
#[test]
fn a_backdrop_is_run_again_only_when_damage_touches_its_box() {
    // the colors of: a rect under the first backdrop, one over it, one
    // under the third backdrop, and one far from all of them
    let scene = |under: u32, over: u32, third: u32, far: u32| {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, W, H), 0.0, Fill::VerticalGradient(0xFF20_4060, 0xFFC0_8040));
        for i in 0..18 {
            dl.rect(Rect::new(i as f32 * 20.0, 0.0, 7.5, H), 0.0, Fill::Solid(0x80FF_FFFF));
        }
        dl.rect(Rect::new(30.0, 30.0, 40.0, 40.0), 6.0, Fill::Solid(under));
        dl.backdrop(Rect::new(20.0, 20.0, 100.0, 80.0), Radii([[30.0, 12.0], [0.0, 0.0], [8.0, 8.0], [4.0, 20.0]]), filter([FilterOp::Blur(3.0)]), None);
        dl.rect(Rect::new(26.0, 26.0, 10.0, 10.0), 0.0, Fill::Solid(over));
        // the second one sits over a part of the first
        dl.backdrop(Rect::new(100.0, 80.0, 60.0, 50.0), Radii::uniform(10.0), filter([FilterOp::Color(ColorMatrix::invert(1.0))]), None);
        dl.rect(Rect::new(250.0, 40.0, 20.0, 20.0), 0.0, Fill::Solid(third));
        dl.backdrop(Rect::new(240.0, 30.0, 80.0, 60.0), Radii::uniform(0.0), filter([FilterOp::Blur(6.0), FilterOp::Color(ColorMatrix::saturate(2.0))]), None);
        dl.rect(Rect::new(300.0, 200.0, 20.0, 20.0), 0.0, Fill::Solid(far));
        dl
    };
    let fonts = FontCollection::new();
    let (w, h) = (W as u32, H as u32);
    let mut kept = Surface::new(w, h);
    let mut changes = FatmapRenderer::new(1);
    let mut step = |name: &str, list: &DisplayList| -> Vec<PixelRect> {
        let damage = changes.render_changes(list, &fonts, &mut kept, 1.0, 0xFF18_1C24).to_vec();
        let mut want = Surface::new(w, h);
        FatmapRenderer::new(1).render(list, &fonts, &mut want, 1.0, 0xFF18_1C24);
        if let Some((x, y)) = same(&kept, &want) {
            panic!("{name}: pixel ({x}, {y}) is {:08X}, a full render gives {:08X}; damage {damage:?}", kept.pixel(x, y), want.pixel(x, y));
        }
        damage
    };
    let (a, b, c) = (0xFFD0_3020, 0xFF20_D030, 0xFF30_20D0);
    assert_eq!(step("first", &scene(a, a, a, a)), [PixelRect::new(0, 0, w as i32, h as i32)]);
    assert!(step("same", &scene(a, a, a, a)).is_empty());
    // far from every backdrop: only that rect
    assert_eq!(step("far", &scene(a, a, a, b)), [PixelRect::new(299, 199, 321, 221)]);
    // under the third backdrop: all of its box, and nothing else
    assert_eq!(step("third", &scene(a, a, b, b)), [PixelRect::new(239, 29, 321, 91)]);
    // under the first: its box, and the box of the second one that sits over it
    let both = PixelRect::new(19, 19, 161, 131);
    assert_eq!(step("under", &scene(b, a, b, b)), [both]);
    // drawn over the first: the same boxes (the box is drawn again from the start)
    assert_eq!(step("over", &scene(b, b, b, b)), [both]);
    // two changes at once: two boxes that do not touch
    let two = step("two", &scene(b, c, c, b));
    assert_eq!(two.len(), 2);
    assert!(two.contains(&both) && two.contains(&PixelRect::new(239, 29, 321, 91)), "{two:?}");
}
