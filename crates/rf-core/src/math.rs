//! CSS math: units, `calc()`, `min()`, `max()`, `clamp()`, the other math
//! functions of CSS Values 4 (`round()`, `mod()`, `rem()`, `abs()`,
//! `sign()`, `sin()` ... `atan2()`, `pow()`, `sqrt()`, `hypot()`, `log()`,
//! `exp()`), their constants (`pi`, `e`, `infinity`, `NaN`) and `env()`.
//!
//! A length is parsed once into the simplest form that holds it:
//! - one unit (`12px`, `50%`, `2em`, `10vw`): a [`Length`] with that unit;
//! - percent plus px (`calc(100% - 24px)`): [`LengthUnit::Calc`];
//! - px only (`round(10.4px, 1px)`, `hypot(3px, 4px)`): the px now;
//! - anything else (`calc(1em + 2px)`, `min(100%, 600px)`): an expression
//!   kept in a table shared by the whole program; the [`Length`] holds its
//!   number ([`LengthUnit::Expr`]). The table has one entry per different
//!   source text.
//!
//! Units that depend on the font or the window become px when a style is
//! computed ([`Length::resolve`]), so layout only sees px and percent.
//!
//! The types are checked as CSS Values 4 says: a sum adds one type, a
//! product has a number on one side, a quotient of two lengths is a
//! number, `sin()` takes an angle or a number, `asin()` gives an angle.
//! A whole value that is infinite is clamped ([`rf_layout::MATH_MAX`]),
//! and NaN is 0.

use crate::anchoring::{AnchorExpr, AnchorFn, AnchorSize, AnchorWhat};
use crate::value::{Length, LengthUnit};
use rf_layout::{DimExpr, Dimension, MathFn, RoundMode};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// The values of `env()` that the platform reports: the safe area of a
/// screen with a notch or round corners, the title bar area of a window
/// whose content goes under the title bar, the part of the window that
/// the keyboard on the screen covers, and the tilt of the device.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CssEnv {
    /// `safe-area-inset-top`, `-right`, `-bottom` and `-left` in px.
    /// All 0 on a desktop window.
    pub safe_area: [f32; 4],
    /// `titlebar-area-x`, `-y`, `-width` and `-height` in px. `None` when
    /// the window shows no title bar over its content: then `env()` gives
    /// its fallback (or 0).
    pub titlebar_area: Option<[f32; 4]>,
    /// The part of the window that the keyboard on the screen covers: x,
    /// y, width and height in px (the web's
    /// `navigator.virtualKeyboard.boundingRect`). `None` while no such
    /// keyboard is shown: then `keyboard-inset-*` are all 0.
    pub keyboard: Option<[f32; 4]>,
    /// How the keyboard moved to `keyboard`: the time and the curve of its
    /// slide, as the platform tells it. All 0: it jumped. The UI moves
    /// `env(keyboard-inset-*)` and the scroll that shows the focused field
    /// above the keyboard with the same time and curve.
    pub keyboard_slide: KeyboardSlide,
    /// The tilt of the device in degrees: its turn around the screen's x
    /// axis and around its y axis since the pose it had when the sensor
    /// started (see `env(device-tilt-x)` in the CSS guide). The host gives
    /// each reading of the sensor; the UI smooths it, caps its rate and
    /// clamps it to -90..90 before styles read it. `None`: the device has
    /// no such sensor (a desktop), or the sensor is off: then
    /// `env(device-tilt-*)` gives its fallback, or 0.
    pub device_tilt: Option<[f32; 2]>,
}

/// The slide of the keyboard on the screen when it shows, hides or changes
/// its height (see [`CssEnv::keyboard_slide`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KeyboardSlide {
    /// How long the slide takes, in seconds. 0: no slide.
    pub seconds: f32,
    /// The curve, as `cubic-bezier(x1, y1, x2, y2)`. All 0: `ease-out`.
    pub curve: [f32; 4],
}

impl KeyboardSlide {
    /// The slide of the keyboard of iOS: its own curve (UIKit's curve 7, a
    /// spring) as near as a cubic Bézier gets.
    pub const IOS_CURVE: [f32; 4] = [0.38, 0.7, 0.125, 1.0];
    /// The slide of the keyboard of Android (the system's
    /// `FAST_OUT_SLOW_IN`-like curve of the IME insets).
    pub const ANDROID_CURVE: [f32; 4] = [0.2, 0.0, 0.0, 1.0];
    /// `ease-out`: the curve when the platform gives none (the web).
    pub const EASE_OUT: [f32; 4] = [0.0, 0.0, 0.58, 1.0];
}

/// The names `env()` knows, in the order of [`CssEnv`].
const ENV_NAMES: [&str; 14] = [
    "safe-area-inset-top",
    "safe-area-inset-right",
    "safe-area-inset-bottom",
    "safe-area-inset-left",
    "titlebar-area-x",
    "titlebar-area-y",
    "titlebar-area-width",
    "titlebar-area-height",
    "keyboard-inset-top",
    "keyboard-inset-right",
    "keyboard-inset-bottom",
    "keyboard-inset-left",
    "keyboard-inset-width",
    "keyboard-inset-height",
];

impl CssEnv {
    /// The value of name number `i` of [`ENV_NAMES`], if there is one now.
    fn get(&self, i: u8) -> Option<f32> {
        let i = i as usize;
        match i {
            0..4 => Some(self.safe_area[i]),
            4..8 => self.titlebar_area.map(|t| t[i - 4]),
            // the edges of the keyboard's box, as a DOMRect gives them
            // (VirtualKeyboard API); 0 while there is none
            _ => {
                let [x, y, w, h] = self.keyboard.unwrap_or_default();
                Some([y, x + w, y + h, x, w, h][i - 8])
            }
        }
    }
}

/// The sizes of the units that come from the font, in em: `ch` (the
/// advance of "0"), `ex` (the x-height), `cap` (the height of the
/// capitals) and `ic` (the advance of the ideograph "水").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontUnits {
    pub ch: f32,
    pub ex: f32,
    pub cap: f32,
    pub ic: f32,
}

impl FontUnits {
    /// What CSS says to use when the font does not say: `ch` and `ex` half
    /// an em, `cap` 0.7 em, `ic` one em.
    pub const GUESS: FontUnits = FontUnits { ch: 0.5, ex: 0.5, cap: 0.7, ic: 1.0 };
}

impl Default for FontUnits {
    fn default() -> Self {
        Self::GUESS
    }
}

/// What relative units are measured against when a style is computed.
#[derive(Clone, Debug)]
pub struct LenEnv {
    /// The font size `em` means (the node's own; its parent's for `font-size`).
    pub em: f32,
    /// The root node's font size (`rem`).
    pub rem: f32,
    /// The window's size in px (`vw`, `vh`, `vmin`, `vmax`).
    pub viewport: (f32, f32),
    /// The content box of the nearest container in px (`cqw` and the
    /// other container units); the window's size when there is none.
    pub container: (f32, f32),
    /// Which kinds of units were used ([`LenEnv::VIEWPORT`], [`LenEnv::REM`]):
    /// the caller then knows what a new window size or root font changes.
    /// [`LenEnv::SCHEME`]: a color read the color scheme (`light-dark()`).
    pub used: Cell<u8>,
    /// The dark side of `light-dark()`. Given to a style: the app's color
    /// scheme is dark; a node's `color-scheme` may choose the other side.
    pub dark: bool,
    /// The node's line height in px (`lh`; its parent's for `line-height`).
    pub lh: f32,
    /// The root node's line height in px (`rlh`).
    pub rlh: f32,
    /// What `env()` reads.
    pub css_env: CssEnv,
    /// The sizes of `ch`, `ex`, `cap` and `ic` in the node's font
    /// ([`FontUnits::GUESS`] until the caller measured the font).
    pub font: FontUnits,
    /// Device pixels per px (2.0 on a HiDPI screen). The widths of
    /// borders, outlines and column rules are whole device pixels.
    pub scale: f32,
}

