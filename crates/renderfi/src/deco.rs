//! Drawing the decorations of a box (`rf_core::deco`): background layers,
//! box shadows, a radius per corner, a border per side and the outline, as
//! the renderer's styled boxes (`rf_render::StyledBox`, `BoxShadow`).
//!
//! A node without decorations never comes here: `frame.rs` draws it with
//! one `Rect` and one `Border`.

use rf_core::deco::{Attach, BgBox, BgLayer, BgSize, BoxDeco, Image as CssImage, Line, Repeat};
use rf_core::effects::{Len, MaskImage};
use rf_core::style::PaintStyle;
use rf_render::{BorderSide, BorderStyle, BoxFill, BoxShadow, DisplayList, Image, Layer, Radii, Rect, Stops, StyledBox, with_opacity};
use crate::vectors::Pictures;
use std::sync::Arc;

/// Call `f` with each picture name that the `url()`s of `ps` use:
/// background layers, `border-image-source`, mask layers and
/// `mask-border-source`. Of an `image-set()` only the picture for the
/// scale `scale`; of a `cross-fade()` every one.
pub(crate) fn css_urls(ps: &PaintStyle, scale: f32, f: &mut impl FnMut(&str)) {
    fn walk(image: &CssImage, scale: f32, f: &mut impl FnMut(&str)) {
        match image.pick(scale).0 {
            CssImage::Url(name) if !name.is_empty() && !name.starts_with('#') => f(name),
            CssImage::CrossFade(parts) => parts.iter().for_each(|(p, _)| walk(p, scale, f)),
            _ => {}
        }
    }
    if let Some(d) = ps.deco.as_deref() {
        d.layers.iter().for_each(|l| walk(&l.image, scale, f));
        if let Some(bi) = d.border_image.as_deref() {
            walk(&bi.source, scale, f);
        }
    }
    if let Some(e) = ps.effects.as_deref() {
        e.masks.iter().for_each(|m| walk(&m.layer.image, scale, f));
        if let Some(bi) = e.mask_border.as_deref() {
            walk(&bi.source, scale, f);
        }
    }
}

/// Most tiles of a gradient that repeats (`background-size` far smaller
/// than the box). More are not drawn.
const MAX_TILES: i64 = 1024;

fn border_style(line: Line) -> BorderStyle {
    match line {
        Line::None => BorderStyle::None,
        Line::Dashed => BorderStyle::Dashed,
        Line::Dotted => BorderStyle::Dotted,
        Line::Solid | Line::Double | Line::Groove | Line::Ridge | Line::Inset | Line::Outset => BorderStyle::Solid,
    }
}

/// A style the renderer has no line for: drawn as two solid rings, or
/// with shaded sides.
fn is_drawn_here(line: Line) -> bool {
    matches!(line, Line::Double | Line::Groove | Line::Ridge | Line::Inset | Line::Outset)
}

/// `color` darker, for the shaded sides of `inset`, `outset`, `groove`
/// and `ridge`.
fn shade(color: u32) -> u32 {
    let ch = |s: u32| ((((color >> s) & 0xFF) as f32 * 0.55).round() as u32) << s;
    (color & 0xFF00_0000) | ch(16) | ch(8) | ch(0)
}

