//! The decorations of a box that go past one color, one radius and one
//! border: background images (gradients and pictures, in layers), box
//! shadows (several, also `inset`), a radius per corner, a border per side,
//! and the outline. Also the text shadows. Typed values with their parsers
//! and the rules to blend two values in a transition.
//!
//! Nearly no node has one of them: the computed style keeps them in one box
//! (`PaintStyle::deco`) that is `None` otherwise, so a plain node pays
//! nothing.

use crate::effects::{Len, MaskImage, Stop, lerp, mix_color, split_top};
use crate::style::split_spaces;
use crate::value::parse_color;

/// A CSS `<image>`: a gradient or a picture (the same values as `mask-image`).
pub type Image = MaskImage;

// ---- box-shadow ----------------------------------------------------------------

/// One CSS box shadow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    pub spread: f32,
    /// Straight alpha 0xAARRGGBB.
    pub color: u32,
    /// `inset`: drawn inside the box, over its background.
    pub inset: bool,
}

/// The lengths (px) and the color of a shadow value, and whether `inset`
/// is in it: `x y [blur [spread]] [color]`, the color and `inset` at any place.
fn shadow_parts(s: &str) -> Option<(Vec<f32>, Option<u32>, bool)> {
    let (mut nums, mut color, mut inset) = (Vec::new(), None, false);
    // rgba(0, 0, 0, 0.4) stays whole
    for t in split_spaces(s) {
        if t.eq_ignore_ascii_case("inset") {
            inset = true;
            continue;
        }
        match t.strip_suffix("px").unwrap_or(t).parse::<f32>() {
            Ok(v) if v.is_finite() => nums.push(v),
            _ => color = Some(parse_color(t)?),
        }
    }
    Some((nums, color, inset))
}

impl Shadow {
    /// The shadow that shows nothing and blends with `like`.
    fn none_like(like: &Shadow) -> Shadow {
        Shadow { dx: 0.0, dy: 0.0, blur: 0.0, spread: 0.0, color: 0, inset: like.inset }
    }

    /// One shadow: `[inset] x y [blur [spread]] [color]`. Default color:
    /// black with 30% alpha.
    pub fn parse(s: &str) -> Option<Shadow> {
        let (nums, color, inset) = shadow_parts(s)?;
        if !(2..=4).contains(&nums.len()) {
            return None;
        }
        Some(Shadow { dx: nums[0], dy: nums[1], blur: nums.get(2).copied().unwrap_or(0.0).max(0.0), spread: nums.get(3).copied().unwrap_or(0.0), color: color.unwrap_or(0x4D00_0000), inset })
    }

    /// CSS `box-shadow`: `none` or shadows separated by commas. The first
    /// one is drawn on top.
    pub fn parse_list(s: &str) -> Result<Vec<Shadow>, String> {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return Ok(Vec::new());
        }
        split_top(s, ',').into_iter().map(|one| Shadow::parse(one).ok_or_else(|| format!("box-shadow: '{one}' is not [inset] x y [blur [spread]] [color]"))).collect()
    }

    fn mix(&self, to: &Shadow, t: f32) -> Shadow {
        Shadow { dx: lerp(self.dx, to.dx, t), dy: lerp(self.dy, to.dy, t), blur: lerp(self.blur, to.blur, t).max(0.0), spread: lerp(self.spread, to.spread, t), color: mix_color(self.color, to.color, t), inset: to.inset }
    }
}

/// Blend two shadow lists as CSS does: shadow by shadow, the shorter list
/// filled up with shadows that show nothing. `None` when an outer shadow
/// meets an `inset` one: such lists do not blend.
pub fn mix_shadows(from: &[Shadow], to: &[Shadow], t: f32) -> Option<Vec<Shadow>> {
    let n = from.len().max(to.len());
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b) = match (from.get(i), to.get(i)) {
            (Some(a), Some(b)) => (*a, *b),
            (Some(a), None) => (*a, Shadow::none_like(a)),
            (None, Some(b)) => (Shadow::none_like(b), *b),
            (None, None) => unreachable!("i is below the longer length"),
        };
        if a.inset != b.inset {
            return None;
        }
        out.push(a.mix(&b, t));
    }
    Some(out)
}

