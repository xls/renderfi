//! CSS shorthands, turned into their longhand declarations when a sheet
//! is parsed (`flex: 1` becomes `flex-grow: 1; flex-shrink: 1; flex-basis:
//! 0%`), and the web's other names for values (`font-weight: 600`,
//! `align-items: start`).
//!
//! Some shorthands are properties of their own in renderfi: `margin`,
//! `padding`, `gap`, `overflow`, `grid-row`, `grid-column`, `transition`,
//! `animation`, and `border-width`, `border-style`, `border-color` and
//! `border-radius` (one value for all sides or corners). They stay one
//! declaration as long as no sheet uses one of their longhands (so old
//! sheets cost what they did); the rule index expands them when one does
//! (see [`families`]). The engine splits a value the property cannot hold
//! (`margin: 0 auto`, `border-radius: 8px 0`) with [`expand`] when it
//! reads it.
//!
//! `border`, `border-top` (and the other sides), `outline` and
//! `background` are plain shorthands. `border` sets `border-width`,
//! `border-style` and `border-color`, which the rule index may expand again.
//!
//! A shorthand with `var()` cannot be split before the variable is known.
//! Each longhand then holds the whole shorthand ([`PENDING`]); the cascade
//! splits it after the substitution ([`resolve_pending`]).

use crate::Declaration;

/// First char of a longhand value that still holds its whole shorthand:
/// `\x01<shorthand name>\x01<shorthand value>`.
pub(crate) const PENDING: char = '\u{1}';

/// A longhand value that still holds its whole shorthand: the shorthand's
/// name and its value as written (`None` for any other value).
pub fn pending_parts(value: &str) -> Option<(&str, &str)> {
    value.strip_prefix(PENDING)?.split_once(PENDING)
}

/// What [`expand`] did with a declaration.
#[derive(Debug, PartialEq, Eq)]
pub enum Expanded {
    /// Not a shorthand: the declaration stays as it is.
    No,
    /// The longhands were given to the callback.
    Yes,
    /// A shorthand with a value that cannot be read.
    Invalid,
}

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

/// The longhands of `transition`, in the order [`join_lists`] writes them.
pub const TRANSITION_LONGHANDS: [&str; 5] = ["transition-property", "transition-duration", "transition-timing-function", "transition-delay", "transition-behavior"];
/// The longhands of `animation`, in the order [`join_lists`] writes them
/// (the name last: a word that is no keyword is the name).
pub const ANIMATION_LONGHANDS: [&str; 8] = [
    "animation-duration",
    "animation-timing-function",
    "animation-delay",
    "animation-iteration-count",
    "animation-direction",
    "animation-fill-mode",
    "animation-play-state",
    "animation-name",
];
/// The longhands that `animation` sets back to their first values but
/// cannot set itself (CSS Animations 2): `animation: spin 1s` makes
/// `animation-timeline` auto again.
pub const ANIMATION_RESET_LONGHANDS: [&str; 4] = ["animation-composition", "animation-timeline", "animation-range-start", "animation-range-end"];
/// The first values of [`ANIMATION_RESET_LONGHANDS`].
pub const ANIMATION_RESET_DEFAULTS: [&str; 4] = ["replace", "auto", "normal", "normal"];
/// Every longhand of `animation`: [`ANIMATION_LONGHANDS`], then
/// [`ANIMATION_RESET_LONGHANDS`].
pub const ANIMATION_ALL: [&str; 12] = [
    "animation-duration",
    "animation-timing-function",
    "animation-delay",
    "animation-iteration-count",
    "animation-direction",
    "animation-fill-mode",
    "animation-play-state",
    "animation-name",
    "animation-composition",
    "animation-timeline",
    "animation-range-start",
    "animation-range-end",
];
/// The mark between the list of `animation` items and the lists of
/// [`ANIMATION_RESET_LONGHANDS`] in a value that [`join_lists`] made.
/// No CSS value has it.
pub const ANIMATION_EXTRAS: char = '\u{2}';

/// The shorthands that are also properties of their own, with their longhands.
const FAMILIES: [(&str, &[&str]); 15] = [
    ("margin", &["margin-top", "margin-right", "margin-bottom", "margin-left"]),
    ("padding", &["padding-top", "padding-right", "padding-bottom", "padding-left"]),
    ("gap", &["row-gap", "column-gap"]),
    ("overflow", &["overflow-x", "overflow-y"]),
    ("grid-row", &["grid-row-start", "grid-row-end"]),
    ("grid-column", &["grid-column-start", "grid-column-end"]),
    ("transition", &TRANSITION_LONGHANDS),
    ("animation", &ANIMATION_ALL),
    ("border-width", &["border-top-width", "border-right-width", "border-bottom-width", "border-left-width"]),
    ("border-style", &["border-top-style", "border-right-style", "border-bottom-style", "border-left-style"]),
    ("border-color", &["border-top-color", "border-right-color", "border-bottom-color", "border-left-color"]),
    ("border-radius", &["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"]),
    ("scroll-padding", &["scroll-padding-top", "scroll-padding-right", "scroll-padding-bottom", "scroll-padding-left"]),
    ("scroll-margin", &["scroll-margin-top", "scroll-margin-right", "scroll-margin-bottom", "scroll-margin-left"]),
    ("overscroll-behavior", &["overscroll-behavior-x", "overscroll-behavior-y"]),
];
/// The [`FAMILIES`] whose own property holds one value only: several
/// values (`border-radius: 8px 0`) always need the longhands.
const ONE_VALUE: std::ops::Range<usize> = 8..12;

/// Which of the [`FAMILIES`] must be expanded, as bits, given every
/// declaration of the sheets: a family whose longhand is declared
/// somewhere. (A shorthand whose value the property itself cannot hold,
/// like `margin: 0 auto`, is split by the engine when it reads the value:
/// with no longhand declared anywhere the result is the same.)
pub(crate) fn families<'a>(decls: impl Iterator<Item = &'a Declaration>) -> u16 {
    let mut mask = 0;
    for d in decls {
        for (i, (_, longhands)) in FAMILIES.iter().enumerate() {
            if longhands.contains(&d.name.as_str()) {
                mask |= 1 << i;
            }
        }
    }
    mask
}

/// The family (see [`families`]) whose shorthand `name` is.
pub(crate) fn family_of(name: &str) -> Option<usize> {
    FAMILIES.iter().position(|(n, _)| *n == name)
}

/// Is `name` a longhand, physical or logical, of the shorthand `short`
/// of the `FAMILIES`? (`border-inline-start-color` of `border-color`.)
pub fn is_longhand_of(short: &str, name: &str) -> bool {
    if family_longhands(short).contains(&name) {
        return true;
    }
    let side = |prefix: &str, suffix: &str| name.strip_prefix(prefix).and_then(|r| r.strip_suffix(suffix)).is_some_and(|s| matches!(s, "inline" | "block" | "inline-start" | "inline-end" | "block-start" | "block-end" | "start-start" | "start-end" | "end-start" | "end-end"));
    match short {
        "margin" | "padding" | "scroll-padding" | "scroll-margin" => side(&format!("{short}-"), ""),
        "border-width" | "border-style" | "border-color" | "border-radius" => side("border-", &short[6..]),
        "overflow" | "overscroll-behavior" => side(&format!("{short}-"), ""),
        _ => false,
    }
}

/// The longhands of a shorthand that is also a property of its own
/// (`margin`, `border-radius`, ...). Empty for other names.
pub fn family_longhands(name: &str) -> &'static [&'static str] {
    family_of(name).map_or(&[], |f| FAMILIES[f].1)
}

/// The shorthand of the `FAMILIES` whose physical longhand `name` is
/// (`padding` for `padding-top`).
pub fn family_shorthand(name: &str) -> Option<&'static str> {
    FAMILIES.iter().find(|(_, longhands)| longhands.contains(&name)).map(|(short, _)| *short)
}

/// The longhands of the shorthand `name`, one level down (`border` gives
/// `border-width`, `border-style` and `border-color`). None for a name
/// that is no shorthand.
pub fn shorthand_longhands(name: &str) -> Option<Vec<String>> {
    longhands(name)
}

/// `decls` with the shorthands of the families in `mask` (see
/// [`families`]) expanded. The other declarations stay as they are, and
/// so does a value that cannot be split: the property reports it.
pub(crate) fn expand_families(decls: &[Declaration], mask: u16) -> Vec<Declaration> {
    let mut out = Vec::with_capacity(decls.len());
    for d in decls {
        let whole = family_of(&d.name).is_none_or(|f| mask & (1 << f) == 0);
        if whole || expand_decl(d, &mut out) != Expanded::Yes {
            out.push(d.clone());
        }
    }
    out
}

/// Expand the families in the frames of one `@keyframes` block. A
/// property is blended between the frames that set it, so all frames must
/// name it the same way: when one frame sets a longhand (or several
/// values, for a property that holds one), every frame gets the longhands.
pub(crate) fn expand_keyframes(frames: &mut [(f32, Vec<Declaration>)]) {
    let decls = || frames.iter().flat_map(|(_, d)| d);
    let mut mask = families(decls());
    for d in decls() {
        if let Some(f) = family_of(&d.name).filter(|f| ONE_VALUE.contains(f))
            && tokens(&d.value, "/").len() > 1
        {
            mask |= 1 << f;
        }
    }
    if mask != 0 {
        frames.iter_mut().for_each(|(_, d)| *d = expand_families(d, mask));
    }
}

