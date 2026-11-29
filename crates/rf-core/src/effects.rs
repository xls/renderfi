//! The CSS effects of a node: `filter`, `backdrop-filter`, `mix-blend-mode`,
//! `mask-image`, `clip-path`, `will-change` and `isolation`. Typed values with their
//! parsers and the rules to blend two values in a transition.
//!
//! Nearly no node has one of them: the computed style keeps them in one box
//! (`PaintStyle::effects`) that is `None` otherwise.

use crate::value::parse_color;

/// A length as px plus a percentage (of what the property says).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Len {
    pub px: f32,
    pub percent: f32,
}

impl Len {
    pub const ZERO: Len = Len { px: 0.0, percent: 0.0 };
    pub const HALF: Len = Len { px: 0.0, percent: 50.0 };

    pub fn px(px: f32) -> Len {
        Len { px, percent: 0.0 }
    }

    /// `12px`, `12`, `50%` or a calc() of the two.
    pub fn parse(s: &str) -> Option<Len> {
        let (px, percent) = crate::style::px_percent(s.trim())?;
        Some(Len { px, percent })
    }

    /// The length in px, with percentages of `base`.
    pub fn resolve(self, base: f32) -> f32 {
        self.px + self.percent * base / 100.0
    }

    pub fn mix(self, to: Len, t: f32) -> Len {
        Len { px: lerp(self.px, to.px, t), percent: lerp(self.percent, to.percent, t) }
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

/// One function of a `filter` or `backdrop-filter` list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilterFn {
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
    /// `drop-shadow(2px 4px 6px #0008)`. The error says what is wrong.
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
                    Some(p) => p.trim().parse::<f32>().map(|v| v / 100.0),
                    None => args.parse::<f32>(),
                };
                v.ok().filter(|v| v.is_finite() && *v >= 0.0).map(|v| v.min(most)).ok_or_else(bad)
            };
            let px = |t: &str| t.strip_suffix("px").unwrap_or(t).trim().parse::<f32>().ok().filter(|v| v.is_finite());
            list.push(match name {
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
                            None => color = Some(parse_color(t).ok_or_else(bad)?),
                        }
                    }
                    if !(2..=3).contains(&nums.len()) {
                        return Err(bad());
                    }
                    FilterFn::DropShadow { dx: nums[0], dy: nums[1], blur: nums.get(2).copied().unwrap_or(0.0).clamp(0.0, MAX_BLUR), color: color.unwrap_or(0xFF00_0000) }
                }
                _ => return Err(format!("{property}: '{name}' is not one of blur, brightness, contrast, grayscale, sepia, saturate, hue-rotate, invert, opacity, drop-shadow")),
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
}