// ---- text-shadow ---------------------------------------------------------------

/// One CSS text shadow. A color with alpha 0 is no shadow.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct TextShadow {
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    /// Straight alpha 0xAARRGGBB.
    pub color: u32,
}

/// The text shadows of a node: the first is drawn on top. Kept in the text
/// style of every node, so there is room for [`TextShadows::MAX`] only.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct TextShadows(pub [TextShadow; TextShadows::MAX]);

impl TextShadows {
    /// How many shadows a text can have. More are not drawn.
    pub const MAX: usize = 2;
    pub const NONE: TextShadows = TextShadows([TextShadow { dx: 0.0, dy: 0.0, blur: 0.0, color: 0 }; TextShadows::MAX]);

    pub fn is_none(&self) -> bool {
        self.0.iter().all(|s| s.color >> 24 == 0)
    }

    /// The shadows that show, the first (top) one first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &TextShadow> {
        self.0.iter().filter(|s| s.color >> 24 != 0)
    }

    /// CSS `text-shadow`: `none` or `x y [blur] [color]`, separated by
    /// commas. `default_color` is the color of a shadow without one (the
    /// text color). Shadows after the first [`TextShadows::MAX`] are an error.
    pub fn parse(s: &str, default_color: u32) -> Result<TextShadows, String> {
        let s = s.trim();
        let mut out = TextShadows::NONE;
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return Ok(out);
        }
        let list = split_top(s, ',');
        if list.len() > TextShadows::MAX {
            return Err(format!("text-shadow: '{s}' has more than {} shadows", TextShadows::MAX));
        }
        for (slot, one) in out.0.iter_mut().zip(list) {
            let parts = shadow_parts(one).filter(|(nums, _, inset)| !inset && (2..=3).contains(&nums.len()));
            let (nums, color, _) = parts.ok_or_else(|| format!("text-shadow: '{one}' is not x y [blur] [color]"))?;
            *slot = TextShadow { dx: nums[0], dy: nums[1], blur: nums.get(2).copied().unwrap_or(0.0).max(0.0), color: color.unwrap_or(default_color) };
        }
        Ok(out)
    }

    /// Between `self` (t = 0) and `to` (t = 1): shadow by shadow. A shadow
    /// that only one side has fades in or out where it is.
    pub fn mix(&self, to: &TextShadows, t: f32) -> TextShadows {
        let mut out = TextShadows::NONE;
        for (slot, (a, b)) in out.0.iter_mut().zip(self.0.iter().zip(&to.0)) {
            let (a, b) = match (a.color >> 24, b.color >> 24) {
                (0, 0) => continue,
                (0, _) => (TextShadow { color: 0, ..*b }, *b),
                (_, 0) => (*a, TextShadow { color: 0, ..*a }),
                _ => (*a, *b),
            };
            *slot = TextShadow { dx: lerp(a.dx, b.dx, t), dy: lerp(a.dy, b.dy, t), blur: lerp(a.blur, b.blur, t).max(0.0), color: mix_color(a.color, b.color, t) };
        }
        out
    }
}

// ---- borders and the outline ---------------------------------------------------

/// How a border side or the outline is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Line {
    /// Not drawn, and the side has no width.
    None,
    #[default]
    Solid,
    Dashed,
    Dotted,
}

impl Line {
    pub fn parse(s: &str) -> Option<Line> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "none" | "hidden" => Line::None,
            "solid" => Line::Solid,
            "dashed" => Line::Dashed,
            "dotted" => Line::Dotted,
            _ => return None,
        })
    }
}

/// What is set for one side of the border (`border-top-width` and so on).
/// A part that is `None` takes the value for all sides (`border-width`,
/// `border-color`, `border-style`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Side {
    pub width: Option<f32>,
    pub color: Option<u32>,
    pub line: Option<Line>,
}

/// CSS `outline`: a ring around the border box. It takes no room in the layout.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Outline {
    pub width: f32,
    /// The gap between the border box and the ring (negative: inside).
    pub offset: f32,
    /// Straight alpha. Alpha 0: the text color.
    pub color: u32,
    pub line: Line,
}

