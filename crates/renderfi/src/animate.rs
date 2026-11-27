//! CSS transitions.
//!
//! Styles are computed as usual. Then, for each node with a `transition`
//! value, the new computed style is compared with the last one, field by
//! field. A changed field starts a track from the value shown now to the new
//! value. Tracks write their current value into the computed style.
//! Working on typed computed values means inherited properties (like
//! `color`) transition with no extra code.

use rf_core::NodeId;
use rf_core::deco::{BgLayer, Shadow, TextShadows};
use rf_core::effects::{Blend, ClipPath, FilterList, MaskImage};
use rf_core::style::{ComputedStyle, TransformList, TransformOrigin};
use rf_layout::{Dimension, Edges};
use std::collections::HashMap;
use std::sync::Arc;

/// One entry of a `transition` value.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    /// Index into `FIELDS`, or None for `all`.
    field: Option<usize>,
    duration: f64,
    delay: f64,
    easing: Easing,
}

/// A CSS timing function: how a transition's progress (0 to 1) maps to
/// how far it has gone. Widgets that animate from code use it with times
/// and curves a skin gives in CSS variables.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Linear,
    CubicBezier(f32, f32, f32, f32),
    /// `steps(n, jump-end)`
    Steps(u32),
}

impl Easing {
    /// `linear`, `ease`, `ease-in`, `ease-out`, `ease-in-out`,
    /// `cubic-bezier(x1, y1, x2, y2)` or `steps(n)`.
    pub fn parse(s: &str) -> Option<Easing> {
        Some(match s {
            "linear" => Easing::Linear,
            "ease" => Easing::CubicBezier(0.25, 0.1, 0.25, 1.0),
            "ease-in" => Easing::CubicBezier(0.42, 0.0, 1.0, 1.0),
            "ease-out" => Easing::CubicBezier(0.0, 0.0, 0.58, 1.0),
            "ease-in-out" => Easing::CubicBezier(0.42, 0.0, 0.58, 1.0),
            _ => {
                let args = |p: &str| -> Option<Vec<f32>> {
                    let inner = s.strip_prefix(p)?.strip_suffix(')')?;
                    inner.split(',').map(|v| v.trim().parse().ok()).collect()
                };
                if let Some(v) = args("cubic-bezier(") {
                    if v.len() == 4 && (0.0..=1.0).contains(&v[0]) && (0.0..=1.0).contains(&v[2]) {
                        return Some(Easing::CubicBezier(v[0], v[1], v[2], v[3]));
                    }
                    return None;
                }
                let inner = s.strip_prefix("steps(")?.strip_suffix(')')?;
                let n: u32 = inner.split(',').next()?.trim().parse().ok()?;
                Easing::Steps(n.max(1))
            }
        })
    }

    /// Progress 0..1 -> eased value.
    pub fn apply(self, t: f32) -> f32 {
        match self {
            Easing::Linear => t,
            Easing::Steps(n) => (t * n as f32).floor() / n as f32,
            Easing::CubicBezier(x1, y1, x2, y2) => {
                // solve x(u) = t for u (Newton, then bisection), return y(u)
                let bez = |a: f32, b: f32, u: f32| 3.0 * a * u * (1.0 - u) * (1.0 - u) + 3.0 * b * u * u * (1.0 - u) + u * u * u;
                let dbez = |a: f32, b: f32, u: f32| 3.0 * a * (1.0 - u) * (1.0 - u) + 6.0 * (b - a) * u * (1.0 - u) + 3.0 * (1.0 - b) * u * u;
                let mut u = t;
                for _ in 0..6 {
                    let d = dbez(x1, x2, u);
                    if d.abs() < 1e-6 {
                        break;
                    }
                    u = (u - (bez(x1, x2, u) - t) / d).clamp(0.0, 1.0);
                }
                if (bez(x1, x2, u) - t).abs() > 1e-4 {
                    let (mut lo, mut hi) = (0.0f32, 1.0f32);
                    for _ in 0..24 {
                        u = (lo + hi) / 2.0;
                        if bez(x1, x2, u) < t { lo = u } else { hi = u }
                    }
                }
                bez(y1, y2, u)
            }
        }
    }
}

fn parse_time(s: &str) -> Option<f64> {
    if let Some(v) = s.strip_suffix("ms") {
        v.parse::<f64>().ok().map(|v| v / 1000.0)
    } else {
        s.strip_suffix('s')?.parse().ok()
    }
}

/// Parse a `transition` value. Unknown properties are reported in `errors`.
pub fn parse(value: &str, errors: &mut Vec<String>) -> Vec<Transition> {
    let mut out = Vec::new();
    // `none`: no transitions (a rule that turns off the ones of another)
    if value.trim() == "none" {
        return out;
    }
    for part in split_top(value) {
        let mut field = None;
        let mut all = false;
        let mut times = Vec::new();
        let mut easing = Easing::CubicBezier(0.25, 0.1, 0.25, 1.0); // CSS default: ease
        for tok in split_ws_top(part) {
            if let Some(t) = parse_time(tok) {
                times.push(t);
            } else if let Some(e) = Easing::parse(tok) {
                easing = e;
            } else if tok == "all" {
                all = true;
            } else if let Some(i) = FIELDS.iter().position(|f| f.name == tok) {
                field = Some(i);
            } else {
                errors.push(format!("transition: '{tok}' is not an animatable property or a time/easing"));
            }
        }
        let duration = times.first().copied().unwrap_or(0.0).max(0.0);
        if duration > 0.0 && (all || field.is_some()) {
            out.push(Transition { field: if all { None } else { field }, duration, delay: times.get(1).copied().unwrap_or(0.0), easing });
        }
    }
    out
}

