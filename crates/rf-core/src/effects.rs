//! The CSS effects of a node: `filter`, `backdrop-filter`, `mix-blend-mode`,
//! `mask-image`, `clip-path`, `will-change` and `isolation`. Typed values with their
//! parsers and the rules to blend two values in a transition.
//!
//! Nearly no node has one of them: the computed style keeps them in one box
//! (`PaintStyle::effects`) that is `None` otherwise.

use crate::value::parse_color;

/// A length as px plus a percentage (of what the property says), or a math
/// expression (`min()`, `max()`, `clamp()` with a percentage inside) from
/// the table of rf-layout, resolved when it is used.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Len {
    pub px: f32,
    pub percent: f32,
    /// 0: none, else the number of the expression plus 1 (then `px` and
    /// `percent` are 0).
    pub expr: u32,
}

impl Len {
    pub const ZERO: Len = Len { px: 0.0, percent: 0.0, expr: 0 };
    pub const HALF: Len = Len { px: 0.0, percent: 50.0, expr: 0 };

    pub const fn px(px: f32) -> Len {
        Len { px, percent: 0.0, expr: 0 }
    }

    pub const fn percent(percent: f32) -> Len {
        Len { px: 0.0, percent, expr: 0 }
    }

    /// `12px`, `12`, `50%`, a calc() or a min(), max() or clamp().
    pub fn parse(s: &str) -> Option<Len> {
        match crate::style::dimension(crate::value::Length::parse(s.trim())?) {
            rf_layout::Dimension::Expr(id) => Some(Len { px: 0.0, percent: 0.0, expr: id + 1 }),
            d => {
                let (percent, px) = d.linear()?;
                Some(Len { px, percent, expr: 0 })
            }
        }
    }

    /// The length in px, with percentages of `base`.
    pub fn resolve(self, base: f32) -> f32 {
        if self.expr == 0 { self.px + self.percent * base / 100.0 } else { rf_layout::eval_expr(self.expr - 1, base).unwrap_or(0.0) }
    }

    /// The value between two. An expression does not blend: the value
    /// switches at the middle.
    pub fn mix(self, to: Len, t: f32) -> Len {
        if self.expr != 0 || to.expr != 0 {
            return if t < 0.5 { self } else { to };
        }
        Len { px: lerp(self.px, to.px, t), percent: lerp(self.percent, to.percent, t), expr: 0 }
    }
}

pub(crate) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Blend two straight alpha colours with premultiplied channels.
pub fn mix_color(a: u32, b: u32, t: f32) -> u32 {
    let ch = |c: u32, s: u32| ((c >> s) & 0xFF) as f32 / 255.0;
    let (aa, ba) = (ch(a, 24), ch(b, 24));
    let alpha = lerp(aa, ba, t);
    if alpha <= 0.0 {
        return 0;
    }
    let mut out = ((alpha * 255.0).round() as u32) << 24;
    for s in [16, 8, 0] {
        let v = lerp(ch(a, s) * aa, ch(b, s) * ba, t) / alpha;
        out |= ((v.clamp(0.0, 1.0) * 255.0).round() as u32) << s;
    }
    out
}

/// Split on `sep` where it is not inside parentheses.
pub fn split_top(s: &str, sep: char) -> Vec<&str> {
    let (mut depth, mut start) = (0i32, 0);
    let mut parts = Vec::new();
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c == sep && depth == 0 => {
                parts.push(s[start..i].trim());
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(s[start..].trim());
    parts
}

/// The functions of a value like `blur(4px) saturate(1.8)`: (name, arguments).
fn functions<'a>(property: &str, s: &'a str) -> Result<Vec<(&'a str, &'a str)>, String> {
    let mut out = Vec::new();
    for text in split_top(s, ' ').into_iter().filter(|t| !t.is_empty()) {
        let (name, args) = text.strip_suffix(')').and_then(|t| t.split_once('(')).ok_or_else(|| format!("{property}: '{text}' is not a function"))?;
        out.push((name.trim(), args.trim()));
    }
    Ok(out)
}

// ---- filter and backdrop-filter ---------------------------------------------

/// The largest blur (px) a style keeps, for `filter`, `backdrop-filter`,
/// `box-shadow` and `text-shadow`. A larger one is read as this. The
/// picture is the same: such a blur is far wider than any window.
pub const MAX_BLUR: f32 = 10_000.0;

/// The text of a `url()` in a `filter` list (`#glass`, `effects.svg#goo`),
/// as a number: a filter function stays a small `Copy` value. The texts
/// are kept for the life of the program (a page names few filters).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FilterUrl(u32);

static FILTER_URLS: std::sync::RwLock<Vec<std::sync::Arc<str>>> = std::sync::RwLock::new(Vec::new());

impl FilterUrl {
    pub fn new(url: &str) -> FilterUrl {
        let mut urls = FILTER_URLS.write().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = urls.iter().position(|u| &**u == url) {
            return FilterUrl(i as u32);
        }
        urls.push(url.into());
        FilterUrl(urls.len() as u32 - 1)
    }

    /// The text between the brackets, without quotes.
    pub fn text(self) -> std::sync::Arc<str> {
        FILTER_URLS.read().unwrap_or_else(|e| e.into_inner())[self.0 as usize].clone()
    }
}

/// One function of a `filter` or `backdrop-filter` list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilterFn {
    /// `url(#id)` or `url(file.svg#id)`: an SVG `<filter>` element.
    Url(FilterUrl),
    /// The standard deviation in px.
    Blur(f32),
    Brightness(f32),
    Contrast(f32),
    Grayscale(f32),
    Sepia(f32),
    Saturate(f32),
    /// Degrees.
    HueRotate(f32),
    Invert(f32),
    Opacity(f32),
    /// Offset, standard deviation of the blur, straight alpha 0xAARRGGBB.
    DropShadow { dx: f32, dy: f32, blur: f32, color: u32 },
}

impl FilterFn {
    /// The function of the same kind that changes nothing (CSS: the value a
    /// missing function counts as in a transition).
    pub fn identity(&self) -> FilterFn {
        match self {
            FilterFn::Url(u) => FilterFn::Url(*u),
            FilterFn::Blur(_) => FilterFn::Blur(0.0),
            FilterFn::Brightness(_) => FilterFn::Brightness(1.0),
            FilterFn::Contrast(_) => FilterFn::Contrast(1.0),
            FilterFn::Grayscale(_) => FilterFn::Grayscale(0.0),
            FilterFn::Sepia(_) => FilterFn::Sepia(0.0),
            FilterFn::Saturate(_) => FilterFn::Saturate(1.0),
            FilterFn::HueRotate(_) => FilterFn::HueRotate(0.0),
            FilterFn::Invert(_) => FilterFn::Invert(0.0),
            FilterFn::Opacity(_) => FilterFn::Opacity(1.0),
            FilterFn::DropShadow { .. } => FilterFn::DropShadow { dx: 0.0, dy: 0.0, blur: 0.0, color: 0 },
        }
    }

