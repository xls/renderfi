//! Effect layers on the UI side: which nodes get a layer, what the layer
//! holds, and the kept pictures ("chunks") that make fades and moves cheap.
//!
//! A node gets a layer (`Cmd::PushLayer`) only when it needs one:
//! - `opacity` below 1 with more than one child that is drawn (group
//!   opacity: overlapping children fade as one picture). A leaf, and a node
//!   with one child, fade the cheap way: each colour is multiplied by the
//!   opacity, and the opacity goes on to the nodes below;
//! - a `filter`;
//! - a `mix-blend-mode` other than normal;
//! - a mask: `mask-image`, or a `clip-path` that is an ellipse or a polygon;
//! - `will-change: transform | opacity | filter`.
//! - `isolation: isolate`: the layer is the group the `mix-blend-mode`
//!   of the nodes inside blends with, so they do not reach what is behind.
//!
//! `clip-path: inset()` and `circle()` are plain rounded clips, and
//! `backdrop-filter` is one `Cmd::Backdrop`: they need no layer.
//!
//! The commands of a layer node's subtree are recorded into a display list
//! of their own, the chunk, in coordinates that start at the node's corner.
//! The frame's list holds `PushLayer`, a `Cmd::List` with the chunk and
//! `PopLayer`. The chunk is kept. While nothing in the subtree changes its
//! picture (`FrameState::touch` notes every change) a later frame uses the
//! chunk again and does not visit the subtree: the opacity, transform or
//! filter of the node can change and nothing is recorded. The layer's
//! `cache` pair tells a GPU backend the same thing, so it keeps the texture.

use rf_core::deco::BgBox;
use rf_core::effects::{Blend, ClipShape, Composite, FilterFn, FilterList, MaskImage, MaskLayer, MaskMode, NodeEffects};
use rf_core::style::PaintStyle;
use rf_core::NodeId;
use rf_render::{BlendMode, Cmd, ColorMatrix, DisplayList, FillRule, Filter, FilterOp, Layer, Paint, Path, PathVerb, Radii, Rect, Spread};
use crate::vectors::Pictures;
use std::sync::Arc;

/// The kept picture of one layer node.
pub(crate) struct Chunk {
    /// The node's subtree, with the corner the node was recorded at as 0,0.
    pub list: Arc<DisplayList>,
    /// A box around what `list` draws (x0 y0 x1 y1).
    pub bounds: [f32; 4],
    /// The mask in the same coordinates, with what it was made from.
    pub mask: Option<(MaskKey, Arc<DisplayList>)>,
    /// A number no other recording has: the layer's cache version.
    pub version: u64,
    /// `FrameState::paint_clock` when it was recorded.
    pub recorded: u64,
    /// The paint that used it last.
    pub used: u64,
    /// Boxes inside were snapped to the pixel grid of this scale. None:
    /// not snapped (the node moves or grows: its text is not hinted). A
    /// scale of 0 is still "on the grid": the text is hinted.
    pub grid: Option<f32>,
    /// How far the node's true corner was from the snapped one it was
    /// recorded at. Another distance snaps the boxes inside to other
    /// pixels, so the picture is recorded again (not while the node's
    /// transform animates: it would be recorded in every frame).
    pub phase: (f32, f32),
    /// The part of the layer it holds, in its coordinates (x0 y0 x1 y1):
    /// the view around it then, grown by its size on each side; all of
    /// it (infinite) when the whole layer fit in that. A layer of a long
    /// list (a feed in a box that fades or has `will-change`) records what
    /// is near the view, and again when the view leaves that part.
    pub view: [f32; 4],
}

/// What a mask list was made from: the same key gives the same mask.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MaskKey {
    masks: Vec<MaskLayer>,
    /// `mask-border`, with the border widths (top, right, bottom, left).
    border: Option<(Box<rf_core::border_image::BorderImage>, [f32; 4])>,
    shape: Option<ClipShape>,
    /// The border box (at 0,0), the padding box and the content box.
    boxes: [Rect; 3],
    /// The corners of the border box: a layer is cut to its `mask-clip`
    /// box with the curves of that box, as a background is.
    radii: Radii,
    /// Where a layer with `mask-clip: no-clip` is painted: the border box
    /// and what the node draws outside it.
    area: Rect,
    /// Id and version of the pixels of each `url()` mask.
    pixels: Vec<(u64, u64)>,
    /// Device pixels per px, for `image-set()`.
    scale: f32,
}