/// Split on commas that are not inside parentheses.
fn split_top(s: &str) -> Vec<&str> {
    let (mut depth, mut start, mut out) = (0, 0, Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out.retain(|p| !p.is_empty());
    out
}

/// Split on whitespace that is not inside parentheses.
fn split_ws_top(s: &str) -> Vec<&str> {
    let (mut depth, mut start, mut out) = (0, None, Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c.is_whitespace() && depth == 0 => {
                if let Some(st) = start.take() {
                    out.push(&s[st..i]);
                }
                continue;
            }
            _ => {}
        }
        if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(st) = start {
        out.push(&s[st..]);
    }
    out
}

// ---- animatable fields ------------------------------------------------------

/// A field value that can be interpolated.
#[derive(Clone, Debug, PartialEq)]
enum Val {
    F(f32),
    /// Straight alpha 0xAARRGGBB.
    C(u32),
    D(Dimension),
    E([f32; 4]),
    /// (in a box: a list is far larger than the other values)
    T(Box<TransformList>),
    /// A `transform-origin` or `perspective-origin`: x and y in px, x and y
    /// in percent, then z in px. `None` for a node without a transform: its
    /// origin is not known (the computed style keeps an origin only next
    /// to a transform). Also `None` for a `perspective` of `none`.
    O(Option<[f32; 5]>),
    /// A `filter` or `backdrop-filter` list.
    Filter(FilterList),
    /// A `clip-path` (`None`: no shape).
    Clip(Option<ClipPath>),
    /// A `box-shadow` list.
    Shadows(Vec<Shadow>),
    /// The `background-image` layers with their sizes, places and repeats.
    Layers(Vec<BgLayer>),
    /// The radius of one corner: across, down.
    Corner([f32; 2]),
    /// A `font-weight`, 1 to 1000.
    Weight(f32),
    TextShadows(TextShadows),
    /// A `mask-image` (`None`: no mask).
    Mask(Option<MaskImage>),
    Blend(Blend),
}

impl Val {
    /// The value is not known (see `Val::O`): nothing to animate from or to.
    fn is_unknown(&self) -> bool {
        *self == Val::O(None)
    }
}

fn origin_val(o: &TransformOrigin) -> Val {
    Val::O(Some([o.x, o.y, o.x_percent, o.y_percent, o.z]))
}

/// Two values that have nothing in between (a blend mode, a picture and
/// a gradient): the first up to the middle, then the second. This is how
/// CSS animates such values in keyframes.
fn flip(a: &Val, b: &Val, t: f32) -> Val {
    if t < 0.5 { a.clone() } else { b.clone() }
}

/// False for a pair that has nothing in between (see `flip`). A
/// transition of `all` does not animate such a pair: it switches at once,
/// as in CSS. A transition that names the property flips it half way.
fn blends(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Shadows(x), Val::Shadows(y)) => rf_core::deco::mix_shadows(x, y, 0.5).is_some(),
        (Val::Mask(Some(x)), Val::Mask(Some(y))) => rf_core::deco::mix_image(x, y, 0.5).is_some(),
        (Val::Mask(_), Val::Mask(_)) | (Val::Blend(_), Val::Blend(_)) => false,
        _ => true,
    }
}

fn lerp(a: &Val, b: &Val, t: f32) -> Val {
    let l = |x: f32, y: f32| x + (y - x) * t;
    match (a, b) {
        // shadow by shadow, the shorter list filled up; inset only with inset
        (Val::Shadows(x), Val::Shadows(y)) => rf_core::deco::mix_shadows(x, y, t).map_or_else(|| flip(a, b, t), Val::Shadows),
        // gradients with the same stops blend; other backgrounds cross-fade
        (Val::Layers(x), Val::Layers(y)) => Val::Layers(rf_core::deco::mix_layers(x, y, t)),
        (Val::Corner(x), Val::Corner(y)) => Val::Corner([l(x[0], y[0]), l(x[1], y[1])]),
        (Val::Weight(x), Val::Weight(y)) => Val::Weight(l(*x, *y)),
        (Val::TextShadows(x), Val::TextShadows(y)) => Val::TextShadows(x.mix(y, t)),
        (Val::Mask(Some(x)), Val::Mask(Some(y))) => rf_core::deco::mix_image(x, y, t).map_or_else(|| flip(a, b, t), |m| Val::Mask(Some(m))),
        (Val::Mask(_), Val::Mask(_)) | (Val::Blend(_), Val::Blend(_)) => flip(a, b, t),
        (Val::F(x), Val::F(y)) => Val::F(l(*x, *y)),
        (Val::C(x), Val::C(y)) => Val::C(lerp_color(*x, *y, t)),
        // px, % and calc() mix (CSS interpolates them as calc)
        (Val::D(x), Val::D(y)) if x.linear().is_some() && y.linear().is_some() => {
            let ((p0, v0), (p1, v1)) = (x.linear().unwrap(), y.linear().unwrap());
            Val::D(Dimension::from_linear(l(p0, p1), l(v0, v1)))
        }
        (Val::E(x), Val::E(y)) => Val::E([l(x[0], y[0]), l(x[1], y[1]), l(x[2], y[2]), l(x[3], y[3])]),
        // px and percent parts blend each on their own (like calc)
        (Val::O(Some(x)), Val::O(Some(y))) => Val::O(Some([0, 1, 2, 3, 4].map(|i| l(x[i], y[i])))),
        // lists with different functions switch at the end too
        (Val::T(x), Val::T(y)) => x.mix(y, t).map_or_else(|| if t < 1.0 { a.clone() } else { b.clone() }, |l| Val::T(Box::new(l))),
        // filter lists blend function by function; lists that do not match switch
        (Val::Filter(x), Val::Filter(y)) => x.mix(y, t).map_or_else(|| if t < 1.0 { a.clone() } else { b.clone() }, Val::Filter),
        // shapes of the same kind blend; others switch
        (Val::Clip(Some(x)), Val::Clip(Some(y))) => x.mix(y, t).map_or_else(|| if t < 1.0 { a.clone() } else { b.clone() }, |c| Val::Clip(Some(c))),
        // different units or auto: switch at the end (CSS: discrete)
        _ => if t < 1.0 { a.clone() } else { b.clone() },
    }
}