impl LenEnv {
    pub const VIEWPORT: u8 = 1;
    pub const REM: u8 = 2;
    pub const CONTAINER: u8 = 4;
    pub const SCHEME: u8 = 8;
    /// A unit of the font was used (`ch`, `ex`, `cap`, `ic`): the caller
    /// measures the node's font and computes the style again with it.
    pub const FONT: u8 = 0x10;
    /// A border, an outline or a column rule has a width: it was snapped
    /// to device pixels, so a new [`LenEnv::scale`] changes it.
    pub const LINES: u8 = 0x20;
    /// `env()` was used.
    pub const ENV: u8 = 0x40;
    /// `rlh` was used.
    pub const RLH: u8 = 0x80;

    /// The line height of a font size when nothing else is known (the
    /// default `line-height` of the root).
    const LINE: f32 = 1.25;

    pub fn new(em: f32, rem: f32, viewport: (f32, f32)) -> LenEnv {
        LenEnv { em, rem, viewport, container: viewport, used: Cell::new(0), dark: false, lh: em * Self::LINE, rlh: rem * Self::LINE, css_env: CssEnv::default(), font: FontUnits::GUESS, scale: 1.0 }
    }

    fn note(&self, bit: u8) {
        self.used.set(self.used.get() | bit);
    }

    /// One `unit` in px. `ch`, `ex`, `cap` and `ic` come from
    /// [`LenEnv::font`].
    /// Percent and auto have no px size.
    fn px_per(&self, unit: LengthUnit) -> f32 {
        let (w, h) = self.viewport;
        match unit {
            LengthUnit::Px => 1.0,
            LengthUnit::Em => self.em,
            LengthUnit::Ch | LengthUnit::Ex | LengthUnit::Cap | LengthUnit::Ic => {
                self.note(Self::FONT);
                self.em
                    * match unit {
                        LengthUnit::Ch => self.font.ch,
                        LengthUnit::Ex => self.font.ex,
                        LengthUnit::Cap => self.font.cap,
                        _ => self.font.ic,
                    }
            }
            LengthUnit::Lh => self.lh,
            LengthUnit::Rlh => {
                self.note(Self::RLH);
                self.rlh
            }
            LengthUnit::Rem => {
                self.note(Self::REM);
                self.rem
            }
            LengthUnit::Vw | LengthUnit::Vh | LengthUnit::Vmin | LengthUnit::Vmax => {
                self.note(Self::VIEWPORT);
                match unit {
                    LengthUnit::Vw => w / 100.0,
                    LengthUnit::Vh => h / 100.0,
                    LengthUnit::Vmin => w.min(h) / 100.0,
                    _ => w.max(h) / 100.0,
                }
            }
            LengthUnit::Cqw | LengthUnit::Cqh | LengthUnit::Cqi | LengthUnit::Cqb | LengthUnit::Cqmin | LengthUnit::Cqmax => {
                self.note(Self::CONTAINER);
                // (a size not known yet, or an inline-size container's height: the window's)
                let (cw, ch) = (if self.container.0.is_finite() { self.container.0 } else { w }, if self.container.1.is_finite() { self.container.1 } else { h });
                match unit {
                    LengthUnit::Cqw | LengthUnit::Cqi => cw / 100.0,
                    LengthUnit::Cqh | LengthUnit::Cqb => ch / 100.0,
                    LengthUnit::Cqmin => cw.min(ch) / 100.0,
                    _ => cw.max(ch) / 100.0,
                }
            }
            LengthUnit::Percent | LengthUnit::Auto | LengthUnit::Calc | LengthUnit::Expr | LengthUnit::MinContent | LengthUnit::MaxContent | LengthUnit::FitContent => 0.0,
        }
    }
}

impl Default for LenEnv {
    /// 13 px fonts (the root default) and no window.
    fn default() -> Self {
        LenEnv::new(13.0, 13.0, (0.0, 0.0))
    }
}

impl Length {
    /// True for px, percent, `calc()` of those, auto and the content sizes:
    /// what layout takes as is.
    pub fn is_absolute(&self) -> bool {
        matches!(self.unit, LengthUnit::Px | LengthUnit::Percent | LengthUnit::Calc | LengthUnit::Auto | LengthUnit::MinContent | LengthUnit::MaxContent | LengthUnit::FitContent)
    }

    /// A number with a unit, or math: not `auto` and not a content size.
    pub fn is_number(&self) -> bool {
        !matches!(self.unit, LengthUnit::Auto | LengthUnit::MinContent | LengthUnit::MaxContent | LengthUnit::FitContent)
    }

    /// The length for layout: relative units become px.
    pub fn resolve(&self, env: &LenEnv) -> Dimension {
        match self.unit {
            LengthUnit::Px => Dimension::Px(self.value),
            LengthUnit::Percent => Dimension::Percent(self.value),
            LengthUnit::Calc => Dimension::Calc(self.value, self.offset),
            LengthUnit::Auto => Dimension::Auto,
            LengthUnit::MinContent => Dimension::MinContent,
            LengthUnit::MaxContent => Dimension::MaxContent,
            LengthUnit::FitContent => Dimension::FitContent,
            LengthUnit::Expr => match expr(self.value as u32) {
                // (placed after the layout: see `crate::anchoring`)
                Some(e) if e.anchors => Dimension::Auto,
                Some(e) => e.math.lower(env).dimension(),
                None => Dimension::Auto,
            },
            unit => Dimension::Px(self.value * env.px_per(unit)),
        }
    }

    /// The length in px, when it has no percentage (and is not auto).
    pub fn resolve_px(&self, env: &LenEnv) -> Option<f32> {
        match self.resolve(env) {
            Dimension::Px(v) => Some(v),
            _ => None,
        }
    }
}

/// A parsed math expression. Angles are in degrees.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Math {
    Num(f32),
    Len(f32, LengthUnit),
    Add(Box<Math>, Box<Math>),
    Sub(Box<Math>, Box<Math>),
    Mul(Box<Math>, Box<Math>),
    Div(Box<Math>, Box<Math>),
    Min(Vec<Math>),
    Max(Vec<Math>),
    Clamp(Box<[Math; 3]>),
    /// `round()`, `mod()`, `sin()` and the other functions.
    Fn(MathFn, Vec<Math>),
    /// `env(name, fallback)`: the name's number in [`ENV_NAMES`].
    Env(u8, Option<Box<Math>>),
    /// `anchor()` or `anchor-size()`: known only when the node is placed
    /// (see `crate::anchoring`).
    Anchor(Box<MathAnchor>),
}

/// One `anchor()` or `anchor-size()` in math.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MathAnchor {
    name: u32,
    what: AnchorWhat,
    fallback: Option<Math>,
}

