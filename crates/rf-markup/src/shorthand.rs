//! CSS shorthands: one declaration that stands for several properties
//! (`border: 1px solid red`). The engine only knows the single properties,
//! so a shorthand is taken apart before the cascade: where it stands in a
//! rule, its parts stand, in the same place. A later `border-color` still
//! wins over an earlier `border`, as in CSS.
//!
//! The shorthands: `border`, `border-top`, `border-right`, `border-bottom`,
//! `border-left`, `outline`, `background`, and the forms of `border-width`,
//! `border-style`, `border-color` and `border-radius` with more than one
//! value. A stylesheet stays as it was written (tools show and edit the
//! shorthand); only the rule index holds the parts.

use crate::Declaration;

/// Which single properties the stylesheets use. A value for all sides or
/// corners (`border-radius: 4px`) must take a value of one side or corner
/// from a weaker rule back. That costs declarations, so it is only done
/// when some rule sets a single side or corner at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Uses {
    /// A rule sets one corner (`border-top-left-radius`, or a
    /// `border-radius` with several values).
    pub corners: bool,
    /// A rule sets one side of the border (`border-top`, `border-left-width`,
    /// or a `border-width`, `border-style` or `border-color` with several values).
    pub sides: bool,
}

impl Uses {
    /// Nothing is taken back: for keyframes, where each property stands alone.
    pub const NONE: Uses = Uses { corners: false, sides: false };
    /// Everything is taken back: for a value that must win over all rules
    /// (the `style` attribute).
    pub const ALL: Uses = Uses { corners: true, sides: true };

    /// What these declarations use, added to `self`.
    pub fn note(&mut self, decls: &[Declaration]) {
        for d in decls {
            let name = d.name.as_str();
            let Some(rest) = name.strip_prefix("border-") else { continue };
            // (a value with var() may turn into several values)
            let many = || d.value.contains("var(") || split(&d.value).len() > 1 || d.value.contains('/');
            match rest {
                "radius" => self.corners |= many(),
                "width" | "style" | "color" => self.sides |= many(),
                _ if rest.ends_with("-radius") => self.corners = true,
                _ if SIDES.iter().any(|s| rest == *s || rest.strip_prefix(s).is_some_and(|p| p.starts_with('-'))) => self.sides = true,
                _ => {}
            }
        }
    }
}

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
const CORNERS: [&str; 4] = ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"];
const SIDE_WIDTHS: [&str; 4] = ["border-top-width", "border-right-width", "border-bottom-width", "border-left-width"];
const SIDE_STYLES: [&str; 4] = ["border-top-style", "border-right-style", "border-bottom-style", "border-left-style"];
const SIDE_COLORS: [&str; 4] = ["border-top-color", "border-right-color", "border-bottom-color", "border-left-color"];

/// The parts of a shorthand: (property, value).
pub type Parts = Vec<(&'static str, String)>;

/// Split on spaces that are not inside parentheses or quotes.
fn split(s: &str) -> Vec<&str> {
    let (mut depth, mut quote, mut start) = (0i32, None, None);
    let mut out = Vec::new();
    for (i, ch) in s.char_indices() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(ch),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, c) if c.is_whitespace() && depth == 0 => {
                if let Some(from) = start.take() {
                    out.push(&s[from..i]);
                }
                continue;
            }
            _ => {}
        }
        start.get_or_insert(i);
    }
    if let Some(from) = start {
        out.push(&s[from..]);
    }
    out
}

/// Split on `sep` where it is not inside parentheses or quotes.
fn split_at(s: &str, sep: char) -> Vec<&str> {
    let (mut depth, mut quote, mut start) = (0i32, None, 0);
    let mut out = Vec::new();
    for (i, ch) in s.char_indices() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(ch),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, c) if c == sep && depth == 0 => {
                out.push(s[start..i].trim());
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}

fn is_length(t: &str) -> bool {
    let number = t.strip_suffix("px").or_else(|| t.strip_suffix('%')).unwrap_or(t);
    !number.is_empty() && number.parse::<f32>().is_ok()
}