/// Interpolate in premultiplied sRGB (no dark fringes when fading from transparent).
fn lerp_color(a: u32, b: u32, t: f32) -> u32 {
    let ch = |c: u32, s: u32| ((c >> s) & 0xFF) as f32 / 255.0;
    let (aa, ba) = (ch(a, 24), ch(b, 24));
    let alpha = aa + (ba - aa) * t;
    if alpha <= 0.0 {
        return 0;
    }
    let mut out = ((alpha * 255.0).round() as u32) << 24;
    for s in [16, 8, 0] {
        let pa = ch(a, s) * aa;
        let pb = ch(b, s) * ba;
        let v = (pa + (pb - pa) * t) / alpha;
        out |= ((v.clamp(0.0, 1.0) * 255.0).round() as u32) << s;
    }
    out
}

struct Field {
    name: &'static str,
    get: fn(&ComputedStyle) -> Val,
    set: fn(&mut ComputedStyle, Val),
}

fn edges_px(e: &Edges<Dimension>) -> [f32; 4] {
    let p = |d: Dimension| if let Dimension::Px(v) = d { v } else { 0.0 };
    [p(e.top), p(e.right), p(e.bottom), p(e.left)]
}

/// Set the px sides; a side that is auto or a percentage stays (the
/// fields of the single sides animate those).
fn set_edges_px(e: &mut Edges<Dimension>, v: [f32; 4]) {
    for (side, v) in [&mut e.top, &mut e.right, &mut e.bottom, &mut e.left].into_iter().zip(v) {
        if matches!(side, Dimension::Px(_)) {
            *side = Dimension::Px(v);
        }
    }
}

macro_rules! field {
    ($name:literal, F, $($path:tt)+) => {
        Field { name: $name, get: |s| Val::F(s.$($path)+), set: |s, v| if let Val::F(x) = v { s.$($path)+ = x } }
    };
    ($name:literal, C, $($path:tt)+) => {
        Field { name: $name, get: |s| Val::C(s.$($path)+), set: |s, v| if let Val::C(x) = v { s.$($path)+ = x } }
    };
    ($name:literal, D, $($path:tt)+) => {
        Field { name: $name, get: |s| Val::D(s.$($path)+), set: |s, v| if let Val::D(x) = v { s.$($path)+ = x } }
    };

}

/// The radius of corner `$i` (0: top left, then clockwise).
macro_rules! corner {
    ($name:literal, $i:literal) => {
        Field {
            name: $name,
            get: |s| Val::Corner(s.paint.radii()[$i]),
            set: |s, v| {
                if let Val::Corner(x) = v {
                    // (the same as `border-radius`: no radius of its own)
                    let own = (x != [s.paint.border_radius; 2]).then_some(x);
                    if own.is_some() || s.paint.deco.is_some() {
                        s.paint.deco_mut().corners[$i] = own;
                        s.paint.trim_deco();
                    }
                }
            },
        }
    };
}

/// The color of border side `$i` (0: top, then clockwise).
macro_rules! side_color {
    ($name:literal, $i:literal) => {
        Field {
            name: $name,
            get: |s| Val::C(s.paint.border_sides()[$i].1),
            set: |s, v| {
                if let Val::C(x) = v {
                    let own = (x != s.paint.border_color).then_some(x);
                    if own.is_some() || s.paint.deco.is_some() {
                        s.paint.deco_mut().sides[$i].color = own;
                        s.paint.trim_deco();
                    }
                }
            },
        }
    };
}

/// The width of border side `$i` (0: top, then clockwise).
macro_rules! side_width {
    ($name:literal, $i:literal) => {
        Field {
            name: $name,
            get: |s| Val::F(s.paint.border_sides()[$i].0),
            set: |s, v| {
                if let Val::F(x) = v {
                    let own = (x != s.paint.border_width).then_some(x.max(0.0));
                    if own.is_some() || s.paint.deco.is_some() {
                        s.paint.deco_mut().sides[$i].width = own;
                        s.paint.trim_deco();
                        s.sync_border();
                    }
                }
            },
        }
    };
}

