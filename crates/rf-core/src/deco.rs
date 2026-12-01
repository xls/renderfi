//! The decorations of a box that go past one color, one radius and one
//! border: background images (gradients and pictures, in layers), box
//! shadows (several, also `inset`), a radius per corner, a border per side,
//! and the outline. Also the text shadows. Typed values with their parsers
//! and the rules to blend two values in a transition.
//!
//! Nearly no node has one of them: the computed style keeps them in one box
//! (`PaintStyle::deco`) that is `None` otherwise, so a plain node pays
//! nothing.

use crate::effects::{Len, MaskImage, RadialSize, Stop, lerp, mix_color, split_top};
use crate::style::split_spaces;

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
fn shadow_parts(s: &str, env: &crate::LenEnv) -> Option<(Vec<f32>, Option<u32>, bool)> {
    let (mut nums, mut color, mut inset) = (Vec::new(), None, false);
    // rgba(0, 0, 0, 0.4) stays whole
    for t in split_spaces(s) {
        if t.eq_ignore_ascii_case("inset") {
            inset = true;
            continue;
        }
        match t.strip_suffix("px").unwrap_or(t).parse::<f32>() {
            Ok(v) if v.is_finite() => nums.push(v),
            _ => match shadow_length(t, env) {
                // a length with another unit: `0.5rem`, `1em`, `calc(...)`
                Some(v) => nums.push(v),
                None => color = Some(crate::value::parse_color_or_current(t)?),
            },
        }
    }
    Some((nums, color, inset))
}

/// A shadow length that is not a plain number: px from `rem`, `em`, the
/// window units and math. (A percentage is no shadow length.)
fn shadow_length(t: &str, env: &crate::LenEnv) -> Option<f32> {
    // (a color is no length: only try what starts like a number or math)
    let first = t.chars().next()?;
    if !(first.is_ascii_digit() || matches!(first, '-' | '+' | '.') || t.contains('(') && !t.contains(',')) {
        return None;
    }
    let l = crate::value::Length::parse(t)?;
    if !l.is_number() || matches!(l.unit, crate::value::LengthUnit::Percent | crate::value::LengthUnit::Calc) {
        return None;
    }
    l.resolve_px(env).filter(|v| v.is_finite())
}

impl Shadow {
    /// The shadow that shows nothing and blends with `like`.
    fn none_like(like: &Shadow) -> Shadow {
        Shadow { dx: 0.0, dy: 0.0, blur: 0.0, spread: 0.0, color: 0, inset: like.inset }
    }

    /// One shadow: `[inset] x y [blur [spread]] [color]`. Default color:
    /// `currentColor`, the text color of [`crate::color::with_context`].
    pub fn parse(s: &str) -> Option<Shadow> {
        Shadow::parse_env(s, &crate::LenEnv::default())
    }

    /// [`Shadow::parse`] with `em`, `rem` and the window units of `env`.
    pub fn parse_env(s: &str, env: &crate::LenEnv) -> Option<Shadow> {
        let (nums, color, inset) = shadow_parts(s, env)?;
        if !(2..=4).contains(&nums.len()) {
            return None;
        }
        Some(Shadow { dx: nums[0], dy: nums[1], blur: nums.get(2).copied().unwrap_or(0.0).clamp(0.0, crate::effects::MAX_BLUR), spread: nums.get(3).copied().unwrap_or(0.0), color: color.unwrap_or_else(crate::color::current), inset })
    }

    /// CSS `box-shadow`: `none` or shadows separated by commas. The first
    /// one is drawn on top.
    pub fn parse_list(s: &str) -> Result<Vec<Shadow>, String> {
        Shadow::parse_list_env(s, &crate::LenEnv::default())
    }

    /// [`Shadow::parse_list`] with `em`, `rem` and the window units of `env`.
    pub fn parse_list_env(s: &str, env: &crate::LenEnv) -> Result<Vec<Shadow>, String> {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return Ok(Vec::new());
        }
        split_top(s, ',').into_iter().map(|one| Shadow::parse_env(one, env).ok_or_else(|| format!("box-shadow: '{one}' is not [inset] x y [blur [spread]] [color]"))).collect()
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
/// style of every node, so it stays small: two shadows inside, and any
/// more in a table shared by the program (`more`: its number + 1).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct TextShadows {
    first: [TextShadow; 2],
    more: u32,
}

