//! `color-picker`, and color math (HSV, hex).
//!
//! ```text
//! <color-picker value="#b87333" on-change="material.color"/>
//! ```
//!
//! The picker shows its color in a `color-swatch`. A click opens a popup
//! with a saturation/value square (`color-sv`), a hue strip (`color-hue`)
//! and a hex field (`color-hex`). Press or drag in the square and the strip;
//! type a hex color (`#rgb` or `#rrggbb`). Every change sends the
//! `on-change` action; read it with [`value`].
//!
//! The square and the strip are made of plain boxes with vertical
//! gradients (no new renderer features): the square is a row of thin
//! columns, each going from its saturation's color down to black.
//!
//! Colors are `0xAARRGGBB` with straight alpha, like `Value::Color`.

use super::{Names, parts};
use renderfi::{Error, NodeId, Ui, Value, atoms};

/// The color of a color-picker (0xAARRGGBB).
pub fn value(ui: &Ui, picker: NodeId) -> u32 {
    match ui.get(picker, "value") {
        Ok(Value::Color(c)) => c,
        _ => 0,
    }
}

/// Set the color and show it. Sends no action.
pub fn set_value(ui: &mut Ui, picker: NodeId, argb: u32) -> Result<(), Error> {
    let n = Names::new(ui)?;
    ui.set(picker, n.value, Value::Color(argb))?;
    sync(ui, &n, picker)
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, picker: NodeId) -> Result<(), Error> {
    if !parts::built(ui, picker, n.color_swatch) {
        parts::add(ui, picker, 0, "color-swatch", "")?;
    }
    let swatch = parts::part(ui, picker, 0)?;
    let color = value(ui, picker);
    ui.set(swatch, atoms::BACKGROUND_COLOR, Value::Color(color))?;
    ui.set(picker, atoms::VALUE_TEXT, to_hex(color))
}

/// HSV to RGB. `h` in degrees (any value, wraps), `s` and `v` from 0 to 1.
/// Returns r, g, b from 0 to 1.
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
    let m = v - c;
    (r + m, g + m, b + m)
}

/// RGB (0 to 1) to HSV: hue in degrees [0, 360), saturation and value 0 to 1.
/// Grays have hue 0.
pub fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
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
    let s = if max == 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

/// An opaque 0xAARRGGBB color from HSV.
pub fn hsv_to_argb(h: f32, s: f32, v: f32) -> u32 {
    let (r, g, b) = hsv_to_rgb(h, s, v);
    let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u32;
    0xFF00_0000 | (c(r) << 16) | (c(g) << 8) | c(b)
}

/// HSV of a 0xAARRGGBB color (alpha is ignored).
pub fn argb_to_hsv(argb: u32) -> (f32, f32, f32) {
    let c = |shift: u32| ((argb >> shift) & 0xFF) as f32 / 255.0;
    rgb_to_hsv(c(16), c(8), c(0))
}

/// "#rrggbb" (alpha is left out).
pub fn to_hex(argb: u32) -> String {
    format!("#{:06x}", argb & 0x00FF_FFFF)
}

/// An opaque color from "#rgb", "#rrggbb", "rgb" or "rrggbb".
pub fn parse_hex(s: &str) -> Option<u32> {
    let h = s.trim();
    let h = h.strip_prefix('#').unwrap_or(h);
    if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = match h.len() {
        3 => {
            let d = |i: usize| u32::from_str_radix(&h[i..i + 1], 16).map(|v| v * 17);
            (d(0).ok()? << 16) | (d(1).ok()? << 8) | d(2).ok()?
        }
        6 => u32::from_str_radix(h, 16).ok()?,
        _ => return None,
    };
    Some(0xFF00_0000 | rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex() {
        assert_eq!(parse_hex("#ff8000"), Some(0xFFFF_8000));
        assert_eq!(parse_hex("0f0"), Some(0xFF00_FF00));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("#gg0000"), None);
        assert_eq!(to_hex(0xFFB8_7333), "#b87333");
    }
}