/// Every animatable property and where it lives in the computed style.
static FIELDS: &[Field] = &[
    field!("background-color", C, paint.background),
    field!("background-gradient-to", C, paint.gradient_to),
    field!("border-color", C, paint.border_color),
    field!("color", C, text.color),
    field!("opacity", F, paint.opacity),
    field!("border-radius", F, paint.border_radius),
    Field { name: "transform", get: |s| Val::T(Box::new(s.paint.transform_list())), set: |s, v| if let Val::T(x) = v { s.paint.set_transform_list(*x) } },
    // after `transform`: an origin is kept only next to a transform
    Field {
        name: "transform-origin",
        get: |s| s.paint.transform.as_ref().map_or(Val::O(None), |t| origin_val(&t.origin)),
        set: |s, v| {
            if let (Val::O(Some([x, y, x_percent, y_percent, z])), Some(t)) = (v, &mut s.paint.transform) {
                t.origin = TransformOrigin { x, y, x_percent, y_percent, z };
            }
        },
    },
    // `none` has no distance: nothing to blend from or to
    Field {
        name: "perspective",
        get: |s| s.paint.transform.as_ref().filter(|t| t.perspective > 0.0).map_or(Val::O(None), |t| Val::F(t.perspective)),
        set: |s, v| {
            if let (Val::F(d), Some(t)) = (v, &mut s.paint.transform) {
                t.perspective = d.max(0.0);
            }
        },
    },
    Field {
        name: "perspective-origin",
        get: |s| s.paint.transform.as_ref().filter(|t| t.perspective > 0.0).map_or(Val::O(None), |t| origin_val(&t.perspective_origin)),
        set: |s, v| {
            if let (Val::O(Some([x, y, x_percent, y_percent, _])), Some(t)) = (v, &mut s.paint.transform) {
                t.perspective_origin = TransformOrigin { x, y, x_percent, y_percent, z: 0.0 };
            }
        },
    },
    Field {
        name: "filter",
        get: |s| Val::Filter(s.paint.effects.as_ref().map_or_else(FilterList::default, |e| e.filter.clone())),
        set: |s, v| {
            if let Val::Filter(x) = v {
                s.paint.effects_mut().filter = x;
                s.paint.trim_effects();
            }
        },
    },
    Field {
        name: "backdrop-filter",
        get: |s| Val::Filter(s.paint.effects.as_ref().map_or_else(FilterList::default, |e| e.backdrop.clone())),
        set: |s, v| {
            if let Val::Filter(x) = v {
                s.paint.effects_mut().backdrop = x;
                s.paint.trim_effects();
            }
        },
    },
    Field {
        name: "clip-path",
        get: |s| Val::Clip(s.paint.effects.as_ref().and_then(|e| e.clip_path.clone())),
        set: |s, v| {
            if let Val::Clip(x) = v {
                s.paint.effects_mut().clip_path = x;
                s.paint.trim_effects();
            }
        },
    },
    Field {
        name: "mask-image",
        get: |s| Val::Mask(s.paint.effects.as_ref().and_then(|e| e.mask.clone())),
        set: |s, v| {
            if let Val::Mask(x) = v {
                s.paint.effects_mut().mask = x;
                s.paint.trim_effects();
            }
        },
    },
    Field {
        name: "mix-blend-mode",
        get: |s| Val::Blend(s.paint.effects.as_ref().map_or(Blend::Normal, |e| e.blend)),
        set: |s, v| {
            if let Val::Blend(x) = v {
                s.paint.effects_mut().blend = x;
                s.paint.trim_effects();
            }
        },
    },
    Field {
        name: "box-shadow",
        get: |s| Val::Shadows(s.paint.deco.as_ref().map_or_else(Vec::new, |d| d.shadows.clone())),
        set: |s, v| {
            if let Val::Shadows(x) = v {
                s.paint.deco_mut().shadows = x;
                s.paint.trim_deco();
            }
        },
    },
    Field {
        name: "background-image",
        get: |s| Val::Layers(s.paint.deco.as_ref().map_or_else(Vec::new, |d| d.layers.clone())),
        set: |s, v| {
            if let Val::Layers(x) = v {
                s.paint.deco_mut().layers = x;
                s.paint.trim_deco();
            }
        },
    },
    corner!("border-top-left-radius", 0),
    corner!("border-top-right-radius", 1),
    corner!("border-bottom-right-radius", 2),
    corner!("border-bottom-left-radius", 3),
    side_color!("border-top-color", 0),
    side_color!("border-right-color", 1),
    side_color!("border-bottom-color", 2),
    side_color!("border-left-color", 3),
    Field {
        name: "outline-color",
        // (alpha 0 is the text color: what is drawn is what blends)
        get: |s| Val::C(s.paint.deco.as_ref().map_or(0, |d| if d.outline.color >> 24 == 0 { s.text.color } else { d.outline.color })),
        set: |s, v| {
            if let (Val::C(x), Some(d)) = (v, &mut s.paint.deco) {
                d.outline.color = x;
            }
        },
    },
    Field {
        name: "outline-width",
        get: |s| Val::F(s.paint.deco.as_ref().map_or(0.0, |d| if d.outline.is_none() { 0.0 } else { d.outline.width })),
        set: |s, v| {
            if let (Val::F(x), Some(d)) = (v, &mut s.paint.deco) {
                d.outline.width = x.max(0.0);
            }
        },
    },
    Field {
        name: "outline-offset",
        get: |s| Val::F(s.paint.deco.as_ref().map_or(0.0, |d| d.outline.offset)),
        set: |s, v| {
            if let (Val::F(x), Some(d)) = (v, &mut s.paint.deco) {
                d.outline.offset = x;
            }
        },
    },
    Field { name: "text-shadow", get: |s| Val::TextShadows(s.text.shadows), set: |s, v| if let Val::TextShadows(x) = v { s.text.shadows = x } },
    Field { name: "font-weight", get: |s| Val::Weight(s.text.weight as f32), set: |s, v| if let Val::Weight(x) = v { s.text.weight = x.round().clamp(1.0, 1000.0) as u16 } },
    field!("font-size", F, text.font_size),
    field!("flex-grow", F, layout.flex_grow),
    field!("flex-shrink", F, layout.flex_shrink),
    field!("width", D, layout.size.width),
    field!("height", D, layout.size.height),
    field!("min-width", D, layout.min_size.width),
    field!("min-height", D, layout.min_size.height),
    field!("max-width", D, layout.max_size.width),
    field!("max-height", D, layout.max_size.height),
    field!("flex-basis", D, layout.flex_basis),
    field!("left", D, layout.inset.left),
    field!("top", D, layout.inset.top),
    field!("right", D, layout.inset.right),
    field!("bottom", D, layout.inset.bottom),
    // (both gaps; reads the column gap)
    Field {
        name: "gap",
        get: |s| Val::F(s.layout.gap.width),
        set: |s, v| {
            if let Val::F(x) = v {
                s.layout.gap = rf_layout::Size { width: x, height: x };
            }
        },
    },
    field!("row-gap", F, layout.gap.height),
    field!("column-gap", F, layout.gap.width),
    field!("margin-top", D, layout.margin.top),
    field!("margin-right", D, layout.margin.right),
    field!("margin-bottom", D, layout.margin.bottom),
    field!("margin-left", D, layout.margin.left),
    field!("padding-top", D, layout.padding.top),
    field!("padding-right", D, layout.padding.right),
    field!("padding-bottom", D, layout.padding.bottom),
    field!("padding-left", D, layout.padding.left),
    Field {
        name: "border-width",
        get: |s| Val::F(s.paint.border_width),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.border_width = x;
                s.sync_border();
            }
        },
    },
    side_width!("border-top-width", 0),
    side_width!("border-right-width", 1),
    side_width!("border-bottom-width", 2),
    side_width!("border-left-width", 3),
    Field { name: "padding", get: |s| Val::E(edges_px(&s.layout.padding)), set: |s, v| if let Val::E(e) = v { set_edges_px(&mut s.layout.padding, e) } },
    Field { name: "margin", get: |s| Val::E(edges_px(&s.layout.margin)), set: |s, v| if let Val::E(e) = v { set_edges_px(&mut s.layout.margin, e) } },
];