/// The units a sum can hold, in the order of [`Math::coeffs`].
const UNITS: [LengthUnit; 20] = [
    LengthUnit::Px,
    LengthUnit::Percent,
    LengthUnit::Em,
    LengthUnit::Rem,
    LengthUnit::Vw,
    LengthUnit::Vh,
    LengthUnit::Vmin,
    LengthUnit::Vmax,
    LengthUnit::Ch,
    LengthUnit::Ex,
    LengthUnit::Cqw,
    LengthUnit::Cqh,
    LengthUnit::Cqi,
    LengthUnit::Cqb,
    LengthUnit::Cqmin,
    LengthUnit::Cqmax,
    LengthUnit::Lh,
    LengthUnit::Rlh,
    LengthUnit::Cap,
    LengthUnit::Ic,
];

/// The factor of each unit of a sum (one per entry of [`UNITS`]).
type Coeffs = [f32; UNITS.len()];

impl Math {
    /// The value with each length measured by `len` (`None`: the value
    /// is not known now). `env()` is not known.
    fn eval(&self, len: &dyn Fn(f32, LengthUnit) -> Option<f32>) -> Option<f32> {
        let all = |list: &[Math]| list.iter().map(|m| m.eval(len)).collect::<Option<Vec<f32>>>();
        let pick = |list: &[Math], f: fn(f32, f32) -> f32| all(list)?.into_iter().reduce(f);
        Some(match self {
            Math::Num(n) => *n,
            Math::Len(v, unit) => len(*v, *unit)?,
            Math::Add(a, b) => a.eval(len)? + b.eval(len)?,
            Math::Sub(a, b) => a.eval(len)? - b.eval(len)?,
            Math::Mul(a, b) => a.eval(len)? * b.eval(len)?,
            Math::Div(a, b) => a.eval(len)? / b.eval(len)?,
            Math::Min(l) => pick(l, f32::min)?,
            Math::Max(l) => pick(l, f32::max)?,
            Math::Clamp(c) => c[1].eval(len)?.min(c[2].eval(len)?).max(c[0].eval(len)?),
            Math::Fn(f, args) => f.apply(&all(args)?),
            Math::Env(..) | Math::Anchor(..) => return None,
        })
    }

    /// The value of an expression made of numbers (and angles) only.
    fn number(&self) -> Option<f32> {
        self.eval(&|_, _| None)
    }

    /// The value of an expression whose lengths are all px.
    fn px(&self) -> Option<f32> {
        self.eval(&|v, unit| (unit == LengthUnit::Px).then_some(v))
    }

    /// The expression as a sum of units (one factor per entry of [`UNITS`]);
    /// `None` when it has a function of lengths (`min()`, `round()` ...).
    fn coeffs(&self) -> Option<Coeffs> {
        let zip = |a: Coeffs, b: Coeffs, f: fn(f32, f32) -> f32| std::array::from_fn(|i| f(a[i], b[i]));
        Some(match self {
            Math::Len(v, unit) => std::array::from_fn(|i| if UNITS[i] == *unit { *v } else { 0.0 }),
            Math::Add(a, b) => zip(a.coeffs()?, b.coeffs()?, |x, y| x + y),
            Math::Sub(a, b) => zip(a.coeffs()?, b.coeffs()?, |x, y| x - y),
            Math::Mul(a, b) => {
                let (k, e) = match a.number() {
                    Some(k) => (k, b),
                    None => (b.number()?, a),
                };
                e.coeffs()?.map(|x| x * k)
            }
            Math::Div(a, b) => {
                let k = b.number()?;
                a.coeffs()?.map(|x| x / k)
            }
            _ => return None,
        })
    }

    /// Does it hold `anchor()` or `anchor-size()`?
    fn has_anchor(&self) -> bool {
        match self {
            Math::Anchor(_) => true,
            Math::Num(_) | Math::Len(..) | Math::Env(..) => false,
            Math::Add(a, b) | Math::Sub(a, b) | Math::Mul(a, b) | Math::Div(a, b) => a.has_anchor() || b.has_anchor(),
            Math::Min(l) | Math::Max(l) | Math::Fn(_, l) => l.iter().any(Math::has_anchor),
            Math::Clamp(c) => c.iter().any(Math::has_anchor),
        }
    }

    /// The expression with its anchor functions, for the placing of an
    /// anchored node (the parts without them as in [`Math::lower`]).
    fn lower_anchor(&self, env: &LenEnv) -> AnchorExpr {
        if !self.has_anchor() {
            return AnchorExpr::Dim(self.lower(env));
        }
        let list = |l: &[Math]| l.iter().map(|m| m.lower_anchor(env)).collect();
        match self {
            Math::Anchor(a) => AnchorExpr::Anchor(Box::new(AnchorFn { name: a.name, what: a.what, fallback: a.fallback.as_ref().map(|f| f.lower_anchor(env)) })),
            Math::Add(a, b) => AnchorExpr::Sum(vec![a.lower_anchor(env), b.lower_anchor(env)]),
            Math::Sub(a, b) => AnchorExpr::Sum(vec![a.lower_anchor(env), AnchorExpr::Scale(-1.0, Box::new(b.lower_anchor(env)))]),
            Math::Mul(a, b) => match (a.number(), b.number()) {
                (Some(k), _) => AnchorExpr::Scale(k, Box::new(b.lower_anchor(env))),
                (None, Some(k)) => AnchorExpr::Scale(k, Box::new(a.lower_anchor(env))),
                (None, None) => AnchorExpr::Fn(MathFn::Mul, vec![a.lower_anchor(env), b.lower_anchor(env)]),
            },
            Math::Div(a, b) => match b.number() {
                Some(k) if k != 0.0 => AnchorExpr::Scale(1.0 / k, Box::new(a.lower_anchor(env))),
                _ => AnchorExpr::Fn(MathFn::Div, vec![a.lower_anchor(env), b.lower_anchor(env)]),
            },
            Math::Min(l) => AnchorExpr::Min(list(l)),
            Math::Max(l) => AnchorExpr::Max(list(l)),
            Math::Clamp(c) => AnchorExpr::Clamp(Box::new([c[0].lower_anchor(env), c[1].lower_anchor(env), c[2].lower_anchor(env)])),
            Math::Fn(f, l) => AnchorExpr::Fn(*f, list(l)),
            // (no anchor function in these: see the test above)
            Math::Num(_) | Math::Len(..) | Math::Env(..) => AnchorExpr::Dim(self.lower(env)),
        }
    }