/// Split on whitespace outside parentheses and quotes. Each char of
/// `marks` (`/`, `,`) outside them is a token of its own.
fn tokens<'a>(value: &'a str, marks: &str) -> Vec<&'a str> {
    let (mut depth, mut quote, mut start) = (0u32, None, None);
    let mut out = Vec::new();
    for (i, c) in value.char_indices() {
        let plain = depth == 0 && quote.is_none();
        match c {
            _ if quote == Some(c) => quote = None,
            _ if quote.is_some() => {}
            '"' | '\'' => quote = Some(c),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        let mark = marks.contains(c);
        if plain && (c.is_whitespace() || mark) {
            if let Some(s) = start.take() {
                out.push(&value[s..i]);
            }
            if mark {
                out.push(&value[i..i + 1]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push(&value[s..]);
    }
    out
}

fn is_number(t: &str) -> bool {
    t.parse::<f32>().is_ok()
}

/// A CSS time: `200ms`, `1.5s`.
fn is_time(t: &str) -> bool {
    // (a time with math: `calc(3 * 50ms)`; the engine works it out)
    if ["calc(", "min(", "max(", "clamp("].iter().any(|f| t.starts_with(f)) && (t.contains("ms") || t.contains("s)") || t.contains("s ")) {
        return true;
    }
    let n = t.strip_suffix("ms").or_else(|| t.strip_suffix('s'));
    n.is_some_and(is_number)
}

/// A CSS easing function.
fn is_easing(t: &str) -> bool {
    matches!(t, "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end") || ["cubic-bezier(", "steps(", "linear("].iter().any(|f| t.starts_with(f))
}

/// Split on commas outside parentheses.
pub(crate) fn commas(value: &str) -> Vec<&str> {
    let (mut depth, mut start, mut out) = (0u32, 0, Vec::new());
    for (i, c) in value.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(value[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(value[start..].trim());
    out
}

/// One item of a `transition` or `animation` list, split into the values
/// of the longhands (in the order of [`TRANSITION_LONGHANDS`] or
/// [`ANIMATION_LONGHANDS`]). A word goes to the first longhand that takes
/// it and has none yet; for `animation` what is left is the name.
fn motion_item(transition: bool, item: &str) -> Option<Vec<&str>> {
    let mut v: Vec<Option<&str>> = vec![None; if transition { 5 } else { 8 }];
    fn set<'a>(v: &mut [Option<&'a str>], i: usize, t: &'a str) -> bool {
        let free = v[i].is_none();
        if free {
            v[i] = Some(t);
        }
        free
    }
    for t in tokens(item, "") {
        let taken = if transition {
            match t {
                _ if is_time(t) => set(&mut v, 1, t) || set(&mut v, 3, t),
                _ if is_easing(t) => set(&mut v, 2, t),
                "normal" | "allow-discrete" => set(&mut v, 4, t),
                _ => set(&mut v, 0, t),
            }
        } else {
            let keyword = match t {
                _ if is_time(t) => set(&mut v, 0, t) || set(&mut v, 2, t),
                _ if is_easing(t) => set(&mut v, 1, t),
                "infinite" => set(&mut v, 3, t),
                _ if is_number(t) || is_math(t) => set(&mut v, 3, t),
                "normal" | "reverse" | "alternate" | "alternate-reverse" => set(&mut v, 4, t),
                "none" | "forwards" | "backwards" | "both" => set(&mut v, 5, t),
                "running" | "paused" => set(&mut v, 6, t),
                _ => false,
            };
            keyword || set(&mut v, 7, t)
        };
        if !taken {
            return None;
        }
    }
    let defaults: &[&str] = if transition { &["all", "0s", "ease", "0s", "normal"] } else { &["0s", "ease", "0s", "1", "normal", "none", "running", "none"] };
    Some(v.iter().zip(defaults).map(|(v, d)| v.unwrap_or(d)).collect())
}

/// `transition` or `animation` (`shorthand`) as the values of its
/// longhands: `base` is the shorthand's value (or none), and `parts` are
/// longhands that replace their list. The lists are put together the CSS
/// way: there are as many items as `transition-property` (or
/// `animation-name`) has, and a shorter list repeats. Returns the
/// shorthand value that says the same, or `None` when `base` cannot be read.
pub fn join_lists(shorthand: &str, base: Option<&str>, parts: &[(&str, &str)]) -> Option<String> {
    let names: &[&str] = match shorthand {
        "transition" => &TRANSITION_LONGHANDS,
        "animation" => &ANIMATION_ALL,
        _ => return None,
    };
    let mut lists: Vec<String> = Vec::with_capacity(names.len());
    let base = base.filter(|b| !b.trim().is_empty()).unwrap_or(if shorthand == "transition" { "none" } else { "none 0s" });
    if expand(shorthand, base, &mut |_, v| lists.push(v)) != Expanded::Yes || lists.len() != names.len() {
        return None;
    }
    for (name, value) in parts {
        if let Some(i) = names.iter().position(|n| n == name) {
            lists[i] = value.trim().to_string();
        }
    }
    let lists: Vec<Vec<&str>> = lists.iter().map(|l| commas(l)).collect();
    // (the list that says how many there are: the property or the name)
    let count = lists[if shorthand == "transition" { 0 } else { 7 }].len();
    let own = if shorthand == "transition" { lists.len() } else { ANIMATION_LONGHANDS.len() };
    let items: Vec<String> = (0..count).map(|i| lists[..own].iter().map(|l| l[i % l.len()]).collect::<Vec<_>>().join(" ")).collect();
    let mut out = items.join(", ");
    // The longhands the shorthand cannot hold (`animation-timeline`):
    // after a mark, list by list, only when one is not at its first value.
    let extras = &lists[own..];
    if extras.iter().zip(ANIMATION_RESET_DEFAULTS).any(|(l, d)| l.iter().any(|v| *v != d)) {
        for l in extras {
            out.push(ANIMATION_EXTRAS);
            out.push_str(&(0..count).map(|i| l[i % l.len()]).collect::<Vec<_>>().join(", "));
        }
    }
    Some(out)
}

/// A name of a part of a view timeline (`animation-range: entry`).
pub fn is_range_name(t: &str) -> bool {
    matches!(t, "cover" | "contain" | "entry" | "exit" | "entry-crossing" | "exit-crossing")
}

/// One item of `animation-range`: the values of `animation-range-start`
/// and `animation-range-end`. A name alone covers its whole part
/// (`entry` is `entry 0%` to `entry 100%`); an end that is left out is
/// `normal`, or the end of the start's part.
fn range_item(item: &str) -> Option<(String, String)> {
    let t = tokens(item, "");
    // (one edge from `t[*i]` on: its text, and its part's name)
    let edge = |i: &mut usize| -> Option<(String, Option<&str>)> {
        let first = *t.get(*i)?;
        *i += 1;
        if !is_range_name(first) {
            return Some((first.to_string(), None));
        }
        match t.get(*i).filter(|x| !is_range_name(x) && **x != "normal") {
            Some(lp) => {
                *i += 1;
                Some((format!("{first} {lp}"), Some(first)))
            }
            None => Some((format!("{first} 0%"), Some(first))),
        }
    };
    let mut i = 0;
    let (start, name) = edge(&mut i)?;
    let end = match t.get(i) {
        Some(_) => {
            let (end, end_name) = edge(&mut i)?;
            // (a name alone at the end is its 100%)
            match end_name {
                Some(n) if end == format!("{n} 0%") && t.get(i - 1) == Some(&n) => format!("{n} 100%"),
                _ => end,
            }
        }
        None => name.map_or_else(|| "normal".to_string(), |n| format!("{n} 100%")),
    };
    (i == t.len()).then_some((start, end))
}

/// The web's other names for alignment values, in renderfi's.
fn align_value<'a>(name: &str, v: &'a str) -> &'a str {
    let own = matches!(name, "align-self" | "justify-self");
    match v {
        // (an absolutely positioned box tells them apart: its own
        // direction, and left and right on the inline axis)
        "self-start" | "self-end" if own => v,
        "left" | "right" if name == "justify-self" => v,
        // (`safe` and `unsafe` matter to an absolutely positioned box)
        "safe start" | "safe flex-start" | "safe self-start" if own => "safe-flex-start",
        "safe end" | "safe flex-end" | "safe self-end" if own => "safe-flex-end",
        "safe center" if own => "safe-center",
        "unsafe start" | "unsafe flex-start" | "unsafe self-start" if own => "unsafe-flex-start",
        "unsafe end" | "unsafe flex-end" | "unsafe self-end" if own => "unsafe-flex-end",
        "unsafe center" if own => "unsafe-center",
        "last baseline" if own => "last-baseline",
        "start" | "self-start" | "left" => "flex-start",
        "end" | "self-end" | "right" => "flex-end",
        "normal" => match name {
            "justify-content" => "normal",
            "align-self" | "justify-self" => "auto",
            _ => "stretch",
        },
        v => v,
    }
}

/// `font-weight` as renderfi has it: `normal`, `bold` or a whole number
/// from 1 to 1000 (any weight: a variable font has them all).
fn weight(v: &str) -> Option<String> {
    match v {
        "normal" | "lighter" => Some("normal".to_string()),
        "bold" | "bolder" => Some("bold".to_string()),
        n => n.parse::<f32>().ok().filter(|n| (1.0..=1000.0).contains(n)).map(|n| (n.round() as u32).to_string()),
    }
}

/// Can `t` be the size in the `font` shorthand: a number, a length, a
/// math function or a size keyword.
fn font_size_like(t: &str) -> bool {
    t.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        || is_math(t)
        || t.starts_with("var(")
        || matches!(t, "xx-small" | "x-small" | "small" | "medium" | "large" | "x-large" | "xx-large" | "xxx-large" | "smaller" | "larger")
}

/// Is `t` a math function of CSS (`calc()`, `round()`, `sin()` ...) or
/// `env()`: a value that can be a length or a number.
fn is_math(t: &str) -> bool {
    const NAMES: [&str; 23] = ["calc", "min", "max", "clamp", "round", "mod", "rem", "abs", "sign", "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "pow", "sqrt", "hypot", "log", "exp", "env", "-webkit-calc"];
    t.split_once('(').is_some_and(|(name, _)| NAMES.iter().any(|n| n.eq_ignore_ascii_case(name)))
}

/// A size or place of a background or mask: a length (with any unit), a
/// percentage, a number, or a math function (`calc()`, `min()`, `clamp()`).
fn is_place_length(t: &str) -> bool {
    let end = t.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').len();
    let (number, unit) = t.split_at(end);
    is_math(t) || (!number.is_empty() && number.parse::<f32>().is_ok() && unit.chars().all(|c| c.is_ascii_alphabetic() || c == '%') && unit.len() <= 4)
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
        _ => ((is_length(t) && !t.ends_with('%')) || is_math(t)).then_some(t),
    }
}

fn line_style(t: &str) -> Option<&'static str> {
    ["none", "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset"].into_iter().find(|s| t.eq_ignore_ascii_case(s)).or(t.eq_ignore_ascii_case("hidden").then_some("none"))
}

/// `width style color` in any order, each at most once. What is left out
/// has its CSS start value: a width of 3 (`medium`) and the style `none`.
/// The color is `None` when left out. `auto` is a style of an outline only.
fn line<'a>(t: &[&'a str], outline: bool) -> Option<(&'a str, &'static str, Option<&'a str>)> {
    let (mut width, mut style, mut color) = (None, None, None);
    for tok in t {
        let slot_taken = if let Some(w) = line_width(tok) {
            width.replace(w).is_some()
        } else if let Some(s) = line_style(tok).or((outline && tok.eq_ignore_ascii_case("auto")).then_some("auto")) {
            style.replace(s).is_some()
        } else {
            color.replace(*tok).is_some()
        };
        if slot_taken {
            return None;
        }
    }
    Some((width.unwrap_or("3"), style.unwrap_or("none"), color))
}

/// One to four values as top, right, bottom, left (or the four corners
/// from the top left, clockwise), the CSS way.
fn four<'a>(t: &[&'a str]) -> Option<[&'a str; 4]> {
    match *t {
        [a] => Some([a, a, a, a]),
        [a, b] => Some([a, b, a, b]),
        [a, b, c] => Some([a, b, c, b]),
        [a, b, c, d] => Some([a, b, c, d]),
        _ => None,
    }
}

/// `background`: layers separated by commas, each an image, a place
/// (`/` a size) and a repeat in any order; the last layer may have the
/// color. The values are in the order of the longhands of `background`.
/// Without a picture the size, place and repeat are left out.
fn background(value: &str) -> Option<[Option<String>; 9]> {
    let t = tokens(value, ",/");
    let layers: Vec<&[&str]> = t.split(|x| *x == ",").collect();
    let (mut images, mut sizes, mut places, mut repeats) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut origins, mut clips, mut attach) = (Vec::new(), Vec::new(), Vec::new());
    let mut any_attach = false;
    let mut any_box = false;
    let mut color = None;
    let last = layers.len() - 1;
    for (i, layer) in layers.iter().enumerate() {
        let (mut image, mut repeat, mut place, mut size) = (None, Vec::new(), Vec::new(), Vec::new());
        let mut moves = None;
        // one box: origin and clip; two: origin, then clip
        let mut boxes: Vec<String> = Vec::new();
        let mut in_size = false;
        for tok in *layer {
            let low = tok.to_ascii_lowercase();
            if *tok == "/" {
                in_size = true;
            } else if low.ends_with(')') && (low.starts_with("url(") || low.contains("gradient(") || low.contains("image-set(") || low.contains("cross-fade(")) || low == "none" {
                if image.replace(*tok).is_some() {
                    return None;
                }
            } else if matches!(low.as_str(), "scroll" | "fixed" | "local") && moves.is_none() {
                moves = Some(low);
            } else if matches!(low.as_str(), "repeat" | "no-repeat" | "repeat-x" | "repeat-y" | "space" | "round") {
                repeat.push(low);
            } else if matches!(low.as_str(), "border-box" | "padding-box" | "content-box" | "text") && boxes.len() < 2 {
                boxes.push(low);
            } else if in_size && (is_place_length(tok) || matches!(low.as_str(), "auto" | "cover" | "contain")) {
                size.push(low);
            } else if is_place_length(tok) || matches!(low.as_str(), "left" | "right" | "top" | "bottom" | "center") {
                place.push(low);
            } else if i == last && color.is_none() {
                color = Some(tok.to_string());
            } else {
                return None;
            }
        }
        images.push(image.unwrap_or("none"));
        sizes.push(if size.is_empty() { "auto".to_string() } else { size.join(" ") });
        places.push(if place.is_empty() { "0 0".to_string() } else { place.join(" ") });
        repeats.push(if repeat.is_empty() { "repeat".to_string() } else { repeat.join(" ") });
        any_box |= !boxes.is_empty();
        any_attach |= moves.is_some();
        attach.push(moves.unwrap_or_else(|| "scroll".to_string()));
        let origin = boxes.first().filter(|b| *b != "text").cloned().unwrap_or_else(|| "padding-box".to_string());
        clips.push(boxes.last().cloned().unwrap_or_else(|| "border-box".to_string()));
        origins.push(origin);
    }
    let color = Some(color.unwrap_or_else(|| "transparent".to_string()));
    // (the old two color gradient is a background too)
    let gradient_to = Some("none".to_string());
    // (only when a box is written: most backgrounds stay two declarations)
    let (origins, clips) = if any_box { (Some(origins.join(", ")), Some(clips.join(", "))) } else { (None, None) };
    let attach = any_attach.then(|| attach.join(", "));
    if images.iter().all(|i| *i == "none") {
        return Some([color, Some("none".to_string()), None, None, None, gradient_to, origins, clips, attach]);
    }
    Some([color, Some(images.join(", ")), Some(sizes.join(", ")), Some(places.join(", ")), Some(repeats.join(", ")), gradient_to, origins, clips, attach])
}