impl Outline {
    pub const NONE: Outline = Outline { width: 0.0, offset: 0.0, color: 0, line: Line::None };

    pub fn is_none(&self) -> bool {
        self.line == Line::None || self.width <= 0.0
    }
}

/// One corner radius: `a` (a circle) or `a b` (across, down), in px.
pub fn parse_corner(s: &str) -> Option<[f32; 2]> {
    let px = |t: &str| t.strip_suffix("px").unwrap_or(t).parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0);
    match split_spaces(s.trim())[..] {
        [a] => px(a).map(|a| [a, a]),
        [a, b] => Some([px(a)?, px(b)?]),
        _ => None,
    }
}

// ---- background images ----------------------------------------------------------

/// CSS `background-size` of one layer.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum BgSize {
    /// The picture's own size; a gradient fills the box.
    #[default]
    Auto,
    Cover,
    Contain,
    /// Width and height; `None` is `auto` (keeps the picture's shape).
    Size(Option<Len>, Option<Len>),
}

/// One background layer: a picture or gradient with its size, place and repeat.
#[derive(Clone, Debug, PartialEq)]
pub struct BgLayer {
    pub image: Image,
    pub size: BgSize,
    /// `background-position`: a percentage lines up that point of the
    /// picture with the same point of the box.
    pub x: Len,
    pub y: Len,
    pub repeat_x: bool,
    pub repeat_y: bool,
    /// 1 but in a cross-fade between two backgrounds.
    pub opacity: f32,
}

impl BgLayer {
    /// The layer fills the whole box with one gradient: nothing to place or repeat.
    pub fn fills_box(&self) -> bool {
        self.size == BgSize::Auto && !matches!(self.image, Image::Url(_))
    }
}

fn parse_size(s: &str) -> Option<BgSize> {
    let one = |t: &str| if t == "auto" { Some(None) } else { Len::parse(t).map(Some) };
    Some(match split_spaces(s)[..] {
        [] | ["auto"] => BgSize::Auto,
        ["cover"] => BgSize::Cover,
        ["contain"] => BgSize::Contain,
        [w] => BgSize::Size(one(w)?, None),
        [w, h] => BgSize::Size(one(w)?, one(h)?),
        _ => return None,
    })
}

/// `background-position`: one or two of left, center, right, top, bottom,
/// a length or a percentage. One value: the other axis is centered.
fn parse_position(s: &str) -> Option<(Len, Len)> {
    let full = Len { px: 0.0, percent: 100.0 };
    let across = |t: &str| match t {
        "left" => Some(Len::ZERO),
        "right" => Some(full),
        "center" => Some(Len::HALF),
        "top" | "bottom" => None,
        _ => Len::parse(t),
    };
    let down = |t: &str| match t {
        "top" => Some(Len::ZERO),
        "bottom" => Some(full),
        "center" => Some(Len::HALF),
        "left" | "right" => None,
        _ => Len::parse(t),
    };
    match split_spaces(s)[..] {
        [] => Some((Len::ZERO, Len::ZERO)),
        [a] => across(a).map(|x| (x, Len::HALF)).or_else(|| down(a).map(|y| (Len::HALF, y))),
        [a, b] => across(a).zip(down(b)).or_else(|| across(b).zip(down(a))),
        _ => None,
    }
}

fn parse_repeat(s: &str) -> Option<(bool, bool)> {
    let one = |t: &str| match t {
        "repeat" => Some(true),
        "no-repeat" => Some(false),
        _ => None,
    };
    Some(match split_spaces(s)[..] {
        [] | ["repeat"] => (true, true),
        ["no-repeat"] => (false, false),
        ["repeat-x"] => (true, false),
        ["repeat-y"] => (false, true),
        [x, y] => (one(x)?, one(y)?),
        _ => return None,
    })
}