    /// The expression over percent and px, for layout.
    fn lower(&self, env: &LenEnv) -> DimExpr {
        let list = |l: &[Math]| l.iter().map(|m| m.lower(env)).collect();
        match self {
            Math::Num(n) => DimExpr::Linear(0.0, *n),
            Math::Len(v, LengthUnit::Percent) => DimExpr::Linear(*v, 0.0),
            Math::Len(v, unit) => DimExpr::Linear(0.0, v * env.px_per(*unit)),
            Math::Add(a, b) => DimExpr::Sum(vec![a.lower(env), b.lower(env)]),
            Math::Sub(a, b) => DimExpr::Sum(vec![a.lower(env), DimExpr::Scale(-1.0, Box::new(b.lower(env)))]),
            Math::Mul(a, b) => match (a.number(), b.number()) {
                (Some(k), _) => DimExpr::Scale(k, Box::new(b.lower(env))),
                (None, Some(k)) => DimExpr::Scale(k, Box::new(a.lower(env))),
                (None, None) => DimExpr::Fn(MathFn::Mul, vec![a.lower(env), b.lower(env)]),
            },
            Math::Div(a, b) => match b.number() {
                Some(k) if k != 0.0 => DimExpr::Scale(1.0 / k, Box::new(a.lower(env))),
                _ => DimExpr::Fn(MathFn::Div, vec![a.lower(env), b.lower(env)]),
            },
            Math::Min(l) => DimExpr::Min(list(l)),
            Math::Max(l) => DimExpr::Max(list(l)),
            Math::Clamp(c) => DimExpr::Clamp(Box::new([c[0].lower(env), c[1].lower(env), c[2].lower(env)])),
            Math::Fn(f, l) => DimExpr::Fn(*f, list(l)),
            Math::Env(i, fallback) => {
                env.note(LenEnv::ENV);
                match (env.css_env.get(*i), fallback) {
                    (Some(v), _) => DimExpr::Linear(0.0, v),
                    (None, Some(f)) => f.lower(env),
                    (None, None) => DimExpr::Linear(0.0, 0.0),
                }
            }
            // (a length with an anchor function is `auto` for the layout:
            // `Length::resolve` does not come here)
            Math::Anchor(_) => DimExpr::Linear(0.0, 0.0),
        }
    }
}

/// One entry of the expression table.
pub(crate) struct Expr {
    /// The CSS text it was parsed from.
    pub text: Arc<str>,
    math: Math,
    /// It holds `anchor()` or `anchor-size()`.
    anchors: bool,
}

#[derive(Default)]
struct Table {
    list: Vec<Arc<Expr>>,
    by_text: HashMap<Arc<str>, u32>,
}

static TABLE: RwLock<Option<Table>> = RwLock::new(None);

pub(crate) fn expr(id: u32) -> Option<Arc<Expr>> {
    let guard = TABLE.read().unwrap_or_else(|p| p.into_inner());
    guard.as_ref()?.list.get(id as usize).cloned()
}

fn intern(text: &str, math: Math) -> u32 {
    let mut guard = TABLE.write().unwrap_or_else(|p| p.into_inner());
    let table = guard.get_or_insert_default();
    if let Some(&id) = table.by_text.get(text) {
        return id;
    }
    let id = table.list.len() as u32;
    let text: Arc<str> = Arc::from(text);
    let anchors = math.has_anchor();
    table.list.push(Arc::new(Expr { text: text.clone(), math, anchors }));
    table.by_text.insert(text, id);
    id
}

/// The anchor functions of a length (`anchor()`, `anchor-size()`), when
/// it has any: then [`Length::resolve`] gives `auto`.
pub fn anchor_expr(l: &Length, env: &LenEnv) -> Option<AnchorExpr> {
    if l.unit != LengthUnit::Expr {
        return None;
    }
    let e = expr(l.value as u32)?;
    e.anchors.then(|| e.math.lower_anchor(env))
}

/// The type of a value in math (CSS Values 4). A percentage is a length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    Num,
    Len,
    Angle,
}

/// Read `s` as one term: a value, or a math function, with its type.
fn parse_term(s: &str) -> Option<(Math, Ty)> {
    if s.trim_start().starts_with('(') {
        return None; // brackets only inside a function
    }
    let mut p = Parser { s: s.as_bytes(), i: 0, depth: 0, terms: 0 };
    let part = p.term()?;
    p.ws();
    (p.i == p.s.len()).then_some(part)
}

/// Parse a length that is a math function or has a unit: `calc(...)`,
/// `min(...)`, `round(...)`, `env(...)`, `2em`, `10vw`. Outside a function
/// a value is one term, as in CSS: `30 / 12` and `10px + 2px` are not
/// lengths (a slash between two values separates them, as in
/// `border-radius: 30 / 12`).
pub(crate) fn parse(s: &str) -> Option<Length> {
    let (math, ty) = parse_term(s)?;
    let expr = |math| Some(Length { value: intern(s, math) as f32, unit: LengthUnit::Expr, offset: 0.0 });
    match ty {
        Ty::Angle => return None,
        // a plain number is px
        Ty::Num => {
            return match math.number() {
                Some(v) => Some(Length::px(rf_layout::finish_math(v))),
                // (a quotient of lengths: known when the style is computed)
                None => expr(math),
            };
        }
        Ty::Len => {}
    }
    match math.coeffs() {
        Some(c) if c.iter().all(|v| v.is_finite()) => {
            let rest = c[2..].iter().filter(|v| **v != 0.0).count();
            match rest {
                0 => Some(Length::calc(c[1], c[0])),
                1 if c[0] == 0.0 && c[1] == 0.0 => {
                    let i = c.iter().position(|v| *v != 0.0)?;
                    Some(Length { value: c[i], unit: UNITS[i], offset: 0.0 })
                }
                _ => expr(math),
            }
        }
        // infinite: px only can be clamped (`calc(infinity * 1px)`)
        Some(_) => math.px().map(|v| Length::px(rf_layout::finish_math(v))),
        None => match math.px() {
            Some(v) => Some(Length::px(rf_layout::finish_math(v))),
            None => expr(math),
        },
    }
}

/// An angle in degrees written with math: `calc(45deg * 2)`,
/// `atan2(1px, 2px)`, `asin(0.5)`. `None` for another type, or for math that
/// has a length in another unit than px.
pub fn parse_angle(s: &str) -> Option<f32> {
    match parse_term(s)? {
        (math, Ty::Angle) => math.px().map(rf_layout::finish_math),
        _ => None,
    }
}