/// A border width: a length, or `thin`, `medium`, `thick`.
fn line_width(t: &str) -> Option<&str> {
    match t.to_ascii_lowercase().as_str() {
        "thin" => Some("1"),
        "medium" => Some("3"),
        "thick" => Some("5"),
        _ => (is_length(t) && !t.ends_with('%')).then_some(t),
    }
}

fn line_style(t: &str) -> Option<&'static str> {
    ["none", "solid", "dashed", "dotted"].into_iter().find(|s| t.eq_ignore_ascii_case(s)).or(t.eq_ignore_ascii_case("hidden").then_some("none"))
}

/// `width style color` in any order, each at most once. What is left out
/// has its CSS start value: a width of 3 (`medium`) and the style `none`.
/// The color is `None` when left out.
fn line(property: &str, value: &str) -> Result<(String, &'static str, Option<String>), String> {
    let (mut width, mut style, mut color) = (None, None, None);
    for t in split(value) {
        let slot_taken = if let Some(w) = line_width(t) {
            width.replace(w.to_string()).is_some()
        } else if let Some(s) = line_style(t) {
            style.replace(s).is_some()
        } else {
            color.replace(t.to_string()).is_some()
        };
        if slot_taken {
            return Err(format!("{property}: '{value}' is not a width, a style and a color"));
        }
    }
    Ok((width.unwrap_or_else(|| "3".into()), style.unwrap_or("none"), color))
}

/// One to four values as top, right, bottom, left (or the four corners
/// from the top left, clockwise), the CSS way.
fn four<'a>(property: &str, tokens: &[&'a str]) -> Result<[&'a str; 4], String> {
    match *tokens {
        [a] => Ok([a, a, a, a]),
        [a, b] => Ok([a, b, a, b]),
        [a, b, c] => Ok([a, b, c, b]),
        [a, b, c, d] => Ok([a, b, c, d]),
        _ => Err(format!("{property}: one to four values, not {}", tokens.len())),
    }
}

