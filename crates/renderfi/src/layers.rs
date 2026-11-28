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

use rf_core::effects::{Blend, ClipShape, FilterFn, FilterList, MaskImage, NodeEffects};
use rf_core::style::PaintStyle;
use rf_core::NodeId;
use rf_render::{BlendMode, Cmd, ColorMatrix, DisplayList, FillRule, Filter, FilterOp, Image, Layer, Paint, Path, PathVerb, Rect, Spread};
use std::collections::HashMap;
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
}

/// What a mask list was made from: the same key gives the same mask.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MaskKey {
    image: Option<MaskImage>,
    place: rf_core::effects::MaskPlace,
    shape: Option<ClipShape>,
    size: (f32, f32),
    /// Id and version of the pixels of a `url()` mask.
    pixels: Option<(u64, u64)>,
}

/// The effects alone ask for a layer. `shape`: the node's `clip-path` in px,
/// if it is known (else every clip-path counts).
pub(crate) fn effect_layer(e: &NodeEffects, shape: Option<&ClipShape>) -> bool {
    let masked = match (shape, &e.clip_path) {
        (Some(s), _) => !matches!(s, ClipShape::Round { .. }),
        (None, Some(c)) => !matches!(c, rf_core::effects::ClipPath::Inset { .. } | rf_core::effects::ClipPath::Circle { .. }),
        (None, None) => false,
    };
    !e.filter.is_none() || e.blend != Blend::Normal || e.mask.is_some() || e.will_change || masked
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

fn blend_mode(b: Blend) -> BlendMode {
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
    }
}

fn rect_path(width: f32, height: f32) -> Arc<Path> {
    Arc::new(Path::new(vec![PathVerb::MoveTo(0.0, 0.0), PathVerb::LineTo(width, 0.0), PathVerb::LineTo(width, height), PathVerb::LineTo(0.0, height), PathVerb::Close]))
}

/// The key of the mask of a node `width x height`, or `None` without one.
pub(crate) fn mask_key(e: &NodeEffects, shape: Option<ClipShape>, width: f32, height: f32, images: &HashMap<String, Arc<Image>>) -> Option<MaskKey> {
    let shape = shape.filter(|s| !matches!(s, ClipShape::Round { .. }));
    if e.mask.is_none() && shape.is_none() {
        return None;
    }
    let pixels = match &e.mask {
        Some(MaskImage::Url(name)) => images.get(name).map(|i| (i.id(), i.version())),
        _ => None,
    };
    Some(MaskKey { image: e.mask.clone(), place: e.mask_place, shape, size: (width, height), pixels })
}

