//! CSS colors beyond hex and `rgb()`: the named colors, `hsl()`, `hwb()`
//! and `color-mix()` (in sRGB, linear sRGB, Oklab, OkLCh, HSL and HWB).
//! All give straight alpha 0xAARRGGBB.

use crate::value::parse_color;

/// Every CSS named color, sorted by name: (name, 0xRRGGBB).
static NAMED: &[(&str, u32)] = &[
    ("aliceblue", 0xF0F8FF),
    ("antiquewhite", 0xFAEBD7),
    ("aqua", 0x00FFFF),
    ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF),
    ("beige", 0xF5F5DC),
    ("bisque", 0xFFE4C4),
    ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD),
    ("blue", 0x0000FF),
    ("blueviolet", 0x8A2BE2),
    ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887),
    ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00),
    ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50),
    ("cornflowerblue", 0x6495ED),
    ("cornsilk", 0xFFF8DC),
    ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B),
    ("darkcyan", 0x008B8B),
    ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xA9A9A9),
    ("darkkhaki", 0xBDB76B),
    ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F),
    ("darkorange", 0xFF8C00),
    ("darkorchid", 0x9932CC),
    ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A),
    ("darkseagreen", 0x8FBC8F),
    ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F),
    ("darkslategrey", 0x2F4F4F),
    ("darkturquoise", 0x00CED1),
    ("darkviolet", 0x9400D3),
    ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0),
    ("forestgreen", 0x228B22),
    ("fuchsia", 0xFF00FF),
    ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xADFF2F),
    ("grey", 0x808080),
    ("honeydew", 0xF0FFF0),
    ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C),
    ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("lavenderblush", 0xFFF0F5),
    ("lawngreen", 0x7CFC00),
    ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080),
    ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2),
    ("lightgray", 0xD3D3D3),
    ("lightgreen", 0x90EE90),
    ("lightgrey", 0xD3D3D3),
    ("lightpink", 0xFFB6C1),
    ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA),
    ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xB0C4DE),
    ("lightyellow", 0xFFFFE0),
    ("lime", 0x00FF00),
    ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6),
    ("magenta", 0xFF00FF),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA),
    ("mediumblue", 0x0000CD),
    ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371),
    ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A),
    ("mediumturquoise", 0x48D1CC),
    ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA),
    ("mistyrose", 0xFFE4E1),
    ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD),
    ("navy", 0x000080),
    ("oldlace", 0xFDF5E6),
    ("olive", 0x808000),
    ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500),
    ("orangered", 0xFF4500),
    ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA),
    ("palegreen", 0x98FB98),
    ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5),
    ("peachpuff", 0xFFDAB9),
    ("peru", 0xCD853F),
    ("pink", 0xFFC0CB),
    ("plum", 0xDDA0DD),
    ("powderblue", 0xB0E0E6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F),
    ("royalblue", 0x4169E1),
    ("saddlebrown", 0x8B4513),
    ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460),
    ("seagreen", 0x2E8B57),
    ("seashell", 0xFFF5EE),
    ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0),
    ("skyblue", 0x87CEEB),
    ("slateblue", 0x6A5ACD),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xFFFAFA),
    ("springgreen", 0x00FF7F),
    ("steelblue", 0x4682B4),
    ("tan", 0xD2B48C),
    ("teal", 0x008080),
    ("thistle", 0xD8BFD8),
    ("tomato", 0xFF6347),
    ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE),
    ("wheat", 0xF5DEB3),
    ("white", 0xFFFFFF),
    ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00),
    ("yellowgreen", 0x9ACD32),
];

/// The named colors with their 0xRRGGBB values, in the order of the
/// alphabet (`transparent` is not in the list).
pub fn named_colors() -> &'static [(&'static str, u32)] {
    NAMED
}

/// A named color (lowercase name), or `transparent`.
pub(crate) fn named(name: &str) -> Option<u32> {
    if name == "transparent" {
        return Some(0);
    }
    NAMED.binary_search_by(|(n, _)| (*n).cmp(name)).ok().map(|i| 0xFF00_0000 | NAMED[i].1)
}