/// Every list of shadows past the second in use (a handful per app; see
/// `crate::intern`). The frame pins the ones its styles hold.
static MORE_SHADOWS: std::sync::LazyLock<crate::intern::Table<Vec<TextShadow>>> = std::sync::LazyLock::new(|| crate::intern::Table::new("text shadows", &SHADOW_BYTES, None));
static SHADOW_BYTES: rf_util::mem::Counter = rf_util::mem::Counter::new("styles/text shadows");

impl crate::intern::Interned for Vec<TextShadow> {
    fn hash_key(&self) -> u64 {
        crate::intern::hash_bytes(self.iter().flat_map(|s| [s.dx.to_bits() as u64 | (s.dy.to_bits() as u64) << 32, s.blur.to_bits() as u64 | (s.color as u64) << 32]))
    }
    fn heap_bytes(&self) -> usize {
        self.capacity() * size_of::<TextShadow>()
    }
}

pub(crate) fn pin_shadows(handle: u32) {
    MORE_SHADOWS.pin(handle);
}

pub(crate) fn unpin_shadows(handle: u32) {
    MORE_SHADOWS.unpin(handle);
}

pub(crate) fn more_shadows_len() -> usize {
    MORE_SHADOWS.len()
}

pub(crate) fn advance_shadows_clock(seconds: f64) {
    MORE_SHADOWS.advance_clock(seconds);
}

impl TextShadows {
    pub const NONE: TextShadows = TextShadows { first: [TextShadow { dx: 0.0, dy: 0.0, blur: 0.0, color: 0 }; 2], more: 0 };

    pub fn is_none(&self) -> bool {
        self.more == 0 && self.first.iter().all(|s| s.color >> 24 == 0)
    }

    /// The shadows from a list, the top one first.
    pub fn from_list(list: &[TextShadow]) -> TextShadows {
        let mut out = TextShadows::NONE;
        for (slot, s) in out.first.iter_mut().zip(list) {
            *slot = *s;
        }
        if list.len() > 2 {
            out.more = MORE_SHADOWS.intern(list[2..].to_vec());
        }
        out
    }

    /// The handle of the shadows past the second (see `crate::intern`); 0: none.
    pub fn more_handle(&self) -> u32 {
        self.more
    }

    /// Every shadow, the first (top) one first; the ones that show have a color.
    pub fn list(&self) -> Vec<TextShadow> {
        let mut out = self.first.to_vec();
        if self.more != 0 {
            MORE_SHADOWS.with(self.more, |more| out.extend_from_slice(more));
        }
        out
    }

    /// The shadows that show, the first (top) one first.
    pub fn visible(&self) -> Vec<TextShadow> {
        let mut l = self.list();
        l.retain(|s| s.color >> 24 != 0);
        l
    }

    /// CSS `text-shadow`: `none` or `x y [blur] [color]`, separated by
    /// commas, as many as wanted. `default_color` is the color of a shadow
    /// without one (the text color).
    pub fn parse(s: &str, default_color: u32) -> Result<TextShadows, String> {
        TextShadows::parse_env(s, default_color, &crate::LenEnv::default())
    }

    /// [`TextShadows::parse`] with `em`, `rem` and the window units of `env`.
    pub fn parse_env(s: &str, default_color: u32, env: &crate::LenEnv) -> Result<TextShadows, String> {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return Ok(TextShadows::NONE);
        }
        let mut list = Vec::new();
        for one in split_top(s, ',') {
            let parts = shadow_parts(one, env).filter(|(nums, _, inset)| !inset && (2..=3).contains(&nums.len()));
            let (nums, color, _) = parts.ok_or_else(|| format!("text-shadow: '{one}' is not x y [blur] [color]"))?;
            list.push(TextShadow { dx: nums[0], dy: nums[1], blur: nums.get(2).copied().unwrap_or(0.0).clamp(0.0, crate::effects::MAX_BLUR), color: color.unwrap_or(default_color) });
        }
        Ok(TextShadows::from_list(&list))
    }

    /// Between `self` (t = 0) and `to` (t = 1): shadow by shadow. A shadow
    /// that only one side has fades in or out where it is.
    pub fn mix(&self, to: &TextShadows, t: f32) -> TextShadows {
        TextShadows::from_list(&TextShadows::mix_lists(&self.list(), &to.list(), t))
    }

    /// [`TextShadows::mix`] of two lists (an animation keeps lists, not
    /// handles, so its values cannot go while it runs).
    pub fn mix_lists(from: &[TextShadow], to: &[TextShadow], t: f32) -> Vec<TextShadow> {
        let none = TextShadow::default();
        (0..from.len().max(to.len()))
            .map(|i| {
                let (a, b) = (from.get(i).copied().unwrap_or(none), to.get(i).copied().unwrap_or(none));
                let (a, b) = match (a.color >> 24, b.color >> 24) {
                    (0, 0) => return none,
                    (0, _) => (TextShadow { color: 0, ..b }, b),
                    (_, 0) => (a, TextShadow { color: 0, ..a }),
                    _ => (a, b),
                };
                TextShadow { dx: lerp(a.dx, b.dx, t), dy: lerp(a.dy, b.dy, t), blur: lerp(a.blur, b.blur, t).max(0.0), color: mix_color(a.color, b.color, t) }
            })
            .collect()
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
    /// Two lines with a gap between, a third of the width each.
    Double,
    /// Carved in: the outer half dark at the top and left, the inner half light.
    Groove,
    /// The other way round from `Groove`.
    Ridge,
    /// The box looks pressed in: top and left darker.
    Inset,
    /// The box looks raised: bottom and right darker.
    Outset,
}