/// The mask of `key` as a drawing with the node's corner at 0,0: its alpha
/// is what stays of the node. With a `mask-image` and a shape, the image is
/// drawn inside the shape.
pub(crate) fn mask_list(key: &MaskKey, images: &HashMap<String, Arc<Image>>) -> DisplayList {
    let (w, h) = key.size;
    let mut dl = DisplayList::new();
    let white = Paint::Solid(0xFFFF_FFFF);
    let shape_path = key.shape.as_ref().map(|shape| match shape {
        ClipShape::Polygon(points) => {
            let mut verbs: Vec<PathVerb> = points.iter().enumerate().map(|(i, p)| if i == 0 { PathVerb::MoveTo(p.0, p.1) } else { PathVerb::LineTo(p.0, p.1) }).collect();
            verbs.push(PathVerb::Close);
            Arc::new(Path::new(verbs))
        }
        ClipShape::Ellipse { cx, cy, rx, ry } => Arc::new(ellipse(*cx, *cy, *rx, *ry)),
        // (a rounded box is a clip, not a mask: `mask_key` leaves it out)
        ClipShape::Round { rect, .. } => rect_path(rect[2] - rect[0], rect[3] - rect[1]),
    });
    let Some(image) = &key.image else {
        if let Some(path) = shape_path {
            dl.path(path, rf_render::IDENTITY, Some((white, FillRule::NonZero)), None);
        }
        return dl;
    };
    // an image inside a shape: the shape is the mask of a layer with the image
    if let Some(path) = &shape_path {
        let mut shape = DisplayList::new();
        shape.path(path.clone(), rf_render::IDENTITY, Some((white, FillRule::NonZero)), None);
        dl.push_layer(Layer { mask: Some(Arc::new(shape)), ..Layer::new(Rect::new(0.0, 0.0, w, h)) });
    }
    // where the image is, and its tiles (`mask-size`, `-position`, `-repeat`)
    let own = match image {
        MaskImage::Url(name) => images.get(name).map(|i| (i.width as f32, i.height as f32)),
        _ => None,
    };
    let p = &key.place;
    let area = Rect::new(0.0, 0.0, w, h);
    let tile = crate::deco::tile_of(p.size, p.x, p.y, &area, own);
    if tile.width > 0.0 && tile.height > 0.0 {
        let range = |repeat: bool, from: f32, size: f32, end: f32| if repeat { (((0.0 - from) / size).floor() as i64, ((end - from) / size).ceil() as i64) } else { (0, 1) };
        let (x0, x1) = range(p.repeat_x, tile.x, tile.width, w);
        let (y0, y1) = range(p.repeat_y, tile.y, tile.height, h);
        if (x1 - x0) * (y1 - y0) <= 1024 {
            for ty in y0..y1 {
                for tx in x0..x1 {
                    let r = Rect::new(tile.x + tile.width * tx as f32, tile.y + tile.height * ty as f32, tile.width, tile.height);
                    mask_tile(&mut dl, image, r, images);
                }
            }
        }
    }
    if shape_path.is_some() {
        dl.pop_layer();
    }
    dl
}

/// One tile of a mask image, at `r`.
fn mask_tile(dl: &mut DisplayList, image: &MaskImage, r: Rect, images: &HashMap<String, Arc<Image>>) {
    let (w, h) = (r.width, r.height);
    let rect = |w: f32, h: f32| Arc::new(Path::new(vec![PathVerb::MoveTo(r.x, r.y), PathVerb::LineTo(r.x + w, r.y), PathVerb::LineTo(r.x + w, r.y + h), PathVerb::LineTo(r.x, r.y + h), PathVerb::Close]));
    match image {
        MaskImage::Linear { angle, stops, repeating } => {
            // CSS: 0deg points up, angles grow clockwise; the line goes
            // through the middle and is as long as the box is in its direction
            let (sin, cos) = angle.to_radians().sin_cos();
            let length = (w * sin).abs() + (h * cos).abs();
            let (cx, cy, dx, dy) = (r.x + w / 2.0, r.y + h / 2.0, sin * length / 2.0, -cos * length / 2.0);
            let stops: Arc<[(f32, u32)]> = MaskImage::resolved_stops(stops, length).into();
            let paint = Paint::Linear { x1: cx - dx, y1: cy - dy, x2: cx + dx, y2: cy + dy, stops, spread: spread(*repeating), transform: rf_render::IDENTITY };
            dl.path(rect(w, h), rf_render::IDENTITY, Some((paint, FillRule::NonZero)), None);
        }
        MaskImage::Radial { circle, x, y, stops, repeating } => {
            // to the farthest corner
            let (cx, cy) = (x.resolve(w), y.resolve(h));
            let (fx, fy) = (cx.max(w - cx), cy.max(h - cy));
            let (rx, ry) = if *circle { (fx.hypot(fy), fx.hypot(fy)) } else { (fx * std::f32::consts::SQRT_2, fy * std::f32::consts::SQRT_2) };
            if rx > 0.0 && ry > 0.0 {
                // an ellipse is a circle drawn through a transform that
                // scales the y axis: path and gradient are given before it
                let k = ry / rx;
                let stops: Arc<[(f32, u32)]> = MaskImage::resolved_stops(stops, rx).into();
                let paint = Paint::Radial { cx: r.x + cx, cy: (r.y + cy) / k, r: rx, fx: r.x + cx, fy: (r.y + cy) / k, stops, spread: spread(*repeating), transform: rf_render::IDENTITY };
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
            }
        }
    }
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