/// The arguments of `name(...)`: channels separated by spaces or commas,
/// and an alpha after `/` or as a fourth channel. `s` is lowercase.
fn args<'a>(s: &'a str, names: &[&str]) -> Option<(Vec<&'a str>, f32)> {
    let inner = names.iter().find_map(|n| s.strip_prefix(n))?.strip_prefix('(')?.strip_suffix(')')?;
    let (channels, alpha) = match inner.split_once('/') {
        Some((c, a)) => (c, Some(a.trim())),
        None => (inner, None),
    };
    let mut parts: Vec<&str> = channels.split([',', ' ']).map(str::trim).filter(|p| !p.is_empty()).collect();
    let alpha = match (alpha, parts.len()) {
        (Some(a), 3) => a,
        (None, 4) => parts.pop()?,
        (None, 3) => "1",
        _ => return None,
    };
    let a = match alpha.strip_suffix('%') {
        Some(pc) => pc.parse::<f32>().ok()? / 100.0,
        None => alpha.parse::<f32>().ok()?,
    };
    a.is_finite().then(|| (parts, a.clamp(0.0, 1.0)))
}

/// A hue in degrees: `120`, `120deg`, `0.5turn`, `2rad`, `100grad`.
fn hue(s: &str) -> Option<f32> {
    let (n, per) = [("deg", 1.0), ("grad", 0.9), ("rad", 180.0 / std::f32::consts::PI), ("turn", 360.0)]
        .iter()
        .find_map(|(unit, k)| s.strip_suffix(unit).map(|n| (n, *k)))
        .unwrap_or((s, 1.0));
    n.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| (v * per).rem_euclid(360.0))
}

fn percent(s: &str) -> Option<f32> {
    let v = s.strip_suffix('%').unwrap_or(s).parse::<f32>().ok()?;
    v.is_finite().then(|| (v / 100.0).clamp(0.0, 1.0))
}

fn pack(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (c(a) << 24) | (c(r) << 16) | (c(g) << 8) | c(b)
}

/// The pure color of hue `h` (degrees): red, green, blue in 0..1.
fn hue_rgb(h: f32) -> [f32; 3] {
    let f = |n: f32| {
        let k = (n + h / 60.0) % 6.0;
        1.0 - k.min(4.0 - k).clamp(0.0, 1.0)
    };
    [f(5.0), f(3.0), f(1.0)]
}

/// `hsl(120 50% 50%)`, `hsla(120, 50%, 50%, 0.5)`, `hwb(120 10% 20% / 50%)`,
/// `color-mix(in srgb, red 30%, blue)`. `s` is lowercase.
pub(crate) fn function(s: &str) -> Option<u32> {
    if let Some((p, a)) = args(s, &["hsla", "hsl"]) {
        let (h, sat, l) = (hue(p[0])?, percent(p[1])?, percent(p[2])?);
        // from the pure hue towards gray, then to the lightness
        let c = (1.0 - (2.0 * l - 1.0).abs()) * sat;
        let [r, g, b] = hue_rgb(h).map(|v| (v - 0.5) * c + l);
        return Some(pack(r, g, b, a));
    }
    if let Some((p, a)) = args(s, &["hwb"]) {
        let (h, mut w, mut k) = (hue(p[0])?, percent(p[1])?, percent(p[2])?);
        if w + k > 1.0 {
            (w, k) = (w / (w + k), k / (w + k));
        }
        let [r, g, b] = hue_rgb(h).map(|v| v * (1.0 - w - k) + w);
        return Some(pack(r, g, b, a));
    }
    // a number, or a percentage of `full`; `none` is 0
    let part = |s: &str, full: f32| match s.strip_suffix('%') {
        Some(pc) => pc.parse::<f32>().ok().map(|v| v / 100.0 * full),
        None if s == "none" => Some(0.0),
        None => s.parse::<f32>().ok(),
    }
    .filter(|v| v.is_finite());
    if let Some((p, a)) = args(s, &["oklch"]) {
        // lightness (0 to 1, or a percentage), chroma (100% is 0.4), hue
        let (l, c, h) = (part(p[0], 1.0)?.clamp(0.0, 1.0), part(p[1], 0.4)?.max(0.0), if p[2] == "none" { 0.0 } else { hue(p[2])? });
        let [r, g, b] = Space::Oklch.to_srgb([l, c, h]);
        return Some(pack(r, g, b, a));
    }
    if let Some((p, a)) = args(s, &["oklab"]) {
        let (l, ca, cb) = (part(p[0], 1.0)?.clamp(0.0, 1.0), part(p[1], 0.4)?, part(p[2], 0.4)?);
        let [r, g, b] = Space::Oklab.to_srgb([l, ca, cb]);
        return Some(pack(r, g, b, a));
    }
    color_mix(s)
}

/// The color spaces `color-mix()` mixes in.
#[derive(Clone, Copy, PartialEq)]
enum Space {
    Srgb,
    SrgbLinear,
    Oklab,
    Oklch,
    Hsl,
    Hwb,
}

