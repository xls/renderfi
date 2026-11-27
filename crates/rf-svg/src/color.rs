//! CSS color parsing.

use crate::num::Scanner;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Col {
    /// 0xAARRGGBB
    Rgba(u32),
    Current,
}

pub(crate) fn pack(r: f64, g: f64, b: f64, a: f64) -> u32 {
    let q = |v: f64| v.clamp(0.0, 255.0).round() as u32;
    (q(a * 255.0) << 24) | (q(r) << 16) | (q(g) << 8) | q(b)
}

pub(crate) fn parse_color(s: &str) -> Option<Col> {
    let s = s.trim();
    if s.is_empty() || !s.is_ascii() {
        return None;
    }
    if let Some(h) = s.strip_prefix('#') {
        return hex(h).map(Col::Rgba);
    }
    let l = s.to_ascii_lowercase();
    if l == "currentcolor" {
        return Some(Col::Current);
    }
    if l == "transparent" {
        return Some(Col::Rgba(0));
    }
    if let Some(open) = l.find('(') {
        let name = l[..open].trim();
        let hsl = name == "hsl" || name == "hsla";
        if name != "rgb" && name != "rgba" && !hsl {
            return None;
        }
        let close = l.rfind(')')?;
        if close < open || !l[close + 1..].trim().is_empty() {
            return None;
        }
        let inner = &l[open + 1..close];
        let toks: Vec<&str> = inner
            .split(|c: char| c == ',' || c == '/' || c.is_ascii_whitespace())
            .filter(|t| !t.is_empty())
            .collect();
        if toks.len() != 3 && toks.len() != 4 {
            return None;
        }
        let chan = |t: &str| -> Option<f64> {
            if let Some(p) = t.strip_suffix('%') {
                Some(num(p)? * 255.0 / 100.0)
            } else {
                num(t)
            }
        };
        let (r, g, b) = if hsl {
            let h = toks[0].strip_suffix("deg").unwrap_or(toks[0]);
            let pct = |t: &str| num(t.strip_suffix('%').unwrap_or(t)).map(|v| (v / 100.0).clamp(0.0, 1.0));
            hsl_to_rgb(num(h)?, pct(toks[1])?, pct(toks[2])?)
        } else {
            (chan(toks[0])?, chan(toks[1])?, chan(toks[2])?)
        };
        let a = match toks.get(3) {
            None => 1.0,
            Some(t) => match t.strip_suffix('%') {
                Some(p) => num(p)? / 100.0,
                None => num(t)?,
            },
        };
        return Some(Col::Rgba(pack(r, g, b, a.clamp(0.0, 1.0))));
    }
    named(&l).map(Col::Rgba)
}

/// HSL (hue in degrees, saturation and lightness 0 to 1) to RGB 0 to 255.
fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    ((r + m) * 255.0, (g + m) * 255.0, (b + m) * 255.0)
}

fn num(t: &str) -> Option<f64> {
    let mut sc = Scanner::new(t);
    let v = sc.number()?;
    sc.eof().then_some(v)
}

fn hex(h: &str) -> Option<u32> {
    if !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    match h.len() {
        3 | 4 => {
            let d = |i: usize| (v >> (4 * (h.len() - 1 - i))) & 0xf;
            let (r, g, b) = (d(0) * 17, d(1) * 17, d(2) * 17);
            let a = if h.len() == 4 { d(3) * 17 } else { 255 };
            Some((a << 24) | (r << 16) | (g << 8) | b)
        }
        6 => Some(0xff00_0000 | v),
        8 => Some(v.rotate_right(8)),
        _ => None,
    }
}

fn named(n: &str) -> Option<u32> {
    NAMED.iter().find(|(k, _)| *k == n).map(|(_, v)| 0xff00_0000 | v)
}