/// The border of the border box `r` with corners `radii`, with the
/// styles the renderer lacks made of what it has: `double` is two rings
/// of a third of the width; `inset` and `outset` shade two sides;
/// `groove` and `ridge` are two rings of half the width, shaded the
/// opposite ways.
fn paint_border(dl: &mut DisplayList, ps: &PaintStyle, r: Rect, radii: Radii, op: f32) {
    let sides = ps.border_sides();
    if !sides.iter().any(|s| is_drawn_here(s.2)) {
        let border = sides.map(|(width, color, line)| BorderSide { width, color: with_opacity(color, op), style: border_style(line) });
        dl.styled_box(StyledBox { rect: r, radii, fill: BoxFill::None, border });
        return;
    }
    let (mut outer, mut inner) = ([BorderSide::NONE; 4], [BorderSide::NONE; 4]);
    for (i, &(w, color, line)) in sides.iter().enumerate() {
        let solid = |width: f32, color: u32| BorderSide { width, color: with_opacity(color, op), style: BorderStyle::Solid };
        // (top and left are the sides an inset box darkens)
        let lit = i == 1 || i == 2;
        let pressed = |c: u32, inset: bool| if inset != lit { shade(c) } else { c };
        match line {
            Line::Double => {
                outer[i] = solid(w / 3.0, color);
                inner[i] = solid(w / 3.0, color);
            }
            Line::Groove | Line::Ridge => {
                outer[i] = solid(w / 2.0, pressed(color, line == Line::Groove));
                inner[i] = solid(w / 2.0, pressed(color, line == Line::Ridge));
            }
            Line::Inset | Line::Outset => outer[i] = solid(w, pressed(color, line == Line::Inset)),
            _ => outer[i] = BorderSide { width: w, color: with_opacity(color, op), style: border_style(line) },
        }
    }
    dl.styled_box(StyledBox { rect: r, radii, fill: BoxFill::None, border: outer });
    if inner.iter().any(|s| s.width > 0.0) {
        // the inner ring ends where the border ends
        let cut: [f32; 4] = std::array::from_fn(|i| sides[i].0 - inner[i].width);
        let rect = Rect::new(r.x + cut[3], r.y + cut[0], (r.width - cut[1] - cut[3]).max(0.0), (r.height - cut[0] - cut[2]).max(0.0));
        dl.styled_box(StyledBox { rect, radii: radii.clamped(r.width, r.height).inset(cut), fill: BoxFill::None, border: inner });
    }
}

/// The corner radii of a node's border box `r`.
pub(crate) fn radii(ps: &PaintStyle, r: &Rect) -> Radii {
    Radii(ps.radii_in(r.width, r.height))
}

/// True when the node's box needs more than `Rect` and `Border`: a
/// background image, corners or sides that differ, a border that is not solid.
pub(crate) fn is_styled(d: &BoxDeco) -> bool {
    !d.layers.is_empty() || d.border_image.is_some() || d.line != Line::Solid || d.corners.iter().any(Option::is_some) || d.sides.iter().any(|s| *s != Default::default()) || d.color_clip != BgBox::Border
}

/// A gradient as the fill of `rect`, its colors faded by `opacity`. `None`
/// for a picture.
pub(crate) fn gradient_fill(image: &CssImage, rect: &Rect, opacity: f32) -> Option<BoxFill> {
    let faded = |stops: Vec<(f32, u32)>| -> Stops { stops.into_iter().map(|(at, c)| (at, with_opacity(c, opacity))).collect() };
    let (w, h) = (rect.width, rect.height);
    match image {
        CssImage::Linear { angle, stops, repeating, space } => {
            // the line goes through the middle and is as long as the box is in its direction
            let (sin, cos) = angle.to_radians().sin_cos();
            let length = (w * sin).abs() + (h * cos).abs();
            Some(BoxFill::linear_css(rect, *angle, faded(MaskImage::stops_in(stops, length, *space)), *repeating))
        }
        CssImage::Radial { circle, size, x, y, stops, repeating, space } => {
            let (cx, cy) = (x.resolve(w), y.resolve(h));
            let (rx, ry) = size.radii(*circle, cx, cy, w, h);
            Some(BoxFill::Radial { center: (rect.x + cx, rect.y + cy), radii: (rx.max(1e-3), ry.max(1e-3)), stops: faded(MaskImage::stops_in(stops, rx, *space)), repeating: *repeating })
        }
        CssImage::Url(_) | CssImage::Conic { .. } | CssImage::Set(_) | CssImage::CrossFade(_) => None,
    }
}

/// Most pixels on a side of the picture of a conic gradient.
const MAX_CONIC: f32 = 1024.0;