fn reset(parts: &mut Parts, names: &[&'static str], value: &str) {
    parts.extend(names.iter().map(|n| (*n, value.to_string())));
}

/// `background`: layers separated by commas, each an image, a place
/// (`/` a size) and a repeat in any order; the last layer may have the color.
fn background(value: &str) -> Result<Parts, String> {
    let layers = split_at(value, ',');
    let (mut images, mut sizes, mut places, mut repeats) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut color = None;
    let last = layers.len() - 1;
    for (i, layer) in layers.iter().enumerate() {
        let bad = || format!("background: '{layer}' is not an image, a place, a size, a repeat and a color");
        let (mut image, mut repeat, mut place, mut size) = (None, Vec::new(), Vec::new(), Vec::new());
        let mut in_size = false;
        // a `/` may stand alone or touch its neighbours
        let mut depth = 0;
        let spaced: String = layer
            .chars()
            .flat_map(|c| {
                depth += (c == '(') as i32 - (c == ')') as i32;
                let lone = c == '/' && depth == 0;
                [lone.then_some(' '), Some(c), lone.then_some(' ')].into_iter().flatten()
            })
            .collect();
        for t in split(&spaced) {
            let low = t.to_ascii_lowercase();
            if t == "/" {
                in_size = true;
            } else if low.ends_with(')') && (low.starts_with("url(") || low.contains("gradient(")) || low == "none" {
                if image.replace(t).is_some() {
                    return Err(bad());
                }
            } else if matches!(low.as_str(), "repeat" | "no-repeat" | "repeat-x" | "repeat-y") {
                repeat.push(low);
            } else if in_size && (is_length(t) || matches!(low.as_str(), "auto" | "cover" | "contain")) {
                size.push(low);
            } else if is_length(t) || matches!(low.as_str(), "left" | "right" | "top" | "bottom" | "center") {
                place.push(low);
            } else if i == last && color.is_none() {
                color = Some(t.to_string());
            } else {
                return Err(bad());
            }
        }
        images.push(image.unwrap_or("none").to_string());
        sizes.push(if size.is_empty() { "auto".to_string() } else { size.join(" ") });
        places.push(if place.is_empty() { "0 0".to_string() } else { place.join(" ") });
        repeats.push(if repeat.is_empty() { "repeat".to_string() } else { repeat.join(" ") });
    }
    let mut parts: Parts = vec![("background-color", color.unwrap_or_else(|| "transparent".into()))];
    if images.iter().all(|i| i == "none") {
        parts.push(("background-image", "none".into()));
    } else {
        parts.extend([("background-image", images.join(", ")), ("background-size", sizes.join(", ")), ("background-position", places.join(", ")), ("background-repeat", repeats.join(", "))]);
    }
    // the old two color gradient is a background too
    parts.push(("background-gradient-to", "transparent".into()));
    Ok(parts)
}

/// `border-radius` with several values or `a / b`.
fn radius(value: &str) -> Result<Parts, String> {
    let halves = split_at(value, '/');
    if halves.len() > 2 {
        return Err(format!("border-radius: '{value}' has more than one '/'"));
    }
    let across = four("border-radius", &split(halves[0]))?;
    let down = match halves.get(1) {
        Some(h) => four("border-radius", &split(h))?,
        None => across,
    };
    Ok(CORNERS.iter().zip(across.iter().zip(down)).map(|(name, (a, d))| (*name, if *a == d { a.to_string() } else { format!("{a} {d}") })).collect())
}

/// The single properties of the declaration `name: value`.
///
/// - `None`: not a shorthand (also: a value for all sides or corners while
///   `uses` says no rule sets a single one). The declaration stays.
/// - `Some(Err(message))`: a shorthand whose value cannot be read.
/// - `Some(Ok(parts))`: use these in its place, in this order.
///
/// A value with `var()` cannot be taken apart before the variables are
/// known: call this again with the substituted value.
pub fn expand(name: &str, value: &str, uses: Uses) -> Option<Result<Parts, String>> {
    let value = value.trim();
    let side = |s: &str| SIDES.iter().position(|x| *x == s);
    Some(match name {
        "border" => line(name, value).map(|(width, style, color)| {
            let mut parts: Parts = vec![("border-width", width), ("border-style", style.into())];
            parts.extend(color.map(|c| ("border-color", c)));
            if uses.sides {
                reset(&mut parts, &SIDE_WIDTHS, "auto");
                reset(&mut parts, &SIDE_STYLES, "auto");
                reset(&mut parts, &SIDE_COLORS, "");
            }
            parts
        }),
        "outline" => line(name, value).map(|(width, style, color)| vec![("outline-width", width), ("outline-style", style.into()), ("outline-color", color.unwrap_or_else(|| "transparent".into()))]),
        "background" => background(value),
        "border-radius" => {
            let many = value.contains('/') || split(value).len() > 1;
            match (many, uses.corners) {
                (true, _) => radius(value),
                (false, false) => return None,
                (false, true) => {
                    let mut parts: Parts = vec![("border-radius", value.to_string())];
                    reset(&mut parts, &CORNERS, "");
                    Ok(parts)
                }
            }
        }
        "border-width" | "border-style" | "border-color" => {
            let (all, names, none): (&'static str, &[&'static str; 4], &str) = match name {
                "border-width" => ("border-width", &SIDE_WIDTHS, "auto"),
                "border-style" => ("border-style", &SIDE_STYLES, "auto"),
                _ => ("border-color", &SIDE_COLORS, ""),
            };
            let tokens = split(value);
            match (tokens.len() > 1, uses.sides) {
                (true, _) => four(name, &tokens).map(|v| names.iter().zip(v).map(|(n, v)| (*n, v.to_string())).collect()),
                (false, false) => return None,
                (false, true) => {
                    let mut parts: Parts = vec![(all, value.to_string())];
                    reset(&mut parts, names, none);
                    Ok(parts)
                }
            }
        }
        _ => {
            let i = name.strip_prefix("border-").and_then(side)?;
            line(name, value).map(|(width, style, color)| {
                let mut parts: Parts = vec![(SIDE_WIDTHS[i], width), (SIDE_STYLES[i], style.into())];
                parts.extend(color.map(|c| (SIDE_COLORS[i], c)));
                parts
            })
        }
    })
}