pub(crate) const NAMED: &[(&str, u32)] = &[
    ("aliceblue", 0xf0f8ff), ("antiquewhite", 0xfaebd7), ("aqua", 0x00ffff), ("aquamarine", 0x7fffd4),
    ("azure", 0xf0ffff), ("beige", 0xf5f5dc), ("bisque", 0xffe4c4), ("black", 0x000000),
    ("blanchedalmond", 0xffebcd), ("blue", 0x0000ff), ("blueviolet", 0x8a2be2), ("brown", 0xa52a2a),
    ("burlywood", 0xdeb887), ("cadetblue", 0x5f9ea0), ("chartreuse", 0x7fff00), ("chocolate", 0xd2691e),
    ("coral", 0xff7f50), ("cornflowerblue", 0x6495ed), ("cornsilk", 0xfff8dc), ("crimson", 0xdc143c),
    ("cyan", 0x00ffff), ("darkblue", 0x00008b), ("darkcyan", 0x008b8b), ("darkgoldenrod", 0xb8860b),
    ("darkgray", 0xa9a9a9), ("darkgreen", 0x006400), ("darkgrey", 0xa9a9a9), ("darkkhaki", 0xbdb76b),
    ("darkmagenta", 0x8b008b), ("darkolivegreen", 0x556b2f), ("darkorange", 0xff8c00), ("darkorchid", 0x9932cc),
    ("darkred", 0x8b0000), ("darksalmon", 0xe9967a), ("darkseagreen", 0x8fbc8f), ("darkslateblue", 0x483d8b),
    ("darkslategray", 0x2f4f4f), ("darkslategrey", 0x2f4f4f), ("darkturquoise", 0x00ced1), ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493), ("deepskyblue", 0x00bfff), ("dimgray", 0x696969), ("dimgrey", 0x696969),
    ("dodgerblue", 0x1e90ff), ("firebrick", 0xb22222), ("floralwhite", 0xfffaf0), ("forestgreen", 0x228b22),
    ("fuchsia", 0xff00ff), ("gainsboro", 0xdcdcdc), ("ghostwhite", 0xf8f8ff), ("gold", 0xffd700),
    ("goldenrod", 0xdaa520), ("gray", 0x808080), ("green", 0x008000), ("greenyellow", 0xadff2f),
    ("grey", 0x808080), ("honeydew", 0xf0fff0), ("hotpink", 0xff69b4), ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082), ("ivory", 0xfffff0), ("khaki", 0xf0e68c), ("lavender", 0xe6e6fa),
    ("lavenderblush", 0xfff0f5), ("lawngreen", 0x7cfc00), ("lemonchiffon", 0xfffacd), ("lightblue", 0xadd8e6),
    ("lightcoral", 0xf08080), ("lightcyan", 0xe0ffff), ("lightgoldenrodyellow", 0xfafad2), ("lightgray", 0xd3d3d3),
    ("lightgreen", 0x90ee90), ("lightgrey", 0xd3d3d3), ("lightpink", 0xffb6c1), ("lightsalmon", 0xffa07a),
    ("lightseagreen", 0x20b2aa), ("lightskyblue", 0x87cefa), ("lightslategray", 0x778899), ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de), ("lightyellow", 0xffffe0), ("lime", 0x00ff00), ("limegreen", 0x32cd32),
    ("linen", 0xfaf0e6), ("magenta", 0xff00ff), ("maroon", 0x800000), ("mediumaquamarine", 0x66cdaa),
    ("mediumblue", 0x0000cd), ("mediumorchid", 0xba55d3), ("mediumpurple", 0x9370db), ("mediumseagreen", 0x3cb371),
    ("mediumslateblue", 0x7b68ee), ("mediumspringgreen", 0x00fa9a), ("mediumturquoise", 0x48d1cc),
    ("mediumvioletred", 0xc71585), ("midnightblue", 0x191970), ("mintcream", 0xf5fffa), ("mistyrose", 0xffe4e1),
    ("moccasin", 0xffe4b5), ("navajowhite", 0xffdead), ("navy", 0x000080), ("oldlace", 0xfdf5e6),
    ("olive", 0x808000), ("olivedrab", 0x6b8e23), ("orange", 0xffa500), ("orangered", 0xff4500),
    ("orchid", 0xda70d6), ("palegoldenrod", 0xeee8aa), ("palegreen", 0x98fb98), ("paleturquoise", 0xafeeee),
    ("palevioletred", 0xdb7093), ("papayawhip", 0xffefd5), ("peachpuff", 0xffdab9), ("peru", 0xcd853f),
    ("pink", 0xffc0cb), ("plum", 0xdda0dd), ("powderblue", 0xb0e0e6), ("purple", 0x800080),
    ("rebeccapurple", 0x663399), ("red", 0xff0000), ("rosybrown", 0xbc8f8f), ("royalblue", 0x4169e1),
    ("saddlebrown", 0x8b4513), ("salmon", 0xfa8072), ("sandybrown", 0xf4a460), ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee), ("sienna", 0xa0522d), ("silver", 0xc0c0c0), ("skyblue", 0x87ceeb),
    ("slateblue", 0x6a5acd), ("slategray", 0x708090), ("slategrey", 0x708090), ("snow", 0xfffafa),
    ("springgreen", 0x00ff7f), ("steelblue", 0x4682b4), ("tan", 0xd2b48c), ("teal", 0x008080),
    ("thistle", 0xd8bfd8), ("tomato", 0xff6347), ("turquoise", 0x40e0d0), ("violet", 0xee82ee),
    ("wheat", 0xf5deb3), ("white", 0xffffff), ("whitesmoke", 0xf5f5f5), ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];