    /// The blend of two functions of the same kind. `None`: other kinds.
    fn mix(&self, to: &FilterFn, t: f32) -> Option<FilterFn> {
        use FilterFn::*;
        Some(match (*self, *to) {
            // (the same filter: nothing to blend; another one switches)
            (Url(a), Url(b)) if a == b => Url(a),
            (Blur(a), Blur(b)) => Blur(lerp(a, b, t).max(0.0)),
            (Brightness(a), Brightness(b)) => Brightness(lerp(a, b, t).max(0.0)),
            (Contrast(a), Contrast(b)) => Contrast(lerp(a, b, t).max(0.0)),
            (Grayscale(a), Grayscale(b)) => Grayscale(lerp(a, b, t).clamp(0.0, 1.0)),
            (Sepia(a), Sepia(b)) => Sepia(lerp(a, b, t).clamp(0.0, 1.0)),
            (Saturate(a), Saturate(b)) => Saturate(lerp(a, b, t).max(0.0)),
            (HueRotate(a), HueRotate(b)) => HueRotate(lerp(a, b, t)),
            (Invert(a), Invert(b)) => Invert(lerp(a, b, t).clamp(0.0, 1.0)),
            (Opacity(a), Opacity(b)) => Opacity(lerp(a, b, t).clamp(0.0, 1.0)),
            (DropShadow { dx, dy, blur, color }, DropShadow { dx: dx2, dy: dy2, blur: blur2, color: color2 }) => {
                DropShadow { dx: lerp(dx, dx2, t), dy: lerp(dy, dy2, t), blur: lerp(blur, blur2, t).max(0.0), color: mix_color(color, color2, t) }
            }
            _ => return None,
        })
    }
}

/// A `filter` or `backdrop-filter` value: the functions in the order they
/// are applied. Empty = `none`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct FilterList(pub Vec<FilterFn>);

impl FilterList {
    pub fn is_none(&self) -> bool {
        self.0.is_empty()
    }

    /// `none`, or functions separated by spaces: `blur(4px)`,
    /// `brightness(1.2)`, `contrast(90%)`, `grayscale(1)`, `sepia(50%)`,
    /// `saturate(1.8)`, `hue-rotate(90deg)`, `invert(1)`, `opacity(0.5)`,
    /// `drop-shadow(2px 4px 6px #0008)`, and `url(#id)` or
    /// `url(file.svg#id)` for an SVG `<filter>` element. The error says
    /// what is wrong.
    pub fn parse_as(property: &str, s: &str) -> Result<FilterList, String> {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return Ok(FilterList::default());
        }
        let mut list = Vec::new();
        for (name, args) in functions(property, s)? {
            let bad = || format!("{property}: wrong arguments in '{name}({args})'");
            // a number or a percentage, not negative; nothing = `default`
            let amount = |default: f32, most: f32| -> Result<f32, String> {
                if args.is_empty() {
                    return Ok(default);
                }
                let v = match args.strip_suffix('%') {
                    Some(p) => p.trim().parse::<f32>().ok().map(|v| v / 100.0),
                    // (or math: `calc(2 * var(--k))` once the variable is in)
                    None => args.parse::<f32>().ok().or_else(|| crate::math::parse_number(args)),
                };
                v.filter(|v| v.is_finite() && *v >= 0.0).map(|v| v.min(most)).ok_or_else(bad)
            };
            // a length in px, also as math (`calc(24px * 1.5)`)
            let px = |t: &str| {
                let plain = t.strip_suffix("px").unwrap_or(t).trim().parse::<f32>().ok();
                let math = || crate::value::Length::parse(t).filter(|l| l.unit == crate::value::LengthUnit::Px).map(|l| l.value);
                plain.or_else(math).filter(|v| v.is_finite())
            };
            list.push(match name {
                "url" => {
                    let url = args.trim_matches(['"', '\'']).trim();
                    if !url.contains('#') || url.ends_with('#') {
                        return Err(format!("{property}: 'url({args})' names no element: write url(#id) or url(file.svg#id)"));
                    }
                    FilterFn::Url(FilterUrl::new(url))
                }
                "blur" => FilterFn::Blur(if args.is_empty() { 0.0 } else { px(args).filter(|v| *v >= 0.0).ok_or_else(bad)?.min(MAX_BLUR) }),
                "brightness" => FilterFn::Brightness(amount(1.0, f32::MAX)?),
                "contrast" => FilterFn::Contrast(amount(1.0, f32::MAX)?),
                "grayscale" => FilterFn::Grayscale(amount(1.0, 1.0)?),
                "sepia" => FilterFn::Sepia(amount(1.0, 1.0)?),
                "saturate" => FilterFn::Saturate(amount(1.0, f32::MAX)?),
                "invert" => FilterFn::Invert(amount(1.0, 1.0)?),
                "opacity" => FilterFn::Opacity(amount(1.0, 1.0)?),
                "hue-rotate" => FilterFn::HueRotate(if args.is_empty() { 0.0 } else { crate::style::parse_angle(args).ok_or_else(bad)? }),
                "drop-shadow" => {
                    let (mut nums, mut color) = (Vec::new(), None);
                    for t in split_top(args, ' ').into_iter().filter(|t| !t.is_empty()) {
                        match px(t) {
                            Some(v) => nums.push(v),
                            None => color = Some(crate::value::parse_color_or_current(t).ok_or_else(bad)?),
                        }
                    }
                    if !(2..=3).contains(&nums.len()) {
                        return Err(bad());
                    }
                    FilterFn::DropShadow { dx: nums[0], dy: nums[1], blur: nums.get(2).copied().unwrap_or(0.0).clamp(0.0, MAX_BLUR), color: color.unwrap_or_else(crate::color::current) }
                }
                _ => return Err(format!("{property}: '{name}' is not one of blur, brightness, contrast, grayscale, sepia, saturate, hue-rotate, invert, opacity, drop-shadow, url")),
            });
        }
        Ok(FilterList(list))
    }

    pub fn parse(s: &str) -> Result<FilterList, String> {
        FilterList::parse_as("filter", s)
    }

    /// The list between `self` (t = 0) and `to` (t = 1), as CSS says: the
    /// functions blend one by one while both lists have the same kinds in
    /// the same order, and a shorter list counts as ending in functions that
    /// change nothing. `None`: the lists do not match (the value switches).
    pub fn mix(&self, to: &FilterList, t: f32) -> Option<FilterList> {
        let n = self.0.len().max(to.0.len());
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let f = match (self.0.get(i), to.0.get(i)) {
                (Some(a), Some(b)) => a.mix(b, t)?,
                (Some(a), None) => a.mix(&a.identity(), t)?,
                (None, Some(b)) => b.identity().mix(b, t)?,
                (None, None) => unreachable!("i is below the longer length"),
            };
            out.push(f);
        }
        Some(FilterList(out))
    }
}

// ---- mix-blend-mode ----------------------------------------------------------

/// `mix-blend-mode`: how a node's picture is mixed with what is behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
    /// The two pictures added.
    PlusLighter,
}