impl Line {
    pub fn parse(s: &str) -> Option<Line> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "none" | "hidden" => Line::None,
            "solid" => Line::Solid,
            "dashed" => Line::Dashed,
            "dotted" => Line::Dotted,
            "double" => Line::Double,
            "groove" => Line::Groove,
            "ridge" => Line::Ridge,
            "inset" => Line::Inset,
            "outset" => Line::Outset,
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
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub width: f32,
    /// The gap between the border box and the ring (negative: inside).
    pub offset: f32,
    /// Straight alpha. Alpha 0: the text color.
    pub color: u32,
    pub line: Line,
}

/// No outline: the style is `none`, as in CSS (a width alone draws nothing).
impl Default for Outline {
    fn default() -> Outline {
        Outline::NONE
    }
}

impl Outline {
    pub const NONE: Outline = Outline { width: 0.0, offset: 0.0, color: 0, line: Line::None };

    pub fn is_none(&self) -> bool {
        self.line == Line::None || self.width <= 0.0
    }
}

/// One corner radius as written: `a` (a circle) or `a b` (across, down),
/// each a length or a percentage (of the box's width across, of its
/// height down).
pub fn parse_corner_len(s: &str) -> Option<[Len; 2]> {
    let len = |t: &str| Len::parse(t).filter(|l| l.px >= 0.0 && l.percent >= 0.0 && l.px.is_finite() && l.percent.is_finite());
    match split_spaces(s.trim())[..] {
        [a] => len(a).map(|a| [a, a]),
        [a, b] => Some([len(a)?, len(b)?]),
        _ => None,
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

impl BgSize {
    /// Between two sizes: the same size, or two lengths each way (px and
    /// percent blend each on their own, as calc() does). None: the sizes
    /// have nothing in between (`cover` and `contain`, `auto` and a length).
    pub fn mix(self, to: BgSize, t: f32) -> Option<BgSize> {
        match (self, to) {
            (a, b) if a == b => Some(b),
            (BgSize::Size(Some(a), Some(b)), BgSize::Size(Some(c), Some(d))) => Some(BgSize::Size(Some(a.mix(c, t)), Some(b.mix(d, t)))),
            _ => None,
        }
    }
}

/// How an image repeats one way (`background-repeat`, `mask-repeat`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Repeat {
    /// Tile after tile. A tile at the edge of the box can be cut.
    #[default]
    Repeat,
    /// The one tile only.
    NoRepeat,
    /// As many whole tiles as fit: the first and the last one touch the
    /// edges and the room that is left is shared between the tiles. With
    /// room for one tile only, that tile is placed by the position.
    Space,
    /// As many whole tiles as fit best, made longer or shorter so that
    /// they fill the box with no room left.
    Round,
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
    pub repeat_x: Repeat,
    pub repeat_y: Repeat,
    /// 1 but in a cross-fade between two backgrounds.
    pub opacity: f32,
    /// `background-clip`: the box the layer is painted in.
    pub clip: BgBox,
    /// `background-origin`: the box `background-position` and
    /// `background-size` measure from.
    pub origin: BgBox,
}

/// `background-attachment`: how a background layer moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Attach {
    /// With the box.
    #[default]
    Scroll,
    /// Still in the window; placed and sized in the window.
    Fixed,
    /// With the scrolled content of the box; placed and sized in it.
    Local,
}

