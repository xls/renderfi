//! Color values in text: read them, and write a color back in the
//! notation it was typed in.
//!
//! Colors are `0xAARRGGBB` with straight alpha, like `Value::Color`.

/// How a color value is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notation {
    /// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`; `upper`: with capital letters.
    Hex { upper: bool, short: bool },
    /// `rgb()` or `rgba()`; `commas`: the old form `rgb(1, 2, 3)`.
    Rgb { commas: bool },
    /// `hsl()` or `hsla()`.
    Hsl { commas: bool },
    /// `hwb()`.
    Hwb,
    /// `oklch()`.
    Oklch,
    /// `hsb()`: hue, saturation and brightness, as color pickers show a
    /// color. It is not CSS: the picker's own fields use it.
    Hsb,
    /// A named color, a `var()`, `color-mix()`, ...: written back as hex.
    Other,
}

impl Notation {
    /// The notations a value can be written in, for a "show as" list.
    pub const ALL: [Notation; 5] = [Notation::Hex { upper: false, short: false }, Notation::Rgb { commas: false }, Notation::Hsl { commas: false }, Notation::Hwb, Notation::Oklch];

    /// The notation of the color value `text`.
    pub fn of(text: &str) -> Notation {
        let t = text.trim();
        if let Some(h) = t.strip_prefix('#') {
            return Notation::Hex { upper: h.bytes().any(|b| b.is_ascii_uppercase()), short: h.len() <= 4 };
        }
        let lower = t.to_ascii_lowercase();
        let commas = lower.contains(',');
        match lower.split_once('(').map(|(name, _)| name.trim_end()) {
            Some("rgb" | "rgba") => Notation::Rgb { commas },
            Some("hsl" | "hsla") => Notation::Hsl { commas },
            Some("hwb") => Notation::Hwb,
            Some("oklch") => Notation::Oklch,
            Some("hsb" | "hsv") => Notation::Hsb,
            _ => Notation::Other,
        }
    }
}

/// A number with at most `digits` digits after the point and no zeros at its end.
fn num(v: f32, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    if s == "-0" { "0".to_string() } else { s.to_string() }
}

fn channels(argb: u32) -> (f32, f32, f32, f32) {
    let c = |shift: u32| ((argb >> shift) & 0xFF) as f32 / 255.0;
    (c(16), c(8), c(0), c(24))
}

/// Hue (degrees), saturation and value of r, g, b (0 to 1).
pub fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if max == 0.0 { 0.0 } else { d / max }, max)
}

/// r, g, b (0 to 1) of a hue (degrees), a saturation and a value.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (r + v - c, g + v - c, b + v - c)
}

/// Lightness, chroma and hue (degrees) of r, g, b (0 to 1) in OKLCH.
fn rgb_to_oklch(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let lin = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let (r, g, b) = (lin(r), lin(g), lin(b));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let ok_l = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let ok_a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let ok_b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    let c = (ok_a * ok_a + ok_b * ok_b).sqrt();
    let h = if c < 1e-5 { 0.0 } else { ok_b.atan2(ok_a).to_degrees().rem_euclid(360.0) };
    (ok_l, c, h)
}