impl Blend {
    pub const NAMES: [&'static str; 17] = [
        "normal",
        "multiply",
        "screen",
        "overlay",
        "darken",
        "lighten",
        "color-dodge",
        "color-burn",
        "hard-light",
        "soft-light",
        "difference",
        "exclusion",
        "hue",
        "saturation",
        "color",
        "luminosity",
        "plus-lighter",
    ];
    const ALL: [Blend; 17] = [
        Blend::Normal,
        Blend::Multiply,
        Blend::Screen,
        Blend::Overlay,
        Blend::Darken,
        Blend::Lighten,
        Blend::ColorDodge,
        Blend::ColorBurn,
        Blend::HardLight,
        Blend::SoftLight,
        Blend::Difference,
        Blend::Exclusion,
        Blend::Hue,
        Blend::Saturation,
        Blend::Color,
        Blend::Luminosity,
        Blend::PlusLighter,
    ];

    pub fn parse(s: &str) -> Option<Blend> {
        let s = s.trim();
        Blend::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Blend::ALL[i])
    }
}

// ---- mask-image --------------------------------------------------------------

/// One colour stop of a gradient: the colour (straight alpha) and where it
/// is on the gradient line (`None`: spread evenly between its neighbours).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub color: u32,
    pub at: Option<Len>,
}

/// A CSS image: a gradient or a picture. As `mask-image`, its alpha,
/// stretched over the border box, multiplies the node's picture. As
/// `background-image` it is one layer of the background (`deco.rs`).
#[derive(Clone, Debug, PartialEq)]
pub enum MaskImage {
    /// `linear-gradient(angle, stops)`. Degrees: 0 points up, 90 to the right.
    /// `repeating`: `repeating-linear-gradient`, the stops start again
    /// after the last one.
    Linear { angle: f32, stops: Vec<Stop>, repeating: bool, space: Interp },
    /// `radial-gradient([circle|ellipse] [at x y], stops)`: from the centre
    /// to the edge that `size` names (default: the farthest corner).
    /// `repeating`: `repeating-radial-gradient`.
    Radial { circle: bool, size: RadialSize, x: Len, y: Len, stops: Vec<Stop>, repeating: bool, space: Interp },
    /// `conic-gradient([from angle] [at x y], stops)`: round the centre,
    /// clockwise from `from` degrees (0: up). Stop places are a percentage
    /// of the turn (`90deg` is `25%`). `repeating`:
    /// `repeating-conic-gradient`.
    Conic { from: f32, x: Len, y: Len, stops: Vec<Stop>, repeating: bool, space: Interp },
    /// `url(name)`: an image of the app (the same names as `image src`).
    Url(String),
    /// `image-set(image 1x, image 2x, ...)`: the image for the screen's
    /// scale, each with its resolution (device pixels per px). See
    /// [`MaskImage::pick`].
    Set(Vec<(MaskImage, f32)>),
    /// `cross-fade(image p%, image p%, ...)`: the images mixed, each by its
    /// part (the parts add up to 1).
    CrossFade(Vec<(MaskImage, f32)>),
}

/// The color space a gradient mixes its colors in (`in oklch` and so on)
/// and the way round the hue goes in a space with a hue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub struct Interp {
    /// An index into [`Interp::SPACES`]; 0 is sRGB.
    pub space: u8,
    /// 0 shorter, 1 longer, 2 increasing, 3 decreasing.
    pub hue: u8,
}

impl Interp {
    pub const SPACES: [&'static str; 15] = ["srgb", "srgb-linear", "display-p3", "a98-rgb", "prophoto-rgb", "rec2020", "lab", "oklab", "xyz", "xyz-d50", "xyz-d65", "hsl", "hwb", "lch", "oklch"];
    const HUES: [&'static str; 4] = ["shorter", "longer", "increasing", "decreasing"];

    /// `in <space> [<way> hue]` as words (after `in`).
    fn parse(words: &[&str]) -> Option<Interp> {
        let space = Interp::SPACES.iter().position(|s| words.first().is_some_and(|w| w.eq_ignore_ascii_case(s)))? as u8;
        let hue = match words[1..] {
            [] => 0,
            [way, "hue"] if space >= 11 => Interp::HUES.iter().position(|h| h.eq_ignore_ascii_case(way))? as u8,
            _ => return None,
        };
        Some(Interp { space, hue })
    }

    /// The color between straight alpha colors `a` (t = 0) and `b` (t = 1)
    /// in this space, as CSS `color-mix()` mixes them.
    pub fn mix(self, a: u32, b: u32, t: f32) -> u32 {
        let way = if self.hue == 0 { String::new() } else { format!(" {} hue", Interp::HUES[self.hue as usize]) };
        let hex = |c: u32| format!("#{:06x}{:02x}", c & 0xFF_FFFF, c >> 24);
        let text = format!("color-mix(in {}{way}, {} {}%, {})", Interp::SPACES[self.space as usize], hex(a), (1.0 - t) * 100.0, hex(b));
        parse_color(&text).unwrap_or_else(|| mix_color(a, b, t))
    }
}

/// The words of `in <space> [<way> hue]` in the first argument of a
/// gradient, taken out of it. `Err`: they are there but wrong.
fn take_interp(first: &str) -> Result<(Interp, String), ()> {
    let words: Vec<&str> = first.split_whitespace().collect();
    let Some(at) = words.iter().position(|w| *w == "in") else { return Ok((Interp::default(), first.to_string())) };
    // the method ends at `to`, `from`, `at` or the end
    let end = (at + 1..words.len()).find(|&i| matches!(words[i], "to" | "from" | "at" | "circle" | "ellipse")).unwrap_or(words.len());
    let interp = Interp::parse(&words[at + 1..end]).ok_or(())?;
    let rest: Vec<&str> = words[..at].iter().chain(&words[end..]).copied().collect();
    Ok((interp, rest.join(" ")))
}

/// A resolution of `image-set()`: `2x`, `2dppx`, `192dpi`, `75.6dpcm`.
fn resolution(s: &str) -> Option<f32> {
    let num = |t: &str| t.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0);
    if let Some(v) = s.strip_suffix("dppx") {
        num(v)
    } else if let Some(v) = s.strip_suffix("dpcm") {
        num(v).map(|v| v * 2.54 / 96.0)
    } else if let Some(v) = s.strip_suffix("dpi") {
        num(v).map(|v| v / 96.0)
    } else {
        s.strip_suffix('x').and_then(num)
    }
}

fn parse_stops(args: &[&str]) -> Option<Vec<Stop>> {
    let mut stops = Vec::new();
    for a in args {
        let parts: Vec<&str> = split_top(a, ' ').into_iter().filter(|t| !t.is_empty()).collect();
        let stop = match parts[..] {
            [color] => Stop { color: crate::value::parse_color_or_current(color)?, at: None },
            [color, at] => Stop { color: crate::value::parse_color_or_current(color)?, at: Some(Len::parse(at)?) },
            // two places: the color from one to the other
            [color, from, to] => {
                let color = crate::value::parse_color_or_current(color)?;
                stops.push(Stop { color, at: Some(Len::parse(from)?) });
                Stop { color, at: Some(Len::parse(to)?) }
            }
            _ => return None,
        };
        stops.push(stop);
    }
    (stops.len() >= 2).then_some(stops)
}

impl MaskImage {
    /// `none` (Ok(None)), `linear-gradient(...)`, `radial-gradient(...)`,
    /// their `repeating-` forms, or `url(...)`.
    pub fn parse(s: &str) -> Result<Option<MaskImage>, String> {
        MaskImage::parse_as("mask-image", s)
    }