/// Is this field part of layout (so animating it needs a relayout)?
fn is_layout(field: usize) -> bool {
    !matches!(
        FIELDS[field].name,
        "background-color"
            | "background-gradient-to"
            | "border-color"
            | "color"
            | "opacity"
            | "border-radius"
            | "transform"
            | "transform-origin"
            | "perspective"
            | "perspective-origin"
            | "filter"
            | "backdrop-filter"
            | "clip-path"
            | "mask-image"
            | "mix-blend-mode"
            | "box-shadow"
            | "background-image"
            | "border-top-left-radius"
            | "border-top-right-radius"
            | "border-bottom-right-radius"
            | "border-bottom-left-radius"
            | "border-top-color"
            | "border-right-color"
            | "border-bottom-color"
            | "border-left-color"
            | "outline-color"
            | "outline-width"
            | "outline-offset"
            | "text-shadow"
    )
}

/// The field moves the node's transform: its functions or its origin.
fn is_transform(field: usize) -> bool {
    matches!(FIELDS[field].name, "transform" | "transform-origin")
}

fn is_origin(field: usize) -> bool {
    FIELDS[field].name == "transform-origin"
}

// ---- running transitions ------------------------------------------------------

#[derive(Clone, Debug)]
struct Track {
    field: usize,
    from: Val,
    to: Val,
    /// The value once done: `to`, or `auto` for a size animated to auto.
    end: Val,
    /// `to` is `auto` and still to be measured (see `Animator::resolve`).
    pending: bool,
    start: f64,
    delay: f64,
    duration: f64,
    easing: Easing,
}

impl Track {
    fn value(&self, now: f64) -> (Val, bool) {
        if self.pending {
            // the measuring layout sees the end value
            return (self.end.clone(), false);
        }
        let t = ((now - self.start - self.delay) / self.duration).clamp(0.0, 1.0) as f32;
        if t >= 1.0 {
            return (self.end.clone(), true);
        }
        (lerp(&self.from, &self.to, self.easing.apply(t)), false)
    }
}

// ---- keyframe animations ----------------------------------------------------

/// One entry of an `animation` value.
#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    name: String,
    duration: f64,
    delay: f64,
    easing: Easing,
    /// None = infinite.
    count: Option<f64>,
    alternate: bool,
    forwards: bool,
}

/// Parse an `animation` value (comma-separated list).
pub fn parse_animations(value: &str, errors: &mut Vec<String>) -> Vec<Animation> {
    let mut out = Vec::new();
    for part in split_top(value) {
        let mut a = Animation {
            name: String::new(),
            duration: 0.0,
            delay: 0.0,
            easing: Easing::CubicBezier(0.25, 0.1, 0.25, 1.0),
            count: Some(1.0),
            alternate: false,
            forwards: false,
        };
        let mut times = Vec::new();
        for tok in split_ws_top(part) {
            if let Some(t) = parse_time(tok) {
                times.push(t);
            } else if let Some(e) = Easing::parse(tok) {
                a.easing = e;
            } else if tok == "infinite" {
                a.count = None;
            } else if let Ok(n) = tok.parse::<f64>() {
                a.count = Some(n.max(0.0));
            } else if tok == "alternate" {
                a.alternate = true;
            } else if tok == "forwards" || tok == "both" {
                a.forwards = true;
            } else if matches!(tok, "normal" | "none" | "backwards" | "running") {
            } else if a.name.is_empty() {
                a.name = tok.to_string();
            } else {
                errors.push(format!("animation: unknown word '{tok}'"));
            }
        }
        a.duration = times.first().copied().unwrap_or(0.0).max(0.0);
        a.delay = times.get(1).copied().unwrap_or(0.0);
        if !a.name.is_empty() && a.duration > 0.0 {
            out.push(a);
        }
    }
    out
}