/// The effects alone ask for a layer. `shape`: the node's `clip-path` in px,
/// if it is known (else every clip-path counts).
pub(crate) fn effect_layer(e: &NodeEffects, shape: Option<&ClipShape>) -> bool {
    let masked = match (shape, &e.clip_path) {
        (Some(s), _) => !matches!(s, ClipShape::Round { .. }),
        (None, Some(c)) => !c.may_be_round(),
        (None, None) => false,
    };
    !e.filter.is_none() || e.blend != Blend::Normal || !e.masks.is_empty() || e.mask_border.is_some() || e.will_change || e.isolate || masked
}

/// A CSS filter list as the renderer's filter (neighbour colour functions
/// become one matrix).
pub(crate) fn to_filter(list: &FilterList) -> Filter {
    rf_render::effect::filter(list.0.iter().map(|f| match *f {
        FilterFn::Blur(sigma) => FilterOp::Blur(sigma),
        FilterFn::Brightness(v) => FilterOp::Color(ColorMatrix::brightness(v)),
        FilterFn::Contrast(v) => FilterOp::Color(ColorMatrix::contrast(v)),
        FilterFn::Grayscale(v) => FilterOp::Color(ColorMatrix::grayscale(v)),
        FilterFn::Sepia(v) => FilterOp::Color(ColorMatrix::sepia(v)),
        FilterFn::Saturate(v) => FilterOp::Color(ColorMatrix::saturate(v)),
        FilterFn::HueRotate(degrees) => FilterOp::Color(ColorMatrix::hue_rotate(degrees)),
        FilterFn::Invert(v) => FilterOp::Color(ColorMatrix::invert(v)),
        FilterFn::Opacity(v) => FilterOp::Color(ColorMatrix::opacity(v)),
        FilterFn::DropShadow { dx, dy, blur, color } => FilterOp::DropShadow { dx, dy, blur, color },
    }))
}

pub(crate) fn blend_mode(b: Blend) -> BlendMode {
    match b {
        Blend::Normal => BlendMode::Normal,
        Blend::Multiply => BlendMode::Multiply,
        Blend::Screen => BlendMode::Screen,
        Blend::Overlay => BlendMode::Overlay,
        Blend::Darken => BlendMode::Darken,
        Blend::Lighten => BlendMode::Lighten,
        Blend::ColorDodge => BlendMode::ColorDodge,
        Blend::ColorBurn => BlendMode::ColorBurn,
        Blend::HardLight => BlendMode::HardLight,
        Blend::SoftLight => BlendMode::SoftLight,
        Blend::Difference => BlendMode::Difference,
        Blend::Exclusion => BlendMode::Exclusion,
        Blend::Hue => BlendMode::Hue,
        Blend::Saturation => BlendMode::Saturation,
        Blend::Color => BlendMode::Color,
        Blend::Luminosity => BlendMode::Luminosity,
        Blend::PlusLighter => BlendMode::PlusLighter,
    }
}

fn rect_path(width: f32, height: f32) -> Arc<Path> {
    Arc::new(Path::new(vec![PathVerb::MoveTo(0.0, 0.0), PathVerb::LineTo(width, 0.0), PathVerb::LineTo(width, height), PathVerb::LineTo(0.0, height), PathVerb::Close]))
}

/// The boxes a mask layer can be cut to or measured from, with the
/// border box `rect` at 0,0: the border box, the padding box and the
/// content box (`content` is where the layout put it), and the corners
/// of the border box.
pub(crate) fn mask_boxes(ps: &PaintStyle, rect: &Rect, content: &Rect) -> ([Rect; 3], Radii) {
    let w = ps.border_sides().map(|s| s.0);
    let border = Rect::new(0.0, 0.0, rect.width, rect.height);
    let padding = Rect::new(w[3], w[0], (rect.width - w[1] - w[3]).max(0.0), (rect.height - w[0] - w[2]).max(0.0));
    ([border, padding, Rect::new(content.x - rect.x, content.y - rect.y, content.width, content.height)], crate::deco::radii(ps, rect))
}