    /// [`MaskImage::parse`] for the property `property` (the name in errors).
    pub fn parse_as(property: &str, s: &str) -> Result<Option<MaskImage>, String> {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        let bad = || format!("{property}: '{s}' is not none, linear-gradient(...), radial-gradient(...), conic-gradient(...), url(...), image-set(...) or cross-fade(...)");
        let (name, args) = s.strip_suffix(')').and_then(|t| t.split_once('(')).ok_or_else(bad)?;
        let wrong = || format!("{property}: wrong arguments in '{s}'");
        // (the first argument without its `in <space>`)
        let first_rest: String;
        let mut args = split_top(args, ',');
        let name = name.trim().to_ascii_lowercase();
        // the old `-webkit-` gradients: the same, but a linear one names the
        // side it starts from (`top` is `to bottom`), and its angles go the
        // other way from the right (`0deg` is `to right`)
        let webkit_first: String;
        let name = match name.strip_prefix("-webkit-").filter(|n| n.ends_with("gradient")) {
            Some(n) => {
                if n.ends_with("linear-gradient")
                    && let Some(first) = args.first()
                {
                    let f = first.trim().to_ascii_lowercase();
                    let side = |w: &str| match w {
                        "top" => Some("bottom"),
                        "bottom" => Some("top"),
                        "left" => Some("right"),
                        "right" => Some("left"),
                        _ => None,
                    };
                    let words: Vec<&str> = f.split_whitespace().collect();
                    let sides: Option<Vec<&str>> = words.iter().map(|w| side(w)).collect();
                    if let Some(sides) = sides.filter(|s| !s.is_empty()) {
                        webkit_first = format!("to {}", sides.join(" "));
                        args[0] = webkit_first.as_str();
                    } else if let Some(a) = crate::style::parse_angle(&f) {
                        webkit_first = format!("{}deg", 90.0 - a);
                        args[0] = webkit_first.as_str();
                    }
                }
                n.to_string()
            }
            None => name,
        };
        // an image inside image-set() or cross-fade(): a string is a url
        let inner = |t: &str| -> Result<MaskImage, String> {
            let t = t.trim();
            if let Some(q) = t.strip_prefix('"').and_then(|t| t.strip_suffix('"')).or_else(|| t.strip_prefix('\'').and_then(|t| t.strip_suffix('\''))) {
                return if q.is_empty() { Err(wrong()) } else { Ok(MaskImage::Url(q.to_string())) };
            }
            match MaskImage::parse_as(property, t)? {
                Some(MaskImage::Set(_)) | None => Err(wrong()),
                Some(i) => Ok(i),
            }
        };
        if name == "image-set" || name == "-webkit-image-set" {
            let mut set = Vec::new();
            for c in &args {
                let parts: Vec<&str> = split_top(c, ' ').into_iter().filter(|p| !p.is_empty()).collect();
                let (image, rest) = parts.split_first().ok_or_else(wrong)?;
                let mut res = 1.0;
                for r in rest {
                    if r.to_ascii_lowercase().starts_with("type(") {
                        continue;
                    }
                    res = resolution(&r.to_ascii_lowercase()).ok_or_else(wrong)?;
                }
                set.push((inner(image)?, res));
            }
            if set.is_empty() {
                return Err(wrong());
            }
            return Ok(Some(MaskImage::Set(set)));
        }
        if name == "cross-fade" || name == "-webkit-cross-fade" {
            // the old form: cross-fade(a, b, 0.3) is b at 30%
            if let [a, b, p] = args[..]
                && let Some(p) = p.trim().strip_suffix('%').map_or_else(|| p.trim().parse::<f32>().ok(), |v| v.trim().parse::<f32>().ok().map(|v| v / 100.0))
            {
                let p = p.clamp(0.0, 1.0);
                return Ok(Some(MaskImage::CrossFade(vec![(inner(a)?, 1.0 - p), (inner(b)?, p)])));
            }
            let mut parts = Vec::new();
            for c in &args {
                let words: Vec<&str> = split_top(c, ' ').into_iter().filter(|p| !p.is_empty()).collect();
                let (image, share) = match words[..] {
                    [i] => (i, None),
                    [i, p] if p.ends_with('%') => (i, Some(p)),
                    [p, i] if p.ends_with('%') => (i, Some(p)),
                    _ => return Err(wrong()),
                };
                let share = share.map(|p| p.trim_end_matches('%').parse::<f32>().ok().filter(|v| (0.0..=100.0).contains(v)).map(|v| v / 100.0).ok_or_else(wrong)).transpose()?;
                parts.push((inner(image)?, share));
            }
            if parts.len() < 2 {
                return Err(wrong());
            }
            // the parts without a percentage share what is left
            let given: f32 = parts.iter().filter_map(|p| p.1).sum();
            let missing = parts.iter().filter(|p| p.1.is_none()).count();
            let rest = if missing > 0 { (1.0 - given).max(0.0) / missing as f32 } else { 0.0 };
            let total = given + rest * missing as f32;
            let scale = if total > 1.0 { 1.0 / total } else { 1.0 };
            return Ok(Some(MaskImage::CrossFade(parts.into_iter().map(|(i, p)| (i, p.unwrap_or(rest) * scale)).collect())));
        }
        // `in <space>`: how the colors of a gradient mix
        let mut space = Interp::default();
        if name.ends_with("gradient")
            && let Some(first) = args.first()
            && first.split_whitespace().any(|w| w == "in")
        {
            let (interp, rest) = take_interp(first).map_err(|()| wrong())?;
            space = interp;
            first_rest = rest;
            if first_rest.is_empty() {
                args.remove(0);
            } else {
                args[0] = first_rest.as_str();
            }
        }
        let (name, repeating) = name.strip_prefix("repeating-").map_or((name.as_str(), false), |n| (n, true));
        Ok(Some(match name {
            "url" if repeating => return Err(bad()),
            "url" => {
                let name = args.join(",");
                let name = name.trim().trim_matches(|c| c == '"' || c == '\'');
                if name.is_empty() {
                    return Err(wrong());
                }
                MaskImage::Url(name.to_string())
            }
            "linear-gradient" => {
                // the direction comes first when there is one
                let first = args.first().copied().unwrap_or("");
                let angle = match first {
                    "to top" => Some(0.0),
                    "to right" => Some(90.0),
                    "to bottom" => Some(180.0),
                    "to left" => Some(270.0),
                    "to top right" | "to right top" => Some(45.0),
                    "to bottom right" | "to right bottom" => Some(135.0),
                    "to bottom left" | "to left bottom" => Some(225.0),
                    "to top left" | "to left top" => Some(315.0),
                    t if t.starts_with("to ") => return Err(wrong()),
                    // an angle has a unit; anything else is the first stop
                    t if t.ends_with("deg") || t.ends_with("rad") || t.ends_with("turn") => Some(crate::style::parse_angle(t).ok_or_else(wrong)?),
                    _ => None,
                };
                if angle.is_some() {
                    args.remove(0);
                }
                MaskImage::Linear { angle: angle.unwrap_or(180.0), stops: parse_stops(&args).ok_or_else(wrong)?, repeating, space }
            }
            "radial-gradient" => {
                let (mut circle, mut size, mut x, mut y) = (false, RadialSize::FarthestCorner, Len::HALF, Len::HALF);
                let first = args.first().copied().unwrap_or("");
                let words: Vec<&str> = first.split_whitespace().collect();
                // the shape and the size come before `at`, in any order
                let shape_end = words.iter().position(|w| *w == "at").unwrap_or(words.len());
                let shape = &words[..shape_end];
                let is_shape_word = |w: &str| matches!(w, "circle" | "ellipse" | "closest-side" | "farthest-side" | "closest-corner" | "farthest-corner") || Len::parse(w).is_some();
                if shape_end < words.len() || (!shape.is_empty() && shape.iter().all(|w| is_shape_word(w))) {
                    let mut lengths = Vec::new();
                    let mut ellipse = false;
                    for w in shape {
                        match *w {
                            "circle" => circle = true,
                            "ellipse" => ellipse = true,
                            "closest-side" => size = RadialSize::ClosestSide,
                            "farthest-side" => size = RadialSize::FarthestSide,
                            "closest-corner" => size = RadialSize::ClosestCorner,
                            "farthest-corner" => size = RadialSize::FarthestCorner,
                            w => lengths.push(Len::parse(w).ok_or_else(wrong)?),
                        }
                    }
                    match lengths[..] {
                        [] => {}
                        // one length is a circle, two are an ellipse (CSS: a circle takes no percentage)
                        [r] if !ellipse && r.percent == 0.0 => (circle, size) = (true, RadialSize::Length(r, r)),
                        [rx, ry] if !circle => size = RadialSize::Length(rx, ry),
                        _ => return Err(wrong()),
                    }
                    if shape_end < words.len() {
                        (x, y) = place(&words[shape_end + 1..]).ok_or_else(wrong)?;
                    }
                    args.remove(0);
                }
                MaskImage::Radial { circle, size, x, y, stops: parse_stops(&args).ok_or_else(wrong)?, repeating, space }
            }
            "conic-gradient" => {
                let (mut from, mut x, mut y) = (0.0, Len::HALF, Len::HALF);
                let first = args.first().copied().unwrap_or("");
                let words: Vec<&str> = first.split_whitespace().collect();
                if words.first().is_some_and(|w| matches!(*w, "from" | "at")) {
                    let mut rest = &words[..];
                    if rest[0] == "from" {
                        from = rest.get(1).and_then(|a| crate::style::parse_angle(a)).ok_or_else(wrong)?;
                        rest = &rest[2..];
                    }
                    match rest {
                        [] => {}
                        ["at", place_words @ ..] => (x, y) = place(place_words).ok_or_else(wrong)?,
                        _ => return Err(wrong()),
                    }
                    args.remove(0);
                }
                // stop places as angles become parts of the turn
                let turned: Vec<String> = args.iter().map(|a| angle_stop(a)).collect();
                let turned: Vec<&str> = turned.iter().map(String::as_str).collect();
                MaskImage::Conic { from, x, y, stops: parse_stops(&turned).ok_or_else(wrong)?, repeating, space }
            }
            _ => return Err(bad()),
        }))
    }