impl Blend {
    pub const NAMES: [&'static str; 12] =
        ["normal", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn", "hard-light", "soft-light", "difference", "exclusion"];
    const ALL: [Blend; 12] = [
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
    Linear { angle: f32, stops: Vec<Stop>, repeating: bool },
    /// `radial-gradient([circle|ellipse] [at x y], stops)`: from the centre
    /// to the farthest corner. `repeating`: `repeating-radial-gradient`.
    Radial { circle: bool, x: Len, y: Len, stops: Vec<Stop>, repeating: bool },
    /// `conic-gradient([from angle] [at x y], stops)`: round the centre,
    /// clockwise from `from` degrees (0: up). Stop places are a percentage
    /// of the turn (`90deg` is `25%`). `repeating`:
    /// `repeating-conic-gradient`.
    Conic { from: f32, x: Len, y: Len, stops: Vec<Stop>, repeating: bool },
    /// `url(name)`: an image of the app (the same names as `image src`).
    Url(String),
}

fn parse_stops(args: &[&str]) -> Option<Vec<Stop>> {
    let mut stops = Vec::new();
    for a in args {
        let parts: Vec<&str> = split_top(a, ' ').into_iter().filter(|t| !t.is_empty()).collect();
        let stop = match parts[..] {
            [color] => Stop { color: parse_color(color)?, at: None },
            [color, at] => Stop { color: parse_color(color)?, at: Some(Len::parse(at)?) },
            // two places: the color from one to the other
            [color, from, to] => {
                let color = parse_color(color)?;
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
        let bad = || format!("{property}: '{s}' is not none, linear-gradient(...), radial-gradient(...), conic-gradient(...) or url(...)");
        let (name, args) = s.strip_suffix(')').and_then(|t| t.split_once('(')).ok_or_else(bad)?;
        let wrong = || format!("{property}: wrong arguments in '{s}'");
        let mut args = split_top(args, ',');
        let name = name.trim().to_ascii_lowercase();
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
                MaskImage::Linear { angle: angle.unwrap_or(180.0), stops: parse_stops(&args).ok_or_else(wrong)?, repeating }
            }
            "radial-gradient" => {
                let (mut circle, mut x, mut y) = (false, Len::HALF, Len::HALF);
                let first = args.first().copied().unwrap_or("");
                let words: Vec<&str> = first.split_whitespace().collect();
                if words.first().is_some_and(|w| matches!(*w, "circle" | "ellipse" | "at")) {
                    let mut rest = &words[..];
                    if rest[0] != "at" {
                        circle = rest[0] == "circle";
                        rest = &rest[1..];
                    }
                    match rest {
                        [] => {}
                        ["at", px, py] => (x, y) = (position(px).ok_or_else(wrong)?, position(py).ok_or_else(wrong)?),
                        ["at", "center"] => {}
                        _ => return Err(wrong()),
                    }
                    args.remove(0);
                }
                MaskImage::Radial { circle, x, y, stops: parse_stops(&args).ok_or_else(wrong)?, repeating }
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
                        [] | ["at", "center"] => {}
                        ["at", px, py] => (x, y) = (position(px).ok_or_else(wrong)?, position(py).ok_or_else(wrong)?),
                        _ => return Err(wrong()),
                    }
                    args.remove(0);
                }
                // stop places as angles become parts of the turn
                let turned: Vec<String> = args.iter().map(|a| angle_stop(a)).collect();
                let turned: Vec<&str> = turned.iter().map(String::as_str).collect();
                MaskImage::Conic { from, x, y, stops: parse_stops(&turned).ok_or_else(wrong)?, repeating }
            }
            _ => return Err(bad()),
        }))
    }

    /// The stops with a place each, from 0 to 1 along a gradient line that
    /// is `length` px long: missing places are spread evenly, and no stop
    /// is before the one in front of it.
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

/// A place on one axis: `left`, `top`, `center`, `right`, `bottom` or a length.
fn position(s: &str) -> Option<Len> {
    match s {
        "left" | "top" => Some(Len::ZERO),
        "center" => Some(Len::HALF),
        "right" | "bottom" => Some(Len { px: 0.0, percent: 100.0 }),
        _ => Len::parse(s),
    }
}

// ---- clip-path ----------------------------------------------------------------

/// `clip-path`: only what is inside the shape is drawn and can be hit.
/// Lengths are relative to the border box.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipPath {
    /// `inset(top right bottom left round radius)`.
    Inset { top: Len, right: Len, bottom: Len, left: Len, radius: f32 },
    /// `circle(radius at x y)`. No radius: `closest-side`.
    Circle { radius: Option<Len>, x: Len, y: Len },
    /// `ellipse(rx ry at x y)`. No radii: `closest-side`.
    Ellipse { radii: Option<(Len, Len)>, x: Len, y: Len },
    /// `polygon(x y, x y, ...)`.
    Polygon(Vec<(Len, Len)>),
}

/// The words before and after `at` in a circle() or ellipse().
fn shape_and_place(args: &str) -> Option<(Vec<&str>, Len, Len)> {
    let words: Vec<&str> = args.split_whitespace().collect();
    let at = words.iter().position(|w| *w == "at").unwrap_or(words.len());
    let (x, y) = match &words[at.min(words.len())..] {
        [] => (Len::HALF, Len::HALF),
        ["at", "center"] => (Len::HALF, Len::HALF),
        ["at", x, y] => (position(x)?, position(y)?),
        _ => return None,
    };
    Some((words[..at].to_vec(), x, y))
}

