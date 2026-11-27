//! CSS transitions.
//!
//! Styles are computed as usual. Then, for each node with a `transition`
//! value, the new computed style is compared with the last one, field by
//! field. A changed field starts a track from the value shown now to the new
//! value. Tracks write their current value into the computed style.
//! Working on typed computed values means inherited properties (like
//! `color`) transition with no extra code.

use rf_core::NodeId;
use rf_core::style::{ComputedStyle, TransformList, TransformOrigin};
use rf_layout::{Dimension, Edges};
use crate::custom::Typed;
use std::collections::HashMap;
use std::sync::Arc;

/// One entry of a `transition` value.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    target: Target,
    duration: f64,
    delay: f64,
    easing: Easing,
}

/// What a transition moves.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    All,
    /// Index into `FIELDS`.
    Field(usize),
    /// A custom property (it moves when `@property` gives it a type).
    Var(Arc<str>),
}

impl Target {
    fn covers_field(&self, f: usize) -> bool {
        matches!(self, Target::All) || *self == Target::Field(f)
    }

    fn covers_var(&self, name: &str) -> bool {
        match self {
            Target::All => true,
            Target::Var(v) => &**v == name,
            Target::Field(_) => false,
        }
    }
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
        let mut target = None;
        let mut times = Vec::new();
        let mut easing = Easing::CubicBezier(0.25, 0.1, 0.25, 1.0); // CSS default: ease
        for tok in split_ws_top(part) {
            if let Some(t) = parse_time(tok) {
                times.push(t);
            } else if let Some(e) = Easing::parse(tok) {
                easing = e;
            } else if tok == "all" {
                target = Some(Target::All);
            } else if let Some(i) = FIELDS.iter().position(|f| f.name == tok) {
                target = Some(Target::Field(i));
            } else if tok.len() > 2 && tok.starts_with("--") {
                target = Some(Target::Var(Arc::from(tok)));
            } else {
                errors.push(format!("transition: '{tok}' is not an animatable property or a time/easing"));
            }
        }
        let duration = times.first().copied().unwrap_or(0.0).max(0.0);
        if let Some(target) = target.filter(|_| duration > 0.0) {
            out.push(Transition { target, duration, delay: times.get(1).copied().unwrap_or(0.0), easing });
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
#[derive(Clone, Copy, Debug, PartialEq)]
enum Val {
    F(f32),
    /// Straight alpha 0xAARRGGBB.
    C(u32),
    D(Dimension),
    E([f32; 4]),
    T(TransformList),
    /// A `transform-origin`: x and y in px, then x and y in percent. `None`
    /// for a node without a transform: its origin is not known (the
    /// computed style keeps an origin only next to a transform).
    O(Option<[f32; 4]>),
}

impl Val {
    /// The value is not known (see `Val::O`): nothing to animate from or to.
    fn is_unknown(self) -> bool {
        self == Val::O(None)
    }
}

fn origin_val(o: &TransformOrigin) -> Val {
    Val::O(Some([o.x, o.y, o.x_percent, o.y_percent]))
}

fn lerp(a: Val, b: Val, t: f32) -> Val {
    let l = |x: f32, y: f32| x + (y - x) * t;
    match (a, b) {
        (Val::F(x), Val::F(y)) => Val::F(l(x, y)),
        (Val::C(x), Val::C(y)) => Val::C(lerp_color(x, y, t)),
        // px, % and calc() mix (CSS interpolates them as calc)
        (Val::D(x), Val::D(y)) if x.linear().is_some() && y.linear().is_some() => {
            let ((p0, v0), (p1, v1)) = (x.linear().unwrap(), y.linear().unwrap());
            Val::D(Dimension::from_linear(l(p0, p1), l(v0, v1)))
        }
        (Val::E(x), Val::E(y)) => Val::E([l(x[0], y[0]), l(x[1], y[1]), l(x[2], y[2]), l(x[3], y[3])]),
        // px and percent parts blend each on their own (like calc)
        (Val::O(Some(x)), Val::O(Some(y))) => Val::O(Some([l(x[0], y[0]), l(x[1], y[1]), l(x[2], y[2]), l(x[3], y[3])])),
        // lists with different functions switch at the end too
        (Val::T(x), Val::T(y)) => x.mix(&y, t).map_or(if t < 1.0 { a } else { b }, Val::T),
        // different units or auto: switch at the end (CSS: discrete)
        _ => if t < 1.0 { a } else { b },
    }
}

/// Interpolate in premultiplied sRGB (no dark fringes when fading from transparent).
pub(crate) fn lerp_color(a: u32, b: u32, t: f32) -> u32 {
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

/// Every animatable property and where it lives in the computed style.
static FIELDS: &[Field] = &[
    field!("background-color", C, paint.background),
    field!("background-gradient-to", C, paint.gradient_to),
    field!("border-color", C, paint.border_color),
    field!("color", C, text.color),
    field!("opacity", F, paint.opacity),
    field!("border-radius", F, paint.border_radius),
    Field { name: "transform", get: |s| Val::T(s.paint.transform_list()), set: |s, v| if let Val::T(x) = v { s.paint.set_transform_list(x) } },
    // after `transform`: an origin is kept only next to a transform
    Field {
        name: "transform-origin",
        get: |s| s.paint.transform.as_ref().map_or(Val::O(None), |t| origin_val(&t.origin)),
        set: |s, v| {
            if let (Val::O(Some([x, y, x_percent, y_percent])), Some(t)) = (v, &mut s.paint.transform) {
                t.origin = TransformOrigin { x, y, x_percent, y_percent };
            }
        },
    },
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
                s.layout.border = Edges::all(x);
            }
        },
    },
    Field { name: "padding", get: |s| Val::E(edges_px(&s.layout.padding)), set: |s, v| if let Val::E(e) = v { set_edges_px(&mut s.layout.padding, e) } },
    Field { name: "margin", get: |s| Val::E(edges_px(&s.layout.margin)), set: |s, v| if let Val::E(e) = v { set_edges_px(&mut s.layout.margin, e) } },
];