    /// The stops with a place each, from 0 to 1 along a gradient line that
    /// is `length` px long: missing places are spread evenly, and no stop
    /// is before the one in front of it.
    /// The image of `image-set()` for a screen with `scale` device pixels
    /// per px, and its resolution: the one with the smallest resolution
    /// that is at least `scale`, else the largest. Another image is itself,
    /// at 1.
    pub fn pick(&self, scale: f32) -> (&MaskImage, f32) {
        let MaskImage::Set(set) = self else { return (self, 1.0) };
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let enough = set.iter().filter(|(_, r)| *r >= scale - 1e-3).min_by(|a, b| a.1.total_cmp(&b.1));
        let best = enough.or_else(|| set.iter().max_by(|a, b| a.1.total_cmp(&b.1)));
        best.map_or((self, 1.0), |(i, r)| (i, *r))
    }

    /// True for an image with no size of its own (a gradient, or a mix of
    /// gradients): it fills what it is drawn in.
    pub fn is_sizeless(&self) -> bool {
        match self {
            MaskImage::Url(_) => false,
            MaskImage::Set(set) => set.iter().all(|(i, _)| i.is_sizeless()),
            MaskImage::CrossFade(parts) => parts.iter().all(|(i, _)| i.is_sizeless()),
            _ => true,
        }
    }

    /// [`MaskImage::resolved_stops`], with more stops between them when the
    /// gradient mixes in another color space than sRGB (the renderers mix
    /// in sRGB), up to `rf_render`'s 20 stops.
    pub fn stops_in(stops: &[Stop], length: f32, space: Interp) -> Vec<(f32, u32)> {
        let plain = MaskImage::resolved_stops(stops, length);
        if space == Interp::default() || plain.len() < 2 {
            return plain;
        }
        const MOST: usize = 20;
        // (a gradient with 20 stops or more gets none between: it has no room)
        let between = MOST.saturating_sub(plain.len()) / (plain.len() - 1);
        let mut out = Vec::with_capacity(MOST);
        for pair in plain.windows(2) {
            let ((a, ca), (b, cb)) = (pair[0], pair[1]);
            out.push((a, ca));
            if b > a {
                for k in 1..=between {
                    let t = k as f32 / (between + 1) as f32;
                    out.push((a + (b - a) * t, space.mix(ca, cb, t)));
                }
            }
        }
        out.push(*plain.last().expect("two stops or more"));
        out
    }

    pub fn resolved_stops(stops: &[Stop], length: f32) -> Vec<(f32, u32)> {
        let n = stops.len();
        let mut at: Vec<Option<f32>> = stops.iter().map(|s| s.at.map(|l| if length > 0.0 { l.resolve(length) / length } else { 0.0 })).collect();
        if n == 0 {
            return Vec::new();
        }
        at[0] = at[0].or(Some(0.0));
        at[n - 1] = at[n - 1].or(Some(1.0));
        let mut most = f32::MIN;
        let mut i = 0;
        while i < n {
            match at[i] {
                Some(v) => {
                    most = most.max(v);
                    at[i] = Some(most);
                    i += 1;
                }
                None => {
                    // a run without places: evenly between its neighbours
                    let end = (i..n).find(|&k| at[k].is_some()).expect("the last stop has a place");
                    let (from, to) = (most, at[end].expect("found above").max(most));
                    let count = (end + 1 - i) as f32;
                    for (step, slot) in at[i..end].iter_mut().enumerate() {
                        *slot = Some(from + (to - from) * (step + 1) as f32 / count);
                    }
                    i = end;
                }
            }
        }
        stops.iter().zip(at).map(|(s, at)| (at.expect("all set").clamp(0.0, 1.0), s.color)).collect()
    }
}

/// A stop of a conic gradient with its place as an angle (`red 90deg`)
/// written as a percentage of the turn (`red 25%`).
fn angle_stop(stop: &str) -> String {
    let parts: Vec<&str> = split_top(stop, ' ').into_iter().filter(|t| !t.is_empty()).collect();
    let turn = |at: &str| if at.ends_with('%') { Some(at.to_string()) } else { crate::style::parse_angle(at).map(|deg| format!("{}%", deg / 3.6)) };
    match parts[..] {
        [color, at] => turn(at).map_or_else(|| stop.to_string(), |a| format!("{color} {a}")),
        [color, a, b] => match (turn(a), turn(b)) {
            (Some(a), Some(b)) => format!("{color} {a} {b}"),
            _ => stop.to_string(),
        },
        _ => stop.to_string(),
    }
}

/// The size of a radial gradient: where its last stop is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RadialSize {
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    FarthestCorner,
    /// The radii across and down (a circle has both the same). A percentage
    /// is of the box's width for the first and of its height for the second.
    Length(Len, Len),
}