/// `border-image` (and `mask-border` with `mask`): a picture, the slice
/// (`/` the width, `/` the outset), the repeat words (and for a mask the
/// mode word), the picture and the repeat in any place. The values are in
/// the order of the longhands.
fn border_image(value: &str, mask: bool) -> Option<Vec<String>> {
    let (mut source, mut repeat, mut mode, mut rest) = (None, Vec::new(), None, Vec::new());
    for tok in tokens(value, "/") {
        let low = tok.to_ascii_lowercase();
        if low == "none" || low.ends_with(')') && (low.starts_with("url(") || low.contains("gradient(") || low.contains("image-set(") || low.starts_with("cross-fade(")) {
            if source.replace(tok.to_string()).is_some() {
                return None;
            }
        } else if matches!(low.as_str(), "stretch" | "repeat" | "round" | "space") {
            repeat.push(low);
        } else if mask && matches!(low.as_str(), "alpha" | "luminance") && mode.is_none() {
            mode = Some(low);
        } else {
            rest.push(tok);
        }
    }
    if repeat.len() > 2 {
        return None;
    }
    // the slice, then `/` the width, then `/` the outset
    let mut parts = rest.split(|t| *t == "/");
    let slice = parts.next().unwrap_or_default().join(" ");
    let width = parts.next().map(|p| p.join(" ")).unwrap_or_default();
    let outset = parts.next().map(|p| p.join(" ")).unwrap_or_default();
    if parts.next().is_some() || (slice.is_empty() && !rest.is_empty()) {
        return None;
    }
    let pick = |v: String, default: &str| if v.is_empty() { default.to_string() } else { v };
    let mut out = vec![
        source.unwrap_or_else(|| "none".to_string()),
        pick(slice, if mask { "0" } else { "100%" }),
        pick(width, if mask { "auto" } else { "1" }),
        pick(outset, "0"),
        pick(repeat.join(" "), "stretch"),
    ];
    if mask {
        out.push(mode.unwrap_or_else(|| "alpha".to_string()));
    }
    Some(out)
}

/// `mask`: layers separated by commas, each a picture, a place (`/` a
/// size), a repeat, one or two boxes (origin, then clip; `no-clip` is a
/// clip), a composite word and a mode word, in any order. The values are
/// in the order of the longhands of `mask`.
fn mask(value: &str) -> Option<[String; 8]> {
    let mut lists: [Vec<String>; 8] = Default::default();
    for layer in crate::css::split_top_level(value, ',') {
        let (mut boxes, mut composite, mut mode, mut rest) = (Vec::new(), None, None, Vec::new());
        for tok in tokens(layer, "/") {
            let low = tok.to_ascii_lowercase();
            match low.as_str() {
                "border-box" | "padding-box" | "content-box" | "fill-box" | "stroke-box" | "view-box" | "no-clip" if boxes.len() < 2 => boxes.push(low),
                "add" | "subtract" | "intersect" | "exclude" if composite.is_none() => composite = Some(low),
                "alpha" | "luminance" | "match-source" if mode.is_none() => mode = Some(low),
                _ => rest.push(tok),
            }
        }
        let [color, image, size, place, repeat, ..] = background(&rest.join(" "))?;
        if color.as_deref() != Some("transparent") {
            return None;
        }
        // one box is the origin and the clip (`no-clip` only the clip)
        let origin = boxes.first().filter(|b| *b != "no-clip").cloned().unwrap_or_else(|| "border-box".to_string());
        let clip = boxes.last().cloned().unwrap_or_else(|| "border-box".to_string());
        if boxes.len() == 2 && boxes[0] == "no-clip" {
            return None;
        }
        let parts = [image.unwrap_or_else(|| "none".to_string()), place.unwrap_or_else(|| "0 0".to_string()), size.unwrap_or_else(|| "auto".to_string()), repeat.unwrap_or_else(|| "repeat".to_string()), origin, clip, composite.unwrap_or_else(|| "add".to_string()), mode.unwrap_or_else(|| "match-source".to_string())];
        for (list, part) in lists.iter_mut().zip(parts) {
            list.push(part);
        }
    }
    Some(lists.map(|l| l.join(", ")))
}

/// The longhands a shorthand sets, whatever its value (for a value that
/// waits for a `var()`).
pub(crate) fn longhands(name: &str) -> Option<Vec<String>> {
    let sides = |prefix: &str| SIDES.iter().map(|s| format!("{prefix}{s}")).collect();
    let list = |names: &[&str]| names.iter().map(|n| n.to_string()).collect();
    Some(match name {
        "margin" => sides("margin-"),
        "padding" => sides("padding-"),
        "inset" => sides(""),
        "scroll-padding" => sides("scroll-padding-"),
        "scroll-margin" => sides("scroll-margin-"),
        "scroll-padding-inline" => list(&["scroll-padding-inline-start", "scroll-padding-inline-end"]),
        "scroll-margin-inline" => list(&["scroll-margin-inline-start", "scroll-margin-inline-end"]),
        "scroll-padding-block" => list(&["scroll-padding-top", "scroll-padding-bottom"]),
        "scroll-margin-block" => list(&["scroll-margin-top", "scroll-margin-bottom"]),
        "overscroll-behavior" => list(&["overscroll-behavior-x", "overscroll-behavior-y"]),
        "margin-inline" => list(&["margin-inline-start", "margin-inline-end"]),
        "padding-inline" => list(&["padding-inline-start", "padding-inline-end"]),
        "margin-block" => list(&["margin-block-start", "margin-block-end"]),
        "padding-block" => list(&["padding-block-start", "padding-block-end"]),
        "inset-block" => list(&["inset-block-start", "inset-block-end"]),
        "inset-inline" => list(&["inset-inline-start", "inset-inline-end"]),
        // (the logical sides of the border: they follow direction and writing-mode)
        "border-block" => list(&["border-block-start-width", "border-block-start-style", "border-block-start-color", "border-block-end-width", "border-block-end-style", "border-block-end-color"]),
        "border-inline" => list(&["border-inline-start-width", "border-inline-start-style", "border-inline-start-color", "border-inline-end-width", "border-inline-end-style", "border-inline-end-color"]),
        "border-block-start" | "border-block-end" | "border-inline-start" | "border-inline-end" => list(&["width", "style", "color"]).iter().map(|part| format!("{name}-{part}")).collect(),
        "border-block-width" | "border-block-style" | "border-block-color" | "border-inline-width" | "border-inline-style" | "border-inline-color" => {
            let (axis, part) = name.rsplit_once('-')?;
            vec![format!("{axis}-start-{part}"), format!("{axis}-end-{part}")]
        }
        "flex" => list(&["flex-grow", "flex-shrink", "flex-basis"]),
        "flex-flow" => list(&["flex-direction", "flex-wrap"]),
        "gap" => list(&["row-gap", "column-gap"]),
        "grid-area" => list(&["grid-row", "grid-column"]),
        "grid-row" => list(&["grid-row-start", "grid-row-end"]),
        "grid-column" => list(&["grid-column-start", "grid-column-end"]),
        "transition" => list(&TRANSITION_LONGHANDS),
        "animation" => list(&ANIMATION_ALL),
        "animation-range" => list(&["animation-range-start", "animation-range-end"]),
        "offset" => list(&["offset-position", "offset-path", "offset-distance", "offset-rotate", "offset-anchor"]),
        "scroll-timeline" => list(&["scroll-timeline-name", "scroll-timeline-axis"]),
        "view-timeline" => list(&["view-timeline-name", "view-timeline-axis", "view-timeline-inset"]),
        "grid-template" => list(&["grid-template-rows", "grid-template-columns", "grid-template-areas"]),
        "place-items" => list(&["align-items", "justify-items"]),
        "place-content" => list(&["align-content", "justify-content"]),
        "place-self" => list(&["align-self", "justify-self"]),
        "overflow" => list(&["overflow-x", "overflow-y"]),
        "border-width" | "border-style" | "border-color" | "border-radius" => list(family_longhands(name)),
        "border" => list(&["border-width", "border-style", "border-color"]),
        "border-top" | "border-right" | "border-bottom" | "border-left" => list(&["width", "style", "color"]).iter().map(|part| format!("{name}-{part}")).collect(),
        "outline" => list(&["outline-width", "outline-style", "outline-color"]),
        "background" => list(&["background-color", "background-image", "background-size", "background-position", "background-repeat", "background-gradient-to", "background-origin", "background-clip", "background-attachment"]),
        "font" => list(&["font-style", "font-weight", "font-size", "line-height", "font-family", "font-variant-caps", "font-stretch"]),
        "font-variant" => list(&["font-variant-ligatures", "font-variant-caps", "font-variant-numeric", "font-variant-east-asian", "font-variant-alternates", "font-variant-position"]),
        "font-synthesis" => list(&["font-synthesis-weight", "font-synthesis-style", "font-synthesis-small-caps"]),
        "list-style" => list(&["list-style-type", "list-style-position", "list-style-image"]),
        "border-image" => list(&["border-image-source", "border-image-slice", "border-image-width", "border-image-outset", "border-image-repeat"]),
        "mask-border" => list(&["mask-border-source", "mask-border-slice", "mask-border-width", "mask-border-outset", "mask-border-repeat", "mask-border-mode"]),
        "mask" => list(&["mask-image", "mask-position", "mask-size", "mask-repeat", "mask-origin", "mask-clip", "mask-composite", "mask-mode"]),
        "columns" => list(&["column-width", "column-count"]),
        "container" => list(&["container-name", "container-type"]),
        "column-rule" => list(&["column-rule-width", "column-rule-style", "column-rule-color"]),
        "text-decoration" => list(&["text-decoration-line", "text-decoration-style", "text-decoration-color", "text-decoration-thickness"]),
        "white-space" => list(&["white-space-collapse", "text-wrap-mode"]),
        "text-wrap" => list(&["text-wrap-mode", "text-wrap-style"]),
        "text-box" => list(&["text-box-trim", "text-box-edge"]),
        "position-try" => list(&["position-try-order", "position-try-fallbacks"]),
        _ => return None,
    })
}

/// The longhands of shorthand `name`, a shorthand among them taken apart
/// too (`border`: the widths, styles and colors of the four sides). Empty
/// for a name that is no shorthand. (For `transition: background 1s`.)
pub fn all_longhands(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for n in longhands(name).unwrap_or_default() {
        match longhands(&n) {
            Some(_) if n != name => out.extend(all_longhands(&n)),
            _ => out.push(n),
        }
    }
    out
}

/// One name for another (the logical names of one side).
fn alias(name: &str) -> Option<&'static str> {
    Some(match name {
        "scroll-padding-block-start" => "scroll-padding-top",
        "scroll-padding-block-end" => "scroll-padding-bottom",
        "scroll-margin-block-start" => "scroll-margin-top",
        "scroll-margin-block-end" => "scroll-margin-bottom",
        "overscroll-behavior-inline" => "overscroll-behavior-x",
        "overscroll-behavior-block" => "overscroll-behavior-y",
        // (the old name)
        "word-wrap" => "overflow-wrap",
        "-webkit-line-clamp" => "line-clamp",
        // (the new name of `font-stretch`)
        "font-width" => "font-stretch",
        // (the `-webkit-` names that web CSS still writes for a standard property)
        "-webkit-background-clip" => "background-clip",
        "-webkit-backdrop-filter" => "backdrop-filter",
        "-webkit-backface-visibility" => "backface-visibility",
        "-webkit-mask-image" => "mask-image",
        "-webkit-mask-size" => "mask-size",
        "-webkit-mask-position" => "mask-position",
        "-webkit-mask-repeat" => "mask-repeat",
        "-webkit-mask-clip" => "mask-clip",
        "-webkit-mask-origin" => "mask-origin",
        "-webkit-mask-composite" => "mask-composite",
        "-webkit-box-decoration-break" => "box-decoration-break",
        "-webkit-box-shadow" => "box-shadow",
        "-webkit-transform" => "transform",
        "-webkit-transform-origin" => "transform-origin",
        "-webkit-transform-style" => "transform-style",
        "-webkit-perspective" => "perspective",
        "-webkit-perspective-origin" => "perspective-origin",
        "-webkit-transition" => "transition",
        "-webkit-transition-property" => "transition-property",
        "-webkit-transition-duration" => "transition-duration",
        "-webkit-transition-timing-function" => "transition-timing-function",
        "-webkit-transition-delay" => "transition-delay",
        "-webkit-animation" => "animation",
        "-webkit-animation-name" => "animation-name",
        "-webkit-animation-duration" => "animation-duration",
        "-webkit-animation-timing-function" => "animation-timing-function",
        "-webkit-animation-delay" => "animation-delay",
        "-webkit-animation-iteration-count" => "animation-iteration-count",
        "-webkit-animation-direction" => "animation-direction",
        "-webkit-animation-fill-mode" => "animation-fill-mode",
        "-webkit-animation-play-state" => "animation-play-state",
        "-webkit-border-radius" => "border-radius",
        "-webkit-border-top-left-radius" => "border-top-left-radius",
        "-webkit-border-top-right-radius" => "border-top-right-radius",
        "-webkit-border-bottom-left-radius" => "border-bottom-left-radius",
        "-webkit-border-bottom-right-radius" => "border-bottom-right-radius",
        "-webkit-filter" => "filter",
        "-webkit-clip-path" => "clip-path",
        "-webkit-hyphens" => "hyphens",
        "-webkit-box-sizing" => "box-sizing",
        "-webkit-column-count" => "column-count",
        "-webkit-column-gap" => "column-gap",
        "-webkit-column-width" => "column-width",
        "-webkit-column-rule" => "column-rule",
        "-webkit-flex" => "flex",
        "-webkit-flex-direction" => "flex-direction",
        "-webkit-flex-wrap" => "flex-wrap",
        "-webkit-flex-flow" => "flex-flow",
        "-webkit-flex-grow" => "flex-grow",
        "-webkit-flex-shrink" => "flex-shrink",
        "-webkit-flex-basis" => "flex-basis",
        "-webkit-align-items" => "align-items",
        "-webkit-align-self" => "align-self",
        "-webkit-align-content" => "align-content",
        "-webkit-justify-content" => "justify-content",
        "-webkit-order" => "order",
        "-webkit-user-select" => "user-select",
        "-webkit-appearance" => "appearance",
        // (it fills the glyphs: renderfi takes it as the text color)
        "-webkit-text-fill-color" => "color",
        // (the web's names of renderfi's `font-smooth`; `expand` maps the values)
        "font-smoothing" | "-webkit-font-smoothing" | "-moz-osx-font-smoothing" => "font-smooth",
        _ => return None,
    })
}