/// The declarations of one `@keyframes` block with every shorthand taken
/// apart. A property is blended between the frames that set it, so all
/// frames must name it the same way: when one frame sets single corners
/// or sides, a value for all corners or sides in another frame is spread
/// over the four single properties too.
pub fn expand_keyframes(frames: &mut [(f32, Vec<Declaration>)]) {
    let mut uses = Uses::NONE;
    frames.iter().for_each(|(_, decls)| uses.note(decls));
    for (_, decls) in frames.iter_mut() {
        let mut out = Vec::with_capacity(decls.len());
        for d in decls.iter() {
            let part = |name: &str, value: &str| Declaration { name: name.to_string(), value: value.to_string(), important: d.important, pos: d.pos };
            let spread = |out: &mut Vec<Declaration>, names: &[&str; 4], value: &str| out.extend(names.iter().map(|n| part(n, value)));
            match (d.name.as_str(), expand(&d.name, &d.value, Uses::NONE)) {
                ("border-radius", None) if uses.corners => spread(&mut out, &CORNERS, &d.value),
                ("border-width", None) if uses.sides => spread(&mut out, &SIDE_WIDTHS, &d.value),
                ("border-color", None) if uses.sides => spread(&mut out, &SIDE_COLORS, &d.value),
                ("border", Some(Ok(parts))) if uses.sides => {
                    for (name, value) in parts {
                        match name {
                            "border-width" => spread(&mut out, &SIDE_WIDTHS, &value),
                            "border-color" => spread(&mut out, &SIDE_COLORS, &value),
                            _ => out.push(part(name, &value)),
                        }
                    }
                }
                (_, Some(Ok(parts))) => out.extend(parts.into_iter().map(|(name, value)| part(name, &value))),
                _ => out.push(d.clone()),
            }
        }
        *decls = out;
    }
}

/// The single properties a shorthand can set, for a shorthand whose value
/// is not known yet (it has a `var()`). Empty for other names.
pub(crate) fn covers(name: &str) -> &'static [&'static str] {
    const BORDER: [&str; 15] = [
        "border-width",
        "border-style",
        "border-color",
        SIDE_WIDTHS[0],
        SIDE_WIDTHS[1],
        SIDE_WIDTHS[2],
        SIDE_WIDTHS[3],
        SIDE_STYLES[0],
        SIDE_STYLES[1],
        SIDE_STYLES[2],
        SIDE_STYLES[3],
        SIDE_COLORS[0],
        SIDE_COLORS[1],
        SIDE_COLORS[2],
        SIDE_COLORS[3],
    ];
    const SIDE: [[&str; 3]; 4] = [
        [SIDE_WIDTHS[0], SIDE_STYLES[0], SIDE_COLORS[0]],
        [SIDE_WIDTHS[1], SIDE_STYLES[1], SIDE_COLORS[1]],
        [SIDE_WIDTHS[2], SIDE_STYLES[2], SIDE_COLORS[2]],
        [SIDE_WIDTHS[3], SIDE_STYLES[3], SIDE_COLORS[3]],
    ];
    match name {
        "border" => &BORDER,
        "outline" => &["outline-width", "outline-style", "outline-color"],
        "background" => &["background-color", "background-image", "background-size", "background-position", "background-repeat", "background-gradient-to"],
        "border-radius" => &CORNERS,
        "border-width" => &SIDE_WIDTHS,
        "border-style" => &SIDE_STYLES,
        "border-color" => &SIDE_COLORS,
        _ => match name.strip_prefix("border-").and_then(|s| SIDES.iter().position(|x| *x == s)) {
            Some(i) => &SIDE[i],
            None => &[],
        },
    }
}

