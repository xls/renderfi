//! Drawing the decorations of a box (`rf_core::deco`): background layers,
//! box shadows, a radius per corner, a border per side and the outline, as
//! the renderer's styled boxes (`rf_render::StyledBox`, `BoxShadow`).
//!
//! A node without decorations never comes here: `frame.rs` draws it with
//! one `Rect` and one `Border`.

use rf_core::deco::{BgLayer, BgSize, BoxDeco, Image as CssImage, Line};
use rf_core::effects::MaskImage;
use rf_core::style::PaintStyle;
use rf_render::{BorderSide, BorderStyle, BoxFill, BoxShadow, DisplayList, Image, Radii, Rect, Stops, StyledBox, with_opacity};
use std::collections::HashMap;
use std::sync::Arc;

/// Most tiles of a gradient that repeats (`background-size` far smaller
/// than the box). More are not drawn.
const MAX_TILES: i64 = 1024;

fn border_style(line: Line) -> BorderStyle {
    match line {
        Line::None => BorderStyle::None,
        Line::Solid => BorderStyle::Solid,
        Line::Dashed => BorderStyle::Dashed,
        Line::Dotted => BorderStyle::Dotted,
    }
}

/// The corner radii of a node's border box.
pub(crate) fn radii(ps: &PaintStyle) -> Radii {
    Radii(ps.radii())
}

/// True when the node's box needs more than `Rect` and `Border`: a
/// background image, corners or sides that differ, a border that is not solid.
pub(crate) fn is_styled(d: &BoxDeco) -> bool {
    !d.layers.is_empty() || d.line != Line::Solid || d.corners.iter().any(Option::is_some) || d.sides.iter().any(|s| *s != Default::default())
}

/// A gradient as the fill of `rect`, its colors faded by `opacity`. `None`
/// for a picture.
pub(crate) fn gradient_fill(image: &CssImage, rect: &Rect, opacity: f32) -> Option<BoxFill> {
    let faded = |stops: Vec<(f32, u32)>| -> Stops { stops.into_iter().map(|(at, c)| (at, with_opacity(c, opacity))).collect() };
    let (w, h) = (rect.width, rect.height);
    match image {
        CssImage::Linear { angle, stops, repeating } => {
            // the line goes through the middle and is as long as the box is in its direction
            let (sin, cos) = angle.to_radians().sin_cos();
            let length = (w * sin).abs() + (h * cos).abs();
            Some(BoxFill::linear_css(rect, *angle, faded(MaskImage::resolved_stops(stops, length)), *repeating))
        }
        CssImage::Radial { circle, x, y, stops, repeating } => {
            // to the farthest corner
            let (cx, cy) = (x.resolve(w), y.resolve(h));
            let (fx, fy) = (cx.max(w - cx), cy.max(h - cy));
            let (rx, ry) = if *circle { (fx.hypot(fy), fx.hypot(fy)) } else { (fx * std::f32::consts::SQRT_2, fy * std::f32::consts::SQRT_2) };
            Some(BoxFill::Radial { center: (rect.x + cx, rect.y + cy), radii: (rx.max(1e-3), ry.max(1e-3)), stops: faded(MaskImage::resolved_stops(stops, rx)), repeating: *repeating })
        }
        CssImage::Url(_) => None,
    }
}

/// One tile of a background layer: `background-size` and
/// `background-position` in the area `area` (the padding box). `own` is the
/// picture's own size, when it has one.
fn tile(layer: &BgLayer, area: &Rect, own: Option<(f32, f32)>) -> Rect {
    let (aw, ah) = (area.width, area.height);
    let (ow, oh) = own.unwrap_or((aw, ah));
    let fit = |pick: fn(f32, f32) -> f32| {
        let k = if ow > 0.0 && oh > 0.0 { pick(aw / ow, ah / oh) } else { 1.0 };
        (ow * k, oh * k)
    };
    let (w, h) = match layer.size {
        BgSize::Auto => (ow, oh),
        BgSize::Cover => fit(f32::max),
        BgSize::Contain => fit(f32::min),
        BgSize::Size(w, h) => {
            let (w, h) = (w.map(|l| l.resolve(aw)), h.map(|l| l.resolve(ah)));
            // `auto` keeps the picture's shape (a gradient has none: the area's size)
            let shaped = |known: f32, known_own: f32, other_own: f32, other_area: f32| if own.is_some() && known_own > 0.0 { known * other_own / known_own } else { other_area };
            match (w, h) {
                (Some(w), Some(h)) => (w, h),
                (Some(w), None) => (w, shaped(w, ow, oh, ah)),
                (None, Some(h)) => (shaped(h, oh, ow, aw), h),
                (None, None) => (ow, oh),
            }
        }
    };
    // a percentage lines up that point of the tile with that point of the area
    let x = area.x + (aw - w) * layer.x.percent / 100.0 + layer.x.px;
    let y = area.y + (ah - h) * layer.y.percent / 100.0 + layer.y.px;
    Rect::new(x, y, w, h)
}