/// How a hue goes from one color to the other (CSS Color 4).
#[derive(Clone, Copy)]
enum HueWay {
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

impl Space {
    /// The place of the hue among the channels, for the spaces with one.
    fn hue(self) -> Option<usize> {
        match self {
            Space::Oklch => Some(2),
            Space::Hsl | Space::Hwb => Some(0),
            _ => None,
        }
    }

    /// sRGB channels (0 to 1) in this space. A hue that means nothing
    /// (a gray) is NaN: the other color's hue is used.
    fn of_srgb(self, [r, g, b]: [f32; 3]) -> [f32; 3] {
        let lin = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        let oklab = || {
            let (r, g, b) = (lin(r), lin(g), lin(b));
            let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
            let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
            let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
            [
                0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
                1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
                0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
            ]
        };
        // the hue of hsl and hwb, in degrees
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        let hue = if d <= 1e-6 {
            f32::NAN
        } else if max == r {
            60.0 * ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        match self {
            Space::Srgb => [r, g, b],
            Space::SrgbLinear => [lin(r), lin(g), lin(b)],
            Space::Oklab => oklab(),
            Space::Oklch => {
                let [l, a, b] = oklab();
                let c = (a * a + b * b).sqrt();
                [l, c, if c < 2e-4 { f32::NAN } else { b.atan2(a).to_degrees().rem_euclid(360.0) }]
            }
            Space::Hsl => {
                let l = (max + min) / 2.0;
                let sat = if l <= 0.0 || l >= 1.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
                [hue, sat, l]
            }
            Space::Hwb => [if min + (1.0 - max) >= 1.0 - 1e-6 { f32::NAN } else { hue }, min, 1.0 - max],
        }
    }

    /// Back to sRGB channels (not clamped yet).
    fn to_srgb(self, c: [f32; 3]) -> [f32; 3] {
        let gamma = |v: f32| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.max(0.0).powf(1.0 / 2.4) - 0.055 };
        let from_oklab = |[l, a, b]: [f32; 3]| {
            let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
            let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
            let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
            [
                gamma(4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_),
                gamma(-1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_38 * s_),
                gamma(-0.004_196_086_3 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_),
            ]
        };
        let hue = |h: f32| if h.is_nan() { 0.0 } else { h };
        match self {
            Space::Srgb => c,
            Space::SrgbLinear => c.map(gamma),
            Space::Oklab => from_oklab(c),
            Space::Oklch => {
                let h = hue(c[2]).to_radians();
                from_oklab([c[0], c[1] * h.cos(), c[1] * h.sin()])
            }
            Space::Hsl => {
                let (sat, l) = (c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0));
                let k = (1.0 - (2.0 * l - 1.0).abs()) * sat;
                hue_rgb(hue(c[0])).map(|v| (v - 0.5) * k + l)
            }
            Space::Hwb => {
                let (mut w, mut k) = (c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0));
                if w + k > 1.0 {
                    (w, k) = (w / (w + k), k / (w + k));
                }
                hue_rgb(hue(c[0])).map(|v| v * (1.0 - w - k) + w)
            }
        }
    }
}

/// The start of `color-mix()`: `in <space> [<way> hue]`.
fn mix_method(s: &str) -> Option<(Space, HueWay)> {
    let words: Vec<&str> = s.strip_prefix("in ")?.split_ascii_whitespace().collect();
    let space = match *words.first()? {
        "srgb" => Space::Srgb,
        "srgb-linear" => Space::SrgbLinear,
        "oklab" => Space::Oklab,
        "oklch" => Space::Oklch,
        "hsl" => Space::Hsl,
        "hwb" => Space::Hwb,
        _ => return None,
    };
    let way = match words[1..] {
        [] => HueWay::Shorter,
        [way, "hue"] if space.hue().is_some() => match way {
            "shorter" => HueWay::Shorter,
            "longer" => HueWay::Longer,
            "increasing" => HueWay::Increasing,
            "decreasing" => HueWay::Decreasing,
            _ => return None,
        },
        _ => return None,
    };
    Some((space, way))
}