/// `argb` as text in `notation`. Reading the text again gives `argb`.
pub fn format(argb: u32, notation: Notation) -> String {
    let (r, g, b, a) = channels(argb);
    let opaque = argb >> 24 == 0xFF;
    // the alpha, as short as it reads back exactly
    let alpha = || {
        let short = num(a, 2);
        if (short.parse::<f32>().unwrap_or(0.0) * 255.0).round() as u32 == argb >> 24 { short } else { num(a, 4) }
    };
    let func = |name: &str, parts: [String; 3], commas: bool| match (commas, opaque) {
        (true, true) => format!("{name}({})", parts.join(", ")),
        (true, false) => format!("{name}a({}, {})", parts.join(", "), alpha()),
        (false, true) => format!("{name}({})", parts.join(" ")),
        (false, false) => format!("{name}({} / {})", parts.join(" "), alpha()),
    };
    let (h, s, v) = rgb_to_hsv(r, g, b);
    match notation {
        Notation::Hex { upper, short } => {
            let (rgb, al) = (argb & 0x00FF_FFFF, argb >> 24);
            // the short form only when no digit is lost
            let twice = |v: u32| v >> 4 == v & 0xF;
            let short = short && [rgb >> 16, (rgb >> 8) & 0xFF, rgb & 0xFF, al].into_iter().all(twice);
            let text = match (short, opaque) {
                (true, true) => format!("#{:x}{:x}{:x}", (rgb >> 16) & 0xF, (rgb >> 8) & 0xF, rgb & 0xF),
                (true, false) => format!("#{:x}{:x}{:x}{:x}", (rgb >> 16) & 0xF, (rgb >> 8) & 0xF, rgb & 0xF, al & 0xF),
                (false, true) => format!("#{rgb:06x}"),
                (false, false) => format!("#{rgb:06x}{al:02x}"),
            };
            if upper { text.to_ascii_uppercase() } else { text }
        }
        Notation::Rgb { commas } => func("rgb", [r, g, b].map(|c| ((c * 255.0).round() as u32).to_string()), commas),
        Notation::Hsl { commas } => {
            let l = v * (1.0 - s / 2.0);
            let sl = if l == 0.0 || l == 1.0 { 0.0 } else { (v - l) / l.min(1.0 - l) };
            func("hsl", [num(h, 2), format!("{}%", num(sl * 100.0, 2)), format!("{}%", num(l * 100.0, 2))], commas)
        }
        Notation::Hwb => func("hwb", [num(h, 2), format!("{}%", num((1.0 - s) * v * 100.0, 2)), format!("{}%", num((1.0 - v) * 100.0, 2))], false),
        Notation::Hsb => func("hsb", [num(h, 2), format!("{}%", num(s * 100.0, 2)), format!("{}%", num(v * 100.0, 2))], false),
        Notation::Oklch => {
            let (l, c, h) = rgb_to_oklch(r, g, b);
            func("oklch", [num(l, 4), num(c, 4), num(h, 2)], false)
        }
        Notation::Other => format(argb, Notation::Hex { upper: false, short: false }),
    }
}

/// `argb` in the place of the color value `old`: in the notation of `old`.
pub fn recolor(old: &str, argb: u32) -> String {
    format(argb, Notation::of(old))
}