/// A number written with math: `calc(1 / 3)`, `sin(30deg)`, `pow(2, 3)`.
/// `None` for another type.
pub fn parse_number(s: &str) -> Option<f32> {
    match parse_term(s)? {
        (math, Ty::Num) => math.px().map(rf_layout::finish_math),
        _ => None,
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    /// How many terms are open around `i` (brackets and functions).
    depth: usize,
    /// How many terms were read so far.
    terms: usize,
}

/// The most terms of one expression. A sum of n terms is a tree n deep,
/// and the layout walks it with one call per level.
const MAX_TERMS: usize = 256;

/// (the expression, its type)
type Part = (Math, Ty);

impl Parser<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        self.ws();
        (self.s.get(self.i) == Some(&c)).then(|| self.i += 1)
    }

    /// A name (letters, digits and `-`), lowercase, at `i`; `i` moves past it.
    fn ident(&mut self) -> Vec<u8> {
        let rest = &self.s[self.i..];
        let n = rest.iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'-').count();
        self.i += n;
        rest[..n].to_ascii_lowercase()
    }

    fn sum(&mut self) -> Option<Part> {
        let (mut a, ty) = self.product()?;
        loop {
            self.ws();
            let op = match self.s.get(self.i) {
                Some(&c @ (b'+' | b'-')) => c,
                _ => return Some((a, ty)),
            };
            self.i += 1;
            let (b, b_ty) = self.product()?;
            if b_ty != ty {
                return None; // a number plus a length
            }
            a = if op == b'+' { Math::Add(Box::new(a), Box::new(b)) } else { Math::Sub(Box::new(a), Box::new(b)) };
        }
    }

    fn product(&mut self) -> Option<Part> {
        let (mut a, mut ty) = self.term()?;
        loop {
            self.ws();
            let op = match self.s.get(self.i) {
                Some(&c @ (b'*' | b'/')) => c,
                _ => return Some((a, ty)),
            };
            self.i += 1;
            let (b, b_ty) = self.term()?;
            ty = match (op, ty, b_ty) {
                (b'*', Ty::Num, t) | (b'*', t, Ty::Num) => t,
                (b'/', t, Ty::Num) => t,
                // a length over a length is a number
                (b'/', t, u) if t == u => Ty::Num,
                _ => return None, // px * px, or a number over a length
            };
            a = if op == b'*' { Math::Mul(Box::new(a), Box::new(b)) } else { Math::Div(Box::new(a), Box::new(b)) };
        }
    }

    /// The arguments of a function, after its `(` (and the `)`).
    fn args(&mut self) -> Option<Vec<Part>> {
        let mut list = vec![self.sum()?];
        while self.eat(b',').is_some() {
            list.push(self.sum()?);
        }
        self.eat(b')')?;
        Some(list)
    }

    /// One term, inside the limits: not nested deeper than
    /// `MAX_NESTING`, and not more than `MAX_TERMS` terms in all.
    fn term(&mut self) -> Option<Part> {
        self.terms += 1;
        if self.terms > MAX_TERMS || self.depth > rf_util::text::MAX_NESTING {
            return None;
        }
        self.depth += 1;
        let part = self.term_inner();
        self.depth -= 1;
        part
    }

    fn term_inner(&mut self) -> Option<Part> {
        self.ws();
        let rest = &self.s[self.i..];
        let name_start = |c: Option<&u8>| c.is_some_and(|c| c.is_ascii_alphabetic());
        if name_start(rest.first()) || (rest.first() == Some(&b'-') && name_start(rest.get(1))) {
            let word = self.ident();
            if self.s.get(self.i) == Some(&b'(') {
                self.i += 1;
                return self.function(&word);
            }
            let n = match &word[..] {
                b"pi" => std::f32::consts::PI,
                b"e" => std::f32::consts::E,
                b"infinity" => f32::INFINITY,
                b"-infinity" => f32::NEG_INFINITY,
                b"nan" => f32::NAN,
                _ => return None,
            };
            return Some((Math::Num(n), Ty::Num));
        }
        if rest.first() == Some(&b'(') {
            self.i += 1;
            let part = self.sum()?;
            self.eat(b')')?;
            return Some(part);
        }
        let start = self.i;
        if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
        }
        let digits = |p: &mut Self| {
            while p.s.get(p.i).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
                p.i += 1;
            }
        };
        digits(self);
        // an exponent: `1e3`, `2.5E-2` (not the `e` of `em`)
        if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
            let at = self.i + 1 + matches!(self.s.get(self.i + 1), Some(b'-' | b'+')) as usize;
            if self.s.get(at).is_some_and(u8::is_ascii_digit) {
                self.i = at;
                digits(self);
            }
        }
        let n: f32 = std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()?;
        let unit_start = self.i;
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'%') {
            self.i += 1;
        }
        let unit = self.s[unit_start..self.i].to_ascii_lowercase();
        let angle = |k: f32| Some((Math::Num(n * k), Ty::Angle));
        let unit = match &unit[..] {
            b"" => return Some((Math::Num(n), Ty::Num)),
            b"deg" => return angle(1.0),
            b"grad" => return angle(0.9),
            b"rad" => return angle(180.0 / std::f32::consts::PI),
            b"turn" => return angle(360.0),
            b"px" => LengthUnit::Px,
            b"%" => LengthUnit::Percent,
            b"em" => LengthUnit::Em,
            b"rem" => LengthUnit::Rem,
            // A window has no bars that come and go: the small, large and
            // dynamic viewport units are the same. The inline axis is
            // horizontal (no writing-mode): `vi` is `vw`, `vb` is `vh`.
            b"vw" | b"svw" | b"lvw" | b"dvw" | b"vi" | b"svi" | b"lvi" | b"dvi" => LengthUnit::Vw,
            b"vh" | b"svh" | b"lvh" | b"dvh" | b"vb" | b"svb" | b"lvb" | b"dvb" => LengthUnit::Vh,
            b"vmin" | b"svmin" | b"lvmin" | b"dvmin" => LengthUnit::Vmin,
            b"vmax" | b"svmax" | b"lvmax" | b"dvmax" => LengthUnit::Vmax,
            b"ch" => LengthUnit::Ch,
            b"ex" => LengthUnit::Ex,
            b"cap" => LengthUnit::Cap,
            b"ic" => LengthUnit::Ic,
            b"lh" => LengthUnit::Lh,
            b"rlh" => LengthUnit::Rlh,
            b"cqw" => LengthUnit::Cqw,
            b"cqh" => LengthUnit::Cqh,
            b"cqi" => LengthUnit::Cqi,
            b"cqb" => LengthUnit::Cqb,
            b"cqmin" => LengthUnit::Cqmin,
            b"cqmax" => LengthUnit::Cqmax,
            _ => return None,
        };
        Some((Math::Len(n, unit), Ty::Len))
    }

    /// The function `word`, after its `(`.
    fn function(&mut self, word: &[u8]) -> Option<Part> {
        if word == b"env" {
            return self.env();
        }
        if word == b"anchor" || word == b"anchor-size" {
            return self.anchor(word == b"anchor-size");
        }
        // `round(up, ...)`: the rounding mode first
        let mut mode = RoundMode::Nearest;
        if word == b"round" {
            self.ws();
            let at = self.i;
            mode = match &self.ident()[..] {
                b"nearest" => RoundMode::Nearest,
                b"up" => RoundMode::Up,
                b"down" => RoundMode::Down,
                b"to-zero" => RoundMode::ToZero,
                _ => {
                    self.i = at;
                    RoundMode::Nearest
                }
            };
            if self.i != at {
                self.eat(b',')?;
            }
        }
        let args = self.args()?;
        let ty = args[0].1;
        let same = args.iter().all(|a| a.1 == ty);
        let n = args.len();
        let mut list: Vec<Math> = args.into_iter().map(|a| a.0).collect();
        let call = |f: MathFn, list: Vec<Math>| Math::Fn(f, list);
        Some(match word {
            b"calc" | b"-webkit-calc" if n == 1 => (list.pop()?, ty),
            b"min" if same => (Math::Min(list), ty),
            b"max" if same => (Math::Max(list), ty),
            b"clamp" if n == 3 && same => {
                let c = list.pop()?;
                let b = list.pop()?;
                (Math::Clamp(Box::new([list.pop()?, b, c])), ty)
            }
            // (without a step, the value is a number: the step is 1)
            b"round" if n == 1 && ty == Ty::Num => (call(MathFn::Round(mode), vec![list.pop()?, Math::Num(1.0)]), ty),
            b"round" if n == 2 && same => (call(MathFn::Round(mode), list), ty),
            b"mod" if n == 2 && same => (call(MathFn::Mod, list), ty),
            b"rem" if n == 2 && same => (call(MathFn::Rem, list), ty),
            b"hypot" if same => (call(MathFn::Hypot, list), ty),
            b"abs" if n == 1 => (call(MathFn::Abs, list), ty),
            b"sign" if n == 1 => (call(MathFn::Sign, list), Ty::Num),
            b"sin" | b"cos" | b"tan" if n == 1 && ty != Ty::Len => {
                let f = match word {
                    b"sin" => MathFn::Sin,
                    b"cos" => MathFn::Cos,
                    _ => MathFn::Tan,
                };
                // (a number is radians; the functions take degrees)
                let a = list.pop()?;
                let a = if ty == Ty::Num { Math::Mul(Box::new(Math::Num(180.0 / std::f32::consts::PI)), Box::new(a)) } else { a };
                (call(f, vec![a]), Ty::Num)
            }
            b"asin" if n == 1 && ty == Ty::Num => (call(MathFn::Asin, list), Ty::Angle),
            b"acos" if n == 1 && ty == Ty::Num => (call(MathFn::Acos, list), Ty::Angle),
            b"atan" if n == 1 && ty == Ty::Num => (call(MathFn::Atan, list), Ty::Angle),
            b"atan2" if n == 2 && same => (call(MathFn::Atan2, list), Ty::Angle),
            b"pow" if n == 2 && same && ty == Ty::Num => (call(MathFn::Pow, list), Ty::Num),
            b"sqrt" if n == 1 && ty == Ty::Num => (call(MathFn::Sqrt, list), Ty::Num),
            b"exp" if n == 1 && ty == Ty::Num => (call(MathFn::Exp, list), Ty::Num),
            b"log" if (n == 1 || n == 2) && same && ty == Ty::Num => (call(MathFn::Log, list), Ty::Num),
            // `progress(value, start, end)`: where the value is from the
            // start to the end, a number from 0 to 1
            b"progress" if n == 3 && same => {
                let end = list.pop()?;
                let start = list.pop()?;
                let value = list.pop()?;
                let part = Math::Div(Box::new(Math::Sub(Box::new(value), Box::new(start.clone()))), Box::new(Math::Sub(Box::new(end), Box::new(start))));
                (Math::Clamp(Box::new([Math::Num(0.0), part, Math::Num(1.0)])), Ty::Num)
            }
            _ => return None,
        })
    }

    /// `env(name)` or `env(name, fallback)`, after the `(`. A name that is
    /// not known gives the fallback; without one, the value is wrong.
    fn env(&mut self) -> Option<Part> {
        self.ws();
        let name = self.ident();
        let known = ENV_NAMES.iter().position(|n| n.as_bytes() == &name[..]).map(|i| i as u8);
        // (the numbers of `env(viewport-segment-width 0 0)`: no such name here)
        loop {
            self.ws();
            match self.s.get(self.i) {
                Some(c) if c.is_ascii_digit() => self.i += 1,
                _ => break,
            }
        }
        let fallback = match self.eat(b',') {
            Some(()) => Some(match self.sum()? {
                (m, Ty::Len) => m,
                // a plain number is px
                (m, Ty::Num) => Math::Len(m.number()?, LengthUnit::Px),
                _ => return None,
            }),
            None => None,
        };
        self.eat(b')')?;
        match known {
            Some(i) => Some((Math::Env(i, fallback.map(Box::new)), Ty::Len)),
            None => Some((fallback?, Ty::Len)),
        }
    }
}

