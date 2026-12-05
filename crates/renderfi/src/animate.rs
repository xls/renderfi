//! CSS transitions, keyframe animations and layout glides ([`Glides`]).
//!
//! Styles are computed as usual. Then, for each node with a `transition`
//! value, the new computed style is compared with the last one, field by
//! field. A changed field starts a track from the value shown now to the new
//! value. Tracks write their current value into the computed style.
//! Working on typed computed values means inherited properties (like
//! `color`) transition with no extra code.

use rf_core::NodeId;
use rf_core::deco::{BgLayer, Shadow, TextShadows};
use rf_core::effects::{Blend, ClipPath, FilterFn, FilterList, Len, MaskImage};
use rf_core::offset;
use rf_core::style::{ComputedStyle, ObjectPlace, Single, TransformFn, TransformList, TransformOrigin};
use rf_layout::{Dimension, Edges};
use crate::custom::Typed;
use crate::timeline::{Composition, RangeEdge, Timeline};
use rf_util::FastMap;
use std::collections::HashMap;
use std::sync::Arc;

mod events;
mod shapes;

pub(crate) use events::{MotionEvent, MotionEventKind, ANIMATION_BITS, TRANSITION_BITS};
use events::{TrackWatch, Watch};

/// One entry of a `transition` value.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    target: Target,
    duration: f64,
    delay: f64,
    easing: Easing,
    /// `transition-behavior: allow-discrete`: `display` and `overlay`
    /// (and with `all` these two) keep the shown value until the end.
    discrete: bool,
}

/// What a transition moves.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    All,
    /// Index into `FIELDS`.
    Field(usize),
    /// A custom property (it moves when `@property` gives it a type).
    Var(Arc<str>),
    /// `layout`: the node glides when the layout moves it (see [`Glides`]).
    /// Not part of `all`: a glide is asked for by name.
    Layout,
    /// `display` or `overlay` (the `top-layer` of a node): with
    /// `allow-discrete`, a node that is hidden keeps showing until the
    /// transition ends (see [`Hold`]).
    Discrete(Discrete),
}

/// The discrete properties a transition with `allow-discrete` holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Discrete {
    Display,
    Overlay,
    /// `visibility`: hidden only at the end (it needs no `allow-discrete`).
    Visibility,
}

impl Target {
    fn covers_field(&self, f: usize) -> bool {
        matches!(self, Target::All) || *self == Target::Field(f)
    }

    fn covers_var(&self, name: &str) -> bool {
        match self {
            Target::All => true,
            Target::Var(v) => &**v == name,
            Target::Field(_) | Target::Layout | Target::Discrete(_) => false,
        }
    }
}

impl Transition {
    /// The time this transition holds the shown value of `what` when the
    /// node is hidden (`display: none`, or out of the top layer): its
    /// delay plus its duration. None: it does not hold it.
    fn holds(&self, what: Discrete) -> Option<f64> {
        let named = match self.target {
            Target::All => true,
            Target::Discrete(d) => d == what,
            _ => false,
        };
        (named && (self.discrete || what == Discrete::Visibility)).then_some(self.delay + self.duration)
    }
}

/// What `transition` moves for the property `name`: its field, or the
/// fields of the longhands of a shorthand (`background`, `border`,
/// `padding`, `inset`, `font` ...). None: nothing of it moves.
fn targets_of(name: &str) -> Option<Vec<Target>> {
    let one = |name: &str| -> Option<Target> {
        Some(match name {
            "display" => Target::Discrete(Discrete::Display),
            "overlay" => Target::Discrete(Discrete::Overlay),
            "visibility" => Target::Discrete(Discrete::Visibility),
            // (the size and place of a background are in its layers)
            "background-position" | "background-position-x" | "background-position-y" | "background-size" => Target::Field(FIELDS.iter().position(|f| f.name == "background-image")?),
            name => Target::Field(FIELDS.iter().position(|f| f.name == name)?),
        })
    };
    if let Some(t) = one(name) {
        return Some(vec![t]);
    }
    let mut out: Vec<Target> = Vec::new();
    for long in rf_markup::all_longhands(name) {
        if let Some(t) = one(&long)
            && !out.contains(&t)
        {
            out.push(t);
        }
    }
    (!out.is_empty()).then_some(out)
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
    /// `steps(n, jump-start)`: the first step comes at once.
    StepsStart(u32),
    /// `linear(0, 0.4 30%, 1)`: straight lines between points (input,
    /// output). The number is a place in a table of point lists the
    /// program shares (so that `Easing` stays small and `Copy`).
    Points(u32),
}

/// Every `linear()` point list in use (see `rf_core::intern`). The lists
/// come from style sheets, so the table keeps them all: copies of an
/// easing live in places no pin reaches.
static POINT_LISTS: std::sync::LazyLock<rf_core::intern::Table<Points>> = std::sync::LazyLock::new(|| rf_core::intern::Table::keeping("linear() easings", &POINT_BYTES));
static POINT_BYTES: rf_util::mem::Counter = rf_util::mem::Counter::new("styles/linear() easings");

/// The points of a `linear()` easing, for the table.
#[derive(Clone, PartialEq)]
struct Points(Vec<(f32, f32)>);

impl rf_core::intern::Interned for Points {
    fn hash_key(&self) -> u64 {
        rf_core::intern::hash_bytes(self.0.iter().map(|(a, b)| a.to_bits() as u64 | (b.to_bits() as u64) << 32))
    }
    fn heap_bytes(&self) -> usize {
        self.0.capacity() * size_of::<(f32, f32)>()
    }
}

/// `linear(...)` without its name: the points, with the inputs that are
/// left out spread evenly between the ones around them (CSS Easing 2).
fn linear_points(inner: &str) -> Option<Vec<(f32, f32)>> {
    let mut points: Vec<(Option<f32>, f32)> = Vec::new();
    for item in inner.split(',') {
        let mut words = item.split_whitespace();
        let out: f32 = words.next()?.parse().ok().filter(|v: &f32| v.is_finite())?;
        let pct = |w: &str| w.strip_suffix('%')?.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v / 100.0);
        match (words.next(), words.next(), words.next()) {
            (None, ..) => points.push((None, out)),
            (Some(a), None, _) => points.push((Some(pct(a)?), out)),
            (Some(a), Some(b), None) => {
                points.push((Some(pct(a)?), out));
                points.push((Some(pct(b)?), out));
            }
            _ => return None,
        }
    }
    if points.len() < 2 {
        return None;
    }
    let n = points.len();
    points[0].0 = points[0].0.or(Some(0.0));
    points[n - 1].0 = points[n - 1].0.or(Some(1.0));
    // no input before the one in front of it
    let mut most = f32::MIN;
    for p in points.iter_mut() {
        if let Some(x) = p.0 {
            most = most.max(x);
            p.0 = Some(most);
        }
    }
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        match points[i].0 {
            Some(x) => {
                out.push((x, points[i].1));
                i += 1;
            }
            None => {
                let end = (i..n).find(|&k| points[k].0.is_some())?;
                let (from, to) = (out.last().map_or(0.0, |p: &(f32, f32)| p.0), points[end].0?);
                let count = (end - i + 1) as f32;
                for (step, k) in (i..end).enumerate() {
                    out.push((from + (to - from) * (step + 1) as f32 / count, points[k].1));
                }
                i = end;
            }
        }
    }
    Some(out)
}

impl Easing {
    /// `linear`, `ease`, `ease-in`, `ease-out`, `ease-in-out`,
    /// `step-start`, `step-end`, `cubic-bezier(x1, y1, x2, y2)`,
    /// `linear(0, 0.5 25%, 1)` or
    /// `steps(n[, start | end | jump-start | jump-end])`.
    pub fn parse(s: &str) -> Option<Easing> {
        Some(match s {
            "linear" => Easing::Linear,
            "step-start" => Easing::StepsStart(1),
            "step-end" => Easing::Steps(1),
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
                if let Some(inner) = s.strip_prefix("linear(").and_then(|r| r.strip_suffix(')')) {
                    let points = linear_points(inner)?;
                    // (0: the table is full; the easing is not taken, with a warning)
                    let at = POINT_LISTS.intern(Points(points));
                    return (at != 0).then_some(Easing::Points(at));
                }
                let inner = s.strip_prefix("steps(")?.strip_suffix(')')?;
                let (n, at) = inner.split_once(',').map_or((inner, "end"), |(n, at)| (n, at.trim()));
                let n: u32 = n.trim().parse().ok()?;
                match at {
                    "start" | "jump-start" => Easing::StepsStart(n.max(1)),
                    "end" | "jump-end" => Easing::Steps(n.max(1)),
                    _ => return None,
                }
            }
        })
    }

    /// The output never leaves 0 to 1: a value in between stays between
    /// the two values it blends (no curve that overshoots).
    pub fn stays_between(self) -> bool {
        match self {
            Easing::Linear | Easing::Steps(_) | Easing::StepsStart(_) => true,
            // (a cubic Bezier stays inside the hull of its points)
            Easing::CubicBezier(_, y1, _, y2) => (0.0..=1.0).contains(&y1) && (0.0..=1.0).contains(&y2),
            Easing::Points(_) => self.points().iter().all(|p| (0.0..=1.0).contains(&p.1)),
        }
    }

    /// The points of a `linear(...)` easing as (input, output) pairs;
    /// empty for the other kinds.
    pub fn points(self) -> Vec<(f32, f32)> {
        match self {
            Easing::Points(id) => POINT_LISTS.get(id).map(|p| p.0).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// The easing as CSS text: `ease`, `linear`, `cubic-bezier(...)`, `steps(...)`.
    pub fn css(self) -> String {
        match self {
            Easing::Linear => "linear".into(),
            Easing::CubicBezier(0.25, 0.1, 0.25, 1.0) => "ease".into(),
            Easing::CubicBezier(0.42, 0.0, 1.0, 1.0) => "ease-in".into(),
            Easing::CubicBezier(0.0, 0.0, 0.58, 1.0) => "ease-out".into(),
            Easing::CubicBezier(0.42, 0.0, 0.58, 1.0) => "ease-in-out".into(),
            Easing::CubicBezier(a, b, c, d) => format!("cubic-bezier({a}, {b}, {c}, {d})"),
            Easing::Steps(n) => format!("steps({n}, jump-end)"),
            Easing::StepsStart(n) => format!("steps({n}, jump-start)"),
            Easing::Points(_) => {
                let points: Vec<String> = self.points().iter().map(|&(x, y)| format!("{y} {}%", x * 100.0)).collect();
                format!("linear({})", points.join(", "))
            }
        }
    }

    /// Progress 0..1 -> eased value.
    pub fn apply(self, t: f32) -> f32 {
        match self {
            Easing::Linear => t,
            Easing::Steps(n) => (t * n as f32).floor() / n as f32,
            Easing::StepsStart(n) => (t * n as f32).ceil() / n as f32,
            Easing::Points(id) => POINT_LISTS
                .with(id, |Points(p)| {
                    if p.len() < 2 {
                        return t;
                    }
                    // the segment t is in; before the first or after the last, the end segment goes on
                    let i = p.partition_point(|q| q.0 <= t).clamp(1, p.len() - 1);
                    let (a, b) = (p[i - 1], p[i]);
                    if b.0 > a.0 { a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0) } else { b.1 }
                })
                .unwrap_or(t),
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
    if s.contains('(') {
        return math_time(s);
    }
    if let Some(v) = s.strip_suffix("ms") {
        v.parse::<f64>().ok().map(|v| v / 1000.0)
    } else {
        s.strip_suffix('s')?.parse().ok()
    }
}

/// A time written with math (`calc(3 * 50ms)`, `max(1s, 200ms)`), in
/// seconds: each time in it is made a number of seconds, then the math
/// is a number.
fn math_time(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len() + 8);
    let mut i = 0;
    while i < b.len() {
        let starts_number = (b[i].is_ascii_digit() || b[i] == b'.') && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'-' || b[i - 1] == b'_'));
        if !starts_number {
            out.push(b[i] as char);
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
            i += 1;
        }
        let n = &s[start..i];
        let unit_end = (i..b.len()).find(|&k| !b[k].is_ascii_alphabetic()).unwrap_or(b.len());
        match &s[i..unit_end] {
            "ms" => out.push_str(&format!("({n} / 1000)")),
            "s" | "" => out.push_str(n),
            _ => return None,
        }
        i = unit_end;
    }
    rf_core::math::parse_number(&out).map(f64::from)
}

/// The longhand lists of a `transition` or `animation` value (see
/// `rf_markup::expand_shorthand`), each split on its commas. `None`: the
/// value cannot be read.
fn lists(shorthand: &str, value: &str) -> Option<Vec<Vec<String>>> {
    let mut out = Vec::new();
    let r = rf_markup::expand_shorthand(shorthand, value, &mut |_, v| out.push(split_top(&v).into_iter().map(str::to_string).collect::<Vec<_>>()));
    (r == rf_markup::Expanded::Yes && out.iter().all(|l| !l.is_empty())).then_some(out)
}

/// Parse a `transition` value. Unknown properties are reported in `errors`.
pub fn parse(value: &str, errors: &mut Vec<String>) -> Vec<Transition> {
    let Some(l) = lists("transition", value) else {
        errors.push(format!("transition: '{value}' cannot be read; write property duration [easing] [delay], ..."));
        return Vec::new();
    };
    let mut out = Vec::new();
    // (as many as there are properties; a shorter list repeats)
    for i in 0..l[0].len() {
        let at = |k: usize| l[k][i % l[k].len()].as_str();
        let targets = match at(0) {
            // `none`: no transitions (a rule that turns off the ones of another)
            "none" => continue,
            "all" => vec![Target::All],
            "layout" => vec![Target::Layout],
            name if name.len() > 2 && name.starts_with("--") => vec![Target::Var(Arc::from(name))],
            name => match targets_of(name) {
                Some(t) => t,
                None => {
                    errors.push(format!("transition: '{name}' is not an animatable property or a time/easing"));
                    continue;
                }
            },
        };
        let (Some(duration), Some(easing), Some(delay)) = (parse_time(at(1)), Easing::parse(at(2)), parse_time(at(3))) else {
            errors.push(format!("transition: '{}' has a time or an easing that cannot be read", at(0)));
            continue;
        };
        let discrete = l.get(4).is_some_and(|b| b[i % b.len()] == "allow-discrete");
        for target in targets.into_iter().filter(|_| duration > 0.0) {
            // a shorthand moves its longhands too, as in CSS: `border-radius`
            // moves each corner, also one with a radius of its own or a
            // percentage (the field of the shorthand holds one px value)
            if let Target::Field(f) = target {
                for long in rf_markup::family_longhands(FIELDS[f].name) {
                    if let Some(g) = FIELDS.iter().position(|x| x.name == *long) {
                        out.push(Transition { target: Target::Field(g), duration, delay, easing, discrete });
                    }
                }
            }
            out.push(Transition { target, duration, delay, easing, discrete });
        }
    }
    out
}

/// How the CSS `transition` of a node moves one property: the times and
/// the curve. A native widget that moves something itself (the slides of a
/// carousel) reads it with [`crate::native::WidgetCx::transition`], so a
/// skin sets the motion like any other transition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransitionTiming {
    /// Seconds from the start to the end.
    pub duration: f64,
    /// Seconds before it starts.
    pub delay: f64,
    pub easing: Easing,
}

impl TransitionTiming {
    /// How far the move is `elapsed` seconds after it was asked for (0 at
    /// the start, 1 at the end; a curve can go past both), and whether
    /// it is over.
    pub fn progress(&self, elapsed: f64) -> (f32, bool) {
        let t = ((elapsed - self.delay) / self.duration.max(1e-6)).clamp(0.0, 1.0) as f32;
        if t >= 1.0 { (1.0, true) } else { (self.easing.apply(t), false) }
    }
}