/// The key of the mask of a node, or `None` without one. `boxes`: see
/// [`mask_boxes`]; `bounds`: a box around what the node draws, with its
/// corner at 0,0 (x0 y0 x1 y1).
pub(crate) fn mask_key(e: &NodeEffects, shape: Option<ClipShape>, (boxes, radii): ([Rect; 3], Radii), bounds: [f32; 4], images: Pictures, scale: f32) -> Option<MaskKey> {
    let shape = shape.filter(|s| !matches!(s, ClipShape::Round { .. }));
    if e.masks.is_empty() && e.mask_border.is_none() && shape.is_none() {
        return None;
    }
    let pixels = e
        .masks
        .iter()
        .filter_map(|m| match m.layer.image.pick(scale).0 {
            MaskImage::Url(name) => images.key(name),
            _ => None,
        })
        .collect();
    let b = boxes[0];
    let area = if e.masks.iter().any(|m| m.no_clip) {
        let (x0, y0, x1, y1) = (bounds[0].min(0.0), bounds[1].min(0.0), bounds[2].max(b.width), bounds[3].max(b.height));
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    } else {
        b
    };
    let mut pixels: Vec<(u64, u64)> = pixels;
    if let Some(MaskImage::Url(name)) = e.mask_border.as_ref().map(|b| &b.source) {
        pixels.extend(images.key(name));
    }
    // (the border widths: a mask border measures with them)
    let p = boxes[1];
    let border = [p.y, boxes[0].width - p.x - p.width, boxes[0].height - p.y - p.height, p.x];
    Some(MaskKey { masks: e.masks.clone(), border: e.mask_border.clone().map(|b| (b, border)), shape, boxes, radii, area, pixels, scale })
}

/// The renderer's operator for a `mask-composite`.
fn composite_mode(c: Composite) -> BlendMode {
    match c {
        Composite::Add => BlendMode::Normal,
        Composite::Subtract => BlendMode::SourceOut,
        Composite::Intersect => BlendMode::SourceIn,
        Composite::Exclude => BlendMode::Xor,
    }
}

/// The mask of `key` as a drawing with the node's corner at 0,0: its alpha
/// is what stays of the node. The layers are drawn from the bottom one
/// up, each put together with those below by its `mask-composite`. With
/// mask layers and a shape, the layers are drawn inside the shape.
pub(crate) fn mask_list(key: &MaskKey, images: Pictures) -> DisplayList {
    let mut dl = DisplayList::new();
    let white = Paint::Solid(0xFFFF_FFFF);
    // the shape as white paths (a rounded box is a clip, not a mask: `mask_key` leaves it out)
    let shape_paths = key.shape.as_ref().map(shape_paths);
    let draw_shape = |dl: &mut DisplayList, paths: &[(Arc<Path>, FillRule)]| {
        for (path, rule) in paths {
            dl.path(path.clone(), rf_render::IDENTITY, Some((white.clone(), *rule)), None);
        }
    };
    if key.masks.is_empty() && key.border.is_none() {
        if let Some(paths) = &shape_paths {
            draw_shape(&mut dl, paths);
        }
        return dl;
    }
    // mask layers inside a shape: the shape is the mask of a layer with them
    if let Some(paths) = &shape_paths {
        let mut shape = DisplayList::new();
        draw_shape(&mut shape, paths);
        dl.push_layer(Layer { mask: Some(Arc::new(shape)), ..Layer::new(key.area) });
    }
    let last = key.masks.len().saturating_sub(1);
    for (i, m) in key.masks.iter().enumerate().rev() {
        // (the bottom layer has nothing below it to be put together with)
        let blend = if i == last { BlendMode::Normal } else { composite_mode(m.composite) };
        let mut one = DisplayList::new();
        mask_layer(&mut one, m, key, images);
        if m.mode == MaskMode::Luminance {
            // the luminance, times the layer's own alpha
            let one = Arc::new(one);
            dl.push_layer(Layer { blend, filter: Some(rf_render::effect::filter([FilterOp::Color(ColorMatrix::LUMINANCE_TO_ALPHA)])), mask: Some(one.clone()), ..Layer::new(key.area) });
            dl.list(one, (0.0, 0.0));
            dl.pop_layer();
        } else if blend != BlendMode::Normal {
            dl.push_layer(Layer { blend, ..Layer::new(key.area) });
            dl.cmds.extend(one.cmds);
            dl.pop_layer();
        } else {
            dl.cmds.extend(one.cmds);
        }
    }
    // the mask border: with mask layers, only where they are too
    if let Some((bi, border)) = &key.border {
        let mut one = DisplayList::new();
        crate::border_image::paint(&mut one, bi, key.boxes[0], *border, images, 1.0, key.scale);
        let blend = if key.masks.is_empty() { BlendMode::Normal } else { BlendMode::SourceIn };
        let area = bi.plan(key.boxes[0].width, key.boxes[0].height, *border, None).area;
        let area = Rect::new(area[0].min(key.area.x), area[1].min(key.area.y), (area[2] - area[0]).max(key.area.width), (area[3] - area[1]).max(key.area.height));
        if bi.luminance {
            let one = Arc::new(one);
            dl.push_layer(Layer { blend, filter: Some(rf_render::effect::filter([FilterOp::Color(ColorMatrix::LUMINANCE_TO_ALPHA)])), mask: Some(one.clone()), ..Layer::new(area) });
            dl.list(one, (0.0, 0.0));
            dl.pop_layer();
        } else if blend != BlendMode::Normal {
            dl.push_layer(Layer { blend, ..Layer::new(area) });
            dl.cmds.extend(one.cmds);
            dl.pop_layer();
        } else {
            dl.cmds.extend(one.cmds);
        }
    }
    if shape_paths.is_some() {
        dl.pop_layer();
    }
    dl
}