impl ClipPath {
    /// `none` (Ok(None)), `inset()`, `circle()`, `ellipse()` or `polygon()`.
    pub fn parse(s: &str) -> Result<Option<ClipPath>, String> {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        let bad = || format!("clip-path: '{s}' is not none, inset(...), circle(...), ellipse(...) or polygon(...)");
        let wrong = || format!("clip-path: wrong arguments in '{s}'");
        let (name, args) = s.strip_suffix(')').and_then(|t| t.split_once('(')).ok_or_else(bad)?;
        let args = args.trim();
        Ok(Some(match name.trim() {
            "inset" => {
                let words: Vec<&str> = args.split_whitespace().collect();
                let round = words.iter().position(|w| *w == "round").unwrap_or(words.len());
                let sides: Vec<Len> = words[..round].iter().map(|w| Len::parse(w)).collect::<Option<_>>().ok_or_else(wrong)?;
                // like margin: 1 to 4 values
                let (top, right, bottom, left) = match sides[..] {
                    [a] => (a, a, a, a),
                    [a, b] => (a, b, a, b),
                    [a, b, c] => (a, b, c, b),
                    [a, b, c, d] => (a, b, c, d),
                    _ => return Err(wrong()),
                };
                let radius = match &words[round.min(words.len())..] {
                    [] => 0.0,
                    ["round", r] => r.strip_suffix("px").unwrap_or(r).parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0).ok_or_else(wrong)?,
                    _ => return Err(wrong()),
                };
                ClipPath::Inset { top, right, bottom, left, radius }
            }
            "circle" => {
                let (shape, x, y) = shape_and_place(args).ok_or_else(wrong)?;
                let radius = match shape[..] {
                    [] | ["closest-side"] => None,
                    [r] => Some(Len::parse(r).ok_or_else(wrong)?),
                    _ => return Err(wrong()),
                };
                ClipPath::Circle { radius, x, y }
            }
            "ellipse" => {
                let (shape, x, y) = shape_and_place(args).ok_or_else(wrong)?;
                let radii = match shape[..] {
                    [] => None,
                    [rx, ry] => Some((Len::parse(rx).ok_or_else(wrong)?, Len::parse(ry).ok_or_else(wrong)?)),
                    _ => return Err(wrong()),
                };
                ClipPath::Ellipse { radii, x, y }
            }
            "polygon" => {
                let mut points = Vec::new();
                for p in split_top(args, ',') {
                    let xy: Vec<&str> = p.split_whitespace().collect();
                    match xy[..] {
                        [x, y] => points.push((Len::parse(x).ok_or_else(wrong)?, Len::parse(y).ok_or_else(wrong)?)),
                        _ => return Err(wrong()),
                    }
                }
                if points.len() < 3 {
                    return Err(wrong());
                }
                ClipPath::Polygon(points)
            }
            _ => return Err(bad()),
        }))
    }

    /// The shape between `self` and `to`: shapes of the same kind blend
    /// (polygons with the same number of points). `None`: they do not match.
    pub fn mix(&self, to: &ClipPath, t: f32) -> Option<ClipPath> {
        use ClipPath::*;
        Some(match (self, to) {
            (Inset { top, right, bottom, left, radius }, Inset { top: t2, right: r2, bottom: b2, left: l2, radius: radius2 }) => {
                Inset { top: top.mix(*t2, t), right: right.mix(*r2, t), bottom: bottom.mix(*b2, t), left: left.mix(*l2, t), radius: lerp(*radius, *radius2, t) }
            }
            (Circle { radius: Some(r), x, y }, Circle { radius: Some(r2), x: x2, y: y2 }) => Circle { radius: Some(r.mix(*r2, t)), x: x.mix(*x2, t), y: y.mix(*y2, t) },
            (Circle { radius: None, x, y }, Circle { radius: None, x: x2, y: y2 }) => Circle { radius: None, x: x.mix(*x2, t), y: y.mix(*y2, t) },
            (Ellipse { radii: Some((rx, ry)), x, y }, Ellipse { radii: Some((rx2, ry2)), x: x2, y: y2 }) => {
                Ellipse { radii: Some((rx.mix(*rx2, t), ry.mix(*ry2, t))), x: x.mix(*x2, t), y: y.mix(*y2, t) }
            }
            (Ellipse { radii: None, x, y }, Ellipse { radii: None, x: x2, y: y2 }) => Ellipse { radii: None, x: x.mix(*x2, t), y: y.mix(*y2, t) },
            (Polygon(a), Polygon(b)) if a.len() == b.len() => Polygon(a.iter().zip(b).map(|(p, q)| (p.0.mix(q.0, t), p.1.mix(q.1, t))).collect()),
            _ => return None,
        })
    }

    /// Is the point (x, y) inside the shape of a border box `width x height`
    /// with its top left corner at 0,0?
    pub fn contains(&self, width: f32, height: f32, x: f32, y: f32) -> bool {
        match self.geometry(width, height) {
            ClipShape::Round { rect: [x0, y0, x1, y1], radius } => {
                if !(x >= x0 && y >= y0 && x < x1 && y < y1) {
                    return false;
                }
                let r = radius.min((x1 - x0) / 2.0).min((y1 - y0) / 2.0);
                // the centre of the nearest corner circle
                // max then min, not clamp: rounding can put x0 + r one step above x1 - r
                let (cx, cy) = (x.max(x0 + r).min(x1 - r), y.max(y0 + r).min(y1 - r));
                (x - cx).hypot(y - cy) <= r || r <= 0.0
            }
            ClipShape::Ellipse { cx, cy, rx, ry } => rx > 0.0 && ry > 0.0 && ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0,
            ClipShape::Polygon(points) => {
                // non-zero winding
                let mut winding = 0;
                for (i, a) in points.iter().enumerate() {
                    let b = points[(i + 1) % points.len()];
                    let side = (b.0 - a.0) * (y - a.1) - (x - a.0) * (b.1 - a.1);
                    if a.1 <= y && b.1 > y && side > 0.0 {
                        winding += 1;
                    } else if a.1 > y && b.1 <= y && side < 0.0 {
                        winding -= 1;
                    }
                }
                winding != 0
            }
        }
    }

    /// The shape in px for a border box `width x height` at 0,0.
    pub fn geometry(&self, width: f32, height: f32) -> ClipShape {
        // CSS: a percentage radius of a circle is of this length
        let diagonal = (width * width + height * height).sqrt() / std::f32::consts::SQRT_2;
        match self {
            ClipPath::Inset { top, right, bottom, left, radius } => {
                let (x0, y0) = (left.resolve(width), top.resolve(height));
                let (x1, y1) = ((width - right.resolve(width)).max(x0), (height - bottom.resolve(height)).max(y0));
                ClipShape::Round { rect: [x0, y0, x1, y1], radius: *radius }
            }
            ClipPath::Circle { radius, x, y } => {
                let (cx, cy) = (x.resolve(width), y.resolve(height));
                let closest = cx.abs().min((width - cx).abs()).min(cy.abs()).min((height - cy).abs());
                let r = radius.map_or(closest, |r| r.resolve(diagonal)).max(0.0);
                ClipShape::Round { rect: [cx - r, cy - r, cx + r, cy + r], radius: r }
            }
            ClipPath::Ellipse { radii, x, y } => {
                let (cx, cy) = (x.resolve(width), y.resolve(height));
                let (rx, ry) = match radii {
                    Some((rx, ry)) => (rx.resolve(width), ry.resolve(height)),
                    None => (cx.abs().min((width - cx).abs()), cy.abs().min((height - cy).abs())),
                };
                ClipShape::Ellipse { cx, cy, rx: rx.max(0.0), ry: ry.max(0.0) }
            }
            ClipPath::Polygon(points) => ClipShape::Polygon(points.iter().map(|(x, y)| (x.resolve(width), y.resolve(height))).collect()),
        }
    }
}

/// A `clip-path` in px (see [`ClipPath::geometry`]).
#[derive(Clone, Debug, PartialEq)]
pub enum ClipShape {
    /// A rounded rectangle x0 y0 x1 y1: `inset()` and `circle()`. A renderer
    /// clips to it without a mask.
    Round { rect: [f32; 4], radius: f32 },
    Ellipse { cx: f32, cy: f32, rx: f32, ry: f32 },
    Polygon(Vec<(f32, f32)>),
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
    pub clip_path: Option<ClipPath>,
    /// `will-change: transform`, `opacity` or `filter`: keep the node's
    /// picture as a layer, so these can change without drawing it again.
    pub will_change: bool,
    /// `isolation: isolate`: the node is a stacking context and a group
    /// for the `mix-blend-mode` of what is inside.
    pub isolate: bool,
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

    /// `will-change`: `auto`, or a comma list. True when it names
    /// `transform`, `opacity` or `filter`.
    pub fn parse_will_change(s: &str) -> bool {
        s.split(',').any(|w| matches!(w.trim(), "transform" | "opacity" | "filter"))
    }
}