/// The background layers from the four properties, each a comma list. The
/// images say how many layers there are; a shorter list of sizes, places
/// or repeats starts again from its first value, as in CSS. The first
/// layer is drawn on top. An image of `none` is no layer.
pub fn parse_layers(image: &str, size: &str, position: &str, repeat: &str) -> Result<Vec<BgLayer>, String> {
    let image = image.trim();
    if image.is_empty() || image.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    let list = |s: &str| -> Vec<String> { split_top(s.trim(), ',').into_iter().map(|t| t.to_ascii_lowercase()).collect() };
    let (sizes, positions, repeats) = (list(size), list(position), list(repeat));
    let mut layers = Vec::new();
    for (i, one) in split_top(image, ',').into_iter().enumerate() {
        let Some(image) = Image::parse_as("background-image", one)? else { continue };
        fn pick(l: &[String], i: usize) -> &str {
            &l[i % l.len()]
        }
        let at = |l| pick(l, i);
        let size = parse_size(at(&sizes)).ok_or_else(|| format!("background-size: '{}' is not auto, cover, contain or one or two lengths", at(&sizes)))?;
        let (x, y) = parse_position(at(&positions)).ok_or_else(|| format!("background-position: '{}' is not one or two of left, center, right, top, bottom or a length", at(&positions)))?;
        let (repeat_x, repeat_y) = parse_repeat(at(&repeats)).ok_or_else(|| format!("background-repeat: '{}' is not repeat, no-repeat, repeat-x or repeat-y", at(&repeats)))?;
        layers.push(BgLayer { image, size, x, y, repeat_x, repeat_y, opacity: 1.0 });
    }
    Ok(layers)
}

fn mix_stops(from: &[Stop], to: &[Stop], t: f32) -> Option<Vec<Stop>> {
    if from.len() != to.len() {
        return None;
    }
    from.iter()
        .zip(to)
        .map(|(a, b)| {
            let at = match (a.at, b.at) {
                (Some(x), Some(y)) => Some(x.mix(y, t)),
                (None, None) => None,
                _ => return None,
            };
            Some(Stop { color: mix_color(a.color, b.color, t), at })
        })
        .collect()
}

/// Between two images: gradients of the same kind with the same number of
/// stops blend stop by stop (colors, places, the angle, the center).
/// `None` for all others (a picture, another kind, another stop count).
pub fn mix_image(from: &Image, to: &Image, t: f32) -> Option<Image> {
    match (from, to) {
        (Image::Linear { angle: a, stops: s, repeating: r }, Image::Linear { angle: b, stops: s2, repeating: r2 }) if r == r2 => Some(Image::Linear { angle: lerp(*a, *b, t), stops: mix_stops(s, s2, t)?, repeating: *r }),
        (Image::Radial { circle: c, x, y, stops: s, repeating: r }, Image::Radial { circle: c2, x: x2, y: y2, stops: s2, repeating: r2 }) if r == r2 && c == c2 => {
            Some(Image::Radial { circle: *c, x: x.mix(*x2, t), y: y.mix(*y2, t), stops: mix_stops(s, s2, t)?, repeating: *r })
        }
        _ => None,
    }
}

/// How much of what is under an image shows through it, as one number:
/// 1 minus the mean alpha of its stops (a picture counts as opaque).
fn see_through(image: &Image) -> f32 {
    match image {
        Image::Linear { stops, .. } | Image::Radial { stops, .. } if !stops.is_empty() => 1.0 - stops.iter().map(|s| (s.color >> 24) as f32 / 255.0).sum::<f32>() / stops.len() as f32,
        _ => 0.0,
    }
}