/// A `clip-path` shape as paths with their fill rules.
fn shape_paths(shape: &ClipShape) -> Vec<(Arc<Path>, FillRule)> {
    match shape {
        ClipShape::Polygon(points) => {
            let mut verbs: Vec<PathVerb> = points.iter().enumerate().map(|(i, p)| if i == 0 { PathVerb::MoveTo(p.0, p.1) } else { PathVerb::LineTo(p.0, p.1) }).collect();
            verbs.push(PathVerb::Close);
            vec![(Arc::new(Path::new(verbs)), FillRule::NonZero)]
        }
        ClipShape::Ellipse { cx, cy, rx, ry } => vec![(Arc::new(ellipse(*cx, *cy, *rx, *ry)), FillRule::NonZero)],
        ClipShape::Round { rect, .. } => vec![(rect_path(rect[2] - rect[0], rect[3] - rect[1]), FillRule::NonZero)],
        ClipShape::Path(parts) => parts
            .iter()
            .map(|p| {
                let verbs = p
                    .cmds
                    .iter()
                    .map(|c| match *c {
                        rf_svg::PathCmd::MoveTo(x, y) => PathVerb::MoveTo(x, y),
                        rf_svg::PathCmd::LineTo(x, y) => PathVerb::LineTo(x, y),
                        rf_svg::PathCmd::QuadTo(a, b, x, y) => PathVerb::QuadTo(a, b, x, y),
                        rf_svg::PathCmd::CubicTo(a, b, c, d, x, y) => PathVerb::CubicTo(a, b, c, d, x, y),
                        rf_svg::PathCmd::Close => PathVerb::Close,
                    })
                    .collect();
                (Arc::new(Path::new(verbs)), if p.even_odd { FillRule::EvenOdd } else { FillRule::NonZero })
            })
            .collect(),
    }
}

/// The boxes of a node for `clip-path` (`margins`: top, right, bottom,
/// left), with its border box at 0,0.
pub(crate) fn clip_boxes(ps: &PaintStyle, rect: &Rect, content: &Rect, margins: [f32; 4]) -> rf_core::effects::ClipBoxes {
    let (w, h) = (rect.width, rect.height);
    let b = ps.border_sides().map(|s| s.0);
    let (cx, cy) = (content.x - rect.x, content.y - rect.y);
    rf_core::effects::ClipBoxes {
        border: [0.0, 0.0, w, h],
        padding: [b[3], b[0], (w - b[1]).max(b[3]), (h - b[2]).max(b[0])],
        content: [cx, cy, cx + content.width, cy + content.height],
        margin: [-margins[3], -margins[0], w + margins[1], h + margins[2]],
        radii: ps.radii_in(w, h),
    }
}