/// A conic gradient as a picture of `width x height` logical pixels (drawn
/// at twice that, for sharp edges between stops): the renderers have no
/// such fill. The last pictures are kept, so a gradient that does not
/// change is made once. `None` for another image.
pub(crate) fn conic_picture(image: &CssImage, width: f32, height: f32) -> Option<Arc<Image>> {
    let CssImage::Conic { from, x, y, stops, repeating, space } = image else { return None };
    if !(width >= 1.0 && height >= 1.0) {
        return None;
    }
    let k = (2.0f32).min(MAX_CONIC / width.max(height));
    let (pw, ph) = ((width * k).ceil() as u32, (height * k).ceil() as u32);
    let stops = MaskImage::stops_in(stops, 360.0, *space);
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (from.to_bits(), x.px.to_bits(), x.percent.to_bits(), x.expr, y.px.to_bits(), y.percent.to_bits(), y.expr, *repeating, pw, ph).hash(&mut h);
    for (at, c) in &stops {
        (at.to_bits(), c).hash(&mut h);
    }
    let key = h.finish();
    static KEPT: std::sync::Mutex<Vec<(u64, Arc<Image>)>> = std::sync::Mutex::new(Vec::new());
    if let Some(found) = KEPT.lock().ok()?.iter().find(|(k, _)| *k == key) {
        return Some(found.1.clone());
    }
    let (cx, cy) = (x.resolve(width) * k, y.resolve(height) * k);
    let (first, last) = (stops.first().map_or(0.0, |s| s.0), stops.last().map_or(1.0, |s| s.0));
    let color_at = |mut t: f32| -> u32 {
        if *repeating && last > first {
            t = first + (t - first).rem_euclid(last - first);
        }
        let i = stops.partition_point(|s| s.0 <= t);
        match (i.checked_sub(1).map(|j| stops[j]), stops.get(i)) {
            (Some(a), Some(b)) if b.0 > a.0 => rf_core::effects::mix_color(a.1, b.1, (t - a.0) / (b.0 - a.0)),
            (Some(a), _) => a.1,
            (None, Some(b)) => b.1,
            (None, None) => 0,
        }
    };
    let mut pixels = Vec::with_capacity((pw * ph) as usize);
    for py in 0..ph {
        for px in 0..pw {
            let (dx, dy) = (px as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
            // clockwise from the top, as a part of the turn
            let turn = (dx.atan2(-dy).to_degrees() - from).rem_euclid(360.0) / 360.0;
            pixels.push(premultiply(color_at(turn)));
        }
    }
    let picture = Arc::new(Image::new(pw, ph, pixels));
    if let Ok(mut kept) = KEPT.lock() {
        if kept.len() >= 32 {
            kept.remove(0);
        }
        kept.push((key, picture.clone()));
    }
    Some(picture)
}

/// Straight alpha to premultiplied.
fn premultiply(c: u32) -> u32 {
    let a = c >> 24;
    let ch = |s: u32| (((c >> s) & 0xFF) * a + 127) / 255;
    (a << 24) | (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// One tile of a background layer: `background-size` and
/// `background-position` in the area `area` (the padding box). `own` is the
/// picture's own size, when it has one.
fn tile(layer: &BgLayer, area: &Rect, own: Option<(f32, f32)>) -> Tiles {
    tiles_of(layer.size, layer.x, layer.y, (layer.repeat_x, layer.repeat_y), area, own)
}

/// The tiles of an image: one tile, how far the next one is (across and
/// down), and whether there are more tiles than the one.
pub(crate) struct Tiles {
    pub tile: Rect,
    pub step: (f32, f32),
    pub repeat: (bool, bool),
}

impl Tiles {
    /// The tiles that can touch `paint`: the first and the one after the
    /// last, across and down.
    pub(crate) fn range(&self, paint: &Rect) -> ((i64, i64), (i64, i64)) {
        (rf_render::tile_range(self.repeat.0, self.tile.x, self.step.0, paint.x, paint.x + paint.width), rf_render::tile_range(self.repeat.1, self.tile.y, self.step.1, paint.y, paint.y + paint.height))
    }

    /// The tile `x` across and `y` down.
    pub(crate) fn at(&self, x: i64, y: i64) -> Rect {
        Rect::new(self.tile.x + self.step.0 * x as f32, self.tile.y + self.step.1 * y as f32, self.tile.width, self.tile.height)
    }
}

/// The tiles of an image of `size` placed at `px`, `py` in `area` and
/// repeated as `repeat` says (across, down): CSS `background-size`,
/// `-position` and `-repeat`, and the same for a mask.
pub(crate) fn tiles_of(size: BgSize, px: Len, py: Len, repeat: (Repeat, Repeat), area: &Rect, own: Option<(f32, f32)>) -> Tiles {
    let mut tile = tile_of(size, px, py, area, own);
    let (w, h) = (tile.width, tile.height);
    // `round`: the number of whole tiles that fits best, and the tile made
    // longer or shorter so that they fill the area
    let fit = |len: f32, room: f32| if len > 0.0 && room > 0.0 { room / (room / len).round().max(1.0) } else { len };
    if repeat.0 == Repeat::Round {
        tile.width = fit(w, area.width);
    }
    if repeat.1 == Repeat::Round {
        tile.height = fit(h, area.height);
    }
    // round one way only, and the other size is `auto`: the tile keeps its shape
    let (auto_w, auto_h) = match size {
        BgSize::Auto => (true, true),
        BgSize::Size(w, h) => (w.is_none(), h.is_none()),
        _ => (false, false),
    };
    if repeat.0 == Repeat::Round && repeat.1 != Repeat::Round && auto_h && w > 0.0 {
        tile.height = h * tile.width / w;
    }
    if repeat.1 == Repeat::Round && repeat.0 != Repeat::Round && auto_w && h > 0.0 {
        tile.width = w * tile.height / h;
    }
    if (tile.width, tile.height) != (w, h) {
        tile = placed(area, tile.width, tile.height, px, py);
    }
    // `space`: whole tiles, the first and the last one at the edges of the
    // area, and the room that is left shared between them. With room for
    // one tile only, that tile stays where the position puts it.
    let mut step = (tile.width, tile.height);
    let mut more = (repeat.0 != Repeat::NoRepeat, repeat.1 != Repeat::NoRepeat);
    let space = |len: f32, room: f32| {
        let count = if len > 0.0 { (room / len).floor() } else { 0.0 };
        (count >= 2.0).then(|| len + (room - count * len) / (count - 1.0))
    };
    if repeat.0 == Repeat::Space {
        match space(tile.width, area.width) {
            Some(s) => (tile.x, step.0) = (area.x, s),
            None => more.0 = false,
        }
    }
    if repeat.1 == Repeat::Space {
        match space(tile.height, area.height) {
            Some(s) => (tile.y, step.1) = (area.y, s),
            None => more.1 = false,
        }
    }
    Tiles { tile, step, repeat: more }
}

/// A tile `w` x `h` in `area`: a percentage of the position lines up that
/// point of the tile with that point of the area.
fn placed(area: &Rect, w: f32, h: f32, px: Len, py: Len) -> Rect {
    Rect::new(area.x + px.resolve(area.width - w), area.y + py.resolve(area.height - h), w, h)
}

/// The tile of an image of `size` placed at `x`, `y` in `area` (see `tile`).
pub(crate) fn tile_of(size: BgSize, px: Len, py: Len, area: &Rect, own: Option<(f32, f32)>) -> Rect {
    let (aw, ah) = (area.width, area.height);
    let (ow, oh) = own.unwrap_or((aw, ah));
    let fit = |pick: fn(f32, f32) -> f32| {
        let k = if ow > 0.0 && oh > 0.0 { pick(aw / ow, ah / oh) } else { 1.0 };
        (ow * k, oh * k)
    };
    let (w, h) = match size {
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
    placed(area, w, h, px, py)
}

/// Everything `paint` needs to know about where the node is drawn.
pub(crate) struct BoxArgs<'a> {
    /// The border box.
    pub rect: Rect,
    /// The opacity the colors are multiplied by.
    pub opacity: f32,
    /// The node's text color (the outline's color when it has none).
    pub text_color: u32,
    pub images: Pictures<'a>,
    /// Device pixels per logical pixel (tile edges go on whole pixels), or 0.
    pub scale: f32,
    /// The content box (`background-clip` and `background-origin`).
    pub content: Rect,
    /// The node's text as a drawing, for `background-clip: text` (its
    /// alpha is where the background shows). `None`: no text.
    pub text_mask: Option<Arc<DisplayList>>,
    /// The window in the list's coordinates, for `background-attachment:
    /// fixed` (`None`: no such layer).
    pub viewport: Option<Rect>,
    /// Device pixels per px (the scale of the screen), for `image-set()`.
    pub pixel_scale: f32,
    /// How far the node's content is scrolled, and the size of what
    /// scrolls in its padding box, for `background-attachment: local`.
    pub scrolled: Option<((f32, f32), (f32, f32))>,
    /// A node of glass (`material: liquid-glass`): the factor of the
    /// offsets and the blur of its outer shadows (the depth of the glass,
    /// `glass-depth`) and of their alpha. `[1, 1]` for other nodes.
    pub shadow: [f32; 2],
    /// A node of glass with `glass-spill`: the colour its outer shadows
    /// move toward, and how far (the alpha; see `glass::spill_tint`). 0
    /// for other nodes.
    pub shadow_tint: u32,
}

/// Some layer of `d` (or its color) is clipped to the text.
pub(crate) fn wants_text(d: &BoxDeco) -> bool {
    d.color_clip == BgBox::Text || d.layers.iter().any(|l| l.clip == BgBox::Text)
}

/// The box `b` of a node (for `background-clip` and `-origin`).
fn bg_box(ps: &PaintStyle, args: &BoxArgs, b: BgBox) -> Rect {
    match b {
        BgBox::Border | BgBox::Text => args.rect,
        BgBox::Padding => padding_box(ps, &args.rect),
        BgBox::Content => args.content,
    }
}

/// The corners of the box `inner` inside the border box `r` with
/// corners `radii`.
pub(crate) fn inner_radii(radii: &Radii, r: &Rect, inner: &Rect) -> Radii {
    if inner == r {
        return *radii;
    }
    radii.clamped(r.width, r.height).inset([inner.y - r.y, r.x + r.width - inner.x - inner.width, r.y + r.height - inner.y - inner.height, inner.x - r.x])
}

/// Paint with `paint` inside the box `clip` stands for: as it is, or,
/// for `text`, through the node's text as a mask (nothing without text).
fn clipped_to(dl: &mut DisplayList, clip: BgBox, args: &BoxArgs, paint: impl FnOnce(&mut DisplayList)) {
    if clip != BgBox::Text {
        return paint(dl);
    }
    let Some(mask) = &args.text_mask else { return };
    dl.push_layer(Layer { mask: Some(mask.clone()), ..Layer::new(args.rect) });
    paint(dl);
    dl.pop_layer();
}

/// Draw the box of a node with decorations: the outer shadows, the
/// background color, the background layers, the inset shadows, the border
/// and the outline, in that order (the CSS painting order).
pub(crate) fn paint(dl: &mut DisplayList, ps: &PaintStyle, d: &BoxDeco, args: &BoxArgs) {
    let (r, op) = (args.rect, args.opacity);
    let radii = radii(ps, &r);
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
    let border_here = ps.border_sides().iter().any(|s| is_drawn_here(s.2));
    if d.layers.is_empty() && !has_inset && d.color_clip == BgBox::Border && !border_here && d.border_image.is_none() {
        // one command for fill and border
        dl.styled_box(StyledBox { rect: r, radii, fill: base, border });
    } else {
        // the box the background is cut to: see `under_border`
        let under = under_border(ps, &r, op);
        let cut = |clip: BgBox| {
            let area = bg_box(ps, args, clip);
            let cut = under.filter(|_| clip != BgBox::Text && (area == r || area == padding_box(ps, &r))).unwrap_or(area);
            (area, cut, inner_radii(&radii, &r, &cut))
        };
        // `background-blend-mode`: the background is a group of its own,
        // so the layers mix with what is below them in it, not behind the node
        let blended = !d.blends.is_empty();
        if blended {
            dl.push_layer(Layer::new(r));
        }
        // An opaque layer that fills the box of the color hides the color
        // and the layers under it: they are not drawn. Drawn, their soft
        // edge showed around a round box as a light fringe (a white color
        // under a gradient: each shape has its own coverage at the edge).
        let hides = d.color_clip != BgBox::Text && op >= 1.0 && !blended;
        let top = d.layers.iter().position(|l| hides && l.clip == d.color_clip && l.hides_below());
        if top.is_none() {
            let (_, color_box, color_radii) = cut(d.color_clip);
            clipped_to(dl, d.color_clip, args, |dl| dl.styled_box(StyledBox { rect: color_box, radii: color_radii, fill: base, border: [BorderSide::NONE; 4] }));
        }
        for (i, layer) in d.layers.iter().enumerate().take(top.map_or(d.layers.len(), |i| i + 1)).rev() {
            let (mut area, clip, clip_radii) = cut(layer.clip);
            let mut origin = bg_box(ps, args, layer.origin);
            // `background-attachment`: placed in the window, or in the scrolled content
            match d.attach.get(i) {
                Some(Attach::Fixed) => {
                    if let Some(v) = args.viewport {
                        (origin, area) = (v, v);
                    }
                }
                Some(Attach::Local) => {
                    if let Some(((sx, sy), (w, h))) = args.scrolled {
                        let pad = padding_box(ps, &r);
                        origin = Rect::new(origin.x - sx, origin.y - sy, origin.width + (w - pad.width).max(0.0), origin.height + (h - pad.height).max(0.0));
                        area = origin;
                    }
                }
                _ => {}
            }
            let blend = d.blends.get(i).copied().filter(|b| *b != rf_core::effects::Blend::Normal);
            if let Some(b) = blend {
                dl.push_layer(Layer { blend: crate::layers::blend_mode(b), ..Layer::new(r) });
            }
            clipped_to(dl, layer.clip, args, |dl| paint_layer(dl, layer, &area, (&clip, &clip_radii), &origin, args));
            if blend.is_some() {
                dl.pop_layer();
            }
        }
        if blended {
            dl.pop_layer();
        }
        inset_shadows(dl, ps, d, args);
        // a border image is drawn instead of the border (while its picture is not loaded, the border)
        let drawn = d.border_image.as_deref().is_some_and(|bi| crate::border_image::paint(dl, bi, r, ps.border_sides().map(|s| s.0), args.images, op, args.pixel_scale));
        if !drawn {
            paint_border(dl, ps, r, radii, op);
        }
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

/// Where the background of the border box `r` is cut when the border hides
/// what is under it (every side that shows is opaque and has no gaps): in
/// the middle of the border. The background is drawn before the border, and
/// on the pixels of the outer edge each covers only a part: the background
/// would show through the border's soft edge as a fringe. A background cut
/// at the inner edge (`background-clip: padding-box`) reaches the middle of
/// the border too, so no gap shows between it and the border. Inside the
/// inner edge nothing changes. (A box drawn with one command gets the same
/// from the renderer: `border_over_fill` in `ui.frag`, `under_border` in
/// rf-render's fatmap.rs.)
fn under_border(ps: &PaintStyle, r: &Rect, op: f32) -> Option<Rect> {
    let sides = ps.border_sides();
    let hides = |&(w, color, line): &(f32, u32, Line)| {
        w <= 0.0 || (with_opacity(color, op) >> 24 == 0xFF && matches!(line, Line::Solid | Line::Groove | Line::Ridge | Line::Inset | Line::Outset))
    };
    if sides.iter().all(|s| s.0 <= 0.0) || !sides.iter().all(hides) {
        return None;
    }
    let h = sides.map(|s| s.0.max(0.0) * 0.5);
    Some(Rect::new(r.x + h[3], r.y + h[0], (r.width - h[1] - h[3]).max(0.0), (r.height - h[0] - h[2]).max(0.0)))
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
    let [deep, alpha] = args.shadow;
    for s in d.shadows.iter().rev().filter(|s| !s.inset) {
        let mut shadow = BoxShadow::outer(r, radii(ps, &r), s.dx * deep, s.dy * deep, s.blur * deep, s.spread, with_opacity(times_alpha(toward(s.color, args.shadow_tint), alpha), op));
        if hides {
            shadow.cut = rf_render::ShadowCut::None;
        }
        dl.box_shadow(shadow);
    }
}

/// `color` (straight alpha 0xAARRGGBB) with its alpha times `k` (may be
/// more than 1), at most opaque.
fn times_alpha(color: u32, k: f32) -> u32 {
    if k == 1.0 {
        return color;
    }
    let a = ((color >> 24) as f32 * k.max(0.0)).round().min(255.0) as u32;
    a << 24 | (color & 0x00FF_FFFF)
}

/// The color `c` (straight 0xAARRGGBB) with its r g b moved toward the
/// r g b of `tint` by the alpha of `tint`; the alpha stays.
fn toward(c: u32, tint: u32) -> u32 {
    let k = (tint >> 24) as f32 / 255.0;
    if k <= 0.0 {
        return c;
    }
    let mix = |shift: u32| {
        let (a, b) = (((c >> shift) & 0xFF) as f32, ((tint >> shift) & 0xFF) as f32);
        ((a + (b - a) * k).round() as u32) << shift
    };
    (c & 0xFF00_0000) | mix(16) | mix(8) | mix(0)
}

/// The inset box shadows: inside the padding box, over the background.
pub(crate) fn inset_shadows(dl: &mut DisplayList, ps: &PaintStyle, d: &BoxDeco, args: &BoxArgs) {
    if !d.shadows.iter().any(|s| s.inset) {
        return;
    }
    let r = args.rect;
    let inner = padding_box(ps, &r);
    let inner_radii = radii(ps, &r).clamped(r.width, r.height).inset(ps.border_sides().map(|s| s.0));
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
    dl.styled_box(StyledBox::outline(r, radii(ps, &r).clamped(r.width, r.height), o.width, o.offset, border_style(o.line), with_opacity(color, args.opacity)));
}

/// One background layer in its clip box `area` (a gradient that fills the
/// box is laid out on it), cut to `cut` (a box and its corners); `inner` is
/// the box `background-origin` names.
fn paint_layer(dl: &mut DisplayList, layer: &BgLayer, area: &Rect, cut: (&Rect, &Radii), inner: &Rect, args: &BoxArgs) {
    let (r, radii) = cut;
    let opacity = args.opacity * layer.opacity;
    if opacity <= 0.0 {
        return;
    }
    // `image-set()`: the picture for the screen's scale
    let (image, density) = layer.image.pick(args.pixel_scale);
    if layer.fills_box() {
        if let Some(fill) = gradient_fill(image, area, opacity) {
            dl.styled_box(StyledBox { rect: *r, radii: *radii, fill, border: [BorderSide::NONE; 4] });
        } else {
            let layered = dl.push_clip_radii(*r, radii);
            draw_image(dl, image, *area, opacity, args.images, args.pixel_scale);
            dl.pop_clip_radii(layered);
        }
        return;
    }
    let area = (inner.width, inner.height);
    let (picture, vector) = match image {
        CssImage::Url(name) => match (args.images.get(name), args.images.vector(name)) {
            (None, None) => return, // not loaded (yet): nothing to draw
            found => found,
        },
        _ => (None, None),
    };
    // the size of the picture in px (a 2x picture is half as large), or of
    // the first picture of a cross-fade
    let own = match image {
        CssImage::Url(name) => args.images.size(name, density, area),
        CssImage::CrossFade(parts) => parts.iter().find_map(|(p, _)| {
            let (p, d) = p.pick(args.pixel_scale);
            if let CssImage::Url(n) = p { args.images.size(n, d, area) } else { None }
        }),
        _ => None,
    };
    let tiles = tile(layer, inner, own);
    if tiles.tile.is_empty() {
        return;
    }
    let layered = dl.push_clip_radii(*r, radii);
    match (picture, vector) {
        (Some(image), _) => dl.image_tiled_spaced(*r, tiles.tile, tiles.step, image.clone(), opacity, tiles.repeat.0, tiles.repeat.1, args.scale),
        // an SVG: its paths in each tile, drawn at the screen's scale
        (None, Some(v)) => {
            let ((x0, x1), (y0, y1)) = tiles.range(r);
            if (x1 - x0) * (y1 - y0) <= MAX_TILES {
                let size = (tiles.tile.width, tiles.tile.height);
                for y in y0..y1 {
                    for x in x0..x1 {
                        v.draw_css(dl, tiles.at(x, y), size, opacity);
                    }
                }
            }
        }
        (None, None) => {
            let ((x0, x1), (y0, y1)) = tiles.range(r);
            if (x1 - x0) * (y1 - y0) <= MAX_TILES {
                for y in y0..y1 {
                    for x in x0..x1 {
                        draw_image(dl, image, tiles.at(x, y), opacity, args.images, args.pixel_scale);
                    }
                }
            }
        }
    }
    dl.pop_clip_radii(layered);
}

/// Draw any CSS image so that it fills `rect`, its colors faded by
/// `opacity`: a picture, a gradient, the picture of `image-set()` for
/// the scale `scale`, or a `cross-fade()` (the pictures added, each by
/// its part: a group with `plus-lighter`). A picture that is not loaded
/// draws nothing.
pub(crate) fn draw_image(dl: &mut DisplayList, image: &CssImage, rect: Rect, opacity: f32, images: Pictures, scale: f32) {
    if opacity <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    match image {
        CssImage::Url(name) => {
            if let Some(i) = images.get(name) {
                dl.image_with_opacity(rect, i.clone(), opacity);
            } else if let Some(v) = images.vector(name) {
                v.draw_css(dl, rect, (rect.width, rect.height), opacity);
            }
        }
        CssImage::Set(_) => draw_image(dl, image.pick(scale).0, rect, opacity, images, scale),
        CssImage::CrossFade(parts) => {
            dl.push_layer(Layer { opacity, ..Layer::new(rect) });
            for (i, (part, share)) in parts.iter().enumerate() {
                if i == 0 {
                    draw_image(dl, part, rect, *share, images, scale);
                } else {
                    dl.push_layer(Layer { blend: rf_render::BlendMode::PlusLighter, ..Layer::new(rect) });
                    draw_image(dl, part, rect, *share, images, scale);
                    dl.pop_layer();
                }
            }
            dl.pop_layer();
        }
        CssImage::Conic { .. } => {
            if let Some(picture) = conic_picture(image, rect.width, rect.height) {
                dl.image_with_opacity(rect, picture, opacity);
            }
        }
        _ => {
            if let Some(fill) = gradient_fill(image, &rect, opacity) {
                dl.styled_box(StyledBox { rect, radii: Radii::ZERO, fill, border: [BorderSide::NONE; 4] });
            }
        }
    }
}

/// The clip of a node's children (`overflow` not `visible`) for the border
/// box `r`: the padding box with the inner radii, as in CSS. A clip at the
/// border box would let the children paint over the border where it
/// curves, so a dark child made the rounded corner look dark.
pub(crate) fn child_clip(ps: &PaintStyle, r: &Rect) -> (Rect, Radii) {
    let widths = ps.border_sides().map(|s| s.0);
    if widths == [0.0; 4] {
        return (*r, radii(ps, r));
    }
    (padding_box(ps, r), radii(ps, r).clamped(r.width, r.height).inset(widths))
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