/// Everything `paint` needs to know about where the node is drawn.
pub(crate) struct BoxArgs<'a> {
    /// The border box.
    pub rect: Rect,
    /// The opacity the colors are multiplied by.
    pub opacity: f32,
    /// The node's text color (the outline's color when it has none).
    pub text_color: u32,
    pub images: &'a HashMap<String, Arc<Image>>,
    /// Device pixels per logical pixel (tile edges go on whole pixels), or 0.
    pub scale: f32,
}

/// Draw the box of a node with decorations: the outer shadows, the
/// background color, the background layers, the inset shadows, the border
/// and the outline, in that order (the CSS painting order).
pub(crate) fn paint(dl: &mut DisplayList, ps: &PaintStyle, d: &BoxDeco, args: &BoxArgs) {
    let (r, op) = (args.rect, args.opacity);
    let radii = radii(ps);
    let border = ps.border_sides().map(|(width, color, line)| BorderSide { width, color: with_opacity(color, op), style: border_style(line) });
    outer_shadows(dl, ps, d, args);

    let base = match gradient_ends(ps) {
        // the old two color gradient, top to bottom
        // (exact points: `styled_box` knows this one as the plain gradient)
        Some((top, bottom)) => {
            let middle = r.x + r.width * 0.5;
            BoxFill::Linear { from: (middle, r.y), to: (middle, r.y + r.height), stops: [(0.0, with_opacity(top, op)), (1.0, with_opacity(bottom, op))].into(), repeating: false }
        }
        None => BoxFill::Solid(with_opacity(ps.background, op)),
    };
    let has_inset = d.shadows.iter().any(|s| s.inset);
    if d.layers.is_empty() && !has_inset {
        // one command for fill and border
        dl.styled_box(StyledBox { rect: r, radii, fill: base, border });
    } else {
        dl.styled_box(StyledBox { rect: r, radii, fill: base, border: [BorderSide::NONE; 4] });
        let inner = padding_box(ps, &r);
        for layer in d.layers.iter().rev() {
            paint_layer(dl, layer, &r, &inner, &radii, args);
        }
        inset_shadows(dl, ps, d, args);
        dl.styled_box(StyledBox { rect: r, radii, fill: BoxFill::None, border });
    }
    paint_outline(dl, ps, d, args);
}

/// The top and bottom colors of the old two color gradient
/// (`background-gradient-to`), or `None` when the box has none. A
/// transparent end is the other end's color with no alpha, so the fade
/// does not pass through gray.
pub(crate) fn gradient_ends(ps: &PaintStyle) -> Option<(u32, u32)> {
    if ps.gradient_to == 0 {
        return None;
    }
    let clear = |c: u32, other: u32| if c >> 24 == 0 { other & 0x00FF_FFFF } else { c };
    Some((clear(ps.background, ps.gradient_to), clear(ps.gradient_to, ps.background)))
}

/// The padding box of the border box `r`: inside the border.
fn padding_box(ps: &PaintStyle, r: &Rect) -> Rect {
    let w = ps.border_sides().map(|s| s.0);
    Rect::new(r.x + w[3], r.y + w[0], (r.width - w[1] - w[3]).max(0.0), (r.height - w[0] - w[2]).max(0.0))
}

/// The outer box shadows, the last one first (it is at the bottom). A
/// shadow under a box that hides it is drawn whole (one cheap command).
/// Under a box one can see through, it is cut out, as in CSS.
pub(crate) fn outer_shadows(dl: &mut DisplayList, ps: &PaintStyle, d: &BoxDeco, args: &BoxArgs) {
    let (r, op) = (args.rect, args.opacity);
    let hides = op >= 1.0 && ps.background >> 24 == 0xFF && (ps.gradient_to == 0 || ps.gradient_to >> 24 == 0xFF);
    for s in d.shadows.iter().rev().filter(|s| !s.inset) {
        let mut shadow = BoxShadow::outer(r, radii(ps), s.dx, s.dy, s.blur, s.spread, with_opacity(s.color, op));
        if hides {
            shadow.cut = rf_render::ShadowCut::None;
        }
        dl.box_shadow(shadow);
    }
}