impl Attach {
    pub fn parse(s: &str) -> Option<Attach> {
        Some(match s.trim() {
            "scroll" => Attach::Scroll,
            "fixed" => Attach::Fixed,
            "local" => Attach::Local,
            _ => return None,
        })
    }
}

/// A box of a node for `background-clip` and `background-origin`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BgBox {
    #[default]
    Border,
    Padding,
    Content,
    /// Only where the text of the node is (`background-clip: text`).
    Text,
}

impl BgBox {
    /// `border-box`, `padding-box`, `content-box` (and `text` when `text`).
    pub fn parse(s: &str, text: bool) -> Option<BgBox> {
        match s.trim().to_ascii_lowercase().as_str() {
            "border-box" => Some(BgBox::Border),
            "padding-box" => Some(BgBox::Padding),
            "content-box" => Some(BgBox::Content),
            "text" if text => Some(BgBox::Text),
            _ => None,
        }
    }

    /// The boxes of a comma list; empty for an empty text.
    pub fn parse_list(s: &str, text: bool) -> Option<Vec<BgBox>> {
        if s.trim().is_empty() {
            return Some(Vec::new());
        }
        s.split(',').map(|t| BgBox::parse(t, text)).collect()
    }
}

impl BgLayer {
    /// The layer fills the whole box with one gradient: nothing to place or repeat.
    pub fn fills_box(&self) -> bool {
        self.size == BgSize::Auto && self.image.is_sizeless()
    }

    /// The layer fills its box with no gap and nothing shows through it:
    /// a gradient with opaque stops only. What is under it in the same box
    /// cannot be seen.
    pub fn hides_below(&self) -> bool {
        self.fills_box() && self.opacity >= 1.0 && see_through(&self.image) == 0.0
    }
}