/// One mask layer: its image in tiles (`mask-size`, `-position`,
/// `-repeat`, measured from the `mask-origin` box), cut to the
/// `mask-clip` box.
fn mask_layer(dl: &mut DisplayList, m: &MaskLayer, key: &MaskKey, images: Pictures) {
    let l = &m.layer;
    let pick = |b: BgBox| match b {
        BgBox::Padding => key.boxes[1],
        BgBox::Content => key.boxes[2],
        BgBox::Border | BgBox::Text => key.boxes[0],
    };
    let (origin, clip) = (pick(l.origin), if m.no_clip { key.area } else { pick(l.clip) });
    let (image, density) = l.image.pick(key.scale);
    let own = match image {
        MaskImage::Url(name) => match images.size(name, density, (origin.width, origin.height)) {
            Some(size) => Some(size),
            // not loaded (yet): the layer is transparent
            None => return,
        },
        _ => None,
    };
    let tiles = crate::deco::tiles_of(l.size, l.x, l.y, (l.repeat_x, l.repeat_y), &origin, own);
    if !(tiles.tile.width > 0.0 && tiles.tile.height > 0.0) {
        return;
    }
    let ((x0, x1), (y0, y1)) = tiles.range(&clip);
    if (x1 - x0) * (y1 - y0) > 1024 {
        return;
    }
    // a tile that reaches past the clip box is cut
    let (first, end) = (tiles.at(x0, y0), tiles.at(x1 - 1, y1 - 1));
    let past = first.x < clip.x || first.y < clip.y || end.x + end.width > clip.x + clip.width || end.y + end.height > clip.y + clip.height;
    // (and the box has the curves of the border box, made smaller by the
    // borders and the padding: CSS cuts a mask layer as a background)
    let radii = if m.no_clip { Radii::default() } else { crate::deco::inner_radii(&key.radii, &key.boxes[0], &clip) };
    let cut = (past || !radii.is_zero()) && !m.no_clip;
    let layered = cut && dl.push_clip_radii(clip, &radii);
    for ty in y0..y1 {
        for tx in x0..x1 {
            mask_tile(dl, image, tiles.at(tx, ty), images, key.scale);
        }
    }
    if cut {
        dl.pop_clip_radii(layered);
    }
}

/// One tile of a mask image, at `r`.
fn mask_tile(dl: &mut DisplayList, image: &MaskImage, r: Rect, images: Pictures, scale: f32) {
    let (w, h) = (r.width, r.height);
    let rect = |w: f32, h: f32| Arc::new(Path::new(vec![PathVerb::MoveTo(r.x, r.y), PathVerb::LineTo(r.x + w, r.y), PathVerb::LineTo(r.x + w, r.y + h), PathVerb::LineTo(r.x, r.y + h), PathVerb::Close]));
    match image {
        MaskImage::Linear { angle, stops, repeating, space } => {
            // CSS: 0deg points up, angles grow clockwise; the line goes
            // through the middle and is as long as the box is in its direction
            let (sin, cos) = angle.to_radians().sin_cos();
            let length = (w * sin).abs() + (h * cos).abs();
            let (cx, cy, dx, dy) = (r.x + w / 2.0, r.y + h / 2.0, sin * length / 2.0, -cos * length / 2.0);
            let (from, to, stops) = repeat_span(MaskImage::stops_in(stops, length, *space), *repeating, false);
            let (x1, y1) = (cx - dx + 2.0 * dx * from, cy - dy + 2.0 * dy * from);
            let (x2, y2) = (cx - dx + 2.0 * dx * to, cy - dy + 2.0 * dy * to);
            let paint = Paint::Linear { x1, y1, x2, y2, stops: stops.into(), spread: spread(*repeating), transform: rf_render::IDENTITY };
            dl.path(rect(w, h), rf_render::IDENTITY, Some((paint, FillRule::NonZero)), None);
        }
        MaskImage::Radial { circle, size, x, y, stops, repeating, space } => {
            let (cx, cy) = (x.resolve(w), y.resolve(h));
            let (rx, ry) = size.radii(*circle, cx, cy, w, h);
            if rx > 0.0 && ry > 0.0 {
                // an ellipse is a circle drawn through a transform that
                // scales the y axis: path and gradient are given before it
                let k = ry / rx;
                // (a repeating radial gradient repeats from the centre to its
                // last stop: the radius is cut there)
                let (_, to, stops) = repeat_span(MaskImage::stops_in(stops, rx, *space), *repeating, true);
                let paint = Paint::Radial { cx: r.x + cx, cy: (r.y + cy) / k, r: rx * to, fx: r.x + cx, fy: (r.y + cy) / k, stops: stops.into(), spread: spread(*repeating), transform: rf_render::IDENTITY };
                let path = Arc::new(Path::new(vec![PathVerb::MoveTo(r.x, r.y / k), PathVerb::LineTo(r.x + w, r.y / k), PathVerb::LineTo(r.x + w, (r.y + h) / k), PathVerb::LineTo(r.x, (r.y + h) / k), PathVerb::Close]));
                dl.path(path, [1.0, 0.0, 0.0, k, 0.0, 0.0], Some((paint, FillRule::NonZero)), None);
            }
        }
        MaskImage::Conic { .. } => {
            if let Some(picture) = crate::deco::conic_picture(image, w, h) {
                dl.image(r, picture);
            }
        }
        MaskImage::Url(name) => {
            if let Some(pixels) = images.get(name) {
                dl.image(r, pixels.clone());
            } else if let Some(v) = images.vector(name) {
                // an SVG: its paths, drawn at the screen's scale (its alpha
                // is the mask; `mask-mode: luminance` reads its colours)
                v.draw_css(dl, r, (r.width, r.height), 1.0);
            }
        }
        // (cross-fade() and image-set() draw as on a background)
        MaskImage::Set(_) | MaskImage::CrossFade(_) => crate::deco::draw_image(dl, image, r, 1.0, images, scale),
    }
}