/// A keyframe value as text -> a value of the same kind as `like`.
fn parse_val(like: &Val, text: &str) -> Option<Val> {
    let t = text.trim();
    Some(match like {
        // (a percentage is a share of one: `opacity: 50%`)
        Val::F(_) => match t.strip_suffix('%') {
            Some(p) => Val::F(p.trim().parse::<f32>().ok()? / 100.0),
            None => Val::F(t.strip_suffix("px").unwrap_or(t).parse().ok()?),
        },
        Val::C(_) => Val::C(rf_core::value::parse_color(t)?),
        Val::D(_) => Val::D(rf_core::style::dimension(rf_core::Length::parse(t)?)),
        Val::E(_) => Val::E(rf_core::value::parse_edges(t)?),
        Val::T(_) => Val::T(Box::new(TransformList::parse(t).ok()?)),
        Val::O(_) => origin_val(&TransformOrigin::parse(t).ok()?),
        Val::Filter(_) => Val::Filter(FilterList::parse(t).ok()?),
        Val::Clip(_) => Val::Clip(ClipPath::parse(t).ok()?),
        Val::Shadows(_) => Val::Shadows(Shadow::parse_list(t).ok()?),
        Val::Layers(_) => Val::Layers(rf_core::deco::parse_layers(t, "", "", "").ok()?),
        Val::Corner(_) => Val::Corner(rf_core::deco::parse_corner(t)?),
        Val::Weight(_) => Val::Weight(match t {
            "normal" => 400.0,
            "bold" => 700.0,
            _ => t.parse().ok().filter(|w| (1.0..=1000.0).contains(w))?,
        }),
        // (a shadow without a color: black, the text color is not known here)
        Val::TextShadows(_) => Val::TextShadows(TextShadows::parse(t, 0xFF00_0000).ok()?),
        Val::Mask(_) => Val::Mask(MaskImage::parse(t).ok()?),
        Val::Blend(_) => Val::Blend(Blend::parse(t)?),
    })
}

#[derive(Default)]
pub(crate) struct Animator {
    /// Last target (un-animated) style of each node with transitions.
    targets: HashMap<NodeId, ComputedStyle>,
    tracks: HashMap<NodeId, Vec<Track>>,
    /// Nodes with a size track still to be measured.
    pending: Vec<NodeId>,
    parsed: HashMap<Arc<str>, Arc<Vec<Transition>>>,
    /// Keyframe animations per node: the `animation` value and when it started.
    playing: HashMap<NodeId, (Arc<str>, f64)>,
    parsed_animations: HashMap<Arc<str>, Arc<Vec<Animation>>>,
}

/// What `apply` found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Running {
    pub any: bool,
    pub layout: bool,
    /// The `transform` is moving in this frame (its functions or its origin).
    pub transform: bool,
    /// Keyframes set the `transform-origin` in this frame.
    pub origin: bool,
}

/// `width` and `height`: sizes that can animate to and from `auto`.
fn is_size(field: usize) -> bool {
    matches!(FIELDS[field].name, "width" | "height")
}

impl Animator {
    pub fn specs(&mut self, value: &Arc<str>, errors: &mut Vec<String>) -> Arc<Vec<Transition>> {
        if let Some(p) = self.parsed.get(value) {
            return p.clone();
        }
        let p = Arc::new(parse(value, errors));
        self.parsed.insert(value.clone(), p.clone());
        p
    }

    /// `cs` is the new target style. Start tracks for changed fields, then
    /// write the current animated values into `cs`.
    ///
    /// `width`/`height` animate to and from `auto` (like CSS
    /// `interpolate-size: allow-keywords`): `auto` at the start is the size
    /// of the last layout (`last_size`); `auto` at the end is measured by
    /// the caller with one extra layout (see `take_pending` and `resolve`).
    pub fn apply(&mut self, node: NodeId, cs: &mut ComputedStyle, specs: &[Transition], now: f64, last_size: Option<(f32, f32)>) -> Running {
        let spec_for = |f: usize| specs.iter().rev().find(|s| s.field == Some(f) || s.field.is_none());
        if let Some(prev) = self.targets.get(&node) {
            for (f, field) in FIELDS.iter().enumerate() {
                let (old, new) = ((field.get)(prev), (field.get)(cs));
                if old == new || old.is_unknown() || new.is_unknown() {
                    continue;
                }
                let Some(spec) = spec_for(f) else { continue };
                // nothing in between: `all` does not animate it
                if spec.field.is_none() && !blends(&old, &new) {
                    continue;
                }
                let tracks = self.tracks.entry(node).or_default();
                // start from what is on screen now (mid-transition reversal)
                let mut from = match tracks.iter().position(|t| t.field == f) {
                    Some(i) => tracks.swap_remove(i).value(now).0,
                    None => old,
                };
                let auto = Val::D(Dimension::Auto);
                if is_size(f) && from == auto
                    && let Some((w, h)) = last_size
                {
                    from = Val::D(Dimension::Px(if field.name == "width" { w } else { h }));
                }
                let pending = is_size(f) && new == auto && from != auto;
                if pending {
                    self.pending.push(node);
                }
                tracks.push(Track { field: f, from, to: new.clone(), end: new, pending, start: now, delay: spec.delay, duration: spec.duration, easing: spec.easing });
            }
        }
        self.targets.insert(node, cs.clone());

        let mut running = Running::default();
        if let Some(tracks) = self.tracks.get_mut(&node) {
            tracks.retain(|t| {
                let (v, done) = t.value(now);
                (FIELDS[t.field].set)(cs, v);
                if !done {
                    running.any = true;
                    running.layout |= is_layout(t.field);
                    running.transform |= is_transform(t.field);
                }
                !done
            });
            if tracks.is_empty() {
                self.tracks.remove(&node);
            }
        }
        running
    }