impl RadialSize {
    /// The radii of the gradient's ending shape, for a centre at `(cx, cy)`
    /// in a box of `w x h`.
    pub fn radii(self, circle: bool, cx: f32, cy: f32, w: f32, h: f32) -> (f32, f32) {
        let (near_x, near_y) = (cx.abs().min((w - cx).abs()), cy.abs().min((h - cy).abs()));
        let (far_x, far_y) = (cx.abs().max((w - cx).abs()), cy.abs().max((h - cy).abs()));
        let corner = |sx: f32, sy: f32| {
            if circle {
                (sx.hypot(sy), sx.hypot(sy))
            } else {
                // the ellipse of the side's proportions that goes through the corner
                (sx * std::f32::consts::SQRT_2, sy * std::f32::consts::SQRT_2)
            }
        };
        match self {
            RadialSize::ClosestSide if circle => (near_x.min(near_y), near_x.min(near_y)),
            RadialSize::ClosestSide => (near_x, near_y),
            RadialSize::FarthestSide if circle => (far_x.max(far_y), far_x.max(far_y)),
            RadialSize::FarthestSide => (far_x, far_y),
            RadialSize::ClosestCorner => corner(near_x, near_y),
            RadialSize::FarthestCorner => corner(far_x, far_y),
            RadialSize::Length(rx, ry) => (rx.resolve(w), ry.resolve(h)),
        }
    }
}

/// `at` of a gradient: one or two words (`top`, `30% 20%`, `right bottom`),
/// as `background-position` reads them. `None` for anything else.
fn place(words: &[&str]) -> Option<(Len, Len)> {
    let vertical = |w: &str| matches!(w, "top" | "bottom");
    let horizontal = |w: &str| matches!(w, "left" | "right");
    match *words {
        [w] if vertical(w) => Some((Len::HALF, position(w)?)),
        [w] => Some((position(w)?, Len::HALF)),
        [a, b] if vertical(a) || horizontal(b) => Some((position(b)?, position(a)?)),
        [a, b] => Some((position(a)?, position(b)?)),
        _ => None,
    }
}

/// A place on one axis: `left`, `top`, `center`, `right`, `bottom` or a length.
fn position(s: &str) -> Option<Len> {
    match s {
        "left" | "top" => Some(Len::ZERO),
        "center" => Some(Len::HALF),
        "right" | "bottom" => Some(Len::percent(100.0)),
        _ => Len::parse(s),
    }
}

// ---- clip-path ----------------------------------------------------------------

pub use crate::clip_path::{BasicShape, ClipBoxes, ClipPart, ClipPath, ClipShape, RefBox, ShapeLen, ShapeRadius};

// ---- the glass material ---------------------------------------------------------

/// The glass material of a node (`material: liquid-glass` and the
/// `glass-` properties). These are properties of renderfi: the web has no
/// standard for them. The renderer computes the glass from the node's
/// rounded box: its curved rim bends what is behind the box like a lens,
/// it blurs (`backdrop-filter`) and tints it, and a light shines on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassStyle {
    /// `material: liquid-glass`. False: the node only holds values of
    /// `glass-` properties (or is a group, see `merge`).
    pub on: bool,
    /// `glass-refraction`: how much the rim bends what is behind it, as a
    /// part of what real glass does (0 to 1).
    pub refraction: f32,
    /// `glass-edge`: the width of the curved rim that bends, in px.
    /// `None` is `auto`: derived from the thickness.
    pub edge: Option<f32>,
    /// `glass-profile`: the shape of the rim in a cut through the glass.
    pub profile: GlassProfile,
    /// `glass-thickness`: how high the glass is, in px. `None` is `auto`:
    /// derived from the size of the box.
    pub thickness: Option<f32>,
    /// `glass-depth`: the factor of the blur and the shadow. `None` is
    /// `auto`: derived from the thickness.
    pub depth: Option<f32>,
    /// `glass-shadow: auto`: the alpha of the node's box-shadow follows
    /// what is behind the glass (stronger over text, weaker over a plain
    /// light page). `none`: the shadow as written.
    pub shadow: bool,
    /// `glass-dispersion`: how far red and blue part at the rim (0 to 1).
    pub dispersion: f32,
    /// `glass-highlight`: the strength of the lights on the glass.
    pub highlight: f32,
    /// `glass-light-angle`: where the light comes from, in degrees (0 from
    /// the top, 90 from the right).
    pub light: f32,
    /// `glass-light-elevation`: how high the light is over the glass, in
    /// degrees (0 along the surface, 90 straight above).
    pub elevation: f32,
    /// `glass-tint`: straight alpha 0xAARRGGBB, the alpha is the
    /// strength. `None` is `auto`: light for a node with dark text, dark
    /// for a node with light text.
    pub tint: Option<u32>,
    /// `glass-adapt`: how much stronger the tint gets where the backdrop
    /// is far from it (dark behind a light tint).
    pub adapt: f32,
    /// `glass-shade`: how dark the rim gets on the side away from the
    /// light (the thickness of the glass).
    pub shade: f32,
    /// `glass-glow`: how strong the glow from inside is (a touch), 0 for
    /// none. renderfi puts its center where the press was and lets it grow.
    pub glow: f32,
    /// `glass-presence`: how much of the glass there is, 0 (none) to 1.
    pub presence: f32,
    /// `glass-spill`: how much the colour next to the glass spills onto
    /// its rim and its shadow (0 to 1). `None` is `auto`: some for a
    /// large glass (a sidebar), none for a small one.
    pub spill: Option<f32>,
    /// `glass-merge` on a container: its children with the material are
    /// drawn as one glass, and shapes closer than this (px) flow
    /// together. `None`: the node is no group.
    pub merge: Option<f32>,
}

/// An angle as CSS writes it (`45deg`, `0.25turn`, `calc(90deg / 2)`), in
/// degrees.
pub fn parse_angle(text: &str) -> Option<f32> {
    crate::style::parse_angle(text.trim())
}