/// The part of the gradient line that a repeating gradient repeats: from
/// its first stop to its last (as parts of the line), with the stops made
/// parts of that span. The renderer's `Spread::Repeat` repeats the whole
/// line, so the line is cut to the span. `from_zero`: the span starts at 0
/// (a radial gradient, whose start is its centre). Not repeating: the
/// whole line.
fn repeat_span(stops: Vec<(f32, u32)>, repeating: bool, from_zero: bool) -> (f32, f32, Vec<(f32, u32)>) {
    let (first, last) = match (stops.first(), stops.last()) {
        (Some(a), Some(b)) if repeating && b.0 > a.0 && b.0 > 0.0 => (if from_zero { 0.0 } else { a.0 }, b.0),
        _ => return (0.0, 1.0, stops),
    };
    let span = last - first;
    (first, last, stops.into_iter().map(|(t, c)| ((t - first) / span, c)).collect())
}

/// How a gradient goes on past its last stop.
fn spread(repeating: bool) -> Spread {
    if repeating { Spread::Repeat } else { Spread::Pad }
}

/// An ellipse from four curves.
fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Path {
    // the control point distance for a quarter circle
    const K: f32 = 0.552_284_8;
    let (kx, ky) = (rx * K, ry * K);
    Path::new(vec![
        PathVerb::MoveTo(cx + rx, cy),
        PathVerb::CubicTo(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry),
        PathVerb::CubicTo(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy),
        PathVerb::CubicTo(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry),
        PathVerb::CubicTo(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy),
        PathVerb::Close,
    ])
}

/// Add the layer of `node` to `dl`: the chunk, placed with its corner at `at`.
pub(crate) fn emit(dl: &mut DisplayList, node: NodeId, chunk: &Chunk, at: (f32, f32), ps: &PaintStyle, opacity: f32) {
    let b = chunk.bounds;
    let mut layer = Layer::new(Rect::new(b[0] + at.0, b[1] + at.1, b[2] - b[0], b[3] - b[1]));
    layer.opacity = opacity;
    if let Some(e) = ps.effects.as_deref() {
        if !e.filter.is_none() {
            layer.filter = Some(to_filter(&e.filter));
        }
        layer.blend = blend_mode(e.blend);
    }
    layer.mask = chunk.mask.as_ref().map(|(_, list)| Arc::new(DisplayList { cmds: vec![Cmd::List { list: list.clone(), offset: at }] }));
    layer.cache = Some((node.0, chunk.version));
    dl.push_layer(layer);
    dl.list(chunk.list.clone(), at);
    dl.pop_layer();
}