/// Between two backgrounds. Lists of the same length whose layers match
/// (same size, place kind and repeat, images that blend) blend layer by
/// layer. All others cross-fade: the layers of `to` come in over the
/// layers of `from`, which go out.
pub fn mix_layers(from: &[BgLayer], to: &[BgLayer], t: f32) -> Vec<BgLayer> {
    let pair = |(a, b): (&BgLayer, &BgLayer)| {
        let same = a.size == b.size && a.repeat_x == b.repeat_x && a.repeat_y == b.repeat_y;
        let image = if same { mix_image(&a.image, &b.image, t) } else { None }?;
        Some(BgLayer { image, size: b.size, x: a.x.mix(b.x, t), y: a.y.mix(b.y, t), repeat_x: b.repeat_x, repeat_y: b.repeat_y, opacity: lerp(a.opacity, b.opacity, t) })
    };
    if from.len() == to.len()
        && let Some(mixed) = from.iter().zip(to).map(pair).collect::<Option<Vec<BgLayer>>>()
    {
        return mixed;
    }
    if t <= 0.0 {
        return from.to_vec();
    }
    if t >= 1.0 {
        return to.to_vec();
    }
    // `to` at t over `from`: `from` keeps the share 1 - t when it is drawn
    // with (1 - t) / (1 - t * alpha of `to`)
    let cover = to.iter().map(|l| 1.0 - see_through(&l.image)).fold(0.0f32, f32::max);
    let under = ((1.0 - t) / (1.0 - t * cover).max(1e-3)).min(1.0);
    let faded = |l: &BgLayer, k: f32| BgLayer { opacity: l.opacity * k, ..l.clone() };
    to.iter().map(|l| faded(l, t)).chain(from.iter().map(|l| faded(l, under))).collect()
}

// ---- the box --------------------------------------------------------------------

/// All decorations of one node (see the module text).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct BoxDeco {
    /// `background-image` and its size, place and repeat. The first layer
    /// is on top; all are over `background-color`.
    pub layers: Vec<BgLayer>,
    /// `box-shadow`. The first shadow is on top.
    pub shadows: Vec<Shadow>,
    /// The corners that have a radius of their own: top left, top right,
    /// bottom right, bottom left, each (across, down). `None`: `border-radius`.
    pub corners: [Option<[f32; 2]>; 4],
    /// `border-style`: how all sides are drawn.
    pub line: Line,
    /// What single sides set: top, right, bottom, left.
    pub sides: [Side; 4],
    pub outline: Outline,
}