/// The entry of the `transition` value `value` that moves `property` (the
/// last one that names it, or `all`). None: the property does not move,
/// or it is not one a transition can move.
pub(crate) fn timing_of(value: &str, property: &str) -> Option<TransitionTiming> {
    let field = FIELDS.iter().position(|f| f.name == property)?;
    let specs = parse(value, &mut Vec::new());
    specs.iter().rev().find(|s| s.target.covers_field(field)).map(|s| TransitionTiming { duration: s.duration, delay: s.delay, easing: s.easing })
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
    /// `translate`, `rotate` or `scale`: one function (`TransformFn::None`
    /// for `none`).
    S(Single, Box<TransformFn>),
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
    /// Two numbers that move each on their own (the gaps: rows, columns).
    Pair([f32; 2]),
    /// The radius of one corner, across and down: each a length with a
    /// percentage (of the width across, of the height down). Px and
    /// percent blend each on their own, as calc() does in CSS, so 0 to
    /// 50% moves in both directions.
    Radius([rf_core::effects::Len; 2]),
    /// A `font-weight`, 1 to 1000.
    Weight(f32),
    /// A `font-stretch` as a percentage (100 is normal).
    Stretch(f32),
    /// An angle in degrees (`glass-light-angle`).
    Deg(f32),
    TextShadows(Vec<rf_core::deco::TextShadow>),
    /// The `mask-image` of each mask layer (empty: no mask).
    Mask(Vec<MaskImage>),
    /// `font-variation-settings`: axis values.
    Tags(rf_core::style::TagSettings),
    /// A `mask-position`.
    MaskPos([rf_core::effects::Len; 2]),
    /// The four sides of `border-image-slice`, `-width` or `-outset`
    /// (`None`: no border image).
    Sides(Option<[rf_core::border_image::Side; 4]>),
    /// A `mask-size`, one per mask layer.
    MaskSize(Vec<rf_core::deco::BgSize>),
    /// A `mask-position`, one per mask layer.
    MaskPositions(Vec<[rf_core::effects::Len; 2]>),
    Blend(Blend),
    /// `offset-path` (`None`: no path).
    OffsetPath(Option<Box<offset::Path>>),
    /// `offset-distance`: px plus a percentage of the path's length.
    Len(Len),
    /// `offset-rotate`.
    OffsetRotate(offset::Rotate),
    /// `offset-anchor` (`None`: auto).
    Anchor(Option<[Len; 2]>),
    /// `offset-position`.
    OffsetPosition(offset::Position),
}

impl Val {
    /// The value is not known (see `Val::O`): nothing to animate from or to.
    fn is_unknown(&self) -> bool {
        *self == Val::O(None)
    }

    /// The value as text for tools (the inspector's animation list).
    fn text(&self) -> String {
        let n = |v: f32| {
            let r = (v * 100.0).round() / 100.0;
            if r == r.trunc() { format!("{}", r as i64) } else { format!("{r}") }
        };
        let d = |v: &Dimension| match v {
            Dimension::Auto => "auto".to_string(),
            Dimension::Px(p) => format!("{}px", n(*p)),
            Dimension::Percent(p) => format!("{}%", n(*p)),
            Dimension::Calc(p, x) => format!("calc({}% + {}px)", n(*p), n(*x)),
            other => format!("{other:?}").to_lowercase(),
        };
        match self {
            Val::F(v) | Val::Weight(v) => n(*v),
            Val::Stretch(v) => format!("{}%", n(*v)),
            Val::Deg(v) => format!("{}deg", n(*v)),
            Val::C(c) => format!("#{:06x}{}", c & 0xFF_FFFF, if c >> 24 == 0xFF { String::new() } else { format!("{:02x}", c >> 24) }),
            Val::D(v) => d(v),
            Val::E(e) => e.iter().map(|v| format!("{}px", n(*v))).collect::<Vec<_>>().join(" "),
            Val::Pair([a, b]) => format!("{}px {}px", n(*a), n(*b)),
            Val::Radius(r) => {
                let len = |l: &rf_core::effects::Len| match (l.px, l.percent) {
                    (px, 0.0) => format!("{}px", n(px)),
                    (0.0, p) => format!("{}%", n(p)),
                    (px, p) => format!("calc({}% + {}px)", n(p), n(px)),
                };
                format!("{} {}", len(&r[0]), len(&r[1]))
            }
            Val::O(Some([x, y, ..])) => format!("{}px {}px", n(*x), n(*y)),
            Val::O(None) => "none".into(),
            other => {
                // (lists and shapes: their debug form, short)
                let t = format!("{other:?}");
                if t.chars().count() > 60 { format!("{}...", t.chars().take(57).collect::<String>()) } else { t }
            }
        }
    }
}

/// The mask layers `layers` with the images `images`: the same layers
/// with other images, or (for another count) a layer per image that takes
/// its other values from `layers`, again from the first one when the list
/// ends (a layer of the defaults when there is none).
fn mask_layers_with(layers: &[rf_core::effects::MaskLayer], images: Vec<MaskImage>) -> Vec<rf_core::effects::MaskLayer> {
    images
        .into_iter()
        .enumerate()
        .map(|(i, image)| {
            let mut m = match layers.get(i % layers.len().max(1)) {
                Some(m) => m.clone(),
                None => rf_core::effects::parse_masks("linear-gradient(#000, #000)", "", "", "", "", "", "", "").ok().and_then(|l| l.into_iter().next()).expect("a plain mask layer"),
            };
            m.layer.image = image;
            m
        })
        .collect()
}

/// A field for one of the sides of `border-image` (`slice`, `width`,
/// `outset`): it changes only while the node has a border image.
macro_rules! border_sides {
    ($name:expr, $part:ident) => {
        Field {
            name: $name,
            get: |s| Val::Sides(s.paint.deco.as_ref().and_then(|d| d.border_image.as_ref()).map(|b| b.$part)),
            set: |s, v| {
                if let Val::Sides(Some(x)) = v
                    && let Some(b) = s.paint.deco.as_mut().and_then(|d| d.border_image.as_mut())
                {
                    b.$part = x;
                }
            },
        }
    };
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
        (Val::Mask(x), Val::Mask(y)) if x.len() == y.len() && !x.is_empty() => x.iter().zip(y).all(|(x, y)| rf_core::deco::mix_image(x, y, 0.5).is_some()),
        (Val::Mask(_), Val::Mask(_)) | (Val::Blend(_), Val::Blend(_)) => false,
        (Val::Sides(Some(x)), Val::Sides(Some(y))) => rf_core::border_image::mix_sides(x, y, 0.5).is_some(),
        // (paths of another kind, a path and none)
        (Val::OffsetPath(Some(x)), Val::OffsetPath(Some(y))) => std::mem::discriminant(&**x) == std::mem::discriminant(&**y),
        (Val::OffsetPath(_), Val::OffsetPath(_)) => false,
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
        (Val::Pair(x), Val::Pair(y)) => Val::Pair([l(x[0], y[0]), l(x[1], y[1])]),
        (Val::Radius(x), Val::Radius(y)) => Val::Radius([x[0].mix(y[0], t), x[1].mix(y[1], t)]),
        (Val::Weight(x), Val::Weight(y)) => Val::Weight(l(*x, *y)),
        (Val::Stretch(x), Val::Stretch(y)) => Val::Stretch(l(*x, *y)),
        (Val::Deg(x), Val::Deg(y)) => Val::Deg(l(*x, *y)),
        (Val::TextShadows(x), Val::TextShadows(y)) => Val::TextShadows(TextShadows::mix_lists(x, y, t)),
        // image by image while the lists have the same length and the images blend
        (Val::Mask(x), Val::Mask(y)) if x.len() == y.len() && !x.is_empty() => {
            x.iter().zip(y).map(|(x, y)| rf_core::deco::mix_image(x, y, t)).collect::<Option<Vec<_>>>().map_or_else(|| flip(a, b, t), Val::Mask)
        }
        (Val::Mask(_), Val::Mask(_)) | (Val::Blend(_), Val::Blend(_)) => flip(a, b, t),
        // layer by layer; a shorter list starts again from its first value
        (Val::MaskPositions(x), Val::MaskPositions(y)) if !x.is_empty() && !y.is_empty() => {
            Val::MaskPositions((0..x.len().max(y.len())).map(|i| [x[i % x.len()][0].mix(y[i % y.len()][0], t), x[i % x.len()][1].mix(y[i % y.len()][1], t)]).collect())
        }
        // axis by axis; an axis only one side has goes from or to its default (left out)
        (Val::Tags(x), Val::Tags(y)) => {
            let mut out = x.clone();
            for (tag, v) in y {
                match out.iter_mut().find(|o| o.0 == *tag) {
                    Some(o) => o.1 = l(o.1, *v),
                    None => out.push((*tag, *v)),
                }
            }
            if !y.iter().all(|(t, _)| x.iter().any(|o| o.0 == *t)) || !x.iter().all(|(t, _)| y.iter().any(|o| o.0 == *t)) {
                return flip(a, b, t);
            }
            Val::Tags(out)
        }
        (Val::MaskPos([x0, y0]), Val::MaskPos([x1, y1])) => Val::MaskPos([x0.mix(*x1, t), y0.mix(*y1, t)]),
        // side by side while the kinds match (numbers, lengths, auto)
        (Val::Sides(Some(x)), Val::Sides(Some(y))) => rf_core::border_image::mix_sides(x, y, t).map_or_else(|| flip(a, b, t), |m| Val::Sides(Some(m))),
        (Val::MaskSize(x), Val::MaskSize(y)) if !x.is_empty() && !y.is_empty() => {
            Val::MaskSize((0..x.len().max(y.len())).map(|i| rf_core::effects::mix_size(x[i % x.len()], y[i % y.len()], t)).collect())
        }
        (Val::F(x), Val::F(y)) => Val::F(l(*x, *y)),
        (Val::C(x), Val::C(y)) => Val::C(lerp_color(*x, *y, t)),
        // paths of one kind blend their numbers; others switch half way
        (Val::OffsetPath(Some(x)), Val::OffsetPath(Some(y))) => Val::OffsetPath(Some(Box::new(x.mix(y, t)))),
        (Val::OffsetPath(_), Val::OffsetPath(_)) => flip(a, b, t),
        (Val::Len(x), Val::Len(y)) => Val::Len(x.mix(*y, t)),
        (Val::OffsetRotate(x), Val::OffsetRotate(y)) => Val::OffsetRotate(x.mix(y, t)),
        (Val::Anchor(x), Val::Anchor(y)) => Val::Anchor(offset::mix_anchor(*x, *y, t)),
        (Val::OffsetPosition(x), Val::OffsetPosition(y)) => Val::OffsetPosition(x.mix(y, t)),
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
        // each by itself, as a list of one function (turns around two
        // axes blend through their matrices)
        (Val::S(k, x), Val::S(_, y)) => {
            let one = |f: &TransformFn| TransformList([*f, TransformFn::None, TransformFn::None, TransformFn::None, TransformFn::None, TransformFn::None]);
            one(x).mix(&one(y), t).map_or_else(|| if t < 1.0 { a.clone() } else { b.clone() }, |l| Val::S(*k, Box::new(l.0[0])))
        }
        // filter lists blend function by function; lists that do not match switch
        (Val::Filter(x), Val::Filter(y)) => x.mix(y, t).map_or_else(|| if t < 1.0 { a.clone() } else { b.clone() }, Val::Filter),
        // shapes of the same kind blend; others switch
        (Val::Clip(Some(x)), Val::Clip(Some(y))) => x.mix(y, t).map_or_else(|| if t < 1.0 { a.clone() } else { b.clone() }, |c| Val::Clip(Some(c))),
        // different units or auto: switch at the end (CSS: discrete)
        _ => if t < 1.0 { a.clone() } else { b.clone() },
    }
}

/// A keyframe value `v` joined with the value under it (`under`), as
/// `animation-composition` says. `add` puts the two together: numbers,
/// lengths and colors are summed, a transform or filter list is `under`
/// followed by `v`. `accumulate` sums function by function when the two
/// lists have the same functions (a `scale` of 1.5 on 2 gives 2.5, where
/// `add` gives 3), and is `add` otherwise. Values that cannot be summed
/// (a shape, a picture, a keyword) are replaced, as with `replace`.
fn composite(under: &Val, v: Val, how: Composition) -> Val {
    if how == Composition::Replace {
        return v;
    }
    let acc = how == Composition::Accumulate;
    match (under, &v) {
        (Val::F(a), Val::F(b)) => Val::F(a + b),
        (Val::Weight(a), Val::Weight(b)) => Val::Weight((a + b).clamp(1.0, 1000.0)),
        (Val::Stretch(a), Val::Stretch(b)) => Val::Stretch(a + b),
        (Val::Deg(a), Val::Deg(b)) => Val::Deg(a + b),
        (Val::C(a), Val::C(b)) => {
            let ch = |c: u32, s: u32| (c >> s) & 0xFF;
            Val::C([24, 16, 8, 0].iter().fold(0, |out, &s| out | ((ch(*a, s) + ch(*b, s)).min(255) << s)))
        }
        (Val::D(x), Val::D(y)) if x.linear().is_some() && y.linear().is_some() => {
            let ((p0, v0), (p1, v1)) = (x.linear().unwrap(), y.linear().unwrap());
            Val::D(Dimension::from_linear(p0 + p1, v0 + v1))
        }
        (Val::E(x), Val::E(y)) => Val::E([x[0] + y[0], x[1] + y[1], x[2] + y[2], x[3] + y[3]]),
        (Val::Pair(x), Val::Pair(y)) => Val::Pair([x[0] + y[0], x[1] + y[1]]),
        (Val::Radius(x), Val::Radius(y)) => {
            let add = |a: rf_core::effects::Len, b: rf_core::effects::Len| rf_core::effects::Len { px: a.px + b.px, percent: a.percent + b.percent, expr: 0 };
            Val::Radius([add(x[0], y[0]), add(x[1], y[1])])
        }
        (Val::O(Some(x)), Val::O(Some(y))) => Val::O(Some([0, 1, 2, 3, 4].map(|i| x[i] + y[i]))),
        (Val::T(x), Val::T(y)) => {
            let n = |l: &TransformList| l.0.iter().take_while(|f| **f != TransformFn::None).count();
            let (nx, ny) = (n(x), n(y));
            if nx == 0 {
                return v;
            }
            if acc && nx == ny {
                let mut out = **x;
                if (0..nx).all(|i| accumulate_fn(x.0[i], y.0[i]).map(|f| out.0[i] = f).is_some()) {
                    return Val::T(Box::new(out));
                }
            }
            // (a list holds six functions: a longer one is replaced)
            if nx + ny > TransformList::MAX {
                return v;
            }
            let mut out = **x;
            out.0[nx..nx + ny].copy_from_slice(&y.0[..ny]);
            Val::T(Box::new(out))
        }
        (Val::S(k, x), Val::S(_, y)) => match (**x, **y) {
            (TransformFn::None, _) => v,
            (_, TransformFn::None) => under.clone(),
            // `scale: 2` added to `scale: 1.5` is 3; accumulated it is 2.5
            (TransformFn::Scale(a, b), TransformFn::Scale(c, d)) if !acc => Val::S(*k, Box::new(TransformFn::Scale(a * c, b * d))),
            (TransformFn::Scale3d(a, b, z), TransformFn::Scale3d(c, d, w)) if !acc => Val::S(*k, Box::new(TransformFn::Scale3d(a * c, b * d, z * w))),
            (a, b) => accumulate_fn(a, b).map_or(v, |f| Val::S(*k, Box::new(f))),
        },
        (Val::Filter(x), Val::Filter(y)) => {
            if acc && x.0.len() == y.0.len() {
                let summed: Option<Vec<FilterFn>> = x.0.iter().zip(&y.0).map(|(a, b)| accumulate_filter(*a, *b)).collect();
                if let Some(list) = summed {
                    return Val::Filter(FilterList(list));
                }
            }
            Val::Filter(FilterList(x.0.iter().chain(&y.0).copied().collect()))
        }
        (Val::Shadows(x), Val::Shadows(y)) => Val::Shadows(x.iter().chain(y).cloned().collect()),
        (Val::Len(x), Val::Len(y)) => Val::Len(Len { px: x.px + y.px, percent: x.percent + y.percent, expr: 0 }),
        (Val::OffsetRotate(x), Val::OffsetRotate(y)) if (x.auto, x.reverse) == (y.auto, y.reverse) => Val::OffsetRotate(offset::Rotate { angle: x.angle + y.angle, ..*x }),
        (Val::TextShadows(x), Val::TextShadows(y)) => Val::TextShadows(x.iter().chain(y).cloned().collect()),
        _ => v,
    }
}

