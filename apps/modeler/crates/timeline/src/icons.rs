//! The icons of the timeline, registered as `<svg src="tl-...">`.
//! They draw with `currentColor`, so CSS colors them.

use crate::model::Interp;
use renderfi::{Error, Ui};

/// Stroke icons in a 16 x 16 box: (name, the shapes inside the svg).
const LINE_ICONS: &[(&str, &str)] = &[
    ("tl-eye", r#"<path d="M1.5 8 C3.5 4.6 5.6 3.4 8 3.4 C10.4 3.4 12.5 4.6 14.5 8 C12.5 11.4 10.4 12.6 8 12.6 C5.6 12.6 3.5 11.4 1.5 8 Z"/><circle cx="8" cy="8" r="2.1" fill="currentColor" stroke="none"/>"#),
    ("tl-audio", r#"<path d="M2.5 6.2 L5 6.2 L8.2 3.4 L8.2 12.6 L5 9.8 L2.5 9.8 Z" fill="currentColor"/><path d="M10.6 5.6 C11.8 6.9 11.8 9.1 10.6 10.4 M12.4 3.8 C14.6 6.1 14.6 9.9 12.4 12.2"/>"#),
    ("tl-solo", r#"<circle cx="8" cy="8" r="3.4" fill="currentColor" stroke="none"/>"#),
    ("tl-lock", r#"<rect x="3.6" y="7.2" width="8.8" height="6.2" rx="1.2" fill="currentColor"/><path d="M5.6 7.2 L5.6 5.4 C5.6 2.2 10.4 2.2 10.4 5.4 L10.4 7.2"/>"#),
    ("tl-twirl", r#"<path d="M6 4 L11 8 L6 12 Z" fill="currentColor" stroke="none"/>"#),
    ("tl-twirl-open", r#"<path d="M4 6 L12 6 L8 11 Z" fill="currentColor" stroke="none"/>"#),
    ("tl-prev", r#"<path d="M10.5 4 L5.5 8 L10.5 12 Z" fill="currentColor" stroke="none"/>"#),
    ("tl-next", r#"<path d="M5.5 4 L10.5 8 L5.5 12 Z" fill="currentColor" stroke="none"/>"#),
    ("tl-nav-key", r#"<path d="M8 2.6 L13.4 8 L8 13.4 L2.6 8 Z" fill="currentColor" fill-opacity="0.25"/>"#),
    ("tl-nav-key-on", r#"<path d="M8 2.6 L13.4 8 L8 13.4 L2.6 8 Z" fill="currentColor"/>"#),
    ("tl-stopwatch", r#"<circle cx="8" cy="9" r="4.6"/><path d="M8 9 L8 6.2 M6.4 2.2 L9.6 2.2 M8 2.2 L8 4.4 M12 4.6 L12.9 3.7"/>"#),
    ("tl-graph", r#"<path d="M2.5 13.5 L2.5 2.5 M2.5 13.5 L13.5 13.5"/><path d="M3.5 11.5 C7.5 11.5 7.5 4.5 12.5 4.5"/>"#),
    ("tl-whip", r#"<path d="M8 8 C8 6.6 10 6.6 10 8.2 C10 10.4 6 10.6 6 7.8 C6 4.4 12 4.2 12 8.4 C12 13 4 13 4 7.6 C4 5 5.6 3.4 7.6 2.8"/>"#),
    ("tl-search", r#"<circle cx="7" cy="7" r="3.8"/><path d="M10 10 L13.5 13.5"/>"#),
    ("tl-layers", r#"<path d="M2.5 4.5 L13.5 4.5 M2.5 8 L13.5 8 M2.5 11.5 L13.5 11.5"/><path d="M5 3 L6.5 4.5 L5 6 L3.5 4.5 Z M10 6.5 L11.5 8 L10 9.5 L8.5 8 Z M7 10 L8.5 11.5 L7 13 L5.5 11.5 Z" fill="currentColor" stroke="none"/>"#),
    ("tl-shy", r#"<path d="M2 9.5 C4 6 12 6 14 9.5 M5 9.5 L5 12 M8 9.5 L8 12.5 M11 9.5 L11 12"/>"#),
    ("tl-blend", r#"<rect x="2.5" y="3.5" width="7" height="7" rx="1"/><rect x="6.5" y="6.5" width="7" height="7" rx="1" fill="currentColor" fill-opacity="0.35"/>"#),
    ("tl-blur", r#"<circle cx="10.5" cy="8" r="3"/><path d="M2 6 L6 6 M1.5 8 L5.5 8 M2 10 L6 10"/>"#),
    ("tl-speed", r#"<path d="M2.5 13.5 L2.5 2.5 M2.5 13.5 L13.5 13.5"/><path d="M3.5 11.5 C5 11.5 5.5 4 8 4 C10.5 4 11 11.5 12.5 11.5"/>"#),
    ("tl-fit",r#"<path d="M2.5 6 L2.5 2.5 L6 2.5 M10 2.5 L13.5 2.5 L13.5 6 M13.5 10 L13.5 13.5 L10 13.5 M6 13.5 L2.5 13.5 L2.5 10"/><path d="M5 9.5 C7 9.5 7.5 6.5 11 6.5"/>"#),
    ("tl-snap", r#"<path d="M4 3 L4 8.5 C4 13.5 12 13.5 12 8.5 L12 3 M4 5.5 L6.4 5.5 M9.6 5.5 L12 5.5 M6.4 3 L6.4 8.5 C6.4 10.6 9.6 10.6 9.6 8.5 L9.6 3"/>"#),
    ("tl-comp", r#"<rect x="2.5" y="3.5" width="11" height="9" rx="1"/><path d="M2.5 6.5 L13.5 6.5 M5.5 3.5 L5.5 6.5"/>"#),
    ("tl-render", r#"<path d="M3 13 L3 8 M6.3 13 L6.3 4 M9.6 13 L9.6 6.5 M13 13 L13 3"/>"#),
    // layer and clip types
    ("tl-type-text", r#"<path d="M3.5 5 L3.5 3.5 L12.5 3.5 L12.5 5 M8 3.5 L8 12.5 M6.2 12.5 L9.8 12.5"/>"#),
    ("tl-type-shape", r#"<path d="M8 2.2 L9.7 6 L13.8 6.4 L10.7 9.1 L11.6 13.2 L8 11.1 L4.4 13.2 L5.3 9.1 L2.2 6.4 L6.3 6 Z" fill="currentColor" fill-opacity="0.3"/>"#),
    ("tl-type-solid", r#"<rect x="3" y="3" width="10" height="10" rx="1.2" fill="currentColor" fill-opacity="0.45"/>"#),
    ("tl-type-null", r#"<path d="M3 3 L6 3 M10 3 L13 3 L13 6 M13 10 L13 13 L10 13 M6 13 L3 13 L3 10 M3 6 L3 3"/>"#),
    ("tl-type-camera", r#"<rect x="2" y="5" width="8.5" height="6.5" rx="1"/><path d="M10.5 7.5 L14 5.6 L14 10.9 L10.5 9" fill="currentColor" fill-opacity="0.3"/>"#),
    ("tl-type-footage", r#"<rect x="2.5" y="3" width="11" height="10" rx="1"/><path d="M5 3 L5 13 M11 3 L11 13 M2.5 6.3 L5 6.3 M2.5 9.6 L5 9.6 M11 6.3 L13.5 6.3 M11 9.6 L13.5 9.6"/>"#),
    ("tl-type-audio", r#"<path d="M2.5 8 L2.5 8.1 M4.7 5.5 L4.7 10.5 M6.9 3 L6.9 13 M9.1 6 L9.1 10 M11.3 4.5 L11.3 11.5 M13.5 7 L13.5 9"/>"#),
    // zoom: a small and a large mountain
    ("tl-zoom-out", r#"<path d="M3 11.5 L6.5 6.5 L8.6 9.3 L9.8 7.8 L13 11.5 Z" fill="currentColor" stroke="none"/>"#),
    ("tl-zoom-in", r#"<path d="M0.5 13 L6 3.5 L9.3 8.6 L11 6.2 L15.5 13 Z" fill="currentColor" stroke="none"/>"#),
];

/// The head of the playhead: a tag with a point at the bottom.
const PLAYHEAD: &str = r##"<svg viewBox="0 0 13 18"><path d="M1.5 0.5 L11.5 0.5 C12.2 0.5 12.5 0.9 12.5 1.5 L12.5 10.5 L6.5 17 L0.5 10.5 L0.5 1.5 C0.5 0.9 0.8 0.5 1.5 0.5 Z" fill="currentColor" stroke="#000000" stroke-opacity="0.35" stroke-width="1"/><path d="M6.5 4 L6.5 10" stroke="#ffffff" stroke-opacity="0.75" stroke-width="1" fill="none"/></svg>"##;

/// A marker flag.
const MARKER: &str = r##"<svg viewBox="0 0 12 12"><path d="M1.5 0.5 L10.5 0.5 L10.5 7 L6 11.5 L1.5 7 Z" fill="currentColor" stroke="#000000" stroke-opacity="0.4" stroke-width="1" stroke-linejoin="round"/></svg>"##;

/// The half shape of a key for an interpolation: the letter in its icon name.
fn half(interp: Interp) -> char {
    match interp {
        Interp::Linear => 'l',
        Interp::Bezier | Interp::EasyEase => 'e',
        Interp::Hold => 'h',
        Interp::AutoBezier => 'a',
    }
}

/// The outline of a half key in a 14 x 14 box: (top y, bottom y, the left
/// half going down, the right half going up).
fn half_shape(kind: char) -> (&'static str, &'static str, &'static str, &'static str) {
    match kind {
        // a diamond
        'l' => ("1", "13", "L1 7 L7 13", "L13 7 L7 1"),
        // an hourglass
        'e' => ("1.5", "12.5", "L2.2 1.5 L5.4 7 L2.2 12.5 L7 12.5", "L11.8 12.5 L8.6 7 L11.8 1.5 L7 1.5"),
        // a square
        'h' => ("2", "12", "L2.2 2 L2.2 12 L7 12", "L11.8 12 L11.8 2 L7 2"),
        // a circle
        _ => ("1.5", "12.5", "A5.5 5.5 0 0 0 7 12.5", "A5.5 5.5 0 0 0 7 1.5"),
    }
}

const HALVES: [char; 4] = ['l', 'e', 'h', 'a'];

/// The names of the 16 key icons, `tl-key-<in><out>`.
const KEY_NAMES: [&str; 16] = [
    "tl-key-ll", "tl-key-le", "tl-key-lh", "tl-key-la", "tl-key-el", "tl-key-ee", "tl-key-eh", "tl-key-ea", "tl-key-hl", "tl-key-he", "tl-key-hh", "tl-key-ha", "tl-key-al", "tl-key-ae",
    "tl-key-ah", "tl-key-aa",
];

fn half_index(interp: Interp) -> usize {
    HALVES.iter().position(|&c| c == half(interp)).unwrap_or(0)
}

/// The icon of a key: its left half shows how the value arrives, its
/// right half how it leaves. A diamond is linear, an hourglass is eased
/// (bezier), a square holds, a circle is auto bezier.
pub(crate) fn key_icon(interp_in: Interp, interp_out: Interp) -> &'static str {
    KEY_NAMES[half_index(interp_in) * 4 + half_index(interp_out)]
}

fn key_svg(left: char, right: char) -> String {
    let (top, _, down, _) = half_shape(left);
    let (_, bottom, _, up) = half_shape(right);
    format!(
        r##"<svg viewBox="0 0 14 14"><path d="M7 {top} {down} L7 {bottom} {up} Z" fill="currentColor" stroke="#000000" stroke-opacity="0.6" stroke-width="1" stroke-linejoin="round"/></svg>"##
    )
}

pub(crate) fn register(ui: &mut Ui) -> Result<(), Error> {
    let bad = |_| Error::InvalidArgument("timeline icon does not parse");
    for (name, body) in LINE_ICONS {
        let svg = format!(r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#);
        ui.add_svg(name, &svg).map_err(bad)?;
    }
    ui.add_svg("tl-playhead", PLAYHEAD).map_err(bad)?;
    ui.add_svg("tl-marker", MARKER).map_err(bad)?;
    for (i, name) in KEY_NAMES.iter().enumerate() {
        ui.add_svg(name, &key_svg(HALVES[i / 4], HALVES[i % 4])).map_err(bad)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_icons_follow_the_interpolation() {
        assert_eq!(key_icon(Interp::Linear, Interp::Linear), "tl-key-ll");
        assert_eq!(key_icon(Interp::EasyEase, Interp::EasyEase), "tl-key-ee");
        assert_eq!(key_icon(Interp::Bezier, Interp::Hold), "tl-key-eh");
        assert_eq!(key_icon(Interp::Linear, Interp::AutoBezier), "tl-key-la");
        // every name is the two half letters
        for (i, name) in KEY_NAMES.iter().enumerate() {
            assert_eq!(*name, format!("tl-key-{}{}", HALVES[i / 4], HALVES[i % 4]));
        }
    }
}