/// The shape of the rim of a glass (`glass-profile`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlassProfile {
    /// `squircle`: fast up at the edge, flat early.
    #[default]
    Squircle,
    /// `circle`: a quarter circle.
    Circle,
    /// `concave`: a bowl, high on the edge.
    Concave,
    /// `lip`: a squircle that turns into a bowl.
    Lip,
}

impl Default for GlassStyle {
    fn default() -> GlassStyle {
        GlassStyle {
            on: false,
            refraction: 1.0,
            edge: None,
            profile: GlassProfile::Squircle,
            thickness: None,
            depth: None,
            shadow: true,
            dispersion: 0.15,
            highlight: 0.6,
            light: -45.0,
            elevation: 45.0,
            tint: None,
            adapt: 0.5,
            shade: 0.25,
            glow: 0.0,
            presence: 1.0,
            spill: None,
            merge: None,
        }
    }
}

impl GlassStyle {
    /// The tint for a node whose text has the color `text` (straight
    /// alpha 0xAARRGGBB): `glass-tint`, or for `auto` a light tint under
    /// dark text and a dark tint under light text.
    pub fn tint_for(&self, text: u32) -> u32 {
        self.tint.unwrap_or_else(|| {
            let ch = |shift: u32| ((text >> shift) & 0xFF) as f32 / 255.0;
            let luminance = 0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0);
            if luminance < 0.5 { 0x24FF_FFFF } else { 0x3310_1114 }
        })
    }

    /// Set the property `name` from its text. An empty text is the default.
    pub fn set(&mut self, name: &str, text: &str) -> Result<(), String> {
        let text = text.trim();
        let d = GlassStyle::default();
        let number = |what: &str| crate::style::parse_number(text).filter(|v| v.is_finite() && *v >= 0.0).ok_or_else(|| format!("{name}: '{text}' is not {what}"));
        let unset = text.is_empty();
        match name {
            "glass-refraction" => self.refraction = if unset { d.refraction } else { number("a number from 0 to 1")?.min(1.0) },
            "glass-dispersion" => self.dispersion = if unset { d.dispersion } else { number("a number from 0 to 1")?.min(1.0) },
            "glass-highlight" => self.highlight = if unset { d.highlight } else { number("a number (0 or more)")?.min(4.0) },
            "glass-adapt" => self.adapt = if unset { d.adapt } else { number("a number (0 or more)")?.min(4.0) },
            "glass-shade" => self.shade = if unset { d.shade } else { number("a number from 0 to 1")?.min(1.0) },
            "glass-glow" => self.glow = if unset { d.glow } else { number("a number (0 or more)")?.min(4.0) },
            "glass-presence" => self.presence = if unset { d.presence } else { number("a number from 0 to 1")?.min(1.0) },
            "glass-edge" => {
                self.edge = if unset || text.eq_ignore_ascii_case("auto") {
                    None
                } else {
                    Some(crate::style::px_percent(text).filter(|(px, percent)| *percent == 0.0 && *px >= 0.0).map(|(px, _)| px).ok_or_else(|| format!("glass-edge: '{text}' is not auto or a length"))?)
                }
            }
            "glass-shadow" => {
                self.shadow = match text.to_ascii_lowercase().as_str() {
                    "" | "auto" => true,
                    "none" => false,
                    _ => return Err(format!("glass-shadow: '{text}' is not auto or none")),
                }
            }
            "glass-spill" => self.spill = if unset || text.eq_ignore_ascii_case("auto") { None } else { Some(number("auto or a number from 0 to 1")?.min(1.0)) },
            "glass-depth" => self.depth = if unset || text.eq_ignore_ascii_case("auto") { None } else { Some(number("auto or a number (0 or more)")?.min(4.0)) },
            "glass-light-angle" => self.light = if unset { d.light } else { crate::style::parse_angle(text).ok_or_else(|| format!("glass-light-angle: '{text}' is not an angle"))? },
            "glass-light-elevation" => {
                self.elevation = if unset { d.elevation } else { crate::style::parse_angle(text).ok_or_else(|| format!("glass-light-elevation: '{text}' is not an angle"))?.clamp(0.0, 90.0) }
            }
            "glass-profile" => {
                self.profile = match text.to_ascii_lowercase().as_str() {
                    "" | "squircle" => GlassProfile::Squircle,
                    "circle" => GlassProfile::Circle,
                    "concave" => GlassProfile::Concave,
                    "lip" => GlassProfile::Lip,
                    _ => return Err(format!("glass-profile: '{text}' is not squircle, circle, concave or lip")),
                }
            }
            "glass-thickness" => {
                self.thickness = if unset || text.eq_ignore_ascii_case("auto") {
                    None
                } else {
                    Some(crate::style::px_percent(text).filter(|(px, percent)| *percent == 0.0 && *px >= 0.0).map(|(px, _)| px).ok_or_else(|| format!("glass-thickness: '{text}' is not auto or a length"))?)
                }
            }
            "glass-tint" => {
                self.tint = if unset || text.eq_ignore_ascii_case("auto") {
                    None
                } else if text.eq_ignore_ascii_case("none") {
                    Some(0)
                } else {
                    Some(crate::value::parse_color_or_current(text).ok_or_else(|| format!("glass-tint: '{text}' is not auto, none or a color"))?)
                }
            }
            "glass-merge" => {
                self.merge = if unset || text.eq_ignore_ascii_case("none") {
                    None
                } else {
                    Some(crate::style::px_percent(text).filter(|(px, percent)| *percent == 0.0 && *px >= 0.0).map(|(px, _)| px).ok_or_else(|| format!("glass-merge: '{text}' is not none or a length"))?)
                }
            }
            _ => {}
        }
        Ok(())
    }
}

// ---- the effects of one node ---------------------------------------------------

/// The effects of one node. See the module text.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct NodeEffects {
    pub filter: FilterList,
    pub backdrop: FilterList,
    pub blend: Blend,
    /// The mask layers (`mask-image` and the other `mask-` properties).
    /// The first layer is on top. Empty: no mask.
    pub masks: Vec<MaskLayer>,
    /// `mask-border`: a border image that masks the node.
    pub mask_border: Option<Box<crate::border_image::BorderImage>>,
    pub clip_path: Option<ClipPath>,
    /// `will-change: transform`, `opacity` or `filter`: keep the node's
    /// picture as a layer, so these can change without drawing it again.
    pub will_change: bool,
    /// `will-change` names a property that makes the node the containing
    /// block of the absolute and fixed boxes below it (`transform`,
    /// `translate`, `rotate`, `scale`, `perspective`, `transform-style`,
    /// `filter`, `backdrop-filter`, `contain`), as that property would.
    pub will_change_block: bool,
    /// `isolation: isolate`: the node is a stacking context and a group
    /// for the `mix-blend-mode` of what is inside.
    pub isolate: bool,
    /// `material: liquid-glass` and the `glass-` properties.
    pub glass: Option<Box<GlassStyle>>,
}

/// `mask-composite`: how a mask layer is put together with the layers
/// below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Composite {
    /// The layer over the ones below (source-over).
    #[default]
    Add,
    /// The layer where the ones below are not (source-out).
    Subtract,
    /// The layer only where the ones below are (source-in).
    Intersect,
    /// Where one of the two is, but not both (xor).
    Exclude,
}