    /// Nodes whose `auto` end size must be measured: lay out with the
    /// styles from `apply` (they hold `auto` there), then call `resolve`.
    pub fn take_pending(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.pending)
    }

    /// The nodes that are moving and the styles they move to (with `auto`
    /// for a size moving to `auto`). An `auto` end is measured with these:
    /// a body that slides open while its padding grows must be measured
    /// with the padding it ends with, or the slide stops short and jumps.
    pub fn ends(&self) -> impl Iterator<Item = (NodeId, &ComputedStyle)> + '_ {
        self.tracks.keys().filter_map(|n| Some((*n, self.targets.get(n)?)))
    }

    /// The measured border-box size of a pending node: its size tracks get
    /// their end in px, and `cs` gets the values to show now.
    pub fn resolve(&mut self, node: NodeId, size: (f32, f32), cs: &mut ComputedStyle, now: f64) {
        let Some(tracks) = self.tracks.get_mut(&node) else { return };
        for t in tracks.iter_mut().filter(|t| t.pending) {
            t.pending = false;
            t.to = Val::D(Dimension::Px(if FIELDS[t.field].name == "width" { size.0 } else { size.1 }));
            (FIELDS[t.field].set)(cs, t.value(now).0);
        }
    }

    /// Play the node's keyframe animations into `cs` (after transitions).
    pub fn animate(
        &mut self,
        node: NodeId,
        cs: &mut ComputedStyle,
        value: &Arc<str>,
        keyframes: &HashMap<String, rf_markup::Keyframes>,
        now: f64,
        errors: &mut Vec<String>,
    ) -> Running {
        // a new or changed value starts the animations now
        let start = match self.playing.get(&node) {
            Some((v, start)) if v == value => *start,
            _ => {
                self.playing.insert(node, (value.clone(), now));
                now
            }
        };
        let list = match self.parsed_animations.get(value) {
            Some(l) => l.clone(),
            None => {
                let l = Arc::new(parse_animations(value, errors));
                self.parsed_animations.insert(value.clone(), l.clone());
                l
            }
        };
        let base = cs.clone();
        let mut running = Running::default();
        for a in list.iter() {
            let Some(kf) = keyframes.get(&a.name) else {
                errors.push(format!("animation: no @keyframes named '{}'", a.name));
                continue;
            };
            let local = now - start - a.delay;
            if local < 0.0 {
                running.any = true; // waiting for the delay
                continue;
            }
            let iteration = local / a.duration;
            let finished = a.count.is_some_and(|c| iteration >= c);
            if finished && !a.forwards {
                continue;
            }
            let (whole, mut p) = if finished {
                let c = a.count.unwrap_or(1.0);
                (c.ceil() - 1.0, if c.fract() == 0.0 { 1.0 } else { c.fract() })
            } else {
                (iteration.floor(), iteration.fract())
            };
            if a.alternate && (whole as i64) % 2 == 1 {
                p = 1.0 - p;
            }
            running.any |= !finished;
            let mut fields = Running::default();
            apply_keyframes(cs, &base, kf, p as f32, a.easing, &mut fields);
            running.layout |= fields.layout;
            running.transform |= fields.transform && !finished;
            running.origin |= fields.origin;
        }
        running
    }

    /// The nodes with a running transition or keyframe animation. (The
    /// style pass goes on to their children only when what those inherit
    /// changed: an opacity, transform or filter transition restyles one
    /// node per frame.)
    pub fn active(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.tracks.keys().chain(self.playing.keys()).copied()
    }

    pub fn stop_animations(&mut self, node: NodeId) {
        self.playing.remove(&node);
    }

    /// Forget a node with no transitions any more.
    pub fn clear(&mut self, node: NodeId) {
        self.targets.remove(&node);
        self.tracks.remove(&node);
    }

    /// Drop state of nodes that no longer exist.
    pub fn prune(&mut self, alive: impl Fn(NodeId) -> bool) {
        self.targets.retain(|n, _| alive(*n));
        self.tracks.retain(|n, _| alive(*n));
        self.playing.retain(|n, _| alive(*n));
    }

    pub fn len(&self) -> usize {
        self.targets.len()
    }
}

/// Set every property the keyframes mention to its value at progress `p`.
/// A property missing from the first or last frame uses the node's own value there.
fn apply_keyframes(cs: &mut ComputedStyle, base: &ComputedStyle, kf: &rf_markup::Keyframes, p: f32, easing: Easing, running: &mut Running) {
    // The fields the keyframes mention, in the order of `FIELDS`: the
    // transform is set before its origin, however the frames list them.
    let mut fields: Vec<usize> = kf.frames.iter().flat_map(|(_, decls)| decls).filter_map(|d| FIELDS.iter().position(|x| x.name == d.name)).collect();
    fields.sort_unstable();
    fields.dedup();
    for f in fields {
        let name = FIELDS[f].name;
        let own = (FIELDS[f].get)(base);
        // (offset, value) of this property in every frame that sets it
        let mut points: Vec<(f32, Val)> =
            kf.frames.iter().filter_map(|(o, ds)| ds.iter().rev().find(|x| x.name == name).and_then(|x| parse_val(&own, &x.value)).map(|v| (*o, v))).collect();
        if points.first().is_none_or(|x| x.0 > 0.0) {
            points.insert(0, (0.0, own.clone()));
        }
        if points.last().is_none_or(|x| x.0 < 1.0) {
            points.push((1.0, own));
        }
        let i = points.partition_point(|x| x.0 <= p).clamp(1, points.len() - 1);
        let ((o0, v0), (o1, v1)) = (&points[i - 1], &points[i]);
        let t = if o1 > o0 { ((p - o0) / (o1 - o0)).clamp(0.0, 1.0) } else { 1.0 };
        let value = lerp(v0, v1, easing.apply(t));
        let unknown = value.is_unknown();
        (FIELDS[f].set)(cs, value);
        running.layout |= is_layout(f);
        running.transform |= is_transform(f);
        running.origin |= is_origin(f) && !unknown;
    }
}

// ---- transforms changed from code ---------------------------------------------