/// Two transform functions of one kind summed (`accumulate`): moves and
/// turns add up, scales add up from 1 (1.5 and 2 give 2.5). None: the
/// kinds differ, or the kind has no sum (a matrix, a perspective).
fn accumulate_fn(a: TransformFn, b: TransformFn) -> Option<TransformFn> {
    use TransformFn as F;
    Some(match (a, b) {
        (F::Translate { x, y, x_percent, y_percent }, F::Translate { x: x1, y: y1, x_percent: xp, y_percent: yp }) => F::Translate { x: x + x1, y: y + y1, x_percent: x_percent + xp, y_percent: y_percent + yp },
        (F::Translate3d { x, y, x_percent, y_percent, z }, F::Translate3d { x: x1, y: y1, x_percent: xp, y_percent: yp, z: z1 }) => F::Translate3d { x: x + x1, y: y + y1, x_percent: x_percent + xp, y_percent: y_percent + yp, z: z + z1 },
        (F::Rotate(p), F::Rotate(q)) => F::Rotate(p + q),
        (F::Rotate3d { x, y, z, degrees }, F::Rotate3d { x: x1, y: y1, z: z1, degrees: d1 }) if (x, y, z) == (x1, y1, z1) => F::Rotate3d { x, y, z, degrees: degrees + d1 },
        (F::Scale(p, q), F::Scale(r, s)) => F::Scale(p + r - 1.0, q + s - 1.0),
        (F::Scale3d(p, q, z), F::Scale3d(r, s, w)) => F::Scale3d(p + r - 1.0, q + s - 1.0, z + w - 1.0),
        (F::Skew(p, q), F::Skew(r, s)) => F::Skew(p + r, q + s),
        _ => return None,
    })
}