impl BoxDeco {
    pub fn is_none(&self) -> bool {
        *self == BoxDeco::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_lists() {
        assert_eq!(Shadow::parse_list("none").unwrap(), []);
        let l = Shadow::parse_list("0 4px 12px rgba(0, 0, 0, 0.5), inset 0 1px 0 2px #fff, 1 2").unwrap();
        assert_eq!(l[0], Shadow { dx: 0.0, dy: 4.0, blur: 12.0, spread: 0.0, color: 0x8000_0000, inset: false });
        assert_eq!(l[1], Shadow { dx: 0.0, dy: 1.0, blur: 0.0, spread: 2.0, color: 0xFFFF_FFFF, inset: true });
        assert_eq!(l[2].color, 0x4D00_0000);
        assert!(Shadow::parse_list("#000 2px 2px inset").unwrap()[0].inset);
        assert!(Shadow::parse_list("1px").is_err());
        assert!(Shadow::parse_list("1px 2px, banana").is_err());
    }

    #[test]
    fn shadow_lists_blend_with_padding() {
        let a = Shadow::parse_list("0 2px 4px #000000").unwrap();
        let b = Shadow::parse_list("0 6px 8px #000000, 10px 0 0 #ff0000").unwrap();
        let m = mix_shadows(&a, &b, 0.5).unwrap();
        assert_eq!((m[0].dy, m[0].blur), (4.0, 6.0));
        // the missing one comes in from nothing
        assert_eq!((m[1].dx, m[1].color), (5.0, 0x80FF_0000));
        // inset only blends with inset
        let inset = Shadow::parse_list("inset 0 2px 4px #000").unwrap();
        assert!(mix_shadows(&a, &inset, 0.5).is_none());
        assert!(mix_shadows(&[], &inset, 0.5).unwrap()[0].inset);
    }

    #[test]
    fn text_shadows() {
        let s = TextShadows::parse("1px 2px 3px red, 0 0 #00f", 0xFF12_3456).unwrap();
        assert_eq!(s.0[0], TextShadow { dx: 1.0, dy: 2.0, blur: 3.0, color: 0xFFFF_0000 });
        assert_eq!(s.0[1], TextShadow { dx: 0.0, dy: 0.0, blur: 0.0, color: 0xFF00_00FF });
        assert_eq!(TextShadows::parse("1px 1px", 0xFF12_3456).unwrap().0[0].color, 0xFF12_3456);
        assert!(TextShadows::parse("none", 0).unwrap().is_none());
        assert!(TextShadows::parse("1px 1px, 2px 2px, 3px 3px", 0).is_err());
        assert!(TextShadows::parse("inset 1px 1px", 0).is_err());
        let half = TextShadows::NONE.mix(&s, 0.5);
        assert_eq!(half.0[0], TextShadow { dx: 1.0, dy: 2.0, blur: 3.0, color: 0x80FF_0000 });
    }

    #[test]
    fn corners_and_lines() {
        assert_eq!(parse_corner("8px"), Some([8.0, 8.0]));
        assert_eq!(parse_corner("8 4px"), Some([8.0, 4.0]));
        assert_eq!(parse_corner("-1"), None);
        assert_eq!(parse_corner("1 2 3"), None);
        assert_eq!(Line::parse("Dashed"), Some(Line::Dashed));
        assert_eq!(Line::parse("wavy"), None);
    }

    #[test]
    fn background_layers() {
        let l = parse_layers("url(a.png), linear-gradient(red, blue)", "cover, 20px auto", "right 10px, center", "no-repeat").unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].image, Image::Url("a.png".into()));
        assert_eq!((l[0].size, l[0].x, l[0].y), (BgSize::Cover, Len { px: 0.0, percent: 100.0 }, Len::px(10.0)));
        assert_eq!(l[1].size, BgSize::Size(Some(Len::px(20.0)), None));
        assert_eq!((l[1].x, l[1].y), (Len::HALF, Len::HALF));
        // a short list starts again
        assert!(!l[1].repeat_x && !l[1].repeat_y);
        assert!(l[1].image != l[0].image && !l[1].fills_box());
        assert_eq!(parse_layers("none", "", "", "").unwrap(), []);
        assert_eq!(parse_layers("none, radial-gradient(red, blue)", "", "top", "repeat-x").unwrap().len(), 1);
        assert!(parse_layers("linear-gradient(red, blue)", "", "", "").unwrap()[0].fills_box());
        assert!(parse_layers("gradient(red)", "", "", "").is_err());
        assert!(parse_layers("url(a.png)", "big", "", "").is_err());
        assert!(parse_layers("url(a.png)", "", "top bottom", "").is_err());
        assert!(parse_layers("url(a.png)", "", "", "sometimes").is_err());
    }

    #[test]
    fn backgrounds_blend_or_cross_fade() {
        let a = parse_layers("linear-gradient(0deg, #000000, #ffffff 100%)", "", "", "").unwrap();
        let b = parse_layers("linear-gradient(90deg, #ffffff 0%, #000000 50%)", "", "", "").unwrap();
        // one stop has a place and the other not: no blend of the stops
        assert_eq!(mix_layers(&a, &b, 0.5).len(), 2);
        let b = parse_layers("linear-gradient(90deg, #ffffff, #000000 50%)", "", "", "").unwrap();
        let a = parse_layers("linear-gradient(0deg, #000000, #ffffff 100%)", "", "", "").unwrap();
        let c = parse_layers("linear-gradient(90deg, #ffffff, #ffffff 50%)", "", "", "").unwrap();
        let m = mix_layers(&a, &c, 0.5);
        assert_eq!(m.len(), 1);
        let Image::Linear { angle, stops, .. } = &m[0].image else { panic!() };
        assert_eq!(*angle, 45.0);
        assert_eq!((stops[0].color, stops[1].at), (0xFF80_8080, Some(Len { px: 0.0, percent: 75.0 })));
        // another count of stops: `to` comes in over `from`
        let d = parse_layers("linear-gradient(red, green, blue)", "", "", "").unwrap();
        let m = mix_layers(&b, &d, 0.25);
        assert_eq!((m.len(), m[0].opacity, m[1].opacity), (2, 0.25, 1.0));
        assert_eq!(mix_layers(&b, &d, 0.0), b);
        assert_eq!(mix_layers(&b, &d, 1.0), d);
        // a see-through target lets the old one fade out under it
        let e = parse_layers("linear-gradient(#00000000, #00000000, #00000000)", "", "", "").unwrap();
        assert_eq!(mix_layers(&b, &e, 0.25)[1].opacity, 0.75);
    }
}