/// Is this field part of layout (so animating it needs a relayout)?
fn is_layout(field: usize) -> bool {
    !matches!(FIELDS[field].name, "background-color" | "background-gradient-to" | "border-color" | "color" | "opacity" | "border-radius" | "transform" | "transform-origin")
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
            return (self.end, false);
        }
        let t = ((now - self.start - self.delay) / self.duration).clamp(0.0, 1.0) as f32;
        if t >= 1.0 {
            return (self.end, true);
        }
        (lerp(self.from, self.to, self.easing.apply(t)), false)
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

/// Where an animation is at `local` seconds after its start (delay included).
enum Phase {
    /// Waiting for its delay.
    Waiting,
    /// Over, and it does not keep its end (`forwards`).
    Over,
    /// At progress 0..1 of the keyframes; `finished`: it stays there.
    At { p: f32, finished: bool },
}

impl Animation {
    fn phase(&self, local: f64) -> Phase {
        let local = local - self.delay;
        if local < 0.0 {
            return Phase::Waiting;
        }
        let iteration = local / self.duration;
        let finished = self.count.is_some_and(|c| iteration >= c);
        if finished && !self.forwards {
            return Phase::Over;
        }
        let (whole, mut p) = if finished {
            let c = self.count.unwrap_or(1.0);
            (c.ceil() - 1.0, if c.fract() == 0.0 { 1.0 } else { c.fract() })
        } else {
            (iteration.floor(), iteration.fract())
        };
        if self.alternate && (whole as i64) % 2 == 1 {
            p = 1.0 - p;
        }
        Phase::At { p: p as f32, finished }
    }
}

/// The two keyframes around progress `p` (offsets sorted, at least two)
/// and how far `p` is from the first to the second (0 to 1).
fn segment<T>(points: &[(f32, T)], p: f32) -> (usize, f32) {
    let i = points.partition_point(|x| x.0 <= p).clamp(1, points.len() - 1);
    let (o0, o1) = (points[i - 1].0, points[i].0);
    (i, if o1 > o0 { ((p - o0) / (o1 - o0)).clamp(0.0, 1.0) } else { 1.0 })
}

/// A keyframe value as text -> a value of the same kind as `like`.
fn parse_val(like: Val, text: &str) -> Option<Val> {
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
        Val::T(_) => Val::T(TransformList::parse(t).ok()?),
        Val::O(_) => origin_val(&TransformOrigin::parse(t).ok()?),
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
    /// Typed custom properties (`@property`) with a transition: the last
    /// target value of each, per node.
    var_targets: HashMap<NodeId, VarTargets>,
    var_tracks: HashMap<NodeId, Vec<VarTrack>>,
}

/// Typed custom properties and the target value of each (None: not set).
type VarTargets = Vec<(Arc<str>, Option<String>)>;

/// A typed custom property moving in a transition.
struct VarTrack {
    name: Arc<str>,
    from: Typed,
    to: Typed,
    start: f64,
    delay: f64,
    duration: f64,
    easing: Easing,
}