impl Composite {
    /// `add`, `subtract`, `intersect`, `exclude`, or the words of
    /// `-webkit-mask-composite`: `source-over`, `source-out`, `source-in`, `xor`.
    pub fn parse(s: &str) -> Option<Composite> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "add" | "source-over" => Composite::Add,
            "subtract" | "source-out" => Composite::Subtract,
            "intersect" | "source-in" => Composite::Intersect,
            "exclude" | "xor" => Composite::Exclude,
            _ => return None,
        })
    }
}

/// `mask-mode`: what of the mask image counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum MaskMode {
    /// `match-source`: the alpha, for a picture and a gradient.
    #[default]
    MatchSource,
    Alpha,
    /// The luminance of the colours, times their alpha.
    Luminance,
}

impl MaskMode {
    pub fn parse(s: &str) -> Option<MaskMode> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "match-source" => MaskMode::MatchSource,
            "alpha" => MaskMode::Alpha,
            "luminance" => MaskMode::Luminance,
            _ => return None,
        })
    }
}

/// One mask layer: the image with its size, place, repeat, `mask-origin`
/// and `mask-clip` (as a background layer has them), and how it is put
/// together with the layers below.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskLayer {
    /// `clip` is `mask-clip`, `origin` is `mask-origin` (both the border
    /// box by default).
    pub layer: crate::deco::BgLayer,
    /// `mask-clip: no-clip`: the layer is not cut to a box.
    pub no_clip: bool,
    pub composite: Composite,
    pub mode: MaskMode,
}

/// The box of a `mask-clip` or `mask-origin` word. `fill-box` is the
/// content box, `stroke-box` and `view-box` are the border box (as for a
/// box that is not SVG). `None`: not such a word.
pub fn mask_box(s: &str) -> Option<crate::deco::BgBox> {
    use crate::deco::BgBox;
    Some(match s.trim().to_ascii_lowercase().as_str() {
        // (`border`, `padding` and `content`: the old words of `-webkit-mask-clip`)
        "border-box" | "stroke-box" | "view-box" | "border" => BgBox::Border,
        "padding-box" | "padding" => BgBox::Padding,
        "content-box" | "fill-box" | "content" => BgBox::Content,
        _ => return None,
    })
}

/// The mask layers from the `mask-` properties, each a comma list (an
/// empty text: the default). The images say how many layers there are; a
/// shorter list starts again from its first value, as in CSS.
#[allow(clippy::too_many_arguments)]
pub fn parse_masks(image: &str, size: &str, position: &str, repeat: &str, clip: &str, origin: &str, composite: &str, mode: &str) -> Result<Vec<MaskLayer>, String> {
    let layers = crate::deco::parse_layers_as("mask", image, size, position, repeat)?;
    if layers.is_empty() {
        return Ok(Vec::new());
    }
    let list = |s: &str| -> Vec<String> { if s.trim().is_empty() { Vec::new() } else { split_top(s.trim(), ',').into_iter().map(str::to_string).collect() } };
    let (clips, origins, composites, modes) = (list(clip), list(origin), list(composite), list(mode));
    let pick = |l: &[String], i: usize| -> Option<String> { (!l.is_empty()).then(|| l[i % l.len()].clone()) };
    let mut out = Vec::with_capacity(layers.len());
    for (i, mut layer) in layers.into_iter().enumerate() {
        layer.origin = crate::deco::BgBox::Border;
        let mut no_clip = false;
        if let Some(c) = pick(&clips, i) {
            if c.trim().eq_ignore_ascii_case("no-clip") {
                no_clip = true;
            } else {
                layer.clip = mask_box(&c).ok_or_else(|| format!("mask-clip: '{c}' is not border-box, padding-box, content-box, fill-box, stroke-box, view-box or no-clip"))?;
            }
        }
        if let Some(o) = pick(&origins, i) {
            layer.origin = mask_box(&o).ok_or_else(|| format!("mask-origin: '{o}' is not border-box, padding-box, content-box, fill-box, stroke-box or view-box"))?;
        }
        let composite = match pick(&composites, i) {
            Some(c) => Composite::parse(&c).ok_or_else(|| format!("mask-composite: '{c}' is not add, subtract, intersect or exclude"))?,
            None => Composite::Add,
        };
        let mode = match pick(&modes, i) {
            Some(m) => MaskMode::parse(&m).ok_or_else(|| format!("mask-mode: '{m}' is not alpha, luminance or match-source"))?,
            None => MaskMode::MatchSource,
        };
        out.push(MaskLayer { layer, no_clip, composite, mode });
    }
    Ok(out)
}

/// Between two `mask-size` or `background-size` values: sizes of the same
/// kind blend, others switch at the middle.
pub fn mix_size(a: crate::deco::BgSize, b: crate::deco::BgSize, t: f32) -> crate::deco::BgSize {
    use crate::deco::BgSize;
    match (a, b) {
        (BgSize::Size(Some(a), Some(b)), BgSize::Size(Some(c), Some(d))) => BgSize::Size(Some(a.mix(c, t)), Some(b.mix(d, t))),
        (a, b) => {
            if t < 0.5 {
                a
            } else {
                b
            }
        }
    }
}

impl NodeEffects {
    pub fn is_none(&self) -> bool {
        *self == NodeEffects::default()
    }

    /// Is `will-change` all there is (or nothing)? It is a hint: it
    /// changes nothing that is drawn (not a group, not a flat 3D space).
    pub fn only_hint(&self) -> bool {
        *self == NodeEffects { will_change: self.will_change, will_change_block: self.will_change_block, ..Default::default() }
    }

    /// The node has the glass material (`material: liquid-glass`). Always
    /// `None` without the `liquid-glass` feature.
    pub fn glass_on(&self) -> Option<&GlassStyle> {
        if !cfg!(feature = "liquid-glass") {
            return None;
        }
        self.glass.as_deref().filter(|g| g.on)
    }

    /// The reach of a glass group (`glass-merge` on a container). Always
    /// `None` without the `liquid-glass` feature.
    pub fn glass_merge(&self) -> Option<f32> {
        if !cfg!(feature = "liquid-glass") {
            return None;
        }
        self.glass.as_deref().and_then(|g| g.merge)
    }

    /// The glass values, made the defaults when the node has none (for an
    /// animation that brings one).
    pub fn glass_mut(&mut self) -> &mut GlassStyle {
        self.glass.get_or_insert_default()
    }

    /// `will-change`: `auto`, or a comma list. True when it names
    /// `transform`, `opacity` or `filter`.
    pub fn parse_will_change(s: &str) -> bool {
        s.split(',').any(|w| matches!(w.trim(), "transform" | "opacity" | "filter"))
    }

    /// `will-change`: does it name a property that makes a containing
    /// block for the absolute and fixed boxes below?
    pub fn will_change_makes_block(s: &str) -> bool {
        s.split(',').any(|w| matches!(w.trim(), "transform" | "translate" | "rotate" | "scale" | "perspective" | "transform-style" | "filter" | "backdrop-filter" | "contain"))
    }
}