/// The inset box shadows: inside the padding box, over the background.
pub(crate) fn inset_shadows(dl: &mut DisplayList, ps: &PaintStyle, d: &BoxDeco, args: &BoxArgs) {
    if !d.shadows.iter().any(|s| s.inset) {
        return;
    }
    let r = args.rect;
    let inner = padding_box(ps, &r);
    let inner_radii = radii(ps).clamped(r.width, r.height).inset(ps.border_sides().map(|s| s.0));
    for s in d.shadows.iter().rev().filter(|s| s.inset) {
        dl.box_shadow(BoxShadow::inset(inner, inner_radii, s.dx, s.dy, s.blur, s.spread, with_opacity(s.color, args.opacity)));
    }
}

/// The outline of a node: a ring around its border box.
pub(crate) fn paint_outline(dl: &mut DisplayList, ps: &PaintStyle, d: &BoxDeco, args: &BoxArgs) {
    let o = &d.outline;
    if o.is_none() {
        return;
    }
    let color = if o.color >> 24 == 0 { args.text_color } else { o.color };
    let r = args.rect;
    dl.styled_box(StyledBox::outline(r, radii(ps).clamped(r.width, r.height), o.width, o.offset, border_style(o.line), with_opacity(color, args.opacity)));
}

/// One background layer over the border box `r`; `inner` is the padding box.
fn paint_layer(dl: &mut DisplayList, layer: &BgLayer, r: &Rect, inner: &Rect, radii: &Radii, args: &BoxArgs) {
    let opacity = args.opacity * layer.opacity;
    if opacity <= 0.0 {
        return;
    }
    if layer.fills_box() {
        if let Some(fill) = gradient_fill(&layer.image, r, opacity) {
            dl.styled_box(StyledBox { rect: *r, radii: *radii, fill, border: [BorderSide::NONE; 4] });
        }
        return;
    }
    let picture = match &layer.image {
        CssImage::Url(name) => match args.images.get(name) {
            Some(i) => Some(i),
            // not loaded (yet): nothing to draw
            None => return,
        },
        _ => None,
    };
    let tile = tile(layer, inner, picture.map(|i| (i.natural_size().0 as f32, i.natural_size().1 as f32)));
    if tile.is_empty() {
        return;
    }
    let layered = dl.push_clip_radii(*r, radii);
    match picture {
        Some(image) => dl.image_tiled(*r, tile, image.clone(), opacity, layer.repeat_x, layer.repeat_y, args.scale),
        None => {
            let range = |repeat: bool, from: f32, size: f32, lo: f32, hi: f32| if repeat { (((lo - from) / size).floor() as i64, ((hi - from) / size).ceil() as i64) } else { (0, 1) };
            let (x0, x1) = range(layer.repeat_x, tile.x, tile.width, r.x, r.x + r.width);
            let (y0, y1) = range(layer.repeat_y, tile.y, tile.height, r.y, r.y + r.height);
            if (x1 - x0) * (y1 - y0) <= MAX_TILES {
                for y in y0..y1 {
                    for x in x0..x1 {
                        let rect = Rect::new(tile.x + tile.width * x as f32, tile.y + tile.height * y as f32, tile.width, tile.height);
                        if let Some(fill) = gradient_fill(&layer.image, &rect, opacity) {
                            dl.styled_box(StyledBox { rect, radii: Radii::ZERO, fill, border: [BorderSide::NONE; 4] });
                        }
                    }
                }
            }
        }
    }
    dl.pop_clip_radii(layered);
}

/// The clip of a node's children (`overflow` not `visible`) for the border
/// box `r`: the padding box with the inner radii, as in CSS. A clip at the
/// border box would let the children paint over the border where it
/// curves, so a dark child made the rounded corner look dark.
pub(crate) fn child_clip(ps: &PaintStyle, r: &Rect) -> (Rect, Radii) {
    let widths = ps.border_sides().map(|s| s.0);
    if widths == [0.0; 4] {
        return (*r, radii(ps));
    }
    (padding_box(ps, r), radii(ps).clamped(r.width, r.height).inset(widths))
}

/// True when the clip of the node's children is a layer (corners that
/// differ) and not a plain rounded clip: see `DisplayList::push_clip_radii`.
pub(crate) fn clip_is_layer(ps: &PaintStyle, rect: &Rect) -> bool {
    if ps.deco.is_none() {
        return false;
    }
    let (r, radii) = child_clip(ps, rect);
    radii.clamped(r.width, r.height).as_uniform().is_none()
}