/// The web's values of `font-smoothing` for `font-smooth`: `antialiased`
/// is grayscale, `subpixel-antialiased` is subpixel. Other values stay.
fn smoothing_value(value: &str) -> String {
    match value.to_ascii_lowercase().as_str() {
        "antialiased" => "grayscale".to_string(),
        "subpixel-antialiased" => "subpixel".to_string(),
        _ => value.to_string(),
    }
}

/// The web's `grid-auto-flow` (`dense`, `row dense`, `dense column`) as
/// renderfi's one word (`row-dense`). `None`: the value is not of that form,
/// so it stays as it is (`row`, `column`, `row-dense`, a `var()`, an error).
fn auto_flow_value(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    let axis = match words.as_slice() {
        ["dense"] => "row",
        [axis @ ("row" | "column"), "dense"] | ["dense", axis @ ("row" | "column")] => axis,
        _ => return None,
    };
    Some(format!("{axis}-dense"))
}

/// Expand the declaration `name: value` (name in lowercase). The
/// longhands go to `out` as (name, value). Also gives a value its
/// renderfi form where the web has other names (`font-weight: 600`,
/// `align-items: start`): then `out` gets the same name with the new value.
///
/// The logical sides (`margin-block`, `border-inline-start`, ...) become
/// logical longhands: the engine puts them on the physical sides when it
/// knows `direction` and `writing-mode`.
pub fn expand(name: &str, value: &str, out: &mut dyn FnMut(&str, String)) -> Expanded {
    let value = value.trim();
    if name == "-webkit-mask" {
        return expand("mask", value, out);
    }
    if name == "-webkit-border-image" {
        return expand("border-image", value, out);
    }
    // the old box of `-webkit-line-clamp`: `display: -webkit-box` with
    // `-webkit-box-orient: vertical` is a block that `line-clamp` cuts
    if name == "-webkit-box-orient" {
        return Expanded::Yes;
    }
    // `-webkit-user-drag: none` keeps a browser from lifting a picture or a
    // link on a desktop drag. renderfi starts a drag only on a node that is
    // `draggable` (or has on-drag), so pictures and links never lift: the
    // declaration has nothing to do
    if name == "-webkit-user-drag" {
        return Expanded::Yes;
    }
    // These ask a phone's browser to leave out things renderfi never draws:
    // the tap highlight, the callout on a long press of a picture or a
    // link, the text zoom after the device turns, and the old iOS switch
    // for momentum scrolling (every scroller glides here). Read, nothing
    // to do
    if matches!(name, "-webkit-tap-highlight-color" | "-webkit-touch-callout" | "-webkit-text-size-adjust" | "text-size-adjust" | "-webkit-overflow-scrolling") {
        return Expanded::Yes;
    }
    if name == "display" && value.contains(char::is_whitespace) {
        return match display_pair(value) {
            Some(v) => {
                out(name, v.to_string());
                Expanded::Yes
            }
            None => Expanded::No,
        };
    }
    if name == "display" && (value.eq_ignore_ascii_case("-webkit-box") || value.eq_ignore_ascii_case("-webkit-inline-box")) {
        out(name, if value.eq_ignore_ascii_case("-webkit-box") { "block" } else { "inline-block" }.to_string());
        return Expanded::Yes;
    }
    if let Some(to) = alias(name) {
        if to == "font-smooth" {
            out(to, smoothing_value(value));
            return Expanded::Yes;
        }
        // (a shorthand under its other name splits as it does there)
        return match expand(to, value, out) {
            Expanded::No => {
                out(to, value.to_string());
                Expanded::Yes
            }
            r => r,
        };
    }
    if name == "grid-auto-flow" {
        return match auto_flow_value(value) {
            Some(v) => {
                out(name, v);
                Expanded::Yes
            }
            None => Expanded::No,
        };
    }
    if matches!(name, "align-items" | "align-self" | "align-content" | "justify-content" | "justify-items" | "justify-self") {
        let mapped = align_value(name, value);
        if mapped == value {
            return Expanded::No;
        }
        out(name, mapped.to_string());
        return Expanded::Yes;
    }
    // (`from-font` is what `auto` does here)
    if matches!(name, "text-decoration-thickness" | "text-underline-offset") && value.eq_ignore_ascii_case("from-font") {
        out(name, "auto".to_string());
        return Expanded::Yes;
    }
    // (`max-width: none`, `letter-spacing: normal`: the first value, which
    // the engine writes another way)
    if matches!(name, "max-width" | "max-height" | "max-inline-size" | "max-block-size") && value.eq_ignore_ascii_case("none") {
        out(name, "auto".to_string());
        return Expanded::Yes;
    }
    if matches!(name, "letter-spacing" | "word-spacing") && value.eq_ignore_ascii_case("normal") {
        out(name, "0".to_string());
        return Expanded::Yes;
    }
    if name == "font-weight" {
        return match weight(value) {
            Some(w) if w == value => Expanded::No,
            Some(w) => {
                out(name, w);
                Expanded::Yes
            }
            None => Expanded::No, // (a var(), or an error the property reports)
        };
    }
    let Some(names) = longhands(name) else { return Expanded::No };
    // the keywords every property takes go to every longhand, and so
    // does a value that still waits for the shorthand above this one
    if crate::css_wide(value).is_some() || value.starts_with(PENDING) {
        for n in &names {
            out(n, value.to_string());
        }
        return Expanded::Yes;
    }
    if has_var(value) || reads_node(value) {
        for n in &names {
            out(n, format!("{PENDING}{name}{PENDING}{value}"));
        }
        return Expanded::Yes;
    }
    match split(name, value, &names, out) {
        Some(()) => Expanded::Yes,
        None => Expanded::Invalid,
    }
}