/// True for a shorthand that could not be taken apart: its value has a `var()`.
pub(crate) fn is_late(d: &Declaration) -> bool {
    d.value.contains("var(") && !covers(&d.name).is_empty()
}

/// `decls` with every shorthand taken apart (see [`expand`]). A shorthand
/// with `var()` or a value that cannot be read stays as it is: the cascade
/// hands it on, and its user calls [`expand`] with the final value.
pub fn expand_all(decls: &[Declaration], uses: Uses) -> Vec<Declaration> {
    let mut out = Vec::with_capacity(decls.len());
    for d in decls {
        match expand(&d.name, &d.value, uses) {
            Some(Ok(parts)) if !d.value.contains("var(") => out.extend(parts.into_iter().map(|(name, value)| Declaration { name: name.to_string(), value, important: d.important, pos: d.pos })),
            _ => out.push(d.clone()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(name: &str, value: &str, uses: Uses) -> Vec<(String, String)> {
        expand(name, value, uses).expect("a shorthand").expect("a good value").into_iter().map(|(n, v)| (n.to_string(), v)).collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    #[test]
    fn border() {
        assert_eq!(parts("border", "1px solid #ff0000", Uses::NONE), pairs(&[("border-width", "1px"), ("border-style", "solid"), ("border-color", "#ff0000")]));
        // any order; what is left out has the CSS start value
        assert_eq!(parts("border", "rgba(0, 0, 0, 0.5) dashed", Uses::NONE), pairs(&[("border-width", "3"), ("border-style", "dashed"), ("border-color", "rgba(0, 0, 0, 0.5)")]));
        assert_eq!(parts("border", "none", Uses::NONE), pairs(&[("border-width", "3"), ("border-style", "none")]));
        assert_eq!(parts("border", "thin dotted", Uses::NONE)[0].1, "1");
        assert!(expand("border", "1px 2px solid", Uses::NONE).unwrap().is_err());
        // the sides are taken back when some rule sets a side
        let all = parts("border", "2px solid red", Uses::ALL);
        assert_eq!(all.len(), 15);
        assert!(all.contains(&("border-left-width".into(), "auto".into())) && all.contains(&("border-top-color".into(), String::new())));
        assert_eq!(parts("border-bottom", "2px dotted blue", Uses::ALL), pairs(&[("border-bottom-width", "2px"), ("border-bottom-style", "dotted"), ("border-bottom-color", "blue")]));
        assert_eq!(parts("outline", "2px solid", Uses::ALL), pairs(&[("outline-width", "2px"), ("outline-style", "solid"), ("outline-color", "transparent")]));
    }

    #[test]
    fn values_for_all_sides() {
        assert!(expand("border-width", "1px", Uses::NONE).is_none());
        assert_eq!(parts("border-width", "1px", Uses::ALL).len(), 5);
        assert_eq!(parts("border-width", "1px 2px", Uses::NONE), pairs(&[("border-top-width", "1px"), ("border-right-width", "2px"), ("border-bottom-width", "1px"), ("border-left-width", "2px")]));
        assert_eq!(parts("border-color", "red rgb(0, 0, 0) blue", Uses::NONE)[3], ("border-left-color".to_string(), "rgb(0, 0, 0)".to_string()));
        assert_eq!(parts("border-style", "solid none dashed dotted", Uses::NONE)[2].1, "dashed");
        assert!(expand("border-width", "1 2 3 4 5", Uses::NONE).unwrap().is_err());
        assert!(expand("border-top-width", "1px", Uses::ALL).is_none());
        assert!(expand("color", "red", Uses::ALL).is_none());
    }

    #[test]
    fn border_radius() {
        assert!(expand("border-radius", "4px", Uses::NONE).is_none());
        assert_eq!(parts("border-radius", "4px", Uses::ALL), pairs(&[("border-radius", "4px"), ("border-top-left-radius", ""), ("border-top-right-radius", ""), ("border-bottom-right-radius", ""), ("border-bottom-left-radius", "")]));
        assert_eq!(parts("border-radius", "8px 0", Uses::NONE), pairs(&[("border-top-left-radius", "8px"), ("border-top-right-radius", "0"), ("border-bottom-right-radius", "8px"), ("border-bottom-left-radius", "0")]));
        assert_eq!(parts("border-radius", "20px / 10px", Uses::NONE)[0].1, "20px 10px");
        assert_eq!(parts("border-radius", "1 2 3 4 / 5 6", Uses::NONE), pairs(&[("border-top-left-radius", "1 5"), ("border-top-right-radius", "2 6"), ("border-bottom-right-radius", "3 5"), ("border-bottom-left-radius", "4 6")]));
        assert!(expand("border-radius", "1 / 2 / 3", Uses::NONE).unwrap().is_err());
    }

    #[test]
    fn background() {
        assert_eq!(parts("background", "#123456", Uses::NONE), pairs(&[("background-color", "#123456"), ("background-image", "none"), ("background-gradient-to", "transparent")]));
        let p = parts("background", "url(\"a b.png\") center / cover no-repeat, linear-gradient(to right, red, blue) rgba(0, 0, 0, 0.5)", Uses::NONE);
        assert_eq!(
            p,
            pairs(&[
                ("background-color", "rgba(0, 0, 0, 0.5)"),
                ("background-image", "url(\"a b.png\"), linear-gradient(to right, red, blue)"),
                ("background-size", "cover, auto"),
                ("background-position", "center, 0 0"),
                ("background-repeat", "no-repeat, repeat"),
                ("background-gradient-to", "transparent"),
            ])
        );
        assert_eq!(parts("background", "url(x.png) 10px 20px/30px auto repeat-x", Uses::NONE)[2].1, "30px auto");
        assert_eq!(parts("background", "none", Uses::NONE)[0].1, "transparent");
        // a color only in the last layer
        assert!(expand("background", "red, url(a.png)", Uses::NONE).unwrap().is_err());
    }

    #[test]
    fn rules_are_taken_apart_in_place() {
        let d = |name: &str, value: &str| Declaration { name: name.into(), value: value.into(), important: false, pos: crate::Pos::default() };
        let decls = [d("color", "red"), d("border", "1px solid red"), d("border-color", "blue"), d("border-top", "var(--line)")];
        let mut uses = Uses::NONE;
        uses.note(&decls);
        assert_eq!(uses, Uses { corners: false, sides: true });
        let out = expand_all(&decls, Uses::NONE);
        let names: Vec<&str> = out.iter().map(|d| d.name.as_str()).collect();
        // the later border-color still comes after the one of `border`; var() stays
        assert_eq!(names, ["color", "border-width", "border-style", "border-color", "border-color", "border-top"]);
        // keyframes: one frame with single corners spreads the others
        let mut frames = vec![(0.0, vec![d("border-radius", "4px"), d("border", "1px solid red")]), (1.0, vec![d("border-radius", "8px 0")])];
        expand_keyframes(&mut frames);
        let names: Vec<&str> = frames[0].1.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius", "border-width", "border-style", "border-color"]);
        assert!(frames[0].1[..4].iter().all(|d| d.value == "4px"));
        let mut frames = vec![(0.0, vec![d("border-radius", "4px")]), (1.0, vec![d("border-radius", "8px")])];
        expand_keyframes(&mut frames);
        assert_eq!(frames[0].1[0].name, "border-radius");
        let mut uses = Uses::NONE;
        uses.note(&[d("border-radius", "4px"), d("border-width", "1px")]);
        assert_eq!(uses, Uses::NONE);
        uses.note(&[d("border-radius", "4px 0")]);
        assert!(uses.corners && !uses.sides);
    }
}