/// `color-mix(in <space> [<way> hue], a [p%], b [p%])` (CSS Color 5):
/// the spaces `srgb`, `srgb-linear`, `oklab`, `oklch`, `hsl` and `hwb`,
/// mixed with premultiplied alpha. Shares that add up to more than 100%
/// are scaled down; less than 100% makes the result more transparent.
fn color_mix(s: &str) -> Option<u32> {
    let inner = s.strip_prefix("color-mix(")?.strip_suffix(')')?;
    let mut parts = split_commas(inner).into_iter();
    let (space, way) = mix_method(parts.next()?.trim())?;
    let mut item = || -> Option<(u32, Option<f32>)> {
        let part = parts.next()?.trim();
        // the percentage is before or after the color
        let (color, share) = match part.rsplit_once(' ') {
            Some((c, p)) if p.ends_with('%') => (c, Some(p)),
            _ => match part.split_once(' ') {
                Some((p, c)) if p.ends_with('%') => (c, Some(p)),
                _ => (part, None),
            },
        };
        let share = match share {
            Some(p) => Some(p.strip_suffix('%')?.parse::<f32>().ok().filter(|v| (0.0..=100.0).contains(v))? / 100.0),
            None => None,
        };
        Some((parse_color(color)?, share))
    };
    let ((c1, p1), (c2, p2)) = (item()?, item()?);
    if parts.next().is_some() {
        return None;
    }
    let (p1, p2) = match (p1, p2) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) => (a, 1.0 - a),
        (None, Some(b)) => (1.0 - b, b),
        (None, None) => (0.5, 0.5),
    };
    let total = p1 + p2;
    if total <= 0.0 {
        return None;
    }
    // (the weight of the second color)
    let t = p2 / total;
    let ch = |c: u32, shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
    let rgb = |c: u32| [ch(c, 16), ch(c, 8), ch(c, 0)];
    let (a1, a2) = (ch(c1, 24), ch(c2, 24));
    let alpha = a1 + (a2 - a1) * t;
    if alpha <= 0.0 {
        return Some(0);
    }
    let (mut x, mut y) = (space.of_srgb(rgb(c1)), space.of_srgb(rgb(c2)));
    let mut out = [0.0; 3];
    for i in 0..3 {
        if space.hue() == Some(i) {
            // a hue that means nothing takes the other one
            let (h1, h2) = match (x[i].is_nan(), y[i].is_nan()) {
                (true, true) => (0.0, 0.0),
                (true, false) => (y[i], y[i]),
                (false, true) => (x[i], x[i]),
                _ => (x[i], y[i]),
            };
            let d = h2 - h1;
            let d = match way {
                HueWay::Shorter if d > 180.0 => d - 360.0,
                HueWay::Shorter if d < -180.0 => d + 360.0,
                HueWay::Longer if (0.0..180.0).contains(&d) && d != 0.0 => d - 360.0,
                HueWay::Longer if (-180.0..0.0).contains(&d) => d + 360.0,
                HueWay::Increasing if d < 0.0 => d + 360.0,
                HueWay::Decreasing if d > 0.0 => d - 360.0,
                _ => d,
            };
            out[i] = (h1 + d * t).rem_euclid(360.0);
        } else {
            // premultiplied: each color counts by its alpha
            (x[i], y[i]) = (x[i] * a1, y[i] * a2);
            out[i] = (x[i] + (y[i] - x[i]) * t) / alpha;
        }
    }
    let [r, g, b] = space.to_srgb(out);
    Some(pack(r, g, b, alpha * total.min(1.0)))
}