/// The values of the longhands `names` of shorthand `name`, from `value`.
fn split(name: &str, value: &str, names: &[String], out: &mut dyn FnMut(&str, String)) -> Option<()> {
    let t = tokens(value, if matches!(name, "font" | "grid-area" | "grid-template" | "grid-row" | "grid-column" | "border-radius") { "/" } else { "" });
    if t.is_empty() {
        return None;
    }
    let mut set = |i: usize, v: &str| out(&names[i], v.to_string());
    match name {
        // one to four values: all; top-bottom, left-right; top, sides, bottom; each
        "margin" | "padding" | "inset" | "border-width" | "border-style" | "border-color" | "scroll-padding" | "scroll-margin" => {
            four(&t)?.iter().enumerate().for_each(|(i, v)| set(i, v));
        }
        // the corners from the top left, clockwise; after a `/` how far
        // each goes down (a quarter of an ellipse)
        "border-radius" => {
            let mut halves = t.split(|x| *x == "/");
            let across = four(halves.next()?)?;
            let down = halves.next().map_or(Some(across), four)?;
            if halves.next().is_some() {
                return None;
            }
            for (i, (a, d)) in across.iter().zip(down).enumerate() {
                out(&names[i], if *a == d { a.to_string() } else { format!("{a} {d}") });
            }
        }
        // a width, a style and a color; a border without a color has
        // the text color (`currentcolor`), an outline too (transparent)
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" | "border-block-start" | "border-block-end" | "border-inline-start" | "border-inline-end" | "outline" => {
            let (width, style, color) = line(&t, name == "outline")?;
            set(0, width);
            set(1, style);
            match color {
                Some(c) => set(2, c),
                None if name == "outline" => set(2, "transparent"),
                None => set(2, "currentcolor"),
            }
        }
        "border-image" | "mask-border" => {
            for (n, v) in names.iter().zip(border_image(value, name == "mask-border")?) {
                out(n, v);
            }
        }
        "mask" => {
            for (n, v) in names.iter().zip(mask(value)?) {
                out(n, v);
            }
        }
        "background" => {
            for (n, v) in names.iter().zip(background(value)?) {
                if let Some(v) = v {
                    out(n, v);
                }
            }
        }
        // both sides of an axis: a width, a style and a color
        "border-block" | "border-inline" => {
            let (width, style, color) = line(&t, false)?;
            for at in [0, 3] {
                set(at, width);
                set(at + 1, style);
                set(at + 2, color.unwrap_or("currentcolor"));
            }
        }
        // one or two values: start, end
        "margin-inline" | "padding-inline" | "margin-block" | "padding-block" | "inset-block" | "inset-inline" | "overflow" | "scroll-padding-inline" | "scroll-margin-inline" | "scroll-padding-block" | "scroll-margin-block" | "overscroll-behavior" | "border-block-width" | "border-block-style" | "border-block-color" | "border-inline-width" | "border-inline-style" | "border-inline-color" => {
            if t.len() > 2 {
                return None;
            }
            set(0, t[0]);
            set(1, t.get(1).unwrap_or(&t[0]));
        }
        // row gap, then column gap
        "gap" => {
            if t.len() > 2 {
                return None;
            }
            set(0, t[0]);
            set(1, t.get(1).unwrap_or(&t[0]));
        }
        // an order (optional), then the list of fallbacks
        "position-try" => {
            let order = ["normal", "most-width", "most-height", "most-block-size", "most-inline-size"];
            let rest = match order.iter().find(|o| t[0].eq_ignore_ascii_case(o)) {
                Some(o) => {
                    set(0, o);
                    value.trim_start()[o.len()..].trim()
                }
                None => {
                    set(0, "normal");
                    value
                }
            };
            if rest.is_empty() {
                return None;
            }
            set(1, rest);
        }
        "place-items" | "place-content" | "place-self" => {
            if t.len() > 2 {
                return None;
            }
            out(&names[0], align_value(&names[0], t[0]).to_string());
            out(&names[1], align_value(&names[1], t.get(1).unwrap_or(&t[0])).to_string());
        }
        "flex" => {
            let (grow, shrink, basis) = match t[..] {
                ["none"] => ("0", "0", "auto"),
                ["auto"] => ("1", "1", "auto"),
                [g] if is_number(g) => (g, "1", "0%"),
                [b] => ("1", "1", b),
                [g, s] if is_number(g) && is_number(s) => (g, s, "0%"),
                [g, b] if is_number(g) => (g, "1", b),
                [g, s, b] if is_number(g) && is_number(s) => (g, s, b),
                _ => return None,
            };
            set(0, grow);
            set(1, shrink);
            set(2, basis);
        }
        "flex-flow" => {
            let (mut direction, mut wrap) = (None, None);
            for tok in &t {
                match *tok {
                    "row" | "column" | "row-reverse" | "column-reverse" if direction.is_none() => direction = Some(*tok),
                    "nowrap" | "wrap" | "wrap-reverse" if wrap.is_none() => wrap = Some(*tok),
                    _ => return None,
                }
            }
            set(0, direction.unwrap_or("row"));
            set(1, wrap.unwrap_or("nowrap"));
        }
        // start / end
        "grid-row" | "grid-column" => {
            let parts: Vec<String> = t.split(|x| *x == "/").map(|p| p.join(" ")).collect();
            if parts.len() > 2 || parts.iter().any(String::is_empty) {
                return None;
            }
            set(0, &parts[0]);
            set(1, parts.get(1).map_or("auto", String::as_str));
        }
        // a list of items, each with the values of the longhands in any order
        "transition" | "animation" => {
            let transition = name == "transition";
            let items = commas(value).into_iter().map(|item| motion_item(transition, item)).collect::<Option<Vec<_>>>()?;
            for (i, n) in names.iter().enumerate() {
                // (a longhand `animation` only sets back: its first value)
                out(n, items.iter().map(|item| item.get(i).copied().unwrap_or_else(|| ANIMATION_RESET_DEFAULTS[i - ANIMATION_LONGHANDS.len()])).collect::<Vec<_>>().join(", "));
            }
        }
        // [position] [path [distance] [rotate]] [/ anchor]
        "offset" => {
            let all = tokens(value, "/");
            let (left, anchor) = match all.iter().position(|t| *t == "/") {
                Some(i) => (&all[..i], Some(all[i + 1..].join(" "))),
                None => (&all[..], None),
            };
            if anchor.as_deref() == Some("") {
                return None;
            }
            let is_box = |t: &str| matches!(t, "border-box" | "padding-box" | "content-box" | "margin-box" | "fill-box" | "stroke-box" | "view-box");
            let is_path = |t: &str| t == "none" || is_box(t) || t.ends_with(')') && !t.starts_with("calc(") && !t.starts_with("var(");
            // the position: the words before the path
            let at = left.iter().position(|t| is_path(t)).unwrap_or(left.len());
            let position = left[..at].join(" ");
            let mut rest = &left[at..];
            let mut path = Vec::new();
            // the path: a shape and a box (either order), or `none`
            while let Some(t) = rest.first().filter(|t| is_path(t) && path.len() < 2 && !(path.first() == Some(&"none"))) {
                path.push(*t);
                rest = &rest[1..];
            }
            let (mut distance, mut rotate) = (None, Vec::new());
            for t in rest {
                match *t {
                    "auto" | "reverse" if rotate.is_empty() => rotate.push(*t),
                    _ if t.ends_with("deg") || t.ends_with("rad") || t.ends_with("turn") || t.ends_with("grad") => rotate.push(*t),
                    _ if distance.is_none() && !path.is_empty() => distance = Some(*t),
                    _ => return None,
                }
            }
            if position.is_empty() && path.is_empty() {
                return None;
            }
            out(&names[0], if position.is_empty() { "normal".to_string() } else { position });
            out(&names[1], if path.is_empty() { "none".to_string() } else { path.join(" ") });
            out(&names[2], distance.unwrap_or("0").to_string());
            out(&names[3], if rotate.is_empty() { "auto".to_string() } else { rotate.join(" ") });
            out(&names[4], anchor.unwrap_or_else(|| "auto".to_string()));
        }
        // a list of items: start [end]
        "animation-range" => {
            let items = commas(value).into_iter().map(range_item).collect::<Option<Vec<_>>>()?;
            out(&names[0], items.iter().map(|i| i.0.as_str()).collect::<Vec<_>>().join(", "));
            out(&names[1], items.iter().map(|i| i.1.as_str()).collect::<Vec<_>>().join(", "));
        }
        // a list of items: name [axis] [inset]
        "scroll-timeline" | "view-timeline" => {
            let view = name == "view-timeline";
            let mut parts: [Vec<String>; 3] = Default::default();
            for item in commas(value) {
                let t = tokens(item, "");
                let (first, rest) = t.split_first()?;
                let (mut axis, mut inset) = (None, Vec::new());
                for tok in rest {
                    match *tok {
                        "block" | "inline" | "x" | "y" if axis.is_none() => axis = Some(*tok),
                        _ if view && inset.len() < 2 => inset.push(*tok),
                        _ => return None,
                    }
                }
                parts[0].push(first.to_string());
                parts[1].push(axis.unwrap_or("block").to_string());
                parts[2].push(if inset.is_empty() { "auto".to_string() } else { inset.join(" ") });
            }
            for (i, n) in names.iter().enumerate() {
                out(n, parts[i].join(", "));
            }
        }
        // row-start / column-start / row-end / column-end
        "grid-area" => {
            let parts: Vec<String> = t.split(|x| *x == "/").map(|p| p.join(" ")).collect();
            if parts.len() > 4 || parts.iter().any(String::is_empty) {
                return None;
            }
            // a part left out is `auto`, or the name before it (`grid-area: main`
            // is the area main on both axes)
            let is_name = |p: &str| p.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && p != "auto" && !p.starts_with("span");
            let mut parts = parts;
            while parts.len() < 4 {
                let from = if parts.len() == 3 { 1 } else { 0 };
                let next = if is_name(&parts[from]) { parts[from].clone() } else { "auto".to_string() };
                parts.push(next);
            }
            let line = |a: &str, b: &str| if b == "auto" { a.to_string() } else { format!("{a} / {b}") };
            out(&names[0], line(&parts[0], &parts[2]));
            out(&names[1], line(&parts[1], &parts[3]));
        }
        // rows / columns
        "grid-template" => {
            if value == "none" {
                set(0, "none");
                set(1, "none");
                set(2, "none");
                return Some(());
            }
            if value.contains(['"', '\'']) {
                // areas: "a a" [row size] "b c" [row size] ... [/ columns]
                let (left, columns) = match value.rsplit_once('/') {
                    Some((l, c)) if !c.contains(['"', '\'']) => (l, c.trim()),
                    _ => (value, "none"),
                };
                let (mut areas, mut rows) = (Vec::new(), Vec::new());
                let mut rest = left.trim();
                while !rest.is_empty() {
                    let q = rest.chars().next()?;
                    if q != '"' && q != '\'' {
                        return None;
                    }
                    let end = rest[1..].find(q)? + 1;
                    areas.push(&rest[..=end]);
                    rest = rest[end + 1..].trim_start();
                    let size_end = rest.find(['"', '\'']).unwrap_or(rest.len());
                    let size = rest[..size_end].trim();
                    rows.push(if size.is_empty() { "auto" } else { size });
                    rest = &rest[size_end..];
                }
                set(0, &rows.join(" "));
                set(1, columns);
                set(2, &areas.join(" "));
                return Some(());
            }
            let parts: Vec<String> = t.split(|x| *x == "/").map(|p| p.join(" ")).collect();
            if parts.len() != 2 || parts.iter().any(|p| p.is_empty()) {
                return None;
            }
            set(0, &parts[0]);
            set(1, &parts[1]);
            set(2, "none");
        }
        // [style] [variant] [weight] [stretch] size[/line-height] family
        // the words of each longhand, in any order (the emoji words are
        // read and left out)
        "font-variant" => {
            let (mut lig, mut caps, mut numeric, mut east, mut alt, mut pos) = (Vec::new(), "normal", Vec::new(), Vec::new(), "normal", "normal");
            let one = t.len() == 1;
            for w in &t {
                match *w {
                    "normal" => {}
                    "none" if one => lig.push("none"),
                    "common-ligatures" | "no-common-ligatures" | "discretionary-ligatures" | "no-discretionary-ligatures" | "historical-ligatures" | "no-historical-ligatures" | "contextual" | "no-contextual" => lig.push(w),
                    "small-caps" | "all-small-caps" | "petite-caps" | "all-petite-caps" | "unicase" | "titling-caps" => caps = w,
                    "lining-nums" | "oldstyle-nums" | "proportional-nums" | "tabular-nums" | "diagonal-fractions" | "stacked-fractions" | "ordinal" | "slashed-zero" => numeric.push(*w),
                    "full-width" | "proportional-width" | "ruby" | "jis78" | "jis83" | "jis90" | "jis04" | "simplified" | "traditional" => east.push(*w),
                    "historical-forms" => alt = w,
                    "sub" | "super" => pos = w,
                    "text" | "emoji" | "unicode" => {}
                    _ => return None,
                }
            }
            let words = |v: &[&str]| if v.is_empty() { "normal".to_string() } else { v.join(" ") };
            set(0, &words(&lig));
            set(1, caps);
            set(2, &words(&numeric));
            set(3, &words(&east));
            set(4, alt);
            set(5, pos);
        }
        // none, or the kinds that may be made: the others are not
        "font-synthesis" => {
            let mut on = [false; 3];
            if t.as_slice() != ["none"] {
                for w in &t {
                    match *w {
                        "weight" => on[0] = true,
                        "style" => on[1] = true,
                        "small-caps" => on[2] = true,
                        // (made superscripts and subscripts: renderfi makes none)
                        "position" => {}
                        _ => return None,
                    }
                }
            }
            for (i, o) in on.iter().enumerate() {
                set(i, if *o { "auto" } else { "none" });
            }
        }
        "font" => {
            let (mut style, mut bold, mut caps, mut stretch) = ("normal", "normal".to_string(), "normal", "normal");
            let mut i = 0;
            // the words before the size, in any order
            while i < t.len() {
                match t[i] {
                    "normal" => {}
                    "small-caps" => caps = t[i],
                    "italic" | "oblique" => style = t[i],
                    "ultra-condensed" | "extra-condensed" | "condensed" | "semi-condensed" | "semi-expanded" | "expanded" | "extra-expanded" | "ultra-expanded" => stretch = t[i],
                    // a plain number is the weight only when a size follows:
                    // `font: 14 sans` and `font: 12/1.5 sans` start with the size
                    w if weight(w).is_some() && (w.parse::<f32>().is_err() || t.get(i + 1).is_some_and(|next| font_size_like(next))) => bold = weight(w)?,
                    _ => break,
                }
                i += 1;
            }
            let size = *t.get(i)?;
            let mut line = "normal";
            i += 1;
            if t.get(i) == Some(&"/") {
                line = t.get(i + 1)?;
                i += 2;
            }
            let family = t.get(i..).filter(|f| !f.is_empty())?.join(" ");
            if size == "/" || family.starts_with('/') {
                return None;
            }
            set(0, style);
            set(1, &bold);
            set(2, size);
            // (`normal`: the height the font asks for, as on the web)
            set(3, line);
            set(4, &family);
            set(5, caps);
            set(6, stretch);
        }
        // name [/ type]
        "container" => {
            let (name, kind) = match value.split_once('/') {
                Some((n, k)) => (n.trim(), k.trim()),
                None => (value, "normal"),
            };
            if name.is_empty() || kind.is_empty() {
                return None;
            }
            set(0, if name == "none" { "" } else { name });
            set(1, kind);
        }
        // a width and a count, in any order; a whole number is the count
        "columns" => {
            if t.len() > 2 {
                return None;
            }
            let (mut width, mut count) = (None, None);
            for tok in &t {
                match *tok {
                    "auto" => {}
                    n if n.parse::<u32>().is_ok() && count.is_none() => count = Some(n),
                    w if width.is_none() => width = Some(w),
                    _ => return None,
                }
            }
            set(0, width.unwrap_or("auto"));
            set(1, count.unwrap_or("auto"));
        }
        // width, style and color, in any order
        "column-rule" => {
            if t.len() > 3 {
                return None;
            }
            let (mut width, mut style, mut color) = (None, None, None);
            for tok in &t {
                match *tok {
                    "none" | "hidden" | "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" if style.is_none() => style = Some(*tok),
                    "thin" | "medium" | "thick" if width.is_none() => width = Some(*tok),
                    w if width.is_none() && w.starts_with(|c: char| c.is_ascii_digit() || c == '.') => width = Some(w),
                    w if width.is_none() && is_math(w) => width = Some(w),
                    c if color.is_none() => color = Some(c),
                    _ => return None,
                }
            }
            set(0, width.unwrap_or("medium"));
            set(1, style.unwrap_or("none"));
            set(2, color.unwrap_or("currentcolor"));
        }
        // lines, a style, a color and a thickness, in any order
        "text-decoration" => {
            let (mut lines, mut style, mut color, mut thick) = (Vec::new(), None, None, None);
            for tok in &t {
                match *tok {
                    "none" | "underline" | "overline" | "line-through" => lines.push(*tok),
                    "blink" => {}
                    "solid" | "double" | "dotted" | "dashed" | "wavy" if style.is_none() => style = Some(*tok),
                    "auto" | "from-font" if thick.is_none() => thick = Some("auto"),
                    w if thick.is_none() && (w.starts_with(|c: char| c.is_ascii_digit() || c == '.') || is_math(w)) => thick = Some(w),
                    c if color.is_none() => color = Some(c),
                    _ => return None,
                }
            }
            if lines.len() > 1 && lines.contains(&"none") {
                return None;
            }
            set(0, &if lines.is_empty() { "none".to_string() } else { lines.join(" ") });
            set(1, style.unwrap_or("solid"));
            set(2, color.unwrap_or("currentcolor"));
            set(3, thick.unwrap_or("auto"));
        }
        // the old keywords, or a way to collapse and a wrap mode in any order
        "white-space" => {
            let (collapse, mode) = match t.as_slice() {
                ["normal"] => ("collapse", "wrap"),
                ["nowrap"] => ("collapse", "nowrap"),
                ["pre"] => ("preserve", "nowrap"),
                ["pre-wrap"] => ("preserve", "wrap"),
                ["pre-line"] => ("preserve-breaks", "wrap"),
                ["break-spaces"] => ("break-spaces", "wrap"),
                _ => {
                    let (mut collapse, mut mode) = (None, None);
                    for tok in &t {
                        match *tok {
                            "collapse" | "preserve" | "preserve-breaks" | "preserve-spaces" | "break-spaces" if collapse.is_none() => collapse = Some(*tok),
                            "wrap" | "nowrap" if mode.is_none() => mode = Some(*tok),
                            _ => return None,
                        }
                    }
                    (collapse.unwrap_or("collapse"), mode.unwrap_or("wrap"))
                }
            };
            set(0, collapse);
            set(1, mode);
        }
        // a wrap mode and a wrap style, in any order
        "text-wrap" => {
            let (mut mode, mut style) = (None, None);
            for tok in &t {
                match *tok {
                    "wrap" | "nowrap" if mode.is_none() => mode = Some(*tok),
                    "auto" | "balance" | "pretty" | "stable" if style.is_none() => style = Some(*tok),
                    _ => return None,
                }
            }
            set(0, mode.unwrap_or("wrap"));
            set(1, style.unwrap_or("auto"));
        }
        // `normal`, or what to trim and the edges, in any order (only the
        // edges: both sides are trimmed)
        "text-box" => {
            if t.as_slice() == ["normal"] {
                set(0, "none");
                set(1, "auto");
                return Some(());
            }
            let (mut trim, mut edge) = (None, Vec::new());
            for tok in &t {
                match *tok {
                    "none" | "trim-start" | "trim-end" | "trim-both" if trim.is_none() && edge.is_empty() => trim = Some(*tok),
                    "auto" | "text" | "cap" | "ex" | "ideographic" | "ideographic-ink" | "alphabetic" if edge.len() < 2 => edge.push(*tok),
                    _ => return None,
                }
            }
            set(0, trim.unwrap_or("trim-both"));
            set(1, &if edge.is_empty() { "auto".to_string() } else { edge.join(" ") });
        }
        // the marker type, its position and its picture, in any order
        "list-style" => {
            let (mut kind, mut position, mut image) = (None, None, None);
            let mut nones = 0;
            for tok in &t {
                match *tok {
                    "inside" | "outside" if position.is_none() => position = Some(*tok),
                    u if u.starts_with("url(") && image.is_none() => image = Some(*tok),
                    "none" => nones += 1,
                    k if kind.is_none() => kind = Some(k),
                    _ => return None,
                }
            }
            // (`none` is the type, the picture or both: whichever is not given)
            match nones {
                0 => {}
                1 if kind.is_none() => kind = Some("none"),
                1 if image.is_none() => image = Some("none"),
                2 if kind.is_none() && image.is_none() => (kind, image) = (Some("none"), Some("none")),
                _ => return None,
            }
            set(0, kind.unwrap_or("disc"));
            set(1, position.unwrap_or("outside"));
            set(2, image.unwrap_or("none"));
        }
        _ => return None,
    }
    Some(())
}