impl Parser<'_> {
    /// `anchor([name] side [, fallback])` or `anchor-size([name] [size]
    /// [, fallback])`, after the `(`. The name and the side come in any order.
    fn anchor(&mut self, size: bool) -> Option<Part> {
        let (mut name, mut what) = (None, None);
        loop {
            self.ws();
            let start = self.i;
            while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'%' | b'.')) {
                self.i += 1;
            }
            if self.i == start {
                break;
            }
            let word = std::str::from_utf8(&self.s[start..self.i]).ok()?.to_ascii_lowercase();
            if word.starts_with("--") {
                if name.is_some() {
                    return None;
                }
                name = Some(crate::anchoring::name_of(&word)?);
                continue;
            }
            if what.is_some() {
                return None;
            }
            what = Some(if size { AnchorWhat::Size(crate::anchoring::size_word(&word)?) } else { AnchorWhat::Side(crate::anchoring::side_word(&word)?) });
        }
        // (anchor() needs a side; anchor-size() without one is the property's axis)
        let what = match what {
            Some(w) => w,
            None if size => AnchorWhat::Size(AnchorSize::Auto),
            None => return None,
        };
        let fallback = match self.eat(b',') {
            Some(()) => Some(match self.sum()? {
                (m, Ty::Len) => m,
                // a plain number is px
                (m, Ty::Num) => Math::Len(m.number()?, LengthUnit::Px),
                _ => return None,
            }),
            None => None,
        };
        self.eat(b')')?;
        Some((Math::Anchor(Box::new(MathAnchor { name: name.unwrap_or(0), what, fallback })), Ty::Len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> LenEnv {
        LenEnv::new(20.0, 10.0, (800.0, 600.0))
    }

    #[test]
    fn units() {
        let px = |s: &str| Length::parse(s).unwrap().resolve_px(&env());
        assert_eq!(px("2em"), Some(40.0));
        assert_eq!(px("1.5rem"), Some(15.0));
        assert_eq!(px("10vw"), Some(80.0));
        assert_eq!(px("10vh"), Some(60.0));
        assert_eq!(px("10vmin"), Some(60.0));
        assert_eq!(px("10vmax"), Some(80.0));
        assert_eq!(px("4ch"), Some(40.0));
        assert_eq!(px("2ex"), Some(20.0));
        assert_eq!(px("2EM"), Some(40.0));
        assert_eq!(Length::parse("2em"), Some(Length { value: 2.0, unit: LengthUnit::Em, offset: 0.0 }));
        assert_eq!(Length::parse("2em").unwrap().to_string(), "2em");
        assert_eq!(Length::parse("3furlongs"), None);
    }

    #[test]
    fn notes_what_was_used() {
        let e = env();
        Length::parse("2em").unwrap().resolve(&e);
        assert_eq!(e.used.get(), 0);
        Length::parse("2rem").unwrap().resolve(&e);
        assert_eq!(e.used.get(), LenEnv::REM);
        Length::parse("calc(1vw + 1px)").unwrap().resolve(&e);
        assert_eq!(e.used.get(), LenEnv::REM | LenEnv::VIEWPORT);
    }

    #[test]
    fn calc_mixes_units() {
        let d = |s: &str| Length::parse(s).unwrap().resolve(&env());
        assert_eq!(d("calc(1em + 2px)"), Dimension::Px(22.0));
        assert_eq!(d("calc(100% - 2rem)"), Dimension::Calc(100.0, -20.0));
        assert_eq!(d("calc(50vw - 1em * 2)"), Dimension::Px(360.0));
        assert_eq!(d("calc(2 * 1em)"), Dimension::Px(40.0));
        assert_eq!(Length::parse("calc(2 * 1em)").unwrap().unit, LengthUnit::Em);
        assert_eq!(d("calc((1em + 4px) / 2)"), Dimension::Px(12.0));
        assert_eq!(Length::parse("calc(1em * 1em)"), None);
        assert_eq!(Length::parse("calc(1em + 2)"), None);
        assert_eq!(Length::parse("calc(1px / 0)"), Some(Length::px(rf_layout::MATH_MAX)));
        // the text is kept for display
        assert_eq!(Length::parse("calc(1em + 2px)").unwrap().to_string(), "calc(1em + 2px)");
    }

    #[test]
    fn min_max_clamp() {
        let d = |s: &str| Length::parse(s).unwrap().resolve(&env());
        assert_eq!(d("min(10px, 2em)"), Dimension::Px(10.0));
        assert_eq!(d("max(10px, 2em)"), Dimension::Px(40.0));
        assert_eq!(d("clamp(1rem, 2.5vw, 2rem)"), Dimension::Px(20.0));
        assert_eq!(d("clamp(10px, 5px, 20px)"), Dimension::Px(10.0));
        assert_eq!(d("calc(min(10px, 1em) + max(1px, 2px))"), Dimension::Px(12.0));
        assert_eq!(d("min(2, 3)"), Dimension::Px(2.0));
        // with a percentage the answer waits for layout
        let Dimension::Expr(id) = d("min(100%, 600px)") else { panic!("not an expression") };
        assert_eq!(d("min(100%, 600px)"), Dimension::Expr(id), "the same expression is the same entry");
        assert_eq!(Length::parse("clamp(1px, 2px)"), None);
        assert_eq!(Length::parse("min(1px, 2)"), None);
        assert_eq!(Length::parse("min()"), None);
    }

    /// The px of a length (with the test env), or None.
    fn px(s: &str) -> Option<f32> {
        Length::parse(s)?.resolve_px(&env())
    }

    fn close(a: Option<f32>, b: f32) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-3)
    }

    #[test]
    fn viewport_and_font_units() {
        // a window has no bars that come and go: small, large, dynamic are one
        for unit in ["vh", "svh", "lvh", "dvh", "vb", "svb", "lvb", "dvb"] {
            assert_eq!(px(&format!("10{unit}")), Some(60.0), "{unit}");
        }
        for unit in ["vw", "svw", "lvw", "dvw", "vi", "svi", "lvi", "dvi"] {
            assert_eq!(px(&format!("10{unit}")), Some(80.0), "{unit}");
        }
        for (unit, v) in [("vmin", 60.0), ("svmin", 60.0), ("lvmin", 60.0), ("dvmin", 60.0), ("vmax", 80.0), ("svmax", 80.0), ("lvmax", 80.0), ("dvmax", 80.0)] {
            assert_eq!(px(&format!("10{unit}")), Some(v), "{unit}");
        }
        assert_eq!(Length::parse("100dvh").unwrap().unit, LengthUnit::Vh);
        // line heights: the env's (em * 1.25 by default)
        let mut e = env();
        e.lh = 30.0;
        e.rlh = 16.0;
        assert_eq!(Length::parse("2lh").unwrap().resolve_px(&e), Some(60.0));
        assert_eq!(Length::parse("2rlh").unwrap().resolve_px(&e), Some(32.0));
        assert_eq!(e.used.get(), LenEnv::RLH);
        assert_eq!(px("2cap"), Some(28.0));
        assert_eq!(px("2ic"), Some(40.0));
        assert_eq!(Length::parse("2lh").unwrap().to_string(), "2lh");
        assert_eq!(px("calc(1lh + 1rlh)"), Some(25.0 + 12.5));
        assert_eq!(px("1e1px"), Some(10.0));
        assert_eq!(px("calc(1e1px + 2.5E-1px)"), Some(10.25));
    }

    #[test]
    fn rounding_and_remainders() {
        assert_eq!(px("round(10.4px, 1px)"), Some(10.0));
        assert_eq!(px("round(10.5px, 1px)"), Some(11.0));
        assert_eq!(px("round(-10.5px, 1px)"), Some(-10.0), "a half goes up");
        assert_eq!(px("round(up, 10.1px, 5px)"), Some(15.0));
        assert_eq!(px("round(down, 14px, 5px)"), Some(10.0));
        assert_eq!(px("round(to-zero, -14px, 5px)"), Some(-10.0));
        assert_eq!(px("round(nearest, 13px, 5px)"), Some(15.0));
        assert_eq!(px("calc(round(2.5) * 1px)"), Some(3.0));
        assert_eq!(Length::parse("round(2.5px)"), None, "a length needs a step");
        assert_eq!(px("mod(10px, 3px)"), Some(1.0));
        assert_eq!(px("mod(-10px, 3px)"), Some(2.0), "the sign of the step");
        assert_eq!(px("rem(-10px, 3px)"), Some(-1.0), "the sign of the value");
        assert_eq!(px("abs(-4px)"), Some(4.0));
        assert_eq!(px("calc(sign(-4px) * 10px)"), Some(-10.0));
        assert_eq!(px("calc(sign(0) * 10px)"), Some(0.0));
        assert_eq!(Length::parse("mod(10px, 3)"), None, "two types");
        // with a relative unit: when the style is computed
        assert_eq!(px("round(1.3em, 1px)"), Some(26.0));
        assert_eq!(px("mod(1em, 3px)"), Some(2.0));
    }

    #[test]
    fn trigonometry_and_angles() {
        assert!(close(px("calc(sin(30deg) * 10px)"), 5.0));
        assert!(close(px("calc(cos(0.5turn) * 10px)"), -10.0));
        assert!(close(px("calc(tan(45deg) * 10px)"), 10.0));
        assert!(close(px("calc(sin(100grad) * 10px)"), 10.0));
        // a number is radians
        assert!(close(px("calc(sin(pi / 2) * 10px)"), 10.0));
        assert!(close(px("calc(cos(3.14159265rad) * 10px)"), -10.0));
        assert!(close(parse_angle("asin(0.5)"), 30.0));
        assert!(close(parse_angle("acos(0)"), 90.0));
        assert!(close(parse_angle("atan(1)"), 45.0));
        assert!(close(parse_angle("atan2(1px, 1px)"), 45.0));
        assert!(close(parse_angle("atan2(-1, 0)"), -90.0));
        assert!(close(parse_angle("calc(asin(1) / 2)"), 45.0));
        assert!(close(parse_angle("calc(0.25turn + 10deg)"), 100.0));
        assert!(close(parse_number("sin(30deg)"), 0.5), "sin() is a number");
        assert_eq!(Length::parse("sin(30deg)").map(|l| l.unit), Some(LengthUnit::Px), "a number where a length goes is px");
        assert_eq!(Length::parse("sin(10px)"), None);
        assert_eq!(Length::parse("asin(0.5)"), None, "an angle is no length");
        assert_eq!(parse_angle("calc(45deg + 1px)"), None);
        assert_eq!(parse_angle("atan2(1px, 1)"), None);
    }

    #[test]
    fn powers_and_constants() {
        assert_eq!(px("hypot(3px, 4px)"), Some(5.0));
        assert_eq!(Length::parse("hypot(3px, 4px)"), Some(Length::px(5.0)), "px only: the px now");
        assert_eq!(px("calc(pow(2, 3) * 1px)"), Some(8.0));
        assert_eq!(px("calc(sqrt(16) * 1px)"), Some(4.0));
        assert!(close(px("calc(log(e) * 1px)"), 1.0));
        assert!(close(px("calc(log(8, 2) * 1px)"), 3.0));
        assert!(close(px("calc(exp(0) * 3px)"), 3.0));
        assert!(close(px("calc(pi * 1px)"), std::f32::consts::PI));
        assert!(close(px("calc(e * 1px)"), std::f32::consts::E));
        assert_eq!(Length::parse("pow(2px, 2)"), None);
        assert_eq!(Length::parse("sqrt(4px)"), None);
        // infinity is clamped, NaN is 0 (CSS Values 4)
        assert_eq!(px("calc(infinity * 1px)"), Some(rf_layout::MATH_MAX));
        assert_eq!(px("calc(-infinity * 1px)"), Some(-rf_layout::MATH_MAX));
        assert_eq!(px("calc(NaN * 1px)"), Some(0.0));
        assert_eq!(px("calc(0 / 0)"), Some(0.0));
        assert_eq!(parse_number("calc(1 / 0)"), Some(rf_layout::MATH_MAX));
        // a length over a length is a number
        assert_eq!(px("calc(10px / 4px * 2px)"), Some(5.0));
        assert_eq!(px("calc(2em / 1px * 1px)"), Some(40.0));
        assert_eq!(Length::parse("calc(-webkit-calc(2px))"), Some(Length::px(2.0)));
        assert_eq!(Length::parse("calc(pie * 1px)"), None);
    }

    #[test]
    fn functions_with_a_percentage_wait_for_layout() {
        let d = |s: &str| Length::parse(s).unwrap().resolve(&env());
        let eval = |s: &str, base: f32| match d(s) {
            Dimension::Expr(id) => rf_layout::eval_expr(id, base),
            other => panic!("{s}: {other:?}"),
        };
        assert_eq!(eval("round(50%, 7px)", 100.0), Some(49.0));
        assert_eq!(eval("mod(100%, 30px)", 100.0), Some(10.0));
        assert_eq!(eval("hypot(30%, 40px)", 100.0), Some(50.0));
        assert_eq!(eval("calc(sign(50% - 40px) * 10px)", 100.0), Some(10.0));
        assert_eq!(eval("calc(sign(50% - 40px) * 10px)", 60.0), Some(-10.0));
        assert_eq!(eval("calc(100% / 4px * 1px)", 100.0), Some(25.0));
        assert_eq!(eval("abs(10px - 100%)", 30.0), Some(20.0));
    }

    #[test]
    fn env_values() {
        let mut e = env();
        let d = |s: &str, e: &LenEnv| Length::parse(s).unwrap().resolve(e);
        // a desktop window: all 0
        assert_eq!(d("env(safe-area-inset-top)", &e), Dimension::Px(0.0));
        assert_eq!(e.used.get(), LenEnv::ENV);
        e.css_env = CssEnv { safe_area: [10.0, 20.0, 30.0, 40.0], ..CssEnv::default() };
        assert_eq!(d("env(safe-area-inset-top)", &e), Dimension::Px(10.0));
        assert_eq!(d("env(safe-area-inset-right, 5px)", &e), Dimension::Px(20.0), "a known name: no fallback");
        assert_eq!(d("env(SAFE-AREA-INSET-BOTTOM)", &e), Dimension::Px(30.0));
        assert_eq!(d("calc(env(safe-area-inset-left) + 1em)", &e), Dimension::Px(60.0));
        assert_eq!(d("max(env(safe-area-inset-left), 1rem)", &e), Dimension::Px(40.0));
        assert_eq!(d("calc(100% - env(safe-area-inset-left))", &e), Dimension::Calc(100.0, -40.0));
        // the title bar area: the fallback while there is none
        assert_eq!(d("env(titlebar-area-height, 33px)", &e), Dimension::Px(33.0));
        assert_eq!(d("env(titlebar-area-width, 100%)", &e), Dimension::Percent(100.0));
        e.css_env.titlebar_area = Some([70.0, 0.0, 600.0, 28.0]);
        assert_eq!(d("env(titlebar-area-height, 33px)", &e), Dimension::Px(28.0));
        assert_eq!(d("env(titlebar-area-x)", &e), Dimension::Px(70.0));
        // the keyboard on the screen: 0 while there is none (not the
        // fallback: the name is known)
        assert_eq!(d("env(keyboard-inset-height, 9px)", &e), Dimension::Px(0.0));
        e.css_env.keyboard = Some([0.0, 500.0, 390.0, 300.0]);
        assert_eq!(d("env(keyboard-inset-top)", &e), Dimension::Px(500.0));
        assert_eq!(d("env(keyboard-inset-bottom)", &e), Dimension::Px(800.0));
        assert_eq!(d("env(keyboard-inset-right)", &e), Dimension::Px(390.0));
        assert_eq!(d("env(keyboard-inset-left)", &e), Dimension::Px(0.0));
        assert_eq!(d("env(keyboard-inset-width)", &e), Dimension::Px(390.0));
        assert_eq!(d("env(keyboard-inset-height)", &e), Dimension::Px(300.0));
        // a name that is not known: the fallback, else no value
        assert_eq!(Length::parse("env(viewport-segment-width 0 0, 4px)"), Some(Length::px(4.0)));
        assert_eq!(Length::parse("env(no-such-inset, 0)"), Some(Length::px(0.0)));
        assert_eq!(Length::parse("env(no-such-inset)"), None);
        assert_eq!(Length::parse("env(safe-area-inset-top, red)"), None);
        assert_eq!(Length::parse("env(safe-area-inset-top)").unwrap().to_string(), "env(safe-area-inset-top)");
    }

    #[test]
    fn anchor_functions_are_auto_for_the_layout_and_kept_for_placing() {
        let e = env();
        for s in ["anchor(top)", "anchor(--a bottom)", "anchor(right --a, 4px)", "anchor(50%)", "calc(anchor(bottom) + 4px)", "anchor-size()", "anchor-size(--a width)", "min(anchor-size(height), 300px)", "anchor(--tip center, 1em)"] {
            let l = Length::parse(s).unwrap_or_else(|| panic!("{s}"));
            assert_eq!(l.resolve(&e), Dimension::Auto, "{s}");
            assert!(anchor_expr(&l, &e).is_some(), "{s}");
            assert_eq!(l.to_string(), s);
        }
        // a side is needed, and one name and one side at most
        for s in ["anchor()", "anchor(--a)", "anchor(top bottom)", "anchor(--a --b top)", "anchor(middle)", "anchor-size(depth)", "anchor(top, red)"] {
            assert_eq!(Length::parse(s), None, "{s}");
        }
        // the fallback and the px parts are measured now; the anchor later
        let x = anchor_expr(&Length::parse("calc(anchor(--a bottom) + 1em)").unwrap(), &e).unwrap();
        let name = crate::anchoring::name_of("--a").unwrap();
        let v = x.eval(100.0, &mut |f| {
            assert_eq!((f.name, f.what), (name, AnchorWhat::Side(crate::anchoring::AnchorSide::Bottom)));
            Some(50.0)
        });
        assert_eq!(v, Some(70.0));
        let fb = anchor_expr(&Length::parse("anchor(top, 10%)").unwrap(), &e).unwrap();
        assert_eq!(fb.eval(200.0, &mut |_| None), Some(20.0), "the fallback, with its percentage");
        let none = anchor_expr(&Length::parse("anchor(top)").unwrap(), &e).unwrap();
        assert_eq!(none.eval(200.0, &mut |_| None), None, "no anchor and no fallback: auto");
        assert!(anchor_expr(&Length::parse("calc(1em + 2px)").unwrap(), &e).is_none());
    }
}