/// Read a color value: everything the engine reads (`renderfi::parse_color`:
/// hex, `rgb()`, `hsl()`, `hwb()`, `oklch()`, `oklab()`, `color-mix()`,
/// names), and `hsb()` / `hsv()` as color pickers write it.
pub fn parse(text: &str) -> Option<u32> {
    let t = text.trim();
    if let Some(c) = renderfi::parse_color(t) {
        return Some(c);
    }
    let lower = t.to_ascii_lowercase();
    let inner = lower.strip_prefix("hsb(").or_else(|| lower.strip_prefix("hsv("))?.strip_suffix(')')?;
    let (main, alpha) = match inner.split_once('/') {
        Some((m, a)) => (m, Some(a.trim())),
        None => (inner, None),
    };
    let parts: Vec<&str> = main.split([',', ' ']).map(str::trim).filter(|p| !p.is_empty()).collect();
    let pct = |s: &str| s.strip_suffix('%').unwrap_or(s).parse::<f32>().ok().map(|v| (v / 100.0).clamp(0.0, 1.0));
    let [h, s, v] = parts[..] else { return None };
    let (r, g, b) = hsv_to_rgb(h.trim_end_matches("deg").parse().ok()?, pct(s)?, pct(v)?);
    let a = match alpha {
        Some(a) => a.strip_suffix('%').map_or_else(|| a.parse::<f32>().ok(), |p| p.parse::<f32>().ok().map(|v| v / 100.0))?.clamp(0.0, 1.0),
        None => 1.0,
    };
    let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u32;
    Some((c(a) << 24) | (c(r) << 16) | (c(g) << 8) | c(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_notation_reads_back_the_same_color() {
        let mut colors = vec![0xFF00_0000u32, 0xFFFF_FFFF, 0xFFB8_7333, 0x80FF_0000, 0x0000_FF00, 0xFF12_3456, 0xCC00_88FF, 0xFF7F_7F7F, 0x01FE_DCBA];
        // a walk through the cube
        let mut x = 0x1234_5678u32;
        for _ in 0..400 {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            colors.push(x | 0xFF00_0000);
            colors.push(x);
        }
        let all = [
            Notation::Hex { upper: false, short: false },
            Notation::Hex { upper: true, short: true },
            Notation::Rgb { commas: false },
            Notation::Rgb { commas: true },
            Notation::Hsl { commas: false },
            Notation::Hsl { commas: true },
            Notation::Hwb,
            Notation::Oklch,
            Notation::Hsb,
            Notation::Other,
        ];
        for &c in &colors {
            for n in all {
                let text = format(c, n);
                assert_eq!(parse(&text), Some(c), "{text} for {c:08x} as {n:?}");
            }
        }
    }

    #[test]
    fn a_value_keeps_its_notation() {
        assert_eq!(recolor("#fff", 0xFF00_FF00), "#0f0");
        assert_eq!(recolor("#fff", 0xFF01_FF00), "#01ff00");
        assert_eq!(recolor("#FFAA00", 0xFFAB_CDEF), "#ABCDEF");
        assert_eq!(recolor("#ffffff80", 0x80FF_0000), "#ff000080");
        assert_eq!(recolor("rgb(1, 2, 3)", 0xFFFF_8000), "rgb(255, 128, 0)");
        assert_eq!(recolor("rgb(1 2 3)", 0x80FF_8000), "rgb(255 128 0 / 0.5)");
        assert_eq!(recolor("rgba(0,0,0,0.5)", 0x80FF_8000), "rgba(255, 128, 0, 0.5)");
        assert_eq!(recolor("hsl(120 100% 50%)", 0xFFFF_0000), "hsl(0 100% 50%)");
        assert_eq!(recolor("hsla(120, 100%, 50%, 1)", 0xFF00_00FF), "hsl(240, 100%, 50%)");
        assert_eq!(recolor("hwb(0 0% 0%)", 0xFF80_8080), "hwb(0 50.2% 49.8%)");
        assert_eq!(recolor("hsb(0 0% 0%)", 0xFFFF_0000), "hsb(0 100% 100%)");
        assert!(recolor("oklch(0.5 0.1 20)", 0xFFFF_0000).starts_with("oklch(0.628 0.2577 29.2"));
        // a name and a variable have no notation of their own: hex
        assert_eq!(recolor("tomato", 0xFF00_0000), "#000000");
        assert_eq!(recolor("var(--accent)", 0xFF4A_8CFF), "#4a8cff");
    }

    #[test]
    fn notations_are_told_apart() {
        assert_eq!(Notation::of("#Fa0"), Notation::Hex { upper: true, short: true });
        assert_eq!(Notation::of("RGBA(1,2,3,1)"), Notation::Rgb { commas: true });
        assert_eq!(Notation::of("hsl(1 2% 3%)"), Notation::Hsl { commas: false });
        assert_eq!(Notation::of("oklch(1 0 0)"), Notation::Oklch);
        assert_eq!(Notation::of("red"), Notation::Other);
        assert_eq!(parse("hsb(120 100% 100%)"), Some(0xFF00_FF00));
        assert_eq!(parse("hsv(0, 0%, 50%)"), Some(0xFF80_8080));
        assert_eq!(parse("oklch(62.8% 0.2577 29.23)"), Some(0xFFFF_0000));
        assert_eq!(parse("nope"), None);
    }
}