/// The one-word form of a two-word (or three-word) `display` value:
/// `block flow` is `block`, `inline flex` is `inline-flex`, `block
/// flow-root` is `flow-root`, `block list-item` is `list-item`, `inline
/// table` is `inline-table`.
fn display_pair(value: &str) -> Option<&'static str> {
    let (mut outer, mut inner, mut item) = (None, None, false);
    for w in value.split_ascii_whitespace() {
        match w.to_ascii_lowercase().as_str() {
            "block" if outer.is_none() => outer = Some(false),
            "inline" if outer.is_none() => outer = Some(true),
            "list-item" if !item => item = true,
            i @ ("flow" | "flow-root" | "flex" | "grid" | "table") if inner.is_none() => {
                inner = Some(match i {
                    "flow" => 0,
                    "flow-root" => 1,
                    "flex" => 2,
                    "table" => 4,
                    _ => 3,
                })
            }
            _ => return None,
        }
    }
    let inline = outer.unwrap_or(false);
    Some(match (inline, inner.unwrap_or(0), item) {
        // (a list item is a block box here; `inline list-item` too)
        (_, 0 | 1, true) => "list-item",
        (_, _, true) => return None,
        (false, 0, _) => "block",
        (true, 0, _) => "inline",
        (false, 1, _) => "flow-root",
        (true, 1, _) => "inline-block",
        (false, 2, _) => "flex",
        (true, 2, _) => "inline-flex",
        (false, 4, _) => "table",
        (true, 4, _) => "inline-table",
        (false, _, _) => "grid",
        (true, _, _) => "inline-grid",
    })
}

/// Like [`expand`] for a parsed declaration: the longhands (with the
/// declaration's importance and position) are pushed to `out`. Returns
/// what [`expand`] did; nothing is pushed unless it is `Yes`.
pub(crate) fn expand_decl(d: &Declaration, out: &mut Vec<Declaration>) -> Expanded {
    let start = out.len();
    let r = expand(&d.name, &d.value, &mut |name, value| out.push(Declaration { name: name.to_string(), value, important: d.important, pos: d.pos }));
    if r != Expanded::Yes {
        out.truncate(start);
    }
    r
}

/// The value of longhand `name` from a pending value (see `PENDING`)
/// whose `var()`s (and `attr()`s ...) are now replaced. `None`: the
/// shorthand cannot be read.
pub fn resolve_pending(name: &str, pending: &str) -> Option<String> {
    let (shorthand, value) = pending.strip_prefix(PENDING)?.split_once(PENDING)?;
    find_longhand(name, shorthand, value)
}

/// The value `shorthand: value` gives the longhand `name`. A part that is
/// a shorthand again (`border-width` of `border`) is looked into.
fn find_longhand(name: &str, shorthand: &str, value: &str) -> Option<String> {
    let mut found = None;
    let r = expand(shorthand, value, &mut |n, v| {
        if n == name {
            found = Some(v);
        } else if family_longhands(n).contains(&name) {
            found = find_longhand(name, n, &v);
        }
    });
    found.filter(|_| r == Expanded::Yes)
}

/// True when `v` has a `var(` (any case).
fn has_var(v: &str) -> bool {
    crate::cascade::has_var(v)
}