/// Two filter functions of one kind summed (`accumulate`), from the value
/// that changes nothing (`brightness(1.2)` and `brightness(1.3)` give
/// `brightness(1.5)`). None: other kinds.
fn accumulate_filter(a: FilterFn, b: FilterFn) -> Option<FilterFn> {
    use FilterFn as F;
    Some(match (a, b) {
        (F::Blur(p), F::Blur(q)) => F::Blur(p + q),
        (F::Brightness(p), F::Brightness(q)) => F::Brightness((p + q - 1.0).max(0.0)),
        (F::Contrast(p), F::Contrast(q)) => F::Contrast((p + q - 1.0).max(0.0)),
        (F::Saturate(p), F::Saturate(q)) => F::Saturate((p + q - 1.0).max(0.0)),
        (F::Opacity(p), F::Opacity(q)) => F::Opacity((p + q - 1.0).clamp(0.0, 1.0)),
        (F::Grayscale(p), F::Grayscale(q)) => F::Grayscale((p + q).min(1.0)),
        (F::Sepia(p), F::Sepia(q)) => F::Sepia((p + q).min(1.0)),
        (F::Invert(p), F::Invert(q)) => F::Invert((p + q).min(1.0)),
        (F::HueRotate(p), F::HueRotate(q)) => F::HueRotate(p + q),
        (F::DropShadow { dx, dy, blur, color }, F::DropShadow { dx: x, dy: y, blur: b, color: c }) => {
            let ch = |v: u32, s: u32| (v >> s) & 0xFF;
            F::DropShadow { dx: dx + x, dy: dy + y, blur: blur + b, color: [24, 16, 8, 0].iter().fold(0, |out, &s| out | ((ch(color, s) + ch(c, s)).min(255) << s)) }
        }
        _ => return None,
    })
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

/// The radius of corner `$i` (0: top left, then clockwise).
macro_rules! corner {
    ($name:literal, $i:literal) => {
        Field {
            name: $name,
            get: |s| Val::Radius(s.paint.corner($i)),
            set: |s, v| {
                if let Val::Radius(x) = v {
                    // (the same as `border-radius`: no radius of its own)
                    let all = rf_core::effects::Len::px(s.paint.border_radius);
                    let own = (x != [all; 2]).then_some(x);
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

/// The field of `translate`, `rotate` or `scale`.
const fn single(which: Single) -> Field {
    let get: fn(&ComputedStyle) -> Val = match which {
        Single::Translate => |s| Val::S(Single::Translate, Box::new(s.paint.single_transform(Single::Translate))),
        Single::Rotate => |s| Val::S(Single::Rotate, Box::new(s.paint.single_transform(Single::Rotate))),
        Single::Scale => |s| Val::S(Single::Scale, Box::new(s.paint.single_transform(Single::Scale))),
    };
    let set: fn(&mut ComputedStyle, Val) = |s, v| {
        if let Val::S(k, f) = v {
            s.paint.set_single_transform(k, *f)
        }
    };
    let name = match which {
        Single::Translate => "translate",
        Single::Rotate => "rotate",
        Single::Scale => "scale",
    };
    Field { name, get, set }
}

/// The motion path of a node (`offset-*`), if it has one.
fn offset_of(s: &ComputedStyle) -> Option<&offset::Offset> {
    s.paint.transform.as_ref()?.offset.as_deref()
}

/// Change the motion path of a node with `f`. A node without one gets
/// one only when `make` is true (an animation brings a path).
fn set_offset(s: &mut ComputedStyle, make: bool, f: impl FnOnce(&mut offset::Offset)) {
    if offset_of(s).is_none() {
        if !make {
            return;
        }
        s.paint.transform.get_or_insert_default().offset = Some(Box::default());
    }
    let t = s.paint.transform.as_mut().expect("it has a transform");
    f(t.offset.as_mut().expect("it has an offset"));
    if t.is_none() {
        s.paint.transform = None;
    }
}

/// `fill` or `stroke` (an SVG paint value): a color. `currentColor` moves
/// as the node's color; none, `url()` and no value move as transparent.
macro_rules! svg_color {
    ($name:literal, $bit:expr) => {
        Field {
            name: $name,
            get: |s| Val::C(rf_core::svg_paint::SvgPaint::of(s.text.svg_paint()).color_of($bit, s.text.color)),
            set: |s, v| {
                if let Val::C(c) = v {
                    s.text.set_svg_paint(|p| {
                        if $bit == rf_core::svg_paint::SvgPaint::FILL {
                            p.fill = rf_core::svg_paint::SvgColor::Color(c);
                        } else {
                            p.stroke = rf_core::svg_paint::SvgColor::Color(c);
                        }
                        p.set |= $bit;
                        p.own |= $bit;
                    });
                }
            },
        }
    };
}

/// A number of the SVG paint values (`stroke-width` ...); `$none` when
/// it is not set.
macro_rules! svg_number {
    ($name:literal, $bit:ident, $field:ident, $none:expr) => {
        Field {
            name: $name,
            get: |s| {
                let p = rf_core::svg_paint::SvgPaint::of(s.text.svg_paint());
                Val::F(if p.set & rf_core::svg_paint::SvgPaint::$bit != 0 { p.$field } else { $none })
            },
            set: |s, v| {
                if let Val::F(x) = v {
                    s.text.set_svg_paint(|p| {
                        p.$field = x;
                        p.set |= rf_core::svg_paint::SvgPaint::$bit;
                        p.own |= rf_core::svg_paint::SvgPaint::$bit;
                    });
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
    single(Single::Translate),
    single(Single::Rotate),
    single(Single::Scale),
    Field { name: "offset-path", get: |s| Val::OffsetPath(offset_of(s).and_then(|o| o.path.clone()).map(Box::new)), set: |s, v| if let Val::OffsetPath(p) = v { set_offset(s, p.is_some(), |o| o.path = p.map(|p| *p)) } },
    Field { name: "offset-distance", get: |s| Val::Len(offset_of(s).map_or(Len::ZERO, |o| o.distance)), set: |s, v| if let Val::Len(d) = v { set_offset(s, false, |o| o.distance = d) } },
    Field { name: "offset-rotate", get: |s| Val::OffsetRotate(offset_of(s).map_or(offset::Rotate::AUTO, |o| o.rotate)), set: |s, v| if let Val::OffsetRotate(r) = v { set_offset(s, false, |o| o.rotate = r) } },
    Field { name: "offset-anchor", get: |s| Val::Anchor(offset_of(s).and_then(|o| o.anchor)), set: |s, v| if let Val::Anchor(a) = v { set_offset(s, false, |o| o.anchor = a) } },
    Field { name: "offset-position", get: |s| Val::OffsetPosition(offset_of(s).map_or(offset::Position::Normal, |o| o.position)), set: |s, v| if let Val::OffsetPosition(p) = v { set_offset(s, false, |o| o.position = p) } },
    // after the transforms: an origin is kept only next to a transform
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
        name: "glass-refraction",
        get: |s| Val::F(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().refraction),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.effects_mut().glass_mut().refraction = x;
            }
        },
    },
    Field {
        name: "glass-edge",
        get: |s| Val::F(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().edge.unwrap_or(0.0)),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.effects_mut().glass_mut().edge = Some(x.max(0.0));
            }
        },
    },
    Field {
        name: "glass-dispersion",
        get: |s| Val::F(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().dispersion),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.effects_mut().glass_mut().dispersion = x;
            }
        },
    },
    Field {
        name: "glass-highlight",
        get: |s| Val::F(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().highlight),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.effects_mut().glass_mut().highlight = x;
            }
        },
    },
    Field {
        name: "glass-light-angle",
        get: |s| Val::Deg(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().light),
        set: |s, v| {
            if let Val::Deg(x) = v {
                s.paint.effects_mut().glass_mut().light = x;
            }
        },
    },
    Field {
        name: "glass-light-elevation",
        get: |s| Val::Deg(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().elevation),
        set: |s, v| {
            if let Val::Deg(x) = v {
                s.paint.effects_mut().glass_mut().elevation = x.clamp(0.0, 90.0);
            }
        },
    },
    Field {
        name: "glass-thickness",
        get: |s| Val::F(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().thickness.unwrap_or(0.0)),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.effects_mut().glass_mut().thickness = Some(x.max(0.0));
            }
        },
    },
    Field {
        name: "glass-depth",
        get: |s| Val::F(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().depth.unwrap_or(1.0)),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.effects_mut().glass_mut().depth = Some(x.max(0.0));
            }
        },
    },
    Field {
        name: "glass-adapt",
        get: |s| Val::F(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().adapt),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.effects_mut().glass_mut().adapt = x;
            }
        },
    },
    Field {
        name: "glass-shade",
        get: |s| Val::F(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().shade),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.effects_mut().glass_mut().shade = x;
            }
        },
    },
    Field {
        name: "glass-glow",
        get: |s| Val::F(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().glow),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.effects_mut().glass_mut().glow = x.max(0.0);
            }
        },
    },
    Field {
        name: "glass-presence",
        get: |s| Val::F(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().presence),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.effects_mut().glass_mut().presence = x.clamp(0.0, 1.0);
            }
        },
    },
    Field {
        // (auto moves as 0)
        name: "glass-spill",
        get: |s| Val::F(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().spill.unwrap_or(0.0)),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.effects_mut().glass_mut().spill = Some(x.clamp(0.0, 1.0));
            }
        },
    },
    Field {
        name: "glass-tint",
        get: |s| Val::C(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().tint_for(s.text.color)),
        set: |s, v| {
            if let Val::C(x) = v {
                s.paint.effects_mut().glass_mut().tint = Some(x);
            }
        },
    },
    Field {
        name: "glass-merge",
        get: |s| Val::F(s.paint.effects.as_ref().and_then(|e| e.glass.as_deref()).copied().unwrap_or_default().merge.unwrap_or(0.0)),
        set: |s, v| {
            if let Val::F(x) = v {
                s.paint.effects_mut().glass_mut().merge = Some(x);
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
        get: |s| Val::Mask(s.paint.effects.as_ref().map_or_else(Vec::new, |e| e.masks.iter().map(|m| m.layer.image.clone()).collect())),
        set: |s, v| {
            if let Val::Mask(x) = v {
                let e = s.paint.effects_mut();
                e.masks = mask_layers_with(&e.masks, x);
                s.paint.trim_effects();
            }
        },
    },
    Field {
        name: "mask-position",
        get: |s| Val::MaskPositions(s.paint.effects.as_ref().map_or_else(Vec::new, |e| e.masks.iter().map(|m| [m.layer.x, m.layer.y]).collect())),
        set: |s, v| {
            if let Val::MaskPositions(p) = v
                && !p.is_empty()
                && let Some(e) = s.paint.effects.as_mut()
            {
                for (i, m) in e.masks.iter_mut().enumerate() {
                    [m.layer.x, m.layer.y] = p[i % p.len()];
                }
            }
        },
    },
    Field {
        name: "object-position",
        get: |s| Val::MaskPos(s.paint.object.as_ref().map_or(ObjectPlace::DEFAULT.position, |o| o.position)),
        set: |s, v| {
            if let Val::MaskPos(position) = v {
                let o = s.paint.object.get_or_insert_with(|| Box::new(ObjectPlace::DEFAULT));
                o.position = position;
                if **o == ObjectPlace::DEFAULT {
                    s.paint.object = None;
                }
            }
        },
    },
    Field {
        name: "mask-size",
        get: |s| Val::MaskSize(s.paint.effects.as_ref().map_or_else(Vec::new, |e| e.masks.iter().map(|m| m.layer.size).collect())),
        set: |s, v| {
            if let Val::MaskSize(x) = v
                && !x.is_empty()
                && let Some(e) = s.paint.effects.as_mut()
            {
                for (i, m) in e.masks.iter_mut().enumerate() {
                    m.layer.size = x[i % x.len()];
                }
            }
        },
    },
    border_sides!("border-image-slice", slice),
    border_sides!("border-image-width", width),
    border_sides!("border-image-outset", outset),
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
        // (alpha 0 is the text color: what is drawn is what blends. The
        // same for a node with no decoration: no outline color is set)
        get: |s| Val::C(s.paint.deco.as_ref().map(|d| d.outline.color).filter(|c| c >> 24 != 0).unwrap_or(s.text.color)),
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
    Field { name: "text-shadow", get: |s| Val::TextShadows(s.text.shadows.list()), set: |s, v| if let Val::TextShadows(x) = v { s.text.shadows = TextShadows::from_list(&x) } },
    Field { name: "font-variation-settings", get: |s| Val::Tags(s.text.variations()), set: |s, v| if let Val::Tags(x) = v { s.text.set_variations(x) } },
    Field { name: "font-stretch", get: |s| Val::Stretch(s.text.rare().stretch()), set: |s, v| if let Val::Stretch(x) = v { s.text.set_stretch(x) } },
    // (px for the node's font size: a percentage is resolved; auto is 0)
    Field { name: "text-decoration-thickness", get: |s| Val::F(s.text.rare().thickness(s.text.font_size).unwrap_or(0.0)), set: |s, v| if let Val::F(x) = v { s.text.set_thickness(x) } },
    Field {
        name: "text-underline-offset",
        // (auto moves like 0: the offset of the font is not known here)
        get: |s| Val::F(s.text.rare().underline_offset(s.text.font_size).unwrap_or(0.0)),
        set: |s, v| if let Val::F(x) = v { s.text.set_underline_offset(Some(x)) },
    },
    Field {
        name: "tab-size",
        get: |s| {
            let r = s.text.rare();
            Val::F(if r.more & rf_core::style::TextRare::TAB != 0 { r.tab_size } else { 8.0 })
        },
        set: |s, v| {
            if let Val::F(x) = v {
                let px = s.text.rare().more & rf_core::style::TextRare::TAB_PX != 0;
                s.text.set_tab_size(x, px)
            }
        },
    },
    svg_color!("fill", rf_core::svg_paint::SvgPaint::FILL),
    svg_color!("stroke", rf_core::svg_paint::SvgPaint::STROKE),
    svg_number!("stroke-width", STROKE_WIDTH, stroke_width, 1.0),
    svg_number!("stroke-opacity", STROKE_OPACITY, stroke_opacity, 1.0),
    svg_number!("fill-opacity", FILL_OPACITY, fill_opacity, 1.0),
    svg_number!("stroke-dashoffset", DASHOFFSET, dash_offset, 0.0),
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
        // (two numbers, as in CSS: the gap between rows, then between columns)
        get: |s| Val::Pair([s.layout.gap.height, s.layout.gap.width]),
        set: |s, v| {
            if let Val::Pair([row, column]) = v {
                s.layout.gap = rf_layout::Size { width: column, height: row };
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
            | "translate"
            | "rotate"
            | "scale"
            | "transform-origin"
            | "perspective"
            | "perspective-origin"
            | "filter"
            | "backdrop-filter"
            | "glass-refraction"
            | "glass-edge"
            | "glass-dispersion"
            | "glass-highlight"
            | "glass-light-angle"
            | "glass-light-elevation"
            | "glass-thickness"
            | "glass-depth"
            | "glass-tint"
            | "glass-adapt"
            | "glass-shade"
            | "glass-glow"
            | "glass-presence"
            | "glass-spill"
            | "glass-merge"
            | "clip-path"
            | "mask-image"
            | "mask-position"
            | "object-position"
            | "mask-size"
            | "mix-blend-mode"
            | "offset-path"
            | "offset-distance"
            | "offset-rotate"
            | "offset-anchor"
            | "offset-position"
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
            | "fill"
            | "stroke"
            | "stroke-width"
            | "stroke-opacity"
            | "fill-opacity"
            | "stroke-dashoffset"
    )
}

/// The field moves the node's transform: its functions or its origin.
fn is_transform(field: usize) -> bool {
    matches!(FIELDS[field].name, "transform" | "translate" | "rotate" | "scale" | "transform-origin" | "offset-path" | "offset-distance" | "offset-rotate" | "offset-anchor" | "offset-position")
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
    /// The value a turn back goes to: where this transition came from
    /// (for a transition that turned back: where the one before came from).
    back: Val,
    /// The part of the full time this one takes (see [`turn_factor`]).
    factor: f32,
    start: f64,
    delay: f64,
    duration: f64,
    easing: Easing,
    /// Its events (see animate/events.rs).
    watch: TrackWatch,
}

impl Track {
    fn value(&self, now: f64) -> (Val, bool) {
        if self.pending {
            // the measuring layout sees the end value
            return (self.end.clone(), false);
        }
        let t = self.progress(now);
        if t >= 1.0 {
            return (self.end.clone(), true);
        }
        (lerp(&self.from, &self.to, self.easing.apply(t)), false)
    }

    /// How far it is at `now`, 0 to 1 (before the curve).
    fn progress(&self, now: f64) -> f32 {
        ((now - self.start - self.delay) / self.duration.max(1e-9)).clamp(0.0, 1.0) as f32
    }

    /// It is over at `now` (a pending one too).
    fn over(&self, now: f64) -> bool {
        self.progress(now) >= 1.0
    }
}

/// The part of the full time that a new transition of a property takes
/// (0 to 1), when it starts while another one of the property runs.
///
/// The new one always starts from the value shown now, so nothing jumps.
/// When it goes back to where the running one came from (a section that
/// opens is shut again), it is shorter, as in CSS (the "reversing
/// shortening factor" of CSS Transitions): it takes the part of the full
/// time that the running one had done. A slide that turns back after a
/// quarter of its way takes about a quarter of the time to go back. Without
/// this rule each click of a quick row starts a new slide of the full time
/// over a short way: the box crawls and shakes.
///
/// `progress` is the output of the running transition's curve now (a
/// curve may go past 0 and 1) and `factor` the part it had itself.
fn turn_factor(progress: f32, factor: f32) -> f32 {
    (progress * factor + 1.0 - factor).abs().clamp(0.0, 1.0)
}

/// The duration and delay of a transition that takes `factor` of the full
/// time (see [`turn_factor`]). A negative delay is shortened too, a
/// positive one is not.
fn turn_times(spec: &Transition, factor: f32) -> (f64, f64) {
    let f = factor as f64;
    (spec.duration * f, if spec.delay < 0.0 { spec.delay * f } else { spec.delay })
}

/// How far a transition that started at `start` is at `now`: the output of
/// its curve (0 during the delay).
fn eased(now: f64, start: f64, delay: f64, duration: f64, easing: Easing) -> f32 {
    easing.apply(((now - start - delay) / duration.max(1e-9)).clamp(0.0, 1.0) as f32)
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
    direction: Direction,
    /// Fill modes: the first keyframe holds during the delay, the last
    /// one after the end.
    backwards: bool,
    forwards: bool,
    /// `animation-play-state: paused`: it keeps its place.
    paused: bool,
    /// `animation-timeline`: auto is time; a scroll or view timeline
    /// gives the progress (see timeline.rs).
    timeline: Timeline,
    /// `animation-range-start` and `-end`: the part of a scroll or view
    /// timeline the animation runs in.
    range: [RangeEdge; 2],
    /// `animation-composition`.
    composition: Composition,
}

impl Animation {
    /// A scroll or view timeline drives it: it has no clock.
    fn driven(&self) -> bool {
        self.timeline != Timeline::Auto
    }
}

/// `animation-direction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}

/// Parse an `animation` value (comma-separated list).
pub fn parse_animations(value: &str, errors: &mut Vec<String>) -> Vec<Animation> {
    // (the longhands the shorthand cannot hold come after a mark: see `rf_markup::join_lists`)
    let mut sections = value.split(rf_markup::ANIMATION_EXTRAS);
    let value = sections.next().unwrap_or_default();
    let extras: Vec<Vec<&str>> = sections.map(split_top).collect();
    let extra = |k: usize, i: usize| extras.get(k).filter(|l| !l.is_empty()).map_or(rf_markup::ANIMATION_RESET_DEFAULTS[k], |l| l[i % l.len()]);
    let Some(l) = lists("animation", value) else {
        errors.push(format!("animation: '{value}' cannot be read; write name duration [easing] [delay] [count] [direction] [fill-mode], ..."));
        return Vec::new();
    };
    let mut out = Vec::new();
    // (as many as there are names; a shorter list repeats)
    for i in 0..l[7].len() {
        let at = |k: usize| l[k][i % l[k].len()].as_str();
        let name = at(7).trim_matches(['"', '\'']);
        let count = match at(3) {
            "infinite" => Some(None),
            n => n.parse::<f64>().ok().or_else(|| rf_core::types::math_number(n)).filter(|n| *n >= 0.0).map(Some),
        };
        let direction = match at(4) {
            "reverse" => Some(Direction::Reverse),
            "alternate" => Some(Direction::Alternate),
            "alternate-reverse" => Some(Direction::AlternateReverse),
            "normal" => Some(Direction::Normal),
            _ => None,
        };
        let fill = at(5);
        let (Some(duration), Some(easing), Some(delay), Some(count), Some(direction)) = (parse_time(at(0)), Easing::parse(at(1)), parse_time(at(2)), count, direction) else {
            errors.push(format!("animation: '{name}' has a value that cannot be read"));
            continue;
        };
        let composition = Composition::parse(extra(0, i)).unwrap_or_else(|| {
            errors.push(format!("animation-composition: '{}' is not replace, add or accumulate", extra(0, i)));
            Composition::Replace
        });
        let timeline = Timeline::parse(extra(1, i)).unwrap_or_else(|| {
            errors.push(format!("animation-timeline: '{}' is not auto, none, scroll(), view() or a name like --name", extra(1, i)));
            Timeline::Auto
        });
        let edge = |k: usize, end: bool, errors: &mut Vec<String>| {
            RangeEdge::parse(extra(k, i), end).unwrap_or_else(|| {
                errors.push(format!("animation-range: '{}' is not normal, a length, a percentage or a range name with one", extra(k, i)));
                RangeEdge::NORMAL
            })
        };
        let range = [edge(2, false, errors), edge(3, true, errors)];
        // (on a scroll or view timeline the range gives the length, not the duration)
        if name != "none" && !name.is_empty() && (duration > 0.0 || timeline != Timeline::Auto) {
            out.push(Animation {
                timeline,
                range,
                composition,
                name: name.to_string(),
                duration,
                delay,
                easing,
                count,
                direction,
                backwards: matches!(fill, "backwards" | "both"),
                forwards: matches!(fill, "forwards" | "both"),
                paused: at(6) == "paused",
            });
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
    /// Where an animation on a scroll or view timeline is at `progress`
    /// of its range (see timeline.rs: below 0 before it, above 1 after
    /// it; None: the timeline is not active). The delay does not count;
    /// the iterations share the range. It never needs a frame of its own.
    fn driven_phase(&self, progress: Option<f32>) -> Phase {
        let Some(p) = progress else { return Phase::Over };
        let count = self.count.unwrap_or(1.0).max(0.0);
        let reversed = |whole: f64| match self.direction {
            Direction::Normal => false,
            Direction::Reverse => true,
            Direction::Alternate => (whole as i64) % 2 == 1,
            Direction::AlternateReverse => (whole as i64) % 2 == 0,
        };
        let (whole, at) = if p < 0.0 {
            if !self.backwards {
                return Phase::Over;
            }
            (0.0, 0.0)
        } else if p > 1.0 && !self.forwards {
            return Phase::Over;
        } else if p >= 1.0 || count == 0.0 {
            // (the end of the range is still in it: the last keyframe shows)
            let last = if count == 0.0 { 0.0 } else if count.fract() == 0.0 { 1.0 } else { count.fract() };
            ((count.ceil() - 1.0).max(0.0), last)
        } else {
            let iteration = p as f64 * count;
            (iteration.floor(), iteration.fract())
        };
        let at = if reversed(whole) { 1.0 - at } else { at };
        Phase::At { p: at as f32, finished: true }
    }

    fn phase(&self, local: f64) -> Phase {
        let local = local - self.delay;
        let reversed = |whole: f64| match self.direction {
            Direction::Normal => false,
            Direction::Reverse => true,
            Direction::Alternate => (whole as i64) % 2 == 1,
            Direction::AlternateReverse => (whole as i64) % 2 == 0,
        };
        if local < 0.0 {
            // (`backwards`: the first keyframe it will show)
            return match self.backwards {
                true => Phase::At { p: if reversed(0.0) { 1.0 } else { 0.0 }, finished: false },
                false => Phase::Waiting,
            };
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
        if reversed(whole) {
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

/// The fonts `em` and `rem` in keyframes are measured with.
#[derive(Clone, Copy)]
pub(crate) struct KeyframeEnv<'a> {
    /// The node's: `em` is its font size.
    pub node: &'a rf_core::LenEnv,
    /// For `font-size` itself: `em` is the parent's font size.
    pub font_size: &'a rf_core::LenEnv,
    /// The node's custom properties: `var()` in a keyframe reads them.
    pub vars: &'a rf_markup::Vars,
}

/// A keyframe value as text -> a value of the same kind as `like`.
/// Lengths in `em`, `rem` and the viewport units become px with `env`.
fn parse_val(like: &Val, text: &str, env: &rf_core::LenEnv) -> Option<Val> {
    let t = text.trim();
    let px = |t: &str| rf_core::Length::parse(t)?.resolve_px(env);
    Some(match like {
        // (a percentage is a share of one: `opacity: 50%`)
        Val::F(_) => match t.strip_suffix('%') {
            Some(p) => Val::F(p.trim().parse::<f32>().ok()? / 100.0),
            None => Val::F(px(t)?),
        },
        // (`light-dark()` in a keyframe: the node's side, `env.dark`)
        Val::C(_) => Val::C(rf_core::color::with_context(rf_core::color::ColorContext { dark: env.dark, ..Default::default() }, || rf_core::value::parse_color(t)).0?),
        Val::D(_) => Val::D(rf_core::Length::parse(t)?.resolve(env)),
        Val::E(_) => Val::E(match rf_core::value::parse_edges(t) {
            Some(e) => e,
            None => {
                let v = t.split_whitespace().map(px).collect::<Option<Vec<f32>>>()?;
                match v[..] {
                    [a] => [a; 4],
                    [a, b] => [a, b, a, b],
                    [a, b, c] => [a, b, c, b],
                    [a, b, c, d] => [a, b, c, d],
                    _ => return None,
                }
            }
        }),
        Val::T(_) => Val::T(Box::new(TransformList::parse(t).ok()?)),
        Val::S(k, _) => Val::S(*k, Box::new(k.parse(t).ok()?)),
        Val::O(_) => origin_val(&TransformOrigin::parse(t).ok()?),
        Val::Filter(_) => Val::Filter(FilterList::parse(t).ok()?),
        Val::Clip(_) => Val::Clip(ClipPath::parse(t).ok()?),
        Val::Shadows(_) => Val::Shadows(Shadow::parse_list_env(t, env).ok()?),
        Val::Layers(_) => Val::Layers(rf_core::deco::parse_layers(t, "", "", "").ok()?),
        // (px, or one or two lengths in other units: `gap: 1em`)
        // (px and %, or one or two lengths in other units: `2em`)
        Val::Radius(_) => Val::Radius(match rf_core::deco::parse_corner_len(t) {
            Some(c) => c,
            None => match t.split_whitespace().map(px).collect::<Option<Vec<f32>>>()?[..] {
                [a] if a >= 0.0 => [rf_core::effects::Len::px(a); 2],
                [a, b] if a >= 0.0 && b >= 0.0 => [rf_core::effects::Len::px(a), rf_core::effects::Len::px(b)],
                _ => return None,
            },
        }),
        Val::Pair(_) => Val::Pair(match rf_core::deco::parse_corner(t) {
            Some(c) => c,
            None => match t.split_whitespace().map(px).collect::<Option<Vec<f32>>>()?[..] {
                [a] if a >= 0.0 => [a, a],
                [a, b] if a >= 0.0 && b >= 0.0 => [a, b],
                _ => return None,
            },
        }),
        Val::Stretch(_) => Val::Stretch(rf_util::text::font_stretch(t)?),
        Val::Deg(_) => Val::Deg(rf_core::effects::parse_angle(t)?),
        Val::Weight(_) => Val::Weight(match t {
            "normal" => 400.0,
            "bold" => 700.0,
            _ => t.parse().ok().filter(|w| (1.0..=1000.0).contains(w))?,
        }),
        // (a shadow without a color: black, the text color is not known here)
        Val::TextShadows(_) => Val::TextShadows(TextShadows::parse_env(t, 0xFF00_0000, env).ok()?.list()),
        Val::Mask(_) => Val::Mask(rf_core::effects::split_top(t, ',').into_iter().filter_map(|one| MaskImage::parse(one).transpose()).collect::<Result<Vec<_>, _>>().ok()?),
        Val::Tags(_) => Val::Tags(rf_core::style::parse_tag_settings(t)?),
        Val::MaskPos(_) => {
            let (x, y) = rf_core::deco::parse_position(&t.to_ascii_lowercase())?;
            Val::MaskPos([x, y])
        }
        Val::Sides(_) => Val::Sides(Some(rf_core::border_image::parse_sides(t)?)),
        Val::MaskSize(_) => Val::MaskSize(rf_core::effects::split_top(t, ',').into_iter().map(|one| rf_core::deco::parse_size(&one.to_ascii_lowercase())).collect::<Option<Vec<_>>>()?),
        Val::MaskPositions(_) => Val::MaskPositions(rf_core::effects::split_top(t, ',').into_iter().map(|one| rf_core::deco::parse_position(&one.to_ascii_lowercase()).map(|(x, y)| [x, y])).collect::<Option<Vec<_>>>()?),
        Val::Blend(_) => Val::Blend(Blend::parse(t)?),
        Val::OffsetPath(_) => Val::OffsetPath(offset::Path::parse(t).ok()?.map(|(p, _)| Box::new(p))),
        Val::Len(_) => Val::Len(Len::parse(t)?),
        Val::OffsetRotate(_) => Val::OffsetRotate(offset::Rotate::parse(t).ok()?),
        Val::Anchor(_) => Val::Anchor(offset::parse_anchor(t).ok()?),
        Val::OffsetPosition(_) => Val::OffsetPosition(offset::Position::parse(t).ok()?),
    })
}

impl Drop for Animator {
    fn drop(&mut self) {
        for cs in self.targets.values() {
            rf_core::style::TextStyle::unpin(cs.text.handles());
        }
    }
}

#[derive(Default)]
pub(crate) struct Animator {
    /// Last target (un-animated) style of each node with transitions.
    targets: HashMap<NodeId, ComputedStyle>,
    tracks: HashMap<NodeId, Vec<Track>>,
    /// Nodes with a size track still to be measured.
    pending: Vec<NodeId>,
    parsed: HashMap<Arc<str>, Arc<Vec<Transition>>>,
    /// Keyframe animations per node.
    playing: HashMap<NodeId, Playing>,
    parsed_animations: HashMap<Arc<str>, Arc<Vec<Animation>>>,
    /// Typed custom properties (`@property`) with a transition: the last
    /// target value of each, per node.
    var_targets: HashMap<NodeId, VarTargets>,
    var_tracks: HashMap<NodeId, Vec<VarTrack>>,
    /// Counts the nodes that began to move (see [`Animator::started`]).
    started: u64,
    /// Nodes that were hidden (`display: none`, or taken out of the top
    /// layer) during a transition with `allow-discrete`: they show until
    /// then.
    holds: HashMap<NodeId, Holds>,
    /// The nodes with an animation on a scroll or view timeline (see
    /// timeline.rs), and a number that changes when that set or one of
    /// their lists changes.
    driven: rf_util::FastSet<NodeId>,
    driven_version: u64,
    /// The transitions and keyframe animations of the elements inside SVG
    /// pictures (animate/shapes.rs), by svg node.
    shapes: shapes::ShapeMotion,
    /// The kinds of events some node has a handler for (animate/events.rs).
    listen: u8,
    /// The events made and not taken yet, and how many were taken.
    events: Vec<MotionEvent>,
    events_made: u64,
    /// The nodes with keyframe animations or transitions whose events
    /// can still come.
    watched_anims: rf_util::FastSet<NodeId>,
    watched_tracks: rf_util::FastSet<NodeId>,
    /// Nodes whose animations stopped because they were hidden: shown
    /// again, they are styled again and start them anew.
    hidden_stopped: rf_util::FastSet<NodeId>,
    /// Nodes whose transitions `finish` ended: their next style starts
    /// none (not even from the style they were shown with).
    finished: rf_util::FastSet<NodeId>,
}

/// What a node that was hidden keeps until its transition ends: the
/// `display` it had (and until when), and its place in the top layer.
#[derive(Clone, Copy, Debug, Default)]
struct Holds {
    display: Option<(rf_layout::Display, f64)>,
    overlay: Option<f64>,
    /// `visibility: hidden` with a transition of it: visible until then.
    visible: Option<f64>,
}

/// Change the holds of `node` with `f`; forget them when none is left.
fn drop_hold(holds: &mut HashMap<NodeId, Holds>, node: NodeId, f: impl FnOnce(&mut Holds)) {
    if let Some(h) = holds.get_mut(&node) {
        f(h);
        if h.display.is_none() && h.overlay.is_none() && h.visible.is_none() {
            holds.remove(&node);
        }
    }
}

/// Where the style a transition starts from comes from (see [`Animator::apply`]).
#[derive(Clone, Copy)]
pub(crate) enum Before<'a> {
    /// The node was shown before: from the target style of its last
    /// transitions; when it had none, from the style it was shown with
    /// (this one). So a class that adds a transition and a new value in
    /// the same update starts that transition, as in CSS.
    Last(Option<&'a ComputedStyle>),
    /// The node appears (it is new, or was `display: none`): from its
    /// starting style (`@starting-style`), or with no transitions.
    Starting(Option<&'a ComputedStyle>),
}

/// Typed custom properties and the target value of each (None: not set).
type VarTargets = Vec<(Arc<str>, Option<String>)>;

/// The keyframe animations of a node: its `animation` value, and a clock
/// for each animation of the list.
struct Playing {
    value: Arc<str>,
    list: Arc<Vec<Animation>>,
    clocks: Vec<Clock>,
    /// The progress of each animation on a scroll or view timeline (see
    /// [`Animation::driven_phase`]); None for the others and until the
    /// first look at the timeline.
    progress: Vec<Option<f32>>,
    /// An animation of the list runs on time: the node is one of
    /// [`Animator::active`]. A node with only scroll-driven animations is
    /// styled again only when a progress changes.
    timed: bool,
    /// What each animation sent of its events (animate/events.rs); empty
    /// when none is watched.
    watch: Vec<Watch>,
}

impl Playing {
    fn new(value: Arc<str>, list: Arc<Vec<Animation>>, now: f64, watched: bool) -> Playing {
        let n = list.len();
        let watch = if watched { vec![Watch::NEW; n] } else { Vec::new() };
        Playing { value, timed: list.iter().any(|a| !a.driven()), list, clocks: vec![Clock { start: now, paused: None }; n], progress: vec![None; n], watch }
    }
}

#[derive(Clone, Copy)]
struct Clock {
    start: f64,
    /// When it was paused (`animation-play-state: paused`).
    paused: Option<f64>,
}

/// A typed custom property moving in a transition.
struct VarTrack {
    name: Arc<str>,
    from: Typed,
    to: Typed,
    /// The target value as the cascade gave it.
    end: Option<String>,
    /// The value a turn back goes to, and the part of the full time this
    /// transition takes (see [`turn_factor`]).
    back: Option<String>,
    factor: f32,
    start: f64,
    delay: f64,
    duration: f64,
    easing: Easing,
}

impl VarTrack {
    /// The value at `now`, and whether the transition is over.
    fn value(&self, now: f64) -> (String, bool) {
        let t = ((now - self.start - self.delay) / self.duration.max(1e-9)).clamp(0.0, 1.0) as f32;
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
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Running {
    pub any: bool,
    pub layout: bool,
    /// The `transform` is moving in this frame (its functions or its origin).
    pub transform: bool,
    /// Keyframes set the `transform-origin` in this frame.
    pub origin: bool,
    /// The fields (bits by their index in `FIELDS`) that keyframes set in
    /// this frame.
    pub fields: u128,
    /// How far the moving transform can take the node (see [`Reach`]).
    pub moves: Moves,
    /// An animation in its delay will move the transform or the layout.
    pub waits_to_move: bool,
}

/// How far a moving transform can take a node, over all its values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Moves {
    /// Nothing moves the transform.
    #[default]
    Still,
    /// One animation or transition moves the `transform` list, within this.
    Within(Reach),
    /// Not known: more than one moves it, or it moves in a way that
    /// `Reach` does not know.
    Anywhere,
}

impl Moves {
    pub(crate) fn and(self, other: Moves) -> Moves {
        match (self, other) {
            (Moves::Still, m) | (m, Moves::Still) => m,
            _ => Moves::Anywhere,
        }
    }

    /// For the values `values` of a `transform` list, blended with `easing`.
    fn of<'a>(values: impl Iterator<Item = &'a Val> + Clone, easing: Easing) -> Moves {
        let lists = values.clone().map(|v| match v {
            Val::T(l) => Some(&**l),
            _ => None,
        });
        if !easing.stays_between() || lists.clone().any(|l| l.is_none()) {
            return Moves::Anywhere;
        }
        Reach::of(lists.flatten()).map_or(Moves::Anywhere, Moves::Within)
    }
}

/// What a `transform` list that moves between some values can do to the
/// node's box: per place in the list, the longest move, the largest scale,
/// or a turn (by any angle). Blended lists of one shape (the same kind of
/// function in each place) have numbers between those of the values, so
/// this holds for every frame. A node that sleeps because it cannot be
/// seen (frame.rs, `sleep_pass`) can be left alone while all it can reach
/// is out of view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reach([Step; TransformList::MAX]);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Step {
    #[default]
    None,
    /// The largest move of each part (px, and % of the border box).
    Move { x: f32, y: f32, x_percent: f32, y_percent: f32 },
    Turn,
    /// The largest scale, on either axis.
    Scale(f32),
}

impl Reach {
    /// `None`: a value has a function of another kind (skew, a matrix, 3D),
    /// or the lists do not have one shape (they blend through matrices).
    fn of<'a>(lists: impl Iterator<Item = &'a TransformList>) -> Option<Reach> {
        let mut steps = [Step::None; TransformList::MAX];
        for list in lists {
            for (step, f) in steps.iter_mut().zip(&list.0) {
                *step = match (*step, *f) {
                    (s, TransformFn::None) => s,
                    (Step::None | Step::Move { .. }, TransformFn::Translate { x, y, x_percent, y_percent }) => {
                        let (a, b, c, d) = match *step {
                            Step::Move { x, y, x_percent, y_percent } => (x, y, x_percent, y_percent),
                            _ => (0.0, 0.0, 0.0, 0.0),
                        };
                        Step::Move { x: a.max(x.abs()), y: b.max(y.abs()), x_percent: c.max(x_percent.abs()), y_percent: d.max(y_percent.abs()) }
                    }
                    (Step::None | Step::Turn, TransformFn::Rotate(_)) => Step::Turn,
                    (Step::None, TransformFn::Scale(x, y)) => Step::Scale(x.abs().max(y.abs()).max(1.0)),
                    (Step::Scale(s), TransformFn::Scale(x, y)) => Step::Scale(s.max(x.abs()).max(y.abs())),
                    _ => return None,
                };
            }
        }
        // (a place that some lists leave out is still, `1` for a scale:
        // the max with 1 above holds it)
        Some(Reach(steps))
    }

    /// (a, b) for a border box `width x height`: every point at a distance
    /// `d` from the transform's origin is, in every frame, at most
    /// `a * d + b` from it.
    pub(crate) fn factors(&self, width: f32, height: f32) -> (f32, f32) {
        // the list reads like nested boxes: the last function applies first
        let (mut a, mut b) = (1.0f32, 0.0f32);
        for step in self.0.iter().rev() {
            match *step {
                Step::None | Step::Turn => {}
                Step::Move { x, y, x_percent, y_percent } => b += (x + x_percent * width / 100.0).hypot(y + y_percent * height / 100.0),
                Step::Scale(s) => (a, b) = (a * s, b * s),
            }
        }
        (a, b)
    }
}

/// The transitions `old` of `node` were dropped before their end.
fn cancel_tracks(node: NodeId, mut old: Vec<Track>, now: f64, listen: u8, events: &mut Vec<MotionEvent>) {
    for t in old.iter_mut().filter(|t| t.watch.watched) {
        events::track_cancel(node, t, now, listen, events);
    }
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

    /// A `transition` value that keeps a node shown while its `display`
    /// turns `none` (`display ... allow-discrete`).
    pub fn holds_display(&mut self, value: &Arc<str>, errors: &mut Vec<String>) -> bool {
        self.specs(value, errors).iter().any(|s| s.holds(Discrete::Display).is_some())
    }

    /// `cs` is the new target style. Start tracks for changed fields, then
    /// write the current animated values into `cs`.
    ///
    /// `width`/`height` animate to and from `auto` (like CSS
    /// `interpolate-size: allow-keywords`): `auto` at the start is the size
    /// of the last layout (`last_size`); `auto` at the end is measured by
    /// the caller with one extra layout (see `take_pending` and `resolve`).
    ///
    /// `before`: what the transitions start from. A node that appears
    /// starts from its starting style; a running transition of it is
    /// dropped (it was hidden).
    ///
    /// Keyframe animations come first (see [`Animator::animate`]): the CSS
    /// cascade puts running transitions above animations. Then `target` is
    /// the style without the animations (None: `cs` is that style), and
    /// `animated` the fields the animations set now. A change of such a
    /// field starts no transition: in CSS the style before and after the
    /// change both show the animation's value. A transition that already
    /// runs goes on and is shown over the animation.
    ///
    /// A node that is not shown (`display: none`, or `hidden_above`: a node
    /// above it is) starts no transition, and its running ones end, as in
    /// CSS. A transition with `allow-discrete` that keeps it shown is the
    /// exception.
    #[allow(clippy::too_many_arguments)]
    pub fn apply(&mut self, node: NodeId, cs: &mut ComputedStyle, target: Option<&ComputedStyle>, animated: u128, hidden_above: bool, specs: &[Transition], now: f64, last_size: Option<(f32, f32)>, before: Before) -> Running {
        let spec_for = |f: usize| specs.iter().rev().find(|s| s.target.covers_field(f));
        let prev = match before {
            Before::Last(shown) => match self.targets.get(&node) {
                Some(t) => Some(t),
                // (`finish`: the next style starts no transition)
                None if !self.finished.is_empty() && self.finished.remove(&node) => None,
                None => shown,
            },
            Before::Starting(start) => {
                if !self.tracks.is_empty() && let Some(old) = self.tracks.remove(&node) {
                    cancel_tracks(node, old, now, self.listen, &mut self.events);
                }
                start
            }
        };
        let new_target = target.unwrap_or(&*cs);
        // `display: none` with `transition: display ... allow-discrete`:
        // the node keeps the display it had until the transition ends
        let hide = prev.is_some_and(|p| p.layout.display != rf_layout::Display::None) && new_target.layout.display == rf_layout::Display::None;
        if hide && let Some(time) = specs.iter().rev().find_map(|s| s.holds(Discrete::Display)) {
            let shown = prev.map_or(rf_layout::Display::Flex, |p| p.layout.display);
            self.holds.entry(node).or_default().display = Some((shown, now + time));
            self.started += 1;
        } else if new_target.layout.display != rf_layout::Display::None && !self.holds.is_empty() {
            drop_hold(&mut self.holds, node, |h| h.display = None);
        }
        // `visibility: hidden` with a transition of `visibility`: as in CSS,
        // the value is `visible` while one end is visible, so the node is
        // seen until the transition ends (and at once when it turns visible)
        if prev.is_some_and(|p| !p.text.hidden) && new_target.text.hidden && !hidden_above {
            if let Some(time) = specs.iter().rev().find_map(|s| s.holds(Discrete::Visibility)) {
                self.holds.entry(node).or_default().visible = Some(now + time);
                self.started += 1;
            }
        } else if !new_target.text.hidden && !self.holds.is_empty() {
            drop_hold(&mut self.holds, node, |h| h.visible = None);
        }
        let held = || self.holds.get(&node).and_then(|h| h.display).is_some_and(|(_, until)| now < until);
        let hidden = hidden_above || (new_target.layout.display == rf_layout::Display::None && !held());
        if hidden && !self.tracks.is_empty() && let Some(old) = self.tracks.remove(&node) {
            cancel_tracks(node, old, now, self.listen, &mut self.events);
        }
        if let Some(prev) = prev.filter(|_| !hidden) {
            for (f, field) in FIELDS.iter().enumerate() {
                if animated & (1 << f) != 0 {
                    continue;
                }
                let (old, new) = ((field.get)(prev), (field.get)(new_target));
                if old == new || old.is_unknown() || new.is_unknown() {
                    continue;
                }
                let Some(spec) = spec_for(f) else { continue };
                // nothing in between: `all` does not animate it
                if spec.target == Target::All && !blends(&old, &new) {
                    continue;
                }
                self.started += 1;
                let tracks = self.tracks.entry(node).or_default();
                // start from what is on screen now; a turn back is shorter (see `turn_factor`)
                let (mut from, back, factor) = match tracks.iter().position(|t| t.field == f) {
                    Some(i) => {
                        let mut t = tracks.swap_remove(i);
                        // (a new value replaces it: as on the web, it is cancelled)
                        events::track_cancel(node, &mut t, now, self.listen, &mut self.events);
                        let shown = t.value(now).0;
                        if t.back == new {
                            let p = eased(now, t.start, t.delay, t.duration, t.easing);
                            (shown, t.end, turn_factor(p, t.factor))
                        } else {
                            (shown.clone(), shown, 1.0)
                        }
                    }
                    None => (old.clone(), old, 1.0),
                };
                let (duration, delay) = turn_times(spec, factor);
                if duration <= 1e-6 && delay <= 0.0 {
                    // (turned back at once: it is where it started, the target)
                    continue;
                }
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
                let watched = self.listen & TRANSITION_BITS != 0;
                let track = Track { field: f, from, to: new.clone(), end: new, pending, back, factor, start: now, delay, duration, easing: spec.easing, watch: TrackWatch { watched, started: false } };
                if watched {
                    events::track_run(node, &track, self.listen, &mut self.events);
                    self.watched_tracks.insert(node);
                }
                tracks.push(track);
            }
        }
        // (a target style is read when a transition starts: it holds its shared values)
        let new_target = new_target.clone();
        rf_core::style::TextStyle::pin(new_target.text.handles());
        let slides_to_auto = self.tracks.get(&node).is_some_and(|ts| ts.iter().any(|t| !t.pending && is_size(t.field) && t.end == Val::D(Dimension::Auto)));
        let new_end = slides_to_auto && !self.pending.contains(&node) && self.targets.get(&node).is_some_and(|old| *old != new_target);
        if let Some(old) = self.targets.insert(node, new_target) {
            rf_core::style::TextStyle::unpin(old.text.handles());
        }
        // a size that slides to `auto` is measured with the end style:
        // another end style (a new padding) measures it again
        if new_end {
            self.pending.push(node);
        }

        let mut running = Running::default();
        if !self.holds.is_empty()
            && let Some((shown, until)) = self.holds.get(&node).and_then(|h| h.display)
        {
            if now < until {
                cs.layout.display = shown;
                cs.layout.reorient();
                running.any = true;
            } else {
                self.drop_hold(node, |h| h.display = None);
            }
        }
        if !self.holds.is_empty()
            && let Some(until) = self.holds.get(&node).and_then(|h| h.visible)
        {
            if now < until {
                cs.text.hidden = false;
                running.any = true;
            } else {
                self.drop_hold(node, |h| h.visible = None);
            }
        }
        if let Some(tracks) = self.tracks.get_mut(&node) {
            let (listen, events) = (self.listen, &mut self.events);
            tracks.retain_mut(|t| {
                let (v, done) = t.value(now);
                if t.watch.watched {
                    events::track_due(node, t, now, listen, events);
                }
                if done {
                    // at its end: `cs` holds that value as the cascade made
                    // it. (Not written again from the track: some values do
                    // not come back the same, like a color that is the text
                    // color, or one side of a pair.)
                    return false;
                }
                (FIELDS[t.field].set)(cs, v);
                cs.layout.reorient();
                if !done {
                    running.any = true;
                    running.layout |= is_layout(t.field);
                    running.transform |= is_transform(t.field);
                    if is_transform(t.field) {
                        let moves = if FIELDS[t.field].name == "transform" { Moves::of([&t.from, &t.to].into_iter(), t.easing) } else { Moves::Anywhere };
                        running.moves = running.moves.and(moves);
                    }
                }
                !done
            });
            follow_current(cs, tracks.iter().map(|t| t.field));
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

    fn drop_hold(&mut self, node: NodeId, f: impl FnOnce(&mut Holds)) {
        drop_hold(&mut self.holds, node, f);
    }

    /// `overlay` with `allow-discrete`: is the node, which was in the top
    /// layer and is no more (`was`, `now_top`), still kept there? A
    /// transition of `overlay` starts the hold; going back into the top
    /// layer ends it.
    pub fn hold_overlay(&mut self, node: NodeId, specs: &[Transition], was: bool, now_top: bool, now: f64) -> bool {
        if now_top {
            if !self.holds.is_empty() {
                self.drop_hold(node, |h| h.overlay = None);
            }
            return true;
        }
        if was && self.holds.get(&node).and_then(|h| h.overlay).is_none()
            && let Some(time) = specs.iter().rev().find_map(|s| s.holds(Discrete::Overlay))
        {
            self.holds.entry(node).or_default().overlay = Some(now + time);
            self.started += 1;
        }
        match self.holds.get(&node).and_then(|h| h.overlay) {
            Some(until) if now < until => true,
            Some(_) => {
                self.drop_hold(node, |h| h.overlay = None);
                false
            }
            None => false,
        }
    }

    /// A transition with `allow-discrete` keeps the node shown now (it
    /// was hidden, see [`Holds`]). Such a node is not one that appears.
    pub fn is_held(&self, node: NodeId) -> bool {
        !self.holds.is_empty() && self.holds.contains_key(&node)
    }

    /// The nodes with a size that slides to `auto` and was measured. The
    /// caller measures such a node again when its content changes in the
    /// slide (see `resolve`).
    pub fn auto_slides(&self) -> Vec<NodeId> {
        let auto = Val::D(Dimension::Auto);
        self.tracks.iter().filter(|(_, ts)| ts.iter().any(|t| !t.pending && t.end == auto && is_size(t.field))).map(|(n, _)| *n).collect()
    }

    /// The style a moving node moves to (with `auto` for a size that
    /// slides to `auto`). An `auto` end is measured with the node's own end
    /// style: a body that slides open while its padding grows must be
    /// measured with the padding it ends with, or the slide stops short and
    /// jumps.
    pub fn end_style(&self, node: NodeId) -> Option<&ComputedStyle> {
        self.targets.get(&node).filter(|_| self.tracks.contains_key(&node))
    }

    /// The measured border-box size of a node that slides to `auto`: its
    /// size tracks get their end in px, and `cs` gets the values to show
    /// now. A slide that runs gets its new end and goes on from where it is
    /// on its curve to there: like `auto` in CSS, which is the size of the
    /// content at each moment.
    pub fn resolve(&mut self, node: NodeId, size: (f32, f32), cs: &mut ComputedStyle, now: f64) {
        let Some(tracks) = self.tracks.get_mut(&node) else { return };
        // `box-sizing: content-box`: the size without the padding and the
        // border it ends with (else the slide goes too far and jumps back)
        let mut size = size;
        if let Some(end) = self.targets.get(&node).filter(|e| e.layout.content_box) {
            let (p, b) = (edges_px(&end.layout.padding), &end.layout.border);
            size.0 = (size.0 - p[1] - p[3] - b.right - b.left).max(0.0);
            size.1 = (size.1 - p[0] - p[2] - b.top - b.bottom).max(0.0);
        }
        let auto = Val::D(Dimension::Auto);
        for t in tracks.iter_mut().filter(|t| is_size(t.field) && t.end == auto) {
            t.pending = false;
            t.to = Val::D(Dimension::Px(if FIELDS[t.field].name == "width" { size.0 } else { size.1 }));
            (FIELDS[t.field].set)(cs, t.value(now).0);
            cs.layout.reorient();
        }
    }

    /// Play the node's keyframe animations into `cs` (before transitions:
    /// see [`Animator::apply`]).
    #[allow(clippy::too_many_arguments)]
    pub fn animate(
        &mut self,
        node: NodeId,
        cs: &mut ComputedStyle,
        value: &Arc<str>,
        keyframes: &HashMap<String, rf_markup::Keyframes>,
        now: f64,
        env: KeyframeEnv,
        errors: &mut Vec<String>,
    ) -> Running {
        let (list, played, progress) = self.playing_list(node, value, now, errors);
        let mut running = Running::default();
        for (i, (a, &played)) in list.iter().zip(&played).enumerate() {
            let Some(kf) = keyframes.get(&a.name) else {
                errors.push(format!("animation: no @keyframes named '{}'", a.name));
                continue;
            };
            let phase = if a.driven() { a.driven_phase(progress.get(i).copied().flatten()) } else { a.phase(played) };
            let (p, finished) = match phase {
                Phase::Waiting => {
                    running.any |= !a.paused;
                    // (when its delay ends it may move the node: a node that
                    // sleeps would not see that)
                    running.waits_to_move |= !a.paused && kf.frames.iter().flat_map(|(_, ds)| ds).any(|d| FIELDS.iter().position(|x| x.name == d.name).is_some_and(|f| is_transform(f) || is_layout(f)));
                    continue;
                }
                Phase::Over => continue,
                Phase::At { p, finished } => (p, finished || a.paused),
            };
            running.any |= !finished;
            let mut fields = Running::default();
            apply_keyframes(cs, kf, p, a.easing, a.composition, env, &mut fields);
            running.layout |= fields.layout;
            running.transform |= fields.transform && !finished;
            if fields.transform && !finished {
                running.moves = running.moves.and(fields.moves);
            }
            running.origin |= fields.origin;
            running.fields |= fields.fields;
        }
        if running.fields != 0 {
            follow_current(cs, (0..FIELDS.len()).filter(|f| running.fields & (1 << f) != 0));
        }
        running
    }

    /// The node's animations (`value`), how long each has played and the
    /// progress of each on its scroll or view timeline: a new value starts
    /// them now, unless only their play states changed.
    fn playing_list(&mut self, node: NodeId, value: &Arc<str>, now: f64, errors: &mut Vec<String>) -> (Arc<Vec<Animation>>, Vec<f64>, Vec<Option<f32>>) {
        let list = match self.parsed_animations.get(value) {
            Some(l) => l.clone(),
            None => {
                let l = Arc::new(parse_animations(value, errors));
                self.parsed_animations.insert(value.clone(), l.clone());
                l
            }
        };
        let fresh = !self.playing.contains_key(&node);
        let watching = self.listen & ANIMATION_BITS != 0;
        if fresh {
            self.playing.insert(node, Playing::new(value.clone(), list.clone(), now, watching));
            self.started += list.iter().any(|a| !a.driven()) as u64;
            if watching {
                self.watched_anims.insert(node);
            }
            if !self.hidden_stopped.is_empty() {
                self.hidden_stopped.remove(&node);
            }
        }
        let p = self.playing.get_mut(&node).expect("just put in");
        let mut list_changed = fresh;
        if p.value != *value {
            // As in CSS, an animation is known by its name: one that was in
            // the list goes on with its clock (a new duration, delay or play
            // state does not start it again); a new name starts now.
            let mut used = vec![false; p.list.len()];
            let mut began = false;
            let watched = watching || !p.watch.is_empty();
            let mut watch = Vec::new();
            let (clocks, progress): (Vec<Clock>, Vec<Option<f32>>) = list
                .iter()
                .enumerate()
                .map(|(j, a)| {
                    let same = |k: usize| !used[k] && p.list[k].name == a.name;
                    match (j < p.list.len() && same(j)).then_some(j).or_else(|| (0..p.list.len()).find(|&k| same(k))) {
                        Some(k) => {
                            used[k] = true;
                            if watched {
                                watch.push(p.watch.get(k).copied().unwrap_or(Watch::OFF));
                            }
                            // (another timeline or range: its progress is looked at again)
                            let keep = p.list[k].timeline == a.timeline && p.list[k].range == a.range;
                            (p.clocks[k], if keep { p.progress[k] } else { None })
                        }
                        None => {
                            began |= !a.driven();
                            if watched {
                                watch.push(if watching { Watch::NEW } else { Watch::OFF });
                            }
                            (Clock { start: now, paused: None }, None)
                        }
                    }
                })
                .unzip();
            // the animations that left the list stop: those that ran are cancelled
            for (k, w) in p.watch.iter_mut().enumerate() {
                if !used[k] {
                    events::animation_cancel(node, &p.list[k], &p.clocks[k], w, now, self.listen, &mut self.events);
                }
            }
            if watch.iter().any(|w| !w.done()) {
                self.watched_anims.insert(node);
            }
            p.timed = list.iter().any(|a| !a.driven());
            (p.value, p.list, p.clocks, p.progress, p.watch) = (value.clone(), list.clone(), clocks, progress, watch);
            self.started += began as u64;
            list_changed = true;
        }
        if list_changed {
            let driven = list.iter().any(Animation::driven);
            if driven || self.driven.contains(&node) {
                self.driven_version += 1;
            }
            if driven {
                self.driven.insert(node);
            } else if !self.driven.is_empty() {
                self.driven.remove(&node);
            }
        }
        let played = list
            .iter()
            .zip(&mut p.clocks)
            .map(|(a, c)| {
                match (a.paused, c.paused) {
                    (true, None) => c.paused = Some(now),
                    (false, Some(at)) => (c.start, c.paused) = (c.start + now - at, None),
                    _ => {}
                }
                c.paused.unwrap_or(now) - c.start
            })
            .collect();
        // (no copy for the many nodes with animations on time only)
        let progress = if self.driven.contains(&node) { p.progress.clone() } else { Vec::new() };
        (list, played, progress)
    }

    /// Some node has an animation on a scroll or view timeline.
    pub fn has_driven(&self) -> bool {
        !self.driven.is_empty()
    }

    /// Changes when a node gets or loses an animation on a scroll or view
    /// timeline, or such a node gets another list.
    pub fn driven_version(&self) -> u64 {
        self.driven_version
    }

    /// The nodes with an animation on a scroll or view timeline, with the
    /// timeline and range of each animation of the list (auto for the
    /// ones that run on time).
    pub fn driven(&self) -> impl Iterator<Item = (NodeId, crate::timeline::Driven)> + '_ {
        self.driven.iter().filter_map(|n| Some((*n, self.playing.get(n)?.list.iter().map(|a| (a.timeline.clone(), a.range)).collect())))
    }

    /// Set the progress of each animation of `node` (see
    /// [`Animation::driven_phase`]). True when one changed: the node must
    /// be styled again.
    pub fn set_progress(&mut self, node: NodeId, progress: Vec<Option<f32>>) -> bool {
        match self.playing.get_mut(&node) {
            Some(p) if p.progress != progress && p.progress.len() == progress.len() => {
                p.progress = progress;
                true
            }
            _ => false,
        }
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
                // from the value shown now; a turn back is shorter (see `turn_factor`)
                let running = tracks.iter().position(|t| t.name == *name).map(|i| tracks.swap_remove(i));
                let (shown, back, factor) = match running {
                    Some(t) if t.back == *new => {
                        let p = eased(now, t.start, t.delay, t.duration, t.easing);
                        (Some(t.value(now).0), t.end, turn_factor(p, t.factor))
                    }
                    Some(t) => {
                        let shown = t.value(now).0;
                        (Some(shown.clone()), Some(shown), 1.0)
                    }
                    None => (None, old.clone(), 1.0),
                };
                let (duration, delay) = turn_times(spec, factor);
                if duration <= 1e-6 && delay <= 0.0 {
                    continue; // (turned back at once: it is at its target)
                }
                let syntax = typed_of(name).expect("a moving name is typed");
                let read = |v: Option<&String>| v.and_then(|v| Typed::parse(syntax, v, input.env));
                // (a value that cannot be read jumps)
                if let (Some(from), Some(to)) = (read(shown.as_ref().or(old.as_ref())), read(new.as_ref())) {
                    self.started += 1;
                    tracks.push(VarTrack { name: name.clone(), from, to, end: new.clone(), back, factor, start: now, delay, duration, easing: spec.easing });
                }
            }
            tracks.retain(|t| {
                let (v, done) = t.value(now);
                // once over, the value is the cascade's, as written there (a
                // mixed value is spelled another way: `#204060ff`)
                match (done, &t.end) {
                    (false, _) => out.push((t.name.clone(), v)),
                    (true, Some(end)) => out.push((t.name.clone(), end.clone())),
                    (true, None) => {}
                }
                running |= !done;
                !done
            });
            if tracks.is_empty() {
                self.var_tracks.remove(&node);
            }
        }
        // keyframes that set a typed custom property
        if let Some(value) = input.animation {
            let (list, played, progress) = self.playing_list(node, value, now, errors);
            for (i, (a, &played)) in list.iter().zip(&played).enumerate() {
                let Some(kf) = input.keyframes.get(&a.name) else { continue };
                let mut names: Vec<&str> = kf.frames.iter().flat_map(|(_, decls)| decls).filter(|d| typed_of(&d.name).is_some()).map(|d| d.name.as_str()).collect();
                if names.is_empty() {
                    continue;
                }
                rf_util::sort::sort(&mut names);
                names.dedup();
                let p = match if a.driven() { a.driven_phase(progress.get(i).copied().flatten()) } else { a.phase(played) } {
                    Phase::Waiting | Phase::Over => continue,
                    Phase::At { p, finished } => {
                        running |= !finished && !a.paused;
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

    /// The SVG picture of `node` has transitions or keyframe animations
    /// of its elements (see [`Animator::move_shapes`]).
    pub fn has_shape_motion(&self, node: NodeId) -> bool {
        self.shapes.has(node)
    }

    /// Move the values the page gives the elements of the picture of the
    /// svg node `node` (svg_shapes.rs): see `shapes::ShapeMotion::apply`.
    /// True: something moves, the node is styled again in the next frame.
    #[allow(clippy::too_many_arguments)]
    pub fn move_shapes(&mut self, node: NodeId, decls: &mut Vec<(u32, String, String)>, elements: &[rf_svg::Shape], keyframes: &HashMap<String, rf_markup::Keyframes>, vars: &rf_markup::Vars, env: &rf_core::LenEnv, now: f64, errors: &mut Vec<String>) -> bool {
        let was = self.shapes.is_moving(node);
        let moves = self.shapes.apply(node, decls, elements, keyframes, vars, env, now, errors);
        if moves && !was {
            self.started += 1;
        }
        moves
    }

    /// The nodes with a running transition or keyframe animation. (The
    /// style pass goes on to their children only when what those inherit
    /// changed: an opacity, transform or filter transition restyles one
    /// node per frame.)
    pub fn active(&self) -> impl Iterator<Item = NodeId> + '_ {
        // (a node with only scroll-driven animations is not: see `Playing::timed`)
        self.tracks.keys().chain(self.playing.iter().filter(|(_, p)| p.timed).map(|(n, _)| n)).chain(self.var_tracks.keys()).chain(self.holds.keys()).copied().chain(self.shapes.active())
    }

    /// Something of `node` still moves at `now`: a transition, keyframes
    /// that have not ended, a hold of `allow-discrete`. Unlike
    /// [`Animator::is_active`], keyframes that keep their end (`forwards`)
    /// do not count once they are there. Read from the clocks, so a node
    /// that was not styled in the last update (it sleeps) gives the same
    /// answer.
    pub fn moves(&self, node: NodeId, now: f64) -> bool {
        if self.shapes.is_moving(node) {
            return true;
        }
        if self.tracks.get(&node).is_some_and(|ts| ts.iter().any(|t| !t.value(now).1)) || self.var_tracks.get(&node).is_some_and(|ts| ts.iter().any(|t| !t.value(now).1)) {
            return true;
        }
        if self.holds.get(&node).is_some_and(|h| h.display.is_some_and(|d| now < d.1) || h.overlay.is_some_and(|o| now < o)) {
            return true;
        }
        self.playing.get(&node).is_some_and(|p| {
            p.list.iter().zip(&p.clocks).any(|(a, c)| {
                !a.paused
                    && !a.driven()
                    && match a.phase(now - c.start) {
                        Phase::Waiting => true,
                        Phase::Over => false,
                        Phase::At { finished, .. } => !finished,
                    }
            })
        })
    }

    /// `node` is one of [`Animator::active`].
    pub fn is_active(&self, node: NodeId) -> bool {
        self.tracks.contains_key(&node) || self.playing.get(&node).is_some_and(|p| p.timed) || self.var_tracks.contains_key(&node) || self.holds.contains_key(&node) || self.shapes.is_moving(node)
    }

    /// Some node has transitions: whether a node was shown before decides
    /// where they start (see [`Before`]).
    pub fn has_transitions(&self) -> bool {
        !self.targets.is_empty()
    }

    /// (tests) `node` has a transition that runs.
    #[cfg(test)]
    pub fn has_track(&self, node: NodeId) -> bool {
        self.tracks.contains_key(&node)
    }

    /// No node moves.
    pub fn is_idle(&self) -> bool {
        self.tracks.is_empty() && self.var_tracks.is_empty() && self.holds.is_empty() && (self.playing.len() == self.driven.len() && self.playing.values().all(|p| !p.timed)) && self.shapes.is_idle()
    }

    /// A number that changes when a node that did not move begins to (a
    /// transition or keyframes; `FrameState::sleep_pass` looks at the
    /// moving nodes again then).
    pub fn started(&self) -> u64 {
        self.started
    }

    /// Changes when the set of [`Animator::active`] changes.
    pub fn signature(&self) -> (u64, u64) {
        // (u64: usize has 32 bits on wasm32)
        (self.started, self.tracks.len() as u64 + ((self.playing.len() as u64) << 20) + ((self.var_tracks.len() as u64) << 40) + ((self.holds.len() as u64) << 60) + ((self.shapes.count() as u64) << 50))
    }

    /// The node's keyframe animations stop (its `animation` is none now,
    /// or it is hidden): those that ran and are watched are cancelled.
    pub fn stop_animations(&mut self, node: NodeId, now: f64) {
        // (most nodes never had one: no hashing then)
        if self.playing.is_empty() {
            return;
        }
        if let Some(mut p) = self.playing.remove(&node) {
            for (k, w) in p.watch.iter_mut().enumerate() {
                events::animation_cancel(node, &p.list[k], &p.clocks[k], w, now, self.listen, &mut self.events);
            }
            if self.driven.remove(&node) {
                self.driven_version += 1;
            }
        }
    }

    /// The node or a node above it is `display: none` now, as on the web:
    /// its keyframe animations and transitions are cancelled, and the
    /// animations start anew when it shows again (see [`Animator::shown`]).
    pub fn hide(&mut self, node: NodeId, now: f64) {
        if !self.playing.is_empty() && self.playing.contains_key(&node) {
            self.stop_animations(node, now);
            self.hidden_stopped.insert(node);
        }
        if !self.tracks.is_empty() && let Some(old) = self.tracks.remove(&node) {
            cancel_tracks(node, old, now, self.listen, &mut self.events);
        }
    }

    /// A node that [`Animator::hide`] stopped shows again: true when it
    /// must be styled again to start its animations.
    pub fn shown(&mut self, node: NodeId) -> bool {
        !self.hidden_stopped.is_empty() && self.hidden_stopped.remove(&node)
    }



    /// Forget a node with no transitions any more: the running ones are
    /// cancelled.
    pub fn clear(&mut self, node: NodeId, now: f64) {
        if !self.targets.is_empty()
            && let Some(old) = self.targets.remove(&node)
        {
            rf_core::style::TextStyle::unpin(old.text.handles());
        }
        if !self.tracks.is_empty() && let Some(old) = self.tracks.remove(&node) {
            cancel_tracks(node, old, now, self.listen, &mut self.events);
        }
        if !self.holds.is_empty() {
            self.holds.remove(&node);
        }
        if !self.finished.is_empty() {
            self.finished.remove(&node);
        }
    }

    /// End the transitions of a node now, and forget the values it had:
    /// its next style starts no transition. See [`crate::Ui::finish_transitions`].
    /// Returns true if a transition ran.
    pub fn finish(&mut self, node: NodeId, now: f64) -> bool {
        let ran = self.tracks.contains_key(&node) || self.var_tracks.contains_key(&node) || self.holds.contains_key(&node);
        let ran = self.shapes.finish(node) || ran;
        self.clear(node, now);
        self.clear_vars(node);
        self.finished.insert(node);
        ran
    }

    /// Forget the moving custom properties of a node (it has none now).
    pub fn clear_vars(&mut self, node: NodeId) {
        if !self.var_targets.is_empty() {
            self.var_targets.remove(&node);
            self.var_tracks.remove(&node);
        }
    }

    /// Forget all of a node that left the tree: its transitions, keyframe
    /// animations and sizes still to be measured. (Its slot may hold
    /// another node soon: nothing of it may reach that one.)
    pub fn forget(&mut self, node: NodeId) {
        // (as on the web, a node that is removed sends no events)
        if !self.watched_tracks.is_empty() {
            self.watched_tracks.remove(&node);
            if let Some(ts) = self.tracks.get_mut(&node) {
                ts.iter_mut().for_each(|t| t.watch.watched = false);
            }
        }
        if !self.watched_anims.is_empty() && self.watched_anims.remove(&node)
            && let Some(p) = self.playing.get_mut(&node)
        {
            p.watch.clear();
        }
        if !self.hidden_stopped.is_empty() {
            self.hidden_stopped.remove(&node);
        }
        self.clear(node, 0.0);
        self.clear_vars(node);
        self.stop_animations(node, 0.0);
        self.shapes.forget(node);
        if !self.pending.is_empty() {
            self.pending.retain(|&n| n != node);
        }
    }

    /// Drop state of nodes that no longer exist.
    pub fn prune(&mut self, alive: impl Fn(NodeId) -> bool) {
        self.targets.retain(|n, cs| {
            let keep = alive(*n);
            if !keep {
                rf_core::style::TextStyle::unpin(cs.text.handles());
            }
            keep
        });
        self.tracks.retain(|n, _| alive(*n));
        self.holds.retain(|n, _| alive(*n));
        self.playing.retain(|n, _| alive(*n));
        self.driven.retain(|n| alive(*n));
        self.var_targets.retain(|n, _| alive(*n));
        self.var_tracks.retain(|n, _| alive(*n));
        self.watched_anims.retain(|n| alive(*n));
        self.watched_tracks.retain(|n| alive(*n));
        self.hidden_stopped.retain(|n| alive(*n));
        self.shapes.prune(alive);
    }

    pub fn len(&self) -> usize {
        self.targets.len() + self.var_targets.len()
    }

    /// Every transition and keyframe animation there is now, for tools
    /// ([`crate::Ui::animations`]). `now` is the animation clock's time.
    pub fn list(&self, now: f64, keyframes: &HashMap<String, rf_markup::Keyframes>) -> Vec<AnimationInfo> {
        let mut out = Vec::new();
        let transition = |node: NodeId, name: &str, (from, to): (String, String), (start, delay, duration): (f64, f64, f64), easing: Easing| {
            let elapsed = now - start;
            let t = ((elapsed - delay) / duration).clamp(0.0, 1.0);
            AnimationInfo {
                node,
                kind: AnimationKind::Transition,
                name: name.to_string(),
                properties: vec![name.to_string()],
                from,
                to,
                start,
                delay,
                duration,
                easing,
                iterations: Some(1.0),
                direction: "normal",
                fill: "none",
                paused: false,
                elapsed,
                iteration: 0.0,
                progress: t as f32,
                finished: t >= 1.0,
                line: 0,
            }
        };
        for (&node, tracks) in &self.tracks {
            for t in tracks {
                out.push(transition(node, FIELDS[t.field].name, (t.from.text(), t.to.text()), (t.start, t.delay, t.duration), t.easing));
            }
        }
        for (&node, tracks) in &self.var_tracks {
            for t in tracks {
                out.push(transition(node, &t.name, (t.from.mix(&t.to, 0.0), t.from.mix(&t.to, 1.0)), (t.start, t.delay, t.duration), t.easing));
            }
        }
        for (&node, p) in &self.playing {
            // (an animation on a scroll or view timeline has no clock: left out)
            for (a, c) in p.list.iter().zip(&p.clocks).filter(|(a, _)| !a.driven()) {
                let elapsed = c.paused.unwrap_or(now) - c.start;
                let kf = keyframes.get(&a.name);
                let mut properties: Vec<String> = kf.map(|k| k.frames.iter().flat_map(|(_, ds)| ds).map(|d| d.name.clone()).collect()).unwrap_or_default();
                rf_util::sort::sort(&mut properties);
                properties.dedup();
                let played = (elapsed - a.delay).max(0.0) / a.duration;
                let (progress, finished) = match a.phase(elapsed) {
                    Phase::Waiting => (0.0, false),
                    Phase::Over => (1.0, true),
                    Phase::At { p, finished } => (p, finished),
                };
                let iteration = match a.count {
                    Some(c) if played >= c => (c.ceil() - 1.0).max(0.0),
                    _ => played.floor(),
                };
                let direction = match a.direction {
                    Direction::Normal => "normal",
                    Direction::Reverse => "reverse",
                    Direction::Alternate => "alternate",
                    Direction::AlternateReverse => "alternate-reverse",
                };
                let fill = match (a.backwards, a.forwards) {
                    (true, true) => "both",
                    (true, false) => "backwards",
                    (false, true) => "forwards",
                    (false, false) => "none",
                };
                let edge = |first: bool| {
                    let frame = kf.and_then(|k| if first { k.frames.first() } else { k.frames.last() });
                    frame.map(|(_, ds)| ds.iter().map(|d| format!("{}: {}", d.name, d.value)).collect::<Vec<_>>().join("; ")).unwrap_or_default()
                };
                out.push(AnimationInfo {
                    node,
                    kind: AnimationKind::Keyframes,
                    name: a.name.clone(),
                    properties,
                    from: edge(true),
                    to: edge(false),
                    start: c.start,
                    delay: a.delay,
                    duration: a.duration,
                    easing: a.easing,
                    iterations: a.count,
                    direction,
                    fill,
                    paused: a.paused,
                    elapsed,
                    iteration,
                    progress,
                    finished,
                    line: kf.map_or(0, |k| k.pos.line),
                });
            }
        }
        // (the same order every time: by node, then by start and name)
        rf_util::sort::sort_by(&mut out, |a, b| a.node.0.cmp(&b.node.0).then(a.start.total_cmp(&b.start)).then_with(|| a.name.cmp(&b.name)));
        out
    }

    /// Start the transitions and keyframe animations of `node` (or of all
    /// nodes) again from their beginning, at `now`.
    pub fn replay(&mut self, node: Option<NodeId>, now: f64) {
        let pick = |n: &NodeId| node.is_none_or(|x| x == *n);
        for (_, tracks) in self.tracks.iter_mut().filter(|(n, _)| pick(n)) {
            for t in tracks {
                t.start = now;
            }
        }
        for (_, tracks) in self.var_tracks.iter_mut().filter(|(n, _)| pick(n)) {
            for t in tracks {
                t.start = now;
            }
        }
        for (_, p) in self.playing.iter_mut().filter(|(n, _)| pick(n)) {
            for c in &mut p.clocks {
                *c = Clock { start: now, paused: c.paused.map(|_| now) };
            }
        }
    }
}

/// What a running animation is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationKind {
    /// A CSS transition (also of a typed custom property).
    Transition,
    /// A keyframe animation (`animation: name ...`).
    Keyframes,
}

/// A transition or keyframe animation of a node, as tools see it
/// ([`crate::Ui::animations`]). Times are seconds on the animation clock
/// ([`crate::Ui::animation_clock`]).
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationInfo {
    pub node: NodeId,
    pub kind: AnimationKind,
    /// A transition: the property. Keyframes: the name of the `@keyframes`.
    pub name: String,
    /// The properties it moves.
    pub properties: Vec<String>,
    /// A transition: the values it moves from and to. Keyframes: the
    /// declarations of the first and of the last keyframe.
    pub from: String,
    pub to: String,
    /// When it started (the delay starts here).
    pub start: f64,
    pub delay: f64,
    /// The time of one iteration.
    pub duration: f64,
    pub easing: Easing,
    /// How many iterations; `None`: infinite.
    pub iterations: Option<f64>,
    /// `normal`, `reverse`, `alternate` or `alternate-reverse`.
    pub direction: &'static str,
    /// `none`, `forwards`, `backwards` or `both`.
    pub fill: &'static str,
    /// `animation-play-state: paused`.
    pub paused: bool,
    /// The time it has played, from its start (the delay is in it).
    pub elapsed: f64,
    /// The iteration it is in (0 is the first).
    pub iteration: f64,
    /// Where it is in its iteration, 0 to 1 (before the easing).
    pub progress: f32,
    /// It is over (it may keep its end value).
    pub finished: bool,
    /// The line of the `@keyframes` rule (0: not known, or a transition).
    pub line: u32,
}

/// The animation clock while a tool changed it: slowed down, paused or
/// moved. Without a tool there is none, and animations use the UI clock.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TimeScale {
    /// The UI clock's time when the rate or the pause last changed...
    real: f64,
    /// ...and the animation time it was then.
    at: f64,
    rate: f64,
    paused: bool,
}

impl TimeScale {
    pub(crate) fn time(&self, real: f64) -> f64 {
        if self.paused { self.at } else { self.at + (real - self.real) * self.rate }
    }

    pub(crate) fn paused(&self) -> bool {
        self.paused
    }
}

/// The animation clock as tools see it ([`crate::Ui::animation_clock`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimationClock {
    /// The time transitions and animations see, in seconds.
    pub time: f64,
    /// How fast it goes: 1 is real time, 0.25 four times slower.
    pub rate: f64,
    pub paused: bool,
}

/// The animation clock, for tools (the inspector's Animations tab). Apps
/// need none of this: without a tool, animations run on the UI clock.
impl crate::Ui {
    /// The time transitions and keyframe animations see: the UI clock
    /// ([`crate::Ui::now`]), unless a tool slowed it down, paused or moved it.
    pub fn animation_time(&self) -> f64 {
        let now = self.now();
        self.anim_clock.map_or(now, |c| c.time(now))
    }

    pub fn animation_clock(&self) -> AnimationClock {
        let c = self.anim_clock;
        AnimationClock { time: self.animation_time(), rate: c.map_or(1.0, |c| c.rate), paused: c.is_some_and(|c| c.paused) }
    }

    /// Change the animation clock: the rate (1 is real time, 0.1 ten times
    /// slower, from 0.01 to 16) and whether it stands still. What shows
    /// changes in the next frame.
    pub fn set_animation_clock(&mut self, rate: f64, paused: bool) {
        let (now, time) = (self.now(), self.animation_time());
        let rate = if rate.is_finite() { rate.clamp(0.01, 16.0) } else { 1.0 };
        self.anim_clock = Some(TimeScale { real: now, at: time, rate, paused });
        self.frame.animations_moved();
    }

    /// Move the animation clock to `time` (seconds, as
    /// [`AnimationInfo::start`]): every animation shows where it is then.
    /// For scrubbing; a running clock goes on from there.
    pub fn seek_animations(&mut self, time: f64) {
        let c = self.animation_clock();
        let now = self.now();
        self.anim_clock = Some(TimeScale { real: now, at: time, rate: c.rate, paused: c.paused });
        self.frame.animations_moved();
    }

    /// Start the transitions and animations of `node` (all with `None`)
    /// again from their beginning.
    pub fn replay_animations(&mut self, node: Option<NodeId>) {
        let time = self.animation_time();
        self.frame.animator.replay(node, time);
        self.frame.animations_moved();
    }

    /// End the transitions of `node` now (like `finish()` of Web
    /// Animations), and let the changes made before its next styling start
    /// none: the node shows its new values at once. A layout glide of the
    /// node ends too. Later changes use the transitions again. Keyframe
    /// animations are not touched.
    ///
    /// For values that code sets from a layout, where the first value is
    /// a place and not a move: an indicator that goes over the chosen tab
    /// when the tabs show for the first time.
    ///
    /// ```
    /// # let mut ui = renderfi::Ui::new();
    /// # let node = ui.add(None, "box", "transition: left 200ms").unwrap();
    /// ui.finish_transitions(node);
    /// ui.set(node, "left", 120.0).unwrap(); // no slide to 120
    /// ```
    pub fn finish_transitions(&mut self, node: NodeId) {
        let ran = self.frame.animator.finish(node, self.animation_time());
        self.frame.finish_glide(node);
        if ran {
            // (with no other change the node still has to show its end values)
            self.frame.invalidate_style_of(&[node]);
        }
    }

    /// The transitions and keyframe animations there are now, finished
    /// ones that keep their end value too.
    pub fn animations(&self) -> Vec<AnimationInfo> {
        self.frame.animator.list(self.animation_time(), &self.keyframes)
    }
}

/// Set every property the keyframes mention to its value at progress `p`.
/// A property missing from the first or last frame uses the value under
/// the animation there: the node's own, or what the animations before
/// this one in the list made of it. `composition` joins each keyframe
/// value with that value (`animation-composition`).
#[allow(clippy::too_many_arguments)]
fn apply_keyframes(cs: &mut ComputedStyle, kf: &rf_markup::Keyframes, p: f32, easing: Easing, composition: Composition, env: KeyframeEnv, running: &mut Running) {
    // The fields the keyframes mention, in the order of `FIELDS`: the
    // transform is set before its origin, however the frames list them.
    let mut fields: Vec<usize> = kf.frames.iter().flat_map(|(_, decls)| decls).filter_map(|d| FIELDS.iter().position(|x| x.name == d.name)).collect();
    rf_util::sort::sort(&mut fields);
    fields.dedup();
    for f in fields {
        let name = FIELDS[f].name;
        let own = (FIELDS[f].get)(cs);
        let vars = env.vars;
        let env = if name == "font-size" { env.font_size } else { env.node };
        // (a value with `var()` is read with the node's variables; one that
        // names a missing variable without a fallback is left out)
        let read = |text: &str| match rf_markup::substitute_vars(text, vars) {
            Some(t) => parse_val(&own, &t, env),
            None => None,
        };
        // (offset, value) of this property in every frame that sets it
        let mut points: Vec<(f32, Val)> = kf.frames.iter().filter_map(|(o, ds)| ds.iter().rev().find(|x| x.name == name).and_then(|x| read(&x.value)).map(|v| (*o, composite(&own, v, composition)))).collect();
        if points.first().is_none_or(|x| x.0 > 0.0) {
            points.insert(0, (0.0, own.clone()));
        }
        if points.last().is_none_or(|x| x.0 < 1.0) {
            points.push((1.0, own));
        }
        let (i, t) = segment(&points, p);
        if is_transform(f) {
            // (only a `transform` list is known; its origin, the single
            // properties and a motion path may move it anywhere)
            let moves = if name == "transform" { Moves::of(points.iter().map(|p| &p.1), easing) } else { Moves::Anywhere };
            running.moves = running.moves.and(moves);
        }
        let value = lerp(&points[i - 1].1, &points[i].1, easing.apply(t));
        let unknown = value.is_unknown();
        (FIELDS[f].set)(cs, value);
        cs.layout.reorient();
        running.fields |= 1 << f;
        running.layout |= is_layout(f);
        running.transform |= is_transform(f);
        running.origin |= is_origin(f) && !unknown;
    }
}

/// A border color that is `currentColor` by default (see
/// `PaintStyle::border_current`) has the text color as it is now, also
/// while the text color moves. Not while the border color moves itself
/// (`moving`: the fields that move).
fn follow_current(cs: &mut ComputedStyle, mut moving: impl Iterator<Item = usize>) {
    if cs.paint.border_current && !moving.any(|f| FIELDS[f].name == "border-color") {
        cs.paint.border_color = cs.text.color;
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

// ---- layout glides ------------------------------------------------------------

/// How a node glides to a new place: the `layout` entry of its
/// `transition` list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlideSpec {
    duration: f64,
    delay: f64,
    easing: Easing,
}

/// The `layout` entry of a transition list (the last one wins), if any.
pub(crate) fn layout_glide(specs: &[Transition]) -> Option<GlideSpec> {
    specs.iter().rev().find(|s| s.target == Target::Layout).map(|s| GlideSpec { duration: s.duration, delay: s.delay, easing: s.easing })
}

/// Layout glides: `transition: layout 250ms ease`.
///
/// When the layout puts a node that asks for it at another place in its
/// parent, the node is drawn at its old place first and glides to the new
/// one. This is paint only, like a `translate` transform: the layout is
/// done once, at the new place; each frame only moves the drawing of the
/// node and its subtree by an offset that goes to zero. Hit tests use the
/// new place.
///
/// - The place is measured in the parent. When the parent moves, its
///   children go with it (and glide with it when the parent glides); a
///   child glides by itself only when its place in the parent changes.
///   A parent that grew or shrank at its top or left and kept its bottom
///   or right edge (a stack held at the bottom) measures from that edge
///   (`FrameState::glide_shift`).
/// - A box with no size before or after (0 wide or 0 high, or hidden)
///   does not glide: there is nothing to see at the old place.
/// - A move during a glide starts a new glide from where the node is
///   drawn now, with no second delay.
/// - A node that leaves the flow (it becomes `position: absolute` or
///   `fixed`) stays drawn where it was, while the others glide into its
///   space: an item that a filter takes away fades out in place. It stays
///   there until it comes back into the flow. Then it glides from there to
///   its new place if it left less than its glide time ago (a quick change
///   back), else it appears at its new place.
/// - With reduced motion (`Ui::set_reduced_motion`) nodes jump (a node
///   that leaves the flow still stays where it was: that is no motion).
///
/// Only nodes with a `layout` transition are in the maps: for all other
/// nodes this costs one check of an empty map.
#[derive(Default)]
pub(crate) struct Glides {
    /// The nodes that ask for glides: how they glide, and their last box
    /// in the parent (x, y, width, height; None: no place yet).
    nodes: FastMap<NodeId, (GlideSpec, Option<[f32; 4]>)>,
    /// The glides that run now.
    runs: FastMap<NodeId, Glide>,
    /// The nodes out of the flow that stay where they were drawn.
    pins: FastMap<NodeId, Pin>,
}

/// A node that left the flow: where it stays, and since when.
struct Pin {
    /// Its place in the parent, as drawn when it left.
    at: (f32, f32),
    since: f64,
    /// How far it is drawn from its place in the layout now.
    offset: (f32, f32),
}

/// One running glide.
struct Glide {
    /// The offset from the new place at the start.
    from: (f32, f32),
    start: f64,
    spec: GlideSpec,
    /// The offset the node is drawn at now.
    now: (f32, f32),
}

impl Glide {
    /// The offset at `now`, and whether the glide is over.
    fn at(&self, now: f64) -> ((f32, f32), bool) {
        let t = ((now - self.start - self.spec.delay) / self.spec.duration).clamp(0.0, 1.0) as f32;
        if t >= 1.0 {
            return ((0.0, 0.0), true);
        }
        let k = 1.0 - self.spec.easing.apply(t);
        ((self.from.0 * k, self.from.1 * k), false)
    }
}

impl Glides {
    /// No node asks for glides.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The transition list of `node` gives this (None: no `layout` entry).
    /// `placed` gives the box the node has in its parent now, for a node
    /// that asks for glides from now on: its next move starts from there
    /// (the layout does not place it again only because it asks).
    /// True when a running glide stopped: the node jumps to its place.
    pub fn set(&mut self, node: NodeId, spec: Option<GlideSpec>, placed: impl FnOnce() -> Option<[f32; 4]>) -> bool {
        match spec {
            Some(spec) => {
                self.nodes.entry(node).and_modify(|n| n.0 = spec).or_insert_with(|| (spec, placed()));
                false
            }
            None if !self.nodes.is_empty() => {
                let pinned = self.pins.remove(&node).is_some();
                (self.nodes.remove(&node).is_some() && self.runs.remove(&node).is_some()) || pinned
            }
            None => false,
        }
    }

    /// The layout gave `node` the box `local` in its parent (x, y, width,
    /// height); `shift`: how far its place moved only because the parent
    /// grew at its top or left (the old place is moved by that much
    /// first); `flow`: it is in the flow (not `position: absolute` or
    /// `fixed`). True when the node's drawing changed: a glide started or
    /// stopped, or it stays where it was while its layout box moved.
    pub fn moved(&mut self, node: NodeId, local: [f32; 4], shift: (f32, f32), flow: bool, now: f64, reduced: bool) -> bool {
        let Some((spec, last)) = self.nodes.get_mut(&node) else { return false };
        let Some(last) = last.replace(local) else { return false };
        let last = [last[0] + shift.0, last[1] + shift.1, last[2], last[3]];
        if !flow {
            // out of the flow: it stays where it is drawn now
            let pin = match self.pins.get_mut(&node) {
                Some(pin) => pin,
                None => {
                    let shown = self.runs.remove(&node).map_or((0.0, 0.0), |g| g.at(now).0);
                    self.pins.entry(node).or_insert(Pin { at: (last[0] + shown.0, last[1] + shown.1), since: now, offset: (0.0, 0.0) })
                }
            };
            let offset = (pin.at.0 - local[0], pin.at.1 - local[1]);
            let changed = offset != pin.offset;
            pin.offset = offset;
            return changed;
        }
        if let Some(pin) = self.pins.remove(&node) {
            // back in the flow: from where it stayed, when it left a moment
            // ago; else it appears at its place
            self.runs.remove(&node);
            if reduced || now - pin.since > spec.delay + spec.duration {
                return pin.offset != (0.0, 0.0);
            }
            let from = (pin.at.0 - local[0], pin.at.1 - local[1]);
            if from != (0.0, 0.0) {
                self.runs.insert(node, Glide { from, start: now - spec.delay, spec: *spec, now: from });
            }
            return true;
        }
        if (last[0], last[1]) == (local[0], local[1]) {
            return false;
        }
        let empty = |b: [f32; 4]| b[2] <= 0.0 || b[3] <= 0.0;
        if reduced || empty(last) || empty(local) {
            return self.runs.remove(&node).is_some();
        }
        // from where it is drawn now: a running glide goes on from there
        let running = self.runs.get(&node).map(|g| g.at(now).0);
        let shown = running.unwrap_or((0.0, 0.0));
        let from = (last[0] + shown.0 - local[0], last[1] + shown.1 - local[1]);
        let start = if running.is_some() { now - spec.delay } else { now };
        self.runs.insert(node, Glide { from, start, spec: *spec, now: from });
        true
    }

    /// Move the running glides on to `now`. `touch` gets each node whose
    /// drawing changed, and each node whose glide ends (it is drawn the
    /// same, but it glides no more: what is known of where it draws holds
    /// no more). True while a glide runs.
    pub fn step(&mut self, now: f64, mut touch: impl FnMut(NodeId)) -> bool {
        if self.runs.is_empty() {
            return false;
        }
        self.runs.retain(|n, g| {
            let (off, done) = g.at(now);
            if off != g.now || done {
                g.now = off;
                touch(*n);
            }
            !done
        });
        !self.runs.is_empty()
    }

    /// The nodes that glide now.
    pub fn moving(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.runs.keys().copied()
    }

    /// How far `node` is drawn from its place in the layout (None: it
    /// does not glide now and stays nowhere else).
    #[inline]
    pub fn offset(&self, node: NodeId) -> Option<(f32, f32)> {
        if self.runs.is_empty() && self.pins.is_empty() {
            return None;
        }
        self.runs.get(&node).map(|g| g.now).or_else(|| self.pins.get(&node).map(|p| p.offset).filter(|o| *o != (0.0, 0.0)))
    }

    /// `node` has no place any more: when it gets one again it does not
    /// glide there.
    pub fn unplaced(&mut self, node: NodeId) {
        if let Some(n) = self.nodes.get_mut(&node) {
            n.1 = None;
            self.runs.remove(&node);
            self.pins.remove(&node);
        }
    }

    /// Forget every node that `stays` does not name (they left the tree).
    pub fn keep(&mut self, mut stays: impl FnMut(NodeId) -> bool) {
        self.nodes.retain(|n, _| stays(*n));
        let nodes = &self.nodes;
        self.runs.retain(|n, _| nodes.contains_key(n));
        self.pins.retain(|n, _| nodes.contains_key(n));
    }

    /// The nodes drawn away from their place now: those that glide and
    /// those pinned where they were.
    pub fn away(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.runs.keys().chain(self.pins.keys()).copied()
    }

    /// Forget `node` (it left the tree).
    pub fn forget(&mut self, node: NodeId) {
        if !self.nodes.is_empty() {
            self.nodes.remove(&node);
            self.runs.remove(&node);
            self.pins.remove(&node);
        }
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.runs.clear();
        self.pins.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Running::fields` has one bit per field.
    #[test]
    fn the_fields_fit_in_a_mask() {
        assert!(FIELDS.len() <= 128);
    }

    #[test]
    fn linear_easing_goes_through_its_points() {
        let e = Easing::parse("linear(0, 0.25 25%, 1 50%, 0.8 62%, 1)").unwrap();
        assert_eq!((e.apply(0.0), e.apply(0.25), e.apply(0.5), e.apply(1.0)), (0.0, 0.25, 1.0, 1.0));
        assert!((e.apply(0.56) - 0.9).abs() < 0.01, "between 1 at 50% and 0.8 at 62%");
        // inputs left out are spread evenly; two places hold a value
        let e = Easing::parse("linear(0, 0.5, 1)").unwrap();
        assert_eq!(e.apply(0.25), 0.25);
        let e = Easing::parse("linear(0, 0.5 20% 80%, 1)").unwrap();
        assert_eq!(e.apply(0.5), 0.5);
        assert!((e.apply(0.9) - 0.75).abs() < 1e-5);
        // the same points are one easing
        assert_eq!(Easing::parse("linear(0, 0.5, 1)"), Easing::parse("linear(0,0.5,1)"));
        assert!(Easing::parse("linear(0)").is_none() && Easing::parse("linear(0, x)").is_none());
        let t = parse("opacity 1s linear(0, 1.2 70%, 1)", &mut Vec::new());
        assert_eq!(t.len(), 1);
    }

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