/// Transforms the app changes itself, frame after frame, with no transition
/// or keyframes: a node that follows the pointer, a dial driven by a timer.
///
/// The display list marks a transform that animates, so renderers reuse
/// their glyph and path sprites instead of drawing sharp new ones for a
/// transform they see once. A CSS animation says so by itself. For changes
/// from code this counts them: a node whose transform changes again within
/// [`CodeMoves::WINDOW`] counts as animating, until it rests that long.
/// One change alone is a jump: it is drawn sharp at once.
///
/// Only nodes that were just changed are in the list, so it is nearly
/// always empty and costs nothing.
#[derive(Default)]
pub(crate) struct CodeMoves {
    nodes: Vec<CodeMove>,
}

struct CodeMove {
    node: NodeId,
    /// When the transform changed last (seconds).
    last: f64,
    /// How many changes came one soon after the other.
    changes: u8,
}

impl CodeMoves {
    /// Two changes this close together (seconds) are one movement.
    pub const WINDOW: f64 = 0.1;

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The transform of `node` changed at `now`, not by a transition or
    /// keyframes. True when it counts as animating.
    pub fn changed(&mut self, node: NodeId, now: f64) -> bool {
        match self.nodes.iter_mut().find(|m| m.node == node) {
            Some(m) if now - m.last <= Self::WINDOW => {
                // (a second style pass at the same time is not a new change)
                if now > m.last {
                    (m.last, m.changes) = (now, m.changes.saturating_add(1));
                }
                m.changes >= 2
            }
            Some(m) => {
                (m.last, m.changes) = (now, 1);
                false
            }
            None => {
                self.nodes.push(CodeMove { node, last: now, changes: 1 });
                false
            }
        }
    }

    /// The transform of `node` counts as animating at `now`.
    pub fn is_moving(&self, node: NodeId, now: f64) -> bool {
        self.nodes.iter().any(|m| m.node == node && m.changes >= 2 && now - m.last <= Self::WINDOW)
    }

    /// A node counts as animating: the UI must draw again soon, to see it rest.
    pub fn any_moving(&self) -> bool {
        self.nodes.iter().any(|m| m.changes >= 2)
    }

    /// Forget the nodes that did not change for [`Self::WINDOW`]. `rested`
    /// is called for each one that counted as animating: it must be drawn
    /// sharp now.
    pub fn settle(&mut self, now: f64, mut rested: impl FnMut(NodeId)) {
        self.nodes.retain(|m| {
            let moving = now - m.last <= Self::WINDOW;
            if !moving && m.changes >= 2 {
                rested(m.node);
            }
            moving
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_from_code_count_as_animating_from_the_second_one() {
        let (a, b) = (NodeId::new(1, 1), NodeId::new(2, 1));
        let mut moves = CodeMoves::default();
        assert!(!moves.changed(a, 1.0), "one change is a jump");
        assert!(!moves.changed(a, 1.0), "the same moment again is the same change");
        assert!(!moves.any_moving());
        assert!(moves.changed(a, 1.016), "again a frame later: it moves");
        assert!(moves.changed(a, 1.032) && moves.is_moving(a, 1.05) && !moves.is_moving(b, 1.05));
        assert!(!moves.changed(b, 1.04));
        // it rests: reported once, then forgotten
        let mut rested = Vec::new();
        moves.settle(1.1, |n| rested.push(n));
        assert!(rested.is_empty() && moves.any_moving());
        moves.settle(1.2, |n| rested.push(n));
        assert_eq!(rested, [a]);
        assert!(moves.is_empty());
        // a change long after the last one starts over
        assert!(!moves.changed(a, 5.0));
        moves.changed(a, 5.05);
        moves.settle(5.06, |_| {});
        assert!(!moves.changed(a, 6.0), "too late to count as the same movement");
    }

    #[test]
    fn parse_values() {
        let mut e = Vec::new();
        let t = parse("background-color 150ms ease-out, width 0.5s linear 100ms, all 1s", &mut e);
        assert!(e.is_empty(), "{e:?}");
        assert_eq!(t.len(), 3);
        assert_eq!(t[0].duration, 0.15);
        assert_eq!(t[1].delay, 0.1);
        assert_eq!(t[1].easing, Easing::Linear);
        assert_eq!(t[2].field, None);
        parse("colour 1s", &mut e);
        assert_eq!(e.len(), 1);
        let t = parse("opacity 1s cubic-bezier(0.1, 0.7, 1, 0.1)", &mut Vec::new());
        assert_eq!(t[0].easing, Easing::CubicBezier(0.1, 0.7, 1.0, 0.1));
    }

    #[test]
    fn easing_curves() {
        for e in [Easing::Linear, Easing::parse("ease").unwrap(), Easing::parse("ease-in-out").unwrap()] {
            assert!((e.apply(0.0)).abs() < 1e-3);
            assert!((e.apply(1.0) - 1.0).abs() < 1e-3);
        }
        // ease-in starts slow, ease-out starts fast
        assert!(Easing::parse("ease-in").unwrap().apply(0.25) < 0.25);
        assert!(Easing::parse("ease-out").unwrap().apply(0.25) > 0.25);
        assert_eq!(Easing::Steps(4).apply(0.3), 0.25);
    }

    #[test]
    fn colors_blend_premultiplied() {
        // fading from transparent keeps the target's hue (no dark fringe)
        let c = lerp_color(0x0000_0000, 0xFFFF_0000, 0.5);
        assert_eq!(c >> 24, 128);
        assert_eq!(c & 0x00FF_FFFF, 0x00FF_0000);
        assert_eq!(lerp_color(0xFF00_0000, 0xFFFF_FFFF, 0.5), 0xFF80_8080);
    }
}