/// True when `v` has a function that reads the node the value is for:
/// `attr()`, `sibling-index()` or `sibling-count()`. The engine puts them
/// in after the cascade; a shorthand with one is split after that
/// ([`resolve_pending`]).
pub fn reads_node(v: &str) -> bool {
    let b = v.as_bytes();
    if !b.contains(&b'(') {
        return false;
    }
    let word = |name: &[u8]| {
        b.windows(name.len()).enumerate().any(|(i, w)| w.eq_ignore_ascii_case(name) && (i == 0 || !matches!(b[i - 1], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_')))
    };
    word(b"attr(") || word(b"sibling-index(") || word(b"sibling-count(")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(name: &str, value: &str) -> String {
        let mut out = Vec::new();
        match expand(name, value, &mut |n, v| out.push(format!("{n}: {v}"))) {
            Expanded::Yes => out.join("; "),
            Expanded::No => "no".to_string(),
            Expanded::Invalid => "invalid".to_string(),
        }
    }

    #[test]
    fn logical_borders() {
        assert_eq!(ex("border-block", "1px solid red"), "border-block-start-width: 1px; border-block-start-style: solid; border-block-start-color: red; border-block-end-width: 1px; border-block-end-style: solid; border-block-end-color: red");
        assert_eq!(ex("border-inline-start", "2px dashed"), "border-inline-start-width: 2px; border-inline-start-style: dashed; border-inline-start-color: currentcolor");
        assert_eq!(ex("border-inline-end", "thin solid #fff"), "border-inline-end-width: 1; border-inline-end-style: solid; border-inline-end-color: #fff");
        assert_eq!(ex("border-block-width", "1px 3px"), "border-block-start-width: 1px; border-block-end-width: 3px");
        assert_eq!(ex("border-inline-color", "red"), "border-inline-start-color: red; border-inline-end-color: red");
        assert_eq!(ex("border-inline-style", "solid dotted"), "border-inline-start-style: solid; border-inline-end-style: dotted");
        assert_eq!(ex("border-block-width", "1px 2px 3px"), "invalid");
        assert_eq!(ex("border-block", "1px solid red blue"), "invalid");
        assert_eq!(ex("border-start-start-radius", "4px"), "no");
        assert_eq!(ex("border-block", "var(--b)"), "border-block-start-width: \u{1}border-block\u{1}var(--b); border-block-start-style: \u{1}border-block\u{1}var(--b); border-block-start-color: \u{1}border-block\u{1}var(--b); border-block-end-width: \u{1}border-block\u{1}var(--b); border-block-end-style: \u{1}border-block\u{1}var(--b); border-block-end-color: \u{1}border-block\u{1}var(--b)");
    }

    #[test]
    fn boxes() {
        assert_eq!(ex("margin", "0 auto"), "margin-top: 0; margin-right: auto; margin-bottom: 0; margin-left: auto");
        assert_eq!(ex("padding", "1em"), "padding-top: 1em; padding-right: 1em; padding-bottom: 1em; padding-left: 1em");
        assert_eq!(ex("padding", "1px 2px 3px"), "padding-top: 1px; padding-right: 2px; padding-bottom: 3px; padding-left: 2px");
        assert_eq!(ex("inset", "0 calc(1px + 2%) 3px 4px"), "top: 0; right: calc(1px + 2%); bottom: 3px; left: 4px");
        assert_eq!(ex("margin", "1 2 3 4 5"), "invalid");
        assert_eq!(ex("margin-inline", "1px 2px"), "margin-inline-start: 1px; margin-inline-end: 2px");
        assert_eq!(ex("padding-block", "3px"), "padding-block-start: 3px; padding-block-end: 3px");
        assert_eq!(ex("margin-block", "auto 1px"), "margin-block-start: auto; margin-block-end: 1px");
        assert_eq!(ex("margin-block-start", "3px"), "no");
        assert_eq!(ex("inset-inline", "1px 2px"), "inset-inline-start: 1px; inset-inline-end: 2px");
        assert_eq!(ex("inset-block", "0"), "inset-block-start: 0; inset-block-end: 0");
        assert_eq!(ex("inset-block-end", "0"), "no");
        assert_eq!(ex("inline-size", "10px"), "no");
        assert_eq!(ex("margin-top", "3px"), "no");
        assert_eq!(ex("overflow", "hidden scroll"), "overflow-x: hidden; overflow-y: scroll");
        assert_eq!(ex("gap", "4px 1em"), "row-gap: 4px; column-gap: 1em");
        assert_eq!(ex("gap", "normal"), "row-gap: normal; column-gap: normal");
        assert_eq!(ex("columns", "3"), "column-width: auto; column-count: 3");
        assert_eq!(ex("columns", "12em 2"), "column-width: 12em; column-count: 2");
        assert_eq!(ex("columns", "auto 200px"), "column-width: 200px; column-count: auto");
        assert_eq!(ex("columns", "2 3 4"), "invalid");
        assert_eq!(ex("column-rule", "1px solid red"), "column-rule-width: 1px; column-rule-style: solid; column-rule-color: red");
        assert_eq!(ex("column-rule", "dotted"), "column-rule-width: medium; column-rule-style: dotted; column-rule-color: currentcolor");
        assert_eq!(ex("column-rule", "thin rgb(1, 2, 3) dashed"), "column-rule-width: thin; column-rule-style: dashed; column-rule-color: rgb(1, 2, 3)");
    }

    #[test]
    fn flex() {
        assert_eq!(ex("flex", "1"), "flex-grow: 1; flex-shrink: 1; flex-basis: 0%");
        assert_eq!(ex("flex", "none"), "flex-grow: 0; flex-shrink: 0; flex-basis: auto");
        assert_eq!(ex("flex", "auto"), "flex-grow: 1; flex-shrink: 1; flex-basis: auto");
        assert_eq!(ex("flex", "2 3"), "flex-grow: 2; flex-shrink: 3; flex-basis: 0%");
        assert_eq!(ex("flex", "1 200px"), "flex-grow: 1; flex-shrink: 1; flex-basis: 200px");
        assert_eq!(ex("flex", "0 0 calc(50% - 4px)"), "flex-grow: 0; flex-shrink: 0; flex-basis: calc(50% - 4px)");
        assert_eq!(ex("flex", "30%"), "flex-grow: 1; flex-shrink: 1; flex-basis: 30%");
        assert_eq!(ex("flex", "1 2 3 4"), "invalid");
        assert_eq!(ex("flex-flow", "column wrap"), "flex-direction: column; flex-wrap: wrap");
        assert_eq!(ex("flex-flow", "wrap"), "flex-direction: row; flex-wrap: wrap");
        assert_eq!(ex("flex-flow", "wrap wrap"), "invalid");
    }

    #[test]
    fn grid_and_place() {
        assert_eq!(ex("grid-area", "1 / 2 / 3 / 4"), "grid-row: 1 / 3; grid-column: 2 / 4");
        assert_eq!(ex("grid-row", "2/4"), "grid-row-start: 2; grid-row-end: 4");
        assert_eq!(ex("grid-area", "2 / span 3"), "grid-row: 2; grid-column: span 3");
        assert_eq!(ex("grid-area", "2"), "grid-row: 2; grid-column: auto");
        assert_eq!(ex("grid-area", "main"), "grid-row: main / main; grid-column: main / main");
        assert_eq!(ex("grid-area", "a / b"), "grid-row: a / a; grid-column: b / b");
        assert_eq!(ex("grid-template", "auto 1fr / repeat(3, 1fr)"), "grid-template-rows: auto 1fr; grid-template-columns: repeat(3, 1fr); grid-template-areas: none");
        assert_eq!(ex("grid-template", "\"a b\" 1fr \"c c\" / 100px 1fr"), "grid-template-rows: 1fr auto; grid-template-columns: 100px 1fr; grid-template-areas: \"a b\" \"c c\"");
        assert_eq!(ex("place-items", "center"), "align-items: center; justify-items: center");
        assert_eq!(ex("place-content", "start space-between"), "align-content: flex-start; justify-content: space-between");
        assert_eq!(ex("place-self", "end normal"), "align-self: flex-end; justify-self: auto");
        assert_eq!(ex("align-items", "start"), "align-items: flex-start");
        assert_eq!(ex("align-items", "center"), "no");
        assert_eq!(ex("justify-content", "end"), "justify-content: flex-end");
    }

    #[test]
    fn font_and_list() {
        assert_eq!(ex("font", "12px Arial"), "font-style: normal; font-weight: normal; font-size: 12px; line-height: normal; font-family: Arial; font-variant-caps: normal; font-stretch: normal");
        assert_eq!(
            ex("font", "italic 600 1.2em/1.5 \"Helvetica Neue\", Arial, sans-serif"),
            "font-style: italic; font-weight: 600; font-size: 1.2em; line-height: 1.5; font-family: \"Helvetica Neue\", Arial, sans-serif; font-variant-caps: normal; font-stretch: normal"
        );
        assert_eq!(ex("font", "bold 14px / 20px mono"), "font-style: normal; font-weight: bold; font-size: 14px; line-height: 20px; font-family: mono; font-variant-caps: normal; font-stretch: normal");
        assert_eq!(ex("font", "12px"), "invalid");
        assert_eq!(ex("font", "caption"), "invalid");
        // a size without a unit (px): a number next to a slash, or before
        // the family, is the size, not the weight
        assert_eq!(ex("font", "12/1.5 sans-serif"), "font-style: normal; font-weight: normal; font-size: 12; line-height: 1.5; font-family: sans-serif; font-variant-caps: normal; font-stretch: normal");
        assert_eq!(ex("font", "12 / 30px sans-serif"), "font-style: normal; font-weight: normal; font-size: 12; line-height: 30px; font-family: sans-serif; font-variant-caps: normal; font-stretch: normal");
        assert_eq!(ex("font", "14 mono"), "font-style: normal; font-weight: normal; font-size: 14; line-height: normal; font-family: mono; font-variant-caps: normal; font-stretch: normal");
        assert_eq!(ex("font", "700 14/2 mono"), "font-style: normal; font-weight: 700; font-size: 14; line-height: 2; font-family: mono; font-variant-caps: normal; font-stretch: normal");
        assert_eq!(
            ex("font", "small-caps condensed italic 16px sans"),
            "font-style: italic; font-weight: normal; font-size: 16px; line-height: normal; font-family: sans; font-variant-caps: small-caps; font-stretch: condensed"
        );
        let rest = "font-variant-east-asian: normal; font-variant-alternates: normal; font-variant-position: normal";
        assert_eq!(ex("font-variant", "small-caps"), format!("font-variant-ligatures: normal; font-variant-caps: small-caps; font-variant-numeric: normal; {rest}"));
        assert_eq!(ex("font-variant", "none"), format!("font-variant-ligatures: none; font-variant-caps: normal; font-variant-numeric: normal; {rest}"));
        assert_eq!(ex("font-variant", "no-common-ligatures all-small-caps tabular-nums slashed-zero"), format!("font-variant-ligatures: no-common-ligatures; font-variant-caps: all-small-caps; font-variant-numeric: tabular-nums slashed-zero; {rest}"));
        assert_eq!(
            ex("font-variant", "jis83 full-width super historical-forms"),
            "font-variant-ligatures: normal; font-variant-caps: normal; font-variant-numeric: normal; font-variant-east-asian: jis83 full-width; font-variant-alternates: historical-forms; font-variant-position: super"
        );
        assert_eq!(ex("font-synthesis", "none"), "font-synthesis-weight: none; font-synthesis-style: none; font-synthesis-small-caps: none");
        assert_eq!(ex("font-synthesis", "style small-caps"), "font-synthesis-weight: none; font-synthesis-style: auto; font-synthesis-small-caps: auto");
        assert_eq!(ex("font-synthesis", "bold"), "invalid");
        assert_eq!(ex("font-variant", "small-caps none"), "invalid");
        assert_eq!(ex("font-variant", "wide"), "invalid");
        assert_eq!(ex("font-width", "75%"), "font-stretch: 75%");
        assert_eq!(ex("text-underline-offset", "from-font"), "text-underline-offset: auto");
        assert_eq!(ex("font-weight", "600"), "no");
        assert_eq!(ex("font-weight", "350"), "no");
        assert_eq!(ex("font-weight", "350.4"), "font-weight: 350");
        assert_eq!(ex("font-weight", "bolder"), "font-weight: bold");
        assert_eq!(ex("font-weight", "bold"), "no");
        assert_eq!(ex("list-style", "square inside"), "list-style-type: square; list-style-position: inside; list-style-image: none");
        assert_eq!(ex("list-style", "none"), "list-style-type: none; list-style-position: outside; list-style-image: none");
        assert_eq!(ex("list-style", "url(dot.png) none"), "list-style-type: none; list-style-position: outside; list-style-image: url(dot.png)");
        assert_eq!(
            ex("text-decoration", "underline"),
            "text-decoration-line: underline; text-decoration-style: solid; text-decoration-color: currentcolor; text-decoration-thickness: auto"
        );
        assert_eq!(
            ex("text-decoration", "red wavy underline line-through 2px"),
            "text-decoration-line: underline line-through; text-decoration-style: wavy; text-decoration-color: red; text-decoration-thickness: 2px"
        );
        assert_eq!(ex("white-space", "pre"), "white-space-collapse: preserve; text-wrap-mode: nowrap");
        assert_eq!(ex("white-space", "pre-line"), "white-space-collapse: preserve-breaks; text-wrap-mode: wrap");
        assert_eq!(ex("white-space", "nowrap"), "white-space-collapse: collapse; text-wrap-mode: nowrap");
        assert_eq!(ex("white-space", "preserve nowrap"), "white-space-collapse: preserve; text-wrap-mode: nowrap");
        assert_eq!(ex("white-space", "wrap wrap"), "invalid");
        assert_eq!(ex("text-wrap", "balance"), "text-wrap-mode: wrap; text-wrap-style: balance");
        assert_eq!(ex("text-wrap", "nowrap"), "text-wrap-mode: nowrap; text-wrap-style: auto");
        assert_eq!(ex("text-wrap", "pretty nowrap"), "text-wrap-mode: nowrap; text-wrap-style: pretty");
        assert_eq!(ex("text-wrap", "tight"), "invalid");
        assert_eq!(ex("text-box", "trim-both cap alphabetic"), "text-box-trim: trim-both; text-box-edge: cap alphabetic");
        assert_eq!(ex("text-box", "normal"), "text-box-trim: none; text-box-edge: auto");
        assert_eq!(ex("text-box", "ex"), "text-box-trim: trim-both; text-box-edge: ex");
        assert_eq!(ex("text-box", "trim-start"), "text-box-trim: trim-start; text-box-edge: auto");
        assert_eq!(ex("text-box", "cap trim-end"), "invalid");
        assert_eq!(ex("text-decoration", "none"), "text-decoration-line: none; text-decoration-style: solid; text-decoration-color: currentcolor; text-decoration-thickness: auto");
        assert_eq!(ex("text-decoration", "none underline"), "invalid");
        assert_eq!(ex("text-decoration-thickness", "from-font"), "text-decoration-thickness: auto");
        assert_eq!(ex("word-wrap", "break-word"), "overflow-wrap: break-word");
    }

    #[test]
    fn grid_auto_flow_takes_both_forms() {
        for (v, want) in [("dense", "row-dense"), ("row dense", "row-dense"), ("column  dense", "column-dense"), ("dense column", "column-dense"), ("DENSE ROW", "row-dense")] {
            assert_eq!(ex("grid-auto-flow", v), format!("grid-auto-flow: {want}"), "{v}");
        }
        for v in ["row", "column", "row-dense", "column-dense", "dense dense", "row column"] {
            assert_eq!(ex("grid-auto-flow", v), "no", "{v}");
        }
    }

    #[test]
    fn font_smoothing_maps_to_font_smooth() {
        for name in ["font-smoothing", "-webkit-font-smoothing", "-moz-osx-font-smoothing"] {
            assert_eq!(ex(name, "antialiased"), "font-smooth: grayscale");
            assert_eq!(ex(name, "subpixel-antialiased"), "font-smooth: subpixel");
            assert_eq!(ex(name, "none"), "font-smooth: none");
            assert_eq!(ex(name, "auto"), "font-smooth: auto");
        }
    }

    #[test]
    fn grid_lines() {
        assert_eq!(ex("grid-row", "1 / 3"), "grid-row-start: 1; grid-row-end: 3");
        assert_eq!(ex("grid-column", "span 2"), "grid-column-start: span 2; grid-column-end: auto");
        assert_eq!(ex("grid-row", "1 / 2 / 3"), "invalid");
    }

    #[test]
    fn motion() {
        assert_eq!(
            ex("transition", "opacity 1s, width 200ms ease-in 50ms"),
            "transition-property: opacity, width; transition-duration: 1s, 200ms; transition-timing-function: ease, ease-in; transition-delay: 0s, 50ms; transition-behavior: normal, normal"
        );
        assert_eq!(ex("transition", "none").split("; ").next(), Some("transition-property: none"));
        assert_eq!(ex("transition", "opacity width 1s"), "invalid");
        assert_eq!(
            ex("animation", "spin 1s linear infinite reverse both paused"),
            "animation-duration: 1s; animation-timing-function: linear; animation-delay: 0s; animation-iteration-count: infinite; animation-direction: reverse; animation-fill-mode: both; animation-play-state: paused; animation-name: spin; animation-composition: replace; animation-timeline: auto; animation-range-start: normal; animation-range-end: normal"
        );
        // a keyword is taken by its longhand first, then it is the name
        assert!(ex("animation", "none none 1s").contains("animation-fill-mode: none; animation-play-state: running; animation-name: none;"));
        assert!(ex("animation", "forwards forwards 1s").contains("animation-name: forwards;"));
        // the lists repeat to the length of the property list
        let parts = [("transition-duration", "1s, 2s"), ("transition-property", "opacity, width, height")];
        assert_eq!(join_lists("transition", None, &parts).as_deref(), Some("opacity 1s ease 0s normal, width 2s ease 0s normal, height 1s ease 0s normal"));
        assert_eq!(join_lists("transition", Some("color 3s linear"), &[("transition-delay", "1s")]).as_deref(), Some("color 3s linear 1s normal"));
        assert_eq!(join_lists("animation", Some("pulse 2s"), &[("animation-play-state", "paused")]).as_deref(), Some("2s ease 0s 1 normal none paused pulse"));
        assert_eq!(join_lists("animation", None, &[("animation-name", "a, b"), ("animation-duration", "1s")]).as_deref(), Some("1s ease 0s 1 normal none running a, 1s ease 0s 1 normal none running b"));
    }

    /// `attr()` and `sibling-*()` wait as `var()` does; a math border
    /// width (with `progress()` in it) is a width.
    #[test]
    fn functions_that_read_the_node_wait() {
        let pending = ex("border", "attr(data-w px) solid red");
        assert!(pending.starts_with("border-width: \u{1}border\u{1}attr(data-w px) solid red;"), "{pending}");
        assert!(ex("flex", "calc(sibling-index() * 1)").starts_with("flex-grow: \u{1}flex\u{1}"));
        assert!(!reads_node("myattr(x) 1px") && reads_node("ATTR(x)"));
        assert_eq!(resolve_pending("border-color", "\u{1}border\u{1}4px solid #00ff00"), Some("#00ff00".to_string()));
        assert!(ex("border", "calc(progress(5px, 0px, 10px) * 4px) solid red").starts_with("border-width: calc(progress(5px, 0px, 10px) * 4px);"));
    }

    #[test]
    fn a_background_or_mask_place_and_size_take_math_and_units() {
        let bg = ex("background", "url(a.png) calc(100% - 4px) 2em / min(40px, 50%) clamp(1px, 2vw, 9px) no-repeat");
        assert!(bg.contains("background-size: min(40px, 50%) clamp(1px, 2vw, 9px)") && bg.contains("background-position: calc(100% - 4px) 2em"), "{bg}");
        let mask = ex("mask", "url(a.svg) top left / calc(4 * 10px) auto repeat");
        assert!(mask.contains("mask-size: calc(4 * 10px) auto") && mask.contains("mask-position: top left"), "{mask}");
    }

    #[test]
    fn a_var_waits() {
        let pending = ex("flex", "var(--f)");
        assert!(pending.starts_with("flex-grow: \u{1}flex\u{1}var(--f); flex-shrink: "), "{pending}");
        assert_eq!(resolve_pending("flex-basis", "\u{1}flex\u{1}2 10px"), Some("10px".to_string()));
        assert_eq!(resolve_pending("flex-grow", "\u{1}flex\u{1}2 10px"), Some("2".to_string()));
        assert_eq!(resolve_pending("flex-grow", "\u{1}flex\u{1}1 2 3 4"), None);
        let rest = "mask-origin: border-box; mask-clip: border-box; mask-composite: add; mask-mode: match-source";
        assert_eq!(ex("mask", "url(m.svg) center / contain no-repeat"), format!("mask-image: url(m.svg); mask-position: center; mask-size: contain; mask-repeat: no-repeat; {rest}"));
        assert_eq!(
            ex("-webkit-mask", "linear-gradient(black, transparent) luminance"),
            "mask-image: linear-gradient(black, transparent); mask-position: 0 0; mask-size: auto; mask-repeat: repeat; mask-origin: border-box; mask-clip: border-box; mask-composite: add; mask-mode: luminance"
        );
        // several layers, each with its boxes, composite and mode
        assert_eq!(
            ex("mask", "url(a.png) padding-box no-clip subtract, linear-gradient(red, blue) content-box alpha"),
            "mask-image: url(a.png), linear-gradient(red, blue); mask-position: 0 0, 0 0; mask-size: auto, auto; mask-repeat: repeat, repeat; mask-origin: padding-box, content-box; mask-clip: no-clip, content-box; mask-composite: subtract, add; mask-mode: match-source, alpha"
        );
        assert_eq!(ex("mask", "url(a.png) no-clip border-box"), "invalid");
        // border-image: the source, the slice / width / outset, the repeat
        assert_eq!(
            ex("border-image", "url(f.png) 30% fill / 2 auto / 4px round space"),
            "border-image-source: url(f.png); border-image-slice: 30% fill; border-image-width: 2 auto; border-image-outset: 4px; border-image-repeat: round space"
        );
        assert_eq!(ex("-webkit-border-image", "repeat linear-gradient(red, blue) 1"), "border-image-source: linear-gradient(red, blue); border-image-slice: 1; border-image-width: 1; border-image-outset: 0; border-image-repeat: repeat");
        assert_eq!(
            ex("mask-border", "url(m.png) 20 luminance"),
            "mask-border-source: url(m.png); mask-border-slice: 20; mask-border-width: auto; mask-border-outset: 0; mask-border-repeat: stretch; mask-border-mode: luminance"
        );
        assert_eq!(ex("border-image", "url(a.png) 1 / 2 / 3 / 4"), "invalid");
        assert_eq!(ex("mask", "red"), "invalid");
        assert_eq!(ex("-webkit-background-clip", "text"), "background-clip: text");
        assert_eq!(ex("-webkit-user-select", "none"), "user-select: none");
        assert_eq!(ex("-webkit-backface-visibility", "hidden"), "backface-visibility: hidden");
        assert_eq!(ex("display", "-webkit-box"), "display: block");
        assert_eq!(ex("display", "block flow-root"), "display: flow-root");
        assert_eq!(ex("display", "inline flex"), "display: inline-flex");
        assert_eq!(ex("display", "block  grid"), "display: grid");
        assert_eq!(ex("display", "inline flow"), "display: inline");
        assert_eq!(ex("display", "list-item block"), "display: list-item");
        assert_eq!(ex("display", "inline flow-root"), "display: inline-block");
        assert_eq!(ex("display", "block table"), "display: table");
        assert_eq!(ex("display", "inline table"), "display: inline-table");
        assert_eq!(ex("-webkit-box-orient", "vertical"), "");
        assert_eq!(ex("-webkit-user-drag", "none"), "");
        assert_eq!(ex("-webkit-touch-callout", "none"), "");
        assert_eq!(ex("-webkit-tap-highlight-color", "transparent"), "");
        assert_eq!(ex("-webkit-text-size-adjust", "100%"), "");
        assert_eq!(ex("text-size-adjust", "100%"), "");
        assert_eq!(ex("-webkit-overflow-scrolling", "touch"), "");
        assert_eq!(ex("margin", "inherit"), "margin-top: inherit; margin-right: inherit; margin-bottom: inherit; margin-left: inherit");
    }

    #[test]
    fn families_expand_only_when_needed() {
        let d = |name: &str, value: &str| Declaration { name: name.to_string(), value: value.to_string(), important: false, pos: crate::Pos::default() };
        assert_eq!(families([d("margin", "4 8"), d("padding", "2px"), d("gap", "4"), d("overflow", "hidden")].iter()), 0);
        assert_eq!(families([d("margin", "0 auto"), d("margin", "var(--m)")].iter()), 0, "the engine splits these");
        assert_eq!(families([d("padding-left", "4px")].iter()), 2);
        assert_eq!(families([d("row-gap", "4"), d("overflow-x", "hidden")].iter()), 4 | 8);
        assert_eq!(families([d("border-radius", "4px 0"), d("border-width", "1px"), d("border-color", "red")].iter()), 0, "the engine splits several values");
        assert_eq!(families([d("border-top-left-radius", "4px"), d("border-left-style", "none")].iter()), (1 << 11) | (1 << 9));
        // only the families a sheet needs are expanded, in place
        let decls = [d("color", "red"), d("border-width", "1px"), d("border-color", "blue"), d("border-radius", "1 2 3 4 5")];
        let names = |mask: u16| expand_families(&decls, mask).iter().map(|d| d.name.clone()).collect::<Vec<_>>().join(" ");
        assert_eq!(names(0), "color border-width border-color border-radius");
        assert_eq!(names((1 << 8) | (1 << 11)), "color border-top-width border-right-width border-bottom-width border-left-width border-color border-radius");
        assert_eq!(families([d("margin-inline-start", "4px")].iter()), 0, "the inline sides are their own properties");
        assert_eq!(families([d("transition-duration", "1s"), d("grid-row-end", "3")].iter()), 64 | 16);
    }

    #[test]
    fn border_and_outline() {
        assert_eq!(ex("border", "1px solid #ff0000"), "border-width: 1px; border-style: solid; border-color: #ff0000");
        // any order; what is left out has the CSS start value (the color: currentcolor)
        assert_eq!(ex("border", "rgba(0, 0, 0, 0.5) dashed"), "border-width: 3; border-style: dashed; border-color: rgba(0, 0, 0, 0.5)");
        assert_eq!(ex("border", "none"), "border-width: 3; border-style: none; border-color: currentcolor");
        assert_eq!(ex("border", "thin dotted"), "border-width: 1; border-style: dotted; border-color: currentcolor");
        assert_eq!(ex("border", "1px 2px solid"), "invalid");
        assert_eq!(ex("border-bottom", "2px dotted blue"), "border-bottom-width: 2px; border-bottom-style: dotted; border-bottom-color: blue");
        assert_eq!(ex("outline", "2px solid"), "outline-width: 2px; outline-style: solid; outline-color: transparent");
        // `none` is the style: no outline (the width is the start value)
        assert_eq!(ex("outline", "none"), "outline-width: 3; outline-style: none; outline-color: transparent");
        assert_eq!(ex("outline", "none 2px red"), "outline-width: 2px; outline-style: none; outline-color: red");
        assert_eq!(ex("outline", "auto"), "outline-width: 3; outline-style: auto; outline-color: transparent");
        assert_eq!(ex("outline", "0"), "outline-width: 0; outline-style: none; outline-color: transparent");
        assert_eq!(ex("border-top", "none"), "border-top-width: 3; border-top-style: none; border-top-color: currentcolor");
        assert_eq!(ex("column-rule", "none"), "column-rule-width: medium; column-rule-style: none; column-rule-color: currentcolor");
        assert_eq!(ex("border-top-width", "1px"), "no");
    }

    #[test]
    fn values_for_all_sides_and_corners() {
        assert_eq!(ex("border-width", "1px"), "border-top-width: 1px; border-right-width: 1px; border-bottom-width: 1px; border-left-width: 1px");
        assert_eq!(ex("border-width", "1px 2px"), "border-top-width: 1px; border-right-width: 2px; border-bottom-width: 1px; border-left-width: 2px");
        assert_eq!(ex("border-color", "red rgb(0, 0, 0) blue"), "border-top-color: red; border-right-color: rgb(0, 0, 0); border-bottom-color: blue; border-left-color: rgb(0, 0, 0)");
        assert_eq!(ex("border-style", "solid none dashed dotted"), "border-top-style: solid; border-right-style: none; border-bottom-style: dashed; border-left-style: dotted");
        assert_eq!(ex("border-width", "1 2 3 4 5"), "invalid");
        assert_eq!(ex("border-radius", "8px 0"), "border-top-left-radius: 8px; border-top-right-radius: 0; border-bottom-right-radius: 8px; border-bottom-left-radius: 0");
        assert!(ex("border-radius", "20px / 10px").starts_with("border-top-left-radius: 20px 10px; "));
        // numbers without a unit around the slash: across / down, never a division
        assert_eq!(
            ex("border-radius", "30 / 12"),
            "border-top-left-radius: 30 12; border-top-right-radius: 30 12; border-bottom-right-radius: 30 12; border-bottom-left-radius: 30 12"
        );
        assert!(ex("border-radius", "10 20 / 5").starts_with("border-top-left-radius: 10 5; border-top-right-radius: 20 5; "));
        assert_eq!(ex("border-radius", "1 2 3 4/5 6"), "border-top-left-radius: 1 5; border-top-right-radius: 2 6; border-bottom-right-radius: 3 5; border-bottom-left-radius: 4 6");
        assert_eq!(ex("border-radius", "1 / 2 / 3"), "invalid");
    }

    #[test]
    fn background() {
        assert_eq!(ex("background", "#123456"), "background-color: #123456; background-image: none; background-gradient-to: none");
        assert_eq!(
            ex("background", "url(\"a b.png\") center / cover no-repeat, linear-gradient(to right, red, blue) rgba(0, 0, 0, 0.5)"),
            "background-color: rgba(0, 0, 0, 0.5); background-image: url(\"a b.png\"), linear-gradient(to right, red, blue); background-size: cover, auto; \
             background-position: center, 0 0; background-repeat: no-repeat, repeat; background-gradient-to: none"
        );
        assert!(ex("background", "linear-gradient(red, blue) text").ends_with("background-origin: padding-box; background-clip: text"));
        assert!(ex("background", "red content-box padding-box").ends_with("background-origin: content-box; background-clip: padding-box"));
        assert!(ex("background", "url(x.png) 10px 20px/30px auto repeat-x").contains("background-size: 30px auto; background-position: 10px 20px; background-repeat: repeat-x"));
        assert!(ex("background", "none").starts_with("background-color: transparent; background-image: none"));
        // a color only in the last layer
        assert_eq!(ex("background", "red, url(a.png)"), "invalid");
    }

    #[test]
    fn a_var_waits_through_two_shorthands() {
        // `border` sets `border-width`; the rule index may split that again
        let d = |name: &str, value: &str| Declaration { name: name.to_string(), value: value.to_string(), important: false, pos: crate::Pos::default() };
        let mut first = Vec::new();
        assert_eq!(expand_decl(&d("border", "var(--line)"), &mut first), Expanded::Yes);
        assert_eq!(first[0].value, "\u{1}border\u{1}var(--line)");
        let sides = expand_families(&first, 1 << 8);
        let names: Vec<&str> = sides.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["border-top-width", "border-right-width", "border-bottom-width", "border-left-width", "border-style", "border-color"]);
        assert!(sides.iter().all(|d| d.value == first[0].value));
        assert_eq!(resolve_pending("border-left-width", "\u{1}border\u{1}2px solid red"), Some("2px".to_string()));
        assert_eq!(resolve_pending("border-color", "\u{1}border\u{1}2px solid red"), Some("red".to_string()));
        assert_eq!(resolve_pending("border-color", "\u{1}border\u{1}2px solid"), Some("currentcolor".to_string()), "a border without a color has the text color");
        assert_eq!(resolve_pending("border-top-right-radius", "\u{1}border-radius\u{1}4px 8px"), Some("8px".to_string()));
    }

    #[test]
    fn keyframes_name_a_property_the_same_way() {
        let d = |name: &str, value: &str| Declaration { name: name.to_string(), value: value.to_string(), important: false, pos: crate::Pos::default() };
        // one frame with single corners: the other frames get the corners too
        let mut frames = vec![(0.0, vec![d("border-radius", "4px"), d("border-width", "1px")]), (1.0, vec![d("border-radius", "8px 0")])];
        expand_keyframes(&mut frames);
        let names: Vec<&str> = frames[0].1.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius", "border-width"]);
        assert!(frames[0].1[..4].iter().all(|d| d.value == "4px"));
        assert_eq!(frames[1].1[1].value, "0");
        let mut frames = vec![(0.0, vec![d("border-radius", "4px"), d("margin", "4 8")]), (1.0, vec![d("border-radius", "8px")])];
        expand_keyframes(&mut frames);
        assert_eq!((frames[0].1[0].name.as_str(), frames[0].1[1].name.as_str()), ("border-radius", "margin"));
    }
}
