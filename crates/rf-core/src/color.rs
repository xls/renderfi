//! CSS colors beyond hex and `rgb()`: the named colors, `hsl()`, `hwb()`
//! and `color-mix()`. All give straight alpha 0xAARRGGBB.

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
    color_mix(s)
}

/// `color-mix(in srgb, a [p%], b [p%])`, mixed with premultiplied alpha.
fn color_mix(s: &str) -> Option<u32> {
    let inner = s.strip_prefix("color-mix(")?.strip_suffix(')')?;
    let mut parts = split_commas(inner).into_iter();
    if parts.next()?.trim() != "in srgb" {
        return None;
    }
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
    let (w1, w2) = (p1 / total, p2 / total);
    let ch = |c: u32, shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
    let (a1, a2) = (ch(c1, 24), ch(c2, 24));
    let alpha = a1 * w1 + a2 * w2;
    if alpha <= 0.0 {
        return Some(0);
    }
    let mix = |shift: u32| (ch(c1, shift) * a1 * w1 + ch(c2, shift) * a2 * w2) / alpha;
    // shares that add up to less than 100% make the result more transparent
    Some(pack(mix(16), mix(8), mix(0), alpha * total.min(1.0)))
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
    fn mixes() {
        assert_eq!(parse_color("color-mix(in srgb, red, blue)"), Some(0xFF80_0080));
        assert_eq!(parse_color("color-mix(in srgb, white 25%, black)"), Some(0xFF40_4040));
        assert_eq!(parse_color("color-mix(in srgb, black, 25% white)"), Some(0xFF40_4040));
        assert_eq!(parse_color("color-mix(in srgb, red, transparent)"), Some(0x80FF_0000));
        assert_eq!(parse_color("color-mix(in srgb, rgb(0, 0, 0) 50%, #fff 50%)"), Some(0xFF80_8080));
        assert_eq!(parse_color("color-mix(in oklab, red, blue)"), None);
    }
}