/// Split on commas that are not inside parentheses.
fn split_commas(s: &str) -> Vec<&str> {
    let (mut depth, mut start, mut out) = (0, 0, Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_sorted_and_found() {
        assert!(NAMED.windows(2).all(|w| w[0].0 < w[1].0), "the list must stay sorted");
        assert_eq!(NAMED.len(), 148);
        assert_eq!(parse_color("navy"), Some(0xFF00_0080));
        assert_eq!(parse_color("RebeccaPurple"), Some(0xFF66_3399));
        assert_eq!(parse_color("transparent"), Some(0));
        assert_eq!(parse_color("nocolor"), None);
    }

    #[test]
    fn hsl_and_hwb() {
        assert_eq!(parse_color("hsl(0, 100%, 50%)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("hsl(120 100% 50%)"), Some(0xFF00_FF00));
        assert_eq!(parse_color("hsl(240deg 100% 50% / 50%)"), Some(0x8000_00FF));
        assert_eq!(parse_color("hsla(0, 0%, 50%, 0.5)"), Some(0x8080_8080));
        assert_eq!(parse_color("hsl(0.5turn 100% 25%)"), Some(0xFF00_8080));
        assert_eq!(parse_color("hsl(210, 50%, 40%)"), Some(0xFF33_6699));
        assert_eq!(parse_color("hwb(0 0% 0%)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("hwb(120 20% 40%)"), Some(0xFF33_9933));
        assert_eq!(parse_color("hwb(0 80% 80% / 0.5)"), Some(0x8080_8080));
        assert_eq!(parse_color("hsl(0, 100%)"), None);
    }

    #[test]
    fn ok_spaces() {
        // lightness from 0 to 1 or as a percentage, chroma, hue
        assert_eq!(parse_color("oklch(0.628 0.2577 29.23)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("oklch(62.8% 0.2577 29.23deg / 50%)"), Some(0x80FF_0000));
        assert_eq!(parse_color("oklch(1 0 0)"), Some(0xFFFF_FFFF));
        assert_eq!(parse_color("oklch(0 0 0)"), Some(0xFF00_0000));
        assert_eq!(parse_color("oklch(0.452 0.3132 264.05)"), Some(0xFF00_00FF));
        assert_eq!(parse_color("oklch(50% 0 none)"), parse_color("oklab(0.5 0 0)"));
        assert_eq!(parse_color("oklab(0.628 0.2249 0.1258)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("oklab(100% 0 0 / 0.5)"), Some(0x80FF_FFFF));
        // a color outside sRGB is cut to it
        assert_eq!(parse_color("oklch(0.7 0.4 150)").map(|c| c >> 24), Some(0xFF));
        assert_eq!(parse_color("oklch(0.5 0.1)"), None);
        assert_eq!(parse_color("oklch(2 5 NaN)"), None);
    }

    #[test]
    fn mixes() {
        assert_eq!(parse_color("color-mix(in srgb, red, blue)"), Some(0xFF80_0080));
        assert_eq!(parse_color("color-mix(in srgb, white 25%, black)"), Some(0xFF40_4040));
        assert_eq!(parse_color("color-mix(in srgb, black, 25% white)"), Some(0xFF40_4040));
        assert_eq!(parse_color("color-mix(in srgb, red, transparent)"), Some(0x80FF_0000));
        assert_eq!(parse_color("color-mix(in srgb, rgb(0, 0, 0) 50%, #fff 50%)"), Some(0xFF80_8080));
        assert_eq!(parse_color("color-mix(in lab, red, blue)"), None, "not a space it knows");
        assert_eq!(parse_color("color-mix(in srgb longer hue, red, blue)"), None, "srgb has no hue");
        assert_eq!(parse_color("color-mix(in srgb, red 0%, blue 0%)"), None);
        // shares over 100% are scaled down, under 100% make it transparent
        assert_eq!(parse_color("color-mix(in srgb, red 80%, blue 80%)"), Some(0xFF80_0080));
        assert_eq!(parse_color("color-mix(in srgb, red 20%, blue 20%)"), Some(0x6680_0080));
    }

    #[test]
    fn mixes_in_other_spaces() {
        let mix = |s: &str| parse_color(&format!("color-mix({s})")).map(|c| format!("{c:08x}"));
        // the ends are the colors themselves
        for space in ["srgb-linear", "oklab", "oklch", "hsl", "hwb"] {
            assert_eq!(mix(&format!("in {space}, #336699 100%, red")).as_deref(), Some("ff336699"), "{space}");
            assert_eq!(mix(&format!("in {space}, #336699, red 100%")).as_deref(), Some("ffff0000"), "{space}");
        }
        assert_eq!(mix("in srgb-linear, black, white").as_deref(), Some("ffbcbcbc"));
        assert_eq!(mix("in oklab, black, white").as_deref(), Some("ff636363"));
        assert_eq!(mix("in oklch, black, white").as_deref(), Some("ff636363"), "two grays: no hue");
        // red (0) and blue (240): the shorter way goes through 300 (magenta)
        assert_eq!(mix("in hsl, red, blue").as_deref(), Some("ffff00ff"));
        assert_eq!(mix("in hsl longer hue, red, blue").as_deref(), Some("ff00ff00"));
        assert_eq!(mix("in hsl increasing hue, red, blue").as_deref(), Some("ff00ff00"));
        assert_eq!(mix("in hsl decreasing hue, red, blue").as_deref(), Some("ffff00ff"));
        assert_eq!(mix("in hwb, red, blue").as_deref(), Some("ffff00ff"));
        // a gray has no hue: the other color gives it
        assert_eq!(mix("in hsl, white, red").as_deref(), Some("ffdf9f9f"), "hsl(0 50% 75%)");
        let (polar, flat) = (mix("in oklch, red, blue").unwrap(), mix("in oklab, red, blue").unwrap());
        assert!(polar != flat && polar.starts_with("ff"), "{polar} {flat}: the hue keeps the color bright");
        // premultiplied: a transparent color adds no hue of its own
        assert_eq!(mix("in oklab, red, transparent").as_deref(), Some("80ff0000"));
        assert_eq!(mix("in hsl, red, transparent").as_deref(), Some("80ff0000"));
    }
}