/// `background-size` or `mask-size` of one layer (lowercase).
pub fn parse_size(s: &str) -> Option<BgSize> {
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
/// `background-position` or `mask-position` of one layer (lowercase).
pub fn parse_position(s: &str) -> Option<(Len, Len)> {
    parse_position_with(s, Len::parse, [Len::ZERO, Len::HALF, Len { px: 0.0, percent: 100.0 }])
}

/// [`parse_position`] for another length type: `len` reads a length,
/// `at` are the places 0%, 50% and 100% (`left`/`top`, `center`,
/// `right`/`bottom`).
pub fn parse_position_with<T: Copy>(s: &str, len: impl Fn(&str) -> Option<T>, at: [T; 3]) -> Option<(T, T)> {
    let [start, middle, full] = at;
    let across = |t: &str| match t {
        "left" => Some(start),
        "right" => Some(full),
        "center" => Some(middle),
        "top" | "bottom" => None,
        _ => len(t),
    };
    let down = |t: &str| match t {
        "top" => Some(start),
        "bottom" => Some(full),
        "center" => Some(middle),
        "left" | "right" => None,
        _ => len(t),
    };
    match split_spaces(s)[..] {
        [] => Some((start, start)),
        [a] => across(a).map(|x| (x, middle)).or_else(|| down(a).map(|y| (middle, y))),
        [a, b] => across(a).zip(down(b)).or_else(|| across(b).zip(down(a))),
        _ => None,
    }
}

/// `background-repeat` or `mask-repeat` of one layer (lowercase).
pub fn parse_repeat(s: &str) -> Option<(Repeat, Repeat)> {
    let one = |t: &str| match t {
        "repeat" => Some(Repeat::Repeat),
        "no-repeat" => Some(Repeat::NoRepeat),
        "space" => Some(Repeat::Space),
        "round" => Some(Repeat::Round),
        _ => None,
    };
    Some(match split_spaces(s)[..] {
        [] => (Repeat::Repeat, Repeat::Repeat),
        ["repeat-x"] => (Repeat::Repeat, Repeat::NoRepeat),
        ["repeat-y"] => (Repeat::NoRepeat, Repeat::Repeat),
        // one word: both ways
        [both] => (one(both)?, one(both)?),
        [x, y] => (one(x)?, one(y)?),
        _ => return None,
    })
}

/// What `background-repeat` and `mask-repeat` take, for a warning.
pub const REPEAT_VALUES: &str = "repeat, no-repeat, repeat-x, repeat-y, space, round, or two of repeat, no-repeat, space and round";

/// The background layers from the four properties, each a comma list. The
/// images say how many layers there are; a shorter list of sizes, places
/// or repeats starts again from its first value, as in CSS. The first
/// layer is drawn on top. An image of `none` is no layer.
pub fn parse_layers(image: &str, size: &str, position: &str, repeat: &str) -> Result<Vec<BgLayer>, String> {
    parse_layers_as("background", image, size, position, repeat)
}

/// [`parse_layers`] for the properties that start with `prefix`
/// (`background` or `mask`: the names in errors).
pub fn parse_layers_as(prefix: &str, image: &str, size: &str, position: &str, repeat: &str) -> Result<Vec<BgLayer>, String> {
    let image = image.trim();
    if image.is_empty() || image.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    let list = |s: &str| -> Vec<String> { split_top(s.trim(), ',').into_iter().map(|t| t.to_ascii_lowercase()).collect() };
    let (sizes, positions, repeats) = (list(size), list(position), list(repeat));
    let mut layers = Vec::new();
    for (i, one) in split_top(image, ',').into_iter().enumerate() {
        let Some(image) = Image::parse_as(&format!("{prefix}-image"), one)? else { continue };
        fn pick(l: &[String], i: usize) -> &str {
            &l[i % l.len()]
        }
        let at = |l| pick(l, i);
        let size = parse_size(at(&sizes)).ok_or_else(|| format!("{prefix}-size: '{}' is not auto, cover, contain or one or two lengths", at(&sizes)))?;
        let (x, y) = parse_position(at(&positions)).ok_or_else(|| format!("{prefix}-position: '{}' is not one or two of left, center, right, top, bottom or a length", at(&positions)))?;
        let (repeat_x, repeat_y) = parse_repeat(at(&repeats)).ok_or_else(|| format!("{prefix}-repeat: '{}' is not {REPEAT_VALUES}", at(&repeats)))?;
        layers.push(BgLayer { image, size, x, y, repeat_x, repeat_y, opacity: 1.0, clip: BgBox::Border, origin: BgBox::Padding });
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
        (Image::Linear { angle: a, stops: s, repeating: r, space }, Image::Linear { angle: b, stops: s2, repeating: r2, space: sp2 }) if r == r2 && space == sp2 => {
            Some(Image::Linear { angle: lerp(*a, *b, t), stops: mix_stops(s, s2, t)?, repeating: *r, space: *space })
        }
        (Image::Radial { circle: c, size, x, y, stops: s, repeating: r, space }, Image::Radial { circle: c2, size: size2, x: x2, y: y2, stops: s2, repeating: r2, space: sp2 }) if r == r2 && c == c2 && space == sp2 => {
            let size = match (size, size2) {
                (RadialSize::Length(a, b), RadialSize::Length(a2, b2)) => RadialSize::Length(a.mix(*a2, t), b.mix(*b2, t)),
                (a, b) if a == b => *a,
                _ => return None,
            };
            Some(Image::Radial { circle: *c, size, x: x.mix(*x2, t), y: y.mix(*y2, t), stops: mix_stops(s, s2, t)?, repeating: *r, space: *space })
        }
        (Image::Conic { from: f, x, y, stops: s, repeating: r, space }, Image::Conic { from: f2, x: x2, y: y2, stops: s2, repeating: r2, space: sp2 }) if r == r2 && space == sp2 => {
            Some(Image::Conic { from: lerp(*f, *f2, t), x: x.mix(*x2, t), y: y.mix(*y2, t), stops: mix_stops(s, s2, t)?, repeating: *r, space: *space })
        }
        _ => None,
    }
}

/// How much of what is under an image shows through it, as one number:
/// 1 minus the mean alpha of its stops (a picture counts as opaque).
fn see_through(image: &Image) -> f32 {
    match image {
        Image::Linear { stops, .. } | Image::Radial { stops, .. } | Image::Conic { stops, .. } if !stops.is_empty() => 1.0 - stops.iter().map(|s| (s.color >> 24) as f32 / 255.0).sum::<f32>() / stops.len() as f32,
        _ => 0.0,
    }
}

/// Between two backgrounds. Lists of the same length whose layers match
/// (same size, place kind and repeat, images that blend) blend layer by
/// layer. All others cross-fade: the layers of `to` come in over the
/// layers of `from`, which go out.
pub fn mix_layers(from: &[BgLayer], to: &[BgLayer], t: f32) -> Vec<BgLayer> {
    let pair = |(a, b): (&BgLayer, &BgLayer)| {
        let size = if a.repeat_x == b.repeat_x && a.repeat_y == b.repeat_y { a.size.mix(b.size, t) } else { None }?;
        let image = mix_image(&a.image, &b.image, t)?;
        Some(BgLayer { image, size, x: a.x.mix(b.x, t), y: a.y.mix(b.y, t), repeat_x: b.repeat_x, repeat_y: b.repeat_y, opacity: lerp(a.opacity, b.opacity, t), clip: b.clip, origin: b.origin })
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
    pub corners: [Option<[Len; 2]>; 4],
    /// The `background-clip` of `background-color`: that of the bottom layer.
    pub color_clip: BgBox,
    /// `border-style`: how all sides are drawn.
    pub line: Line,
    /// What single sides set: top, right, bottom, left.
    pub sides: [Side; 4],
    pub outline: Outline,
    /// `background-attachment` of each layer; empty: all `scroll`.
    pub attach: Vec<Attach>,
    /// `background-blend-mode` of each layer; empty: all `normal`.
    pub blends: Vec<crate::effects::Blend>,
    /// `border-image`: drawn over the border area instead of the border.
    pub border_image: Option<Box<crate::border_image::BorderImage>>,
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
    fn shadow_lengths_with_units() {
        let env = crate::LenEnv::new(10.0, 16.0, (800.0, 600.0));
        let l = Shadow::parse_list_env("0 0.5rem 1em -0.25rem rgba(0, 0, 0, 0.5), 1vw 2px", &env).unwrap();
        assert_eq!((l[0].dx, l[0].dy, l[0].blur, l[0].spread), (0.0, 8.0, 10.0, -4.0));
        assert_eq!((l[1].dx, l[1].dy), (8.0, 2.0));
        let t = TextShadows::parse_env("1rem 0.5em 2px #f00", 0, &env).unwrap();
        assert_eq!(t.list()[0], TextShadow { dx: 16.0, dy: 5.0, blur: 2.0, color: 0xFFFF_0000 });
        // a percentage is no shadow length
        assert!(Shadow::parse_list_env("10% 2px", &env).is_err());
    }

    #[test]
    fn shadow_lists() {
        assert_eq!(Shadow::parse_list("none").unwrap(), []);
        let l = Shadow::parse_list("0 4px 12px rgba(0, 0, 0, 0.5), inset 0 1px 0 2px #fff, 1 2").unwrap();
        assert_eq!(l[0], Shadow { dx: 0.0, dy: 4.0, blur: 12.0, spread: 0.0, color: 0x8000_0000, inset: false });
        assert_eq!(l[1], Shadow { dx: 0.0, dy: 1.0, blur: 0.0, spread: 2.0, color: 0xFFFF_FFFF, inset: true });
        // no color: currentColor (black outside of a style)
        assert_eq!(l[2].color, 0xFF00_0000);
        let red = crate::color::ColorContext { current: 0xFFFF_0000, ..Default::default() };
        assert_eq!(crate::color::with_context(red, || Shadow::parse_list("1 2, 1 2 currentColor").unwrap()).0.iter().map(|s| s.color).collect::<Vec<_>>(), [0xFFFF_0000; 2]);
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
        assert_eq!(s.list()[0], TextShadow { dx: 1.0, dy: 2.0, blur: 3.0, color: 0xFFFF_0000 });
        assert_eq!(s.list()[1], TextShadow { dx: 0.0, dy: 0.0, blur: 0.0, color: 0xFF00_00FF });
        assert_eq!(TextShadows::parse("1px 1px", 0xFF12_3456).unwrap().list()[0].color, 0xFF12_3456);
        assert!(TextShadows::parse("none", 0).unwrap().is_none());
        assert_eq!(TextShadows::parse("1px 1px red, 2px 2px red, 3px 3px red", 0).unwrap().visible().len(), 3, "any number");
        assert!(TextShadows::parse("inset 1px 1px", 0).is_err());
        let half = TextShadows::NONE.mix(&s, 0.5);
        assert_eq!(half.list()[0], TextShadow { dx: 1.0, dy: 2.0, blur: 3.0, color: 0x80FF_0000 });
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
        assert_eq!((l[1].repeat_x, l[1].repeat_y), (Repeat::NoRepeat, Repeat::NoRepeat));
        assert_eq!(parse_repeat("space"), Some((Repeat::Space, Repeat::Space)));
        assert_eq!(parse_repeat("round no-repeat"), Some((Repeat::Round, Repeat::NoRepeat)));
        assert_eq!(parse_repeat("repeat-x"), Some((Repeat::Repeat, Repeat::NoRepeat)));
        assert_eq!(parse_repeat(""), Some((Repeat::Repeat, Repeat::Repeat)));
        assert_eq!(parse_repeat("repeat-x space"), None);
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