impl VarTrack {
    /// The value at `now`, and whether the transition is over.
    fn value(&self, now: f64) -> (String, bool) {
        let t = ((now - self.start - self.delay) / self.duration).clamp(0.0, 1.0) as f32;
        (self.from.mix(&self.to, self.easing.apply(t)), t >= 1.0)
    }
}

/// What [`Animator::move_vars`] needs to know about the node.
pub(crate) struct VarInputs<'a> {
    /// The node's variables as the cascade gives them (the targets).
    pub vars: &'a rf_markup::Vars,
    pub transition: Option<&'a Arc<str>>,
    pub animation: Option<&'a Arc<str>>,
    /// The typed custom properties.
    pub typed: &'a [(String, rf_markup::Syntax)],
    pub keyframes: &'a HashMap<String, rf_markup::Keyframes>,
    /// For `em`, `rem` and the viewport units in the values.
    pub env: &'a rf_core::LenEnv,
    pub now: f64,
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
        let spec_for = |f: usize| specs.iter().rev().find(|s| s.target.covers_field(f));
        if let Some(prev) = self.targets.get(&node) {
            for (f, field) in FIELDS.iter().enumerate() {
                let (old, new) = ((field.get)(prev), (field.get)(cs));
                if old == new || old.is_unknown() || new.is_unknown() {
                    continue;
                }
                let Some(spec) = spec_for(f) else { continue };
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
                tracks.push(Track { field: f, from, to: new, end: new, pending, start: now, delay: spec.delay, duration: spec.duration, easing: spec.easing });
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
        let (start, list) = self.playing_list(node, value, now, errors);
        let base = cs.clone();
        let mut running = Running::default();
        for a in list.iter() {
            let Some(kf) = keyframes.get(&a.name) else {
                errors.push(format!("animation: no @keyframes named '{}'", a.name));
                continue;
            };
            let (p, finished) = match a.phase(now - start) {
                Phase::Waiting => {
                    running.any = true;
                    continue;
                }
                Phase::Over => continue,
                Phase::At { p, finished } => (p, finished),
            };
            running.any |= !finished;
            let mut fields = Running::default();
            apply_keyframes(cs, &base, kf, p, a.easing, &mut fields);
            running.layout |= fields.layout;
            running.transform |= fields.transform && !finished;
            running.origin |= fields.origin;
        }
        running
    }

    /// When the node's animations (`value`) started, and their list: a
    /// new or changed value starts them now.
    fn playing_list(&mut self, node: NodeId, value: &Arc<str>, now: f64, errors: &mut Vec<String>) -> (f64, Arc<Vec<Animation>>) {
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
        (start, list)
    }

    /// The typed custom properties of `node` that move now, from a
    /// transition (`transition: --angle 1s`) or from keyframes that set
    /// them, with their values at `now`. Called before the node's other
    /// values are worked out: `var()` puts these values in them. The flag
    /// is true while something still moves.
    pub fn move_vars(&mut self, node: NodeId, input: &VarInputs, errors: &mut Vec<String>) -> (Vec<(Arc<str>, String)>, bool) {
        let (now, mut running) = (input.now, false);
        let mut out: Vec<(Arc<str>, String)> = Vec::new();
        let typed_of = |name: &str| input.typed.iter().find(|(n, _)| n == name).map(|(_, s)| s);
        // transitions: a new target starts a track from the value shown now
        let specs = input.transition.map(|t| self.specs(t, errors)).unwrap_or_default();
        let moving: Vec<(Arc<str>, Option<String>, &Transition)> = input
            .typed
            .iter()
            .filter_map(|(name, _)| Some((Arc::from(name.as_str()), input.vars.get(name).cloned(), specs.iter().rev().find(|s| s.target.covers_var(name))?)))
            .collect();
        if moving.is_empty() {
            self.var_targets.remove(&node);
            self.var_tracks.remove(&node);
        } else {
            let before = self.var_targets.insert(node, moving.iter().map(|(n, v, _)| (n.clone(), v.clone())).collect());
            let tracks = self.var_tracks.entry(node).or_default();
            for (name, new, spec) in &moving {
                let old = before.as_ref().and_then(|b| b.iter().find(|(n, _)| n == name)).map(|(_, v)| v);
                let Some(old) = old.filter(|old| *old != new) else { continue };
                let shown = tracks.iter().position(|t| t.name == *name).map(|i| tracks.swap_remove(i).value(now).0);
                let syntax = typed_of(name).expect("a moving name is typed");
                let read = |v: Option<&String>| v.and_then(|v| Typed::parse(syntax, v, input.env));
                // (a value that cannot be read jumps)
                if let (Some(from), Some(to)) = (read(shown.as_ref().or(old.as_ref())), read(new.as_ref())) {
                    tracks.push(VarTrack { name: name.clone(), from, to, start: now, delay: spec.delay, duration: spec.duration, easing: spec.easing });
                }
            }
            tracks.retain(|t| {
                let (v, done) = t.value(now);
                out.push((t.name.clone(), v));
                running |= !done;
                !done
            });
            if tracks.is_empty() {
                self.var_tracks.remove(&node);
            }
        }
        // keyframes that set a typed custom property
        if let Some(value) = input.animation {
            let (start, list) = self.playing_list(node, value, now, errors);
            for a in list.iter() {
                let Some(kf) = input.keyframes.get(&a.name) else { continue };
                let mut names: Vec<&str> = kf.frames.iter().flat_map(|(_, decls)| decls).filter(|d| typed_of(&d.name).is_some()).map(|d| d.name.as_str()).collect();
                if names.is_empty() {
                    continue;
                }
                names.sort_unstable();
                names.dedup();
                let p = match a.phase(now - start) {
                    Phase::Waiting | Phase::Over => continue,
                    Phase::At { p, finished } => {
                        running |= !finished;
                        p
                    }
                };
                for name in names {
                    let syntax = typed_of(name).expect("a typed name");
                    // the value without the keyframes: a transition's, or the target
                    let own = out.iter().rev().find(|(n, _)| &**n == name).map(|(_, v)| v).or_else(|| input.vars.get(name));
                    let Some(own) = own.and_then(|v| Typed::parse(syntax, v, input.env)) else { continue };
                    let mut points: Vec<(f32, Typed)> =
                        kf.frames.iter().filter_map(|(o, ds)| ds.iter().rev().find(|d| d.name == name).and_then(|d| Typed::parse(syntax, &d.value, input.env)).map(|v| (*o, v))).collect();
                    if points.first().is_none_or(|x| x.0 > 0.0) {
                        points.insert(0, (0.0, own.clone()));
                    }
                    if points.last().is_none_or(|x| x.0 < 1.0) {
                        points.push((1.0, own));
                    }
                    let (i, t) = segment(&points, p);
                    out.push((Arc::from(name), points[i - 1].1.mix(&points[i].1, a.easing.apply(t))));
                }
            }
        }
        (out, running)
    }

    /// The nodes with a running transition or keyframe animation.
    pub fn active(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.tracks.keys().chain(self.playing.keys()).chain(self.var_tracks.keys()).copied()
    }

    pub fn stop_animations(&mut self, node: NodeId) {
        self.playing.remove(&node);
    }

    /// Forget a node with no transitions any more.
    pub fn clear(&mut self, node: NodeId) {
        self.targets.remove(&node);
        self.tracks.remove(&node);
    }

    /// Forget the moving custom properties of a node (it has none now).
    pub fn clear_vars(&mut self, node: NodeId) {
        if !self.var_targets.is_empty() {
            self.var_targets.remove(&node);
            self.var_tracks.remove(&node);
        }
    }

    /// Drop state of nodes that no longer exist.
    pub fn prune(&mut self, alive: impl Fn(NodeId) -> bool) {
        self.targets.retain(|n, _| alive(*n));
        self.tracks.retain(|n, _| alive(*n));
        self.playing.retain(|n, _| alive(*n));
        self.var_targets.retain(|n, _| alive(*n));
        self.var_tracks.retain(|n, _| alive(*n));
    }

    pub fn len(&self) -> usize {
        self.targets.len() + self.var_targets.len()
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
            kf.frames.iter().filter_map(|(o, ds)| ds.iter().rev().find(|x| x.name == name).and_then(|x| parse_val(own, &x.value)).map(|v| (*o, v))).collect();
        if points.first().is_none_or(|x| x.0 > 0.0) {
            points.insert(0, (0.0, own));
        }
        if points.last().is_none_or(|x| x.0 < 1.0) {
            points.push((1.0, own));
        }
        let (i, t) = segment(&points, p);
        let value = lerp(points[i - 1].1, points[i].1, easing.apply(t));
        (FIELDS[f].set)(cs, value);
        running.layout |= is_layout(f);
        running.transform |= is_transform(f);
        running.origin |= is_origin(f) && !value.is_unknown();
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
        assert_eq!(t[2].target, Target::All);
        assert_eq!(parse("--angle 1s", &mut e)[0].target, Target::Var(Arc::from("--angle")));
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
