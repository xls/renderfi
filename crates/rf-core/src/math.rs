//! CSS length math: units, `calc()`, `min()`, `max()` and `clamp()`.
//!
//! A length is parsed once into the simplest form that holds it:
//! - one unit (`12px`, `50%`, `2em`, `10vw`): a [`Length`] with that unit;
//! - percent plus px (`calc(100% - 24px)`): [`LengthUnit::Calc`];
//! - anything else (`calc(1em + 2px)`, `min(100%, 600px)`): an expression
//!   kept in a table shared by the whole program; the [`Length`] holds its
//!   number ([`LengthUnit::Expr`]). The table has one entry per different
//!   source text.
//!
//! Units that depend on the font or the window become px when a style is
//! computed ([`Length::resolve`]), so layout only sees px and percent.

use crate::value::{Length, LengthUnit};
use rf_layout::{DimExpr, Dimension};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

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
}

impl LenEnv {
    pub const VIEWPORT: u8 = 1;
    pub const REM: u8 = 2;
    pub const CONTAINER: u8 = 4;
    pub const SCHEME: u8 = 8;

    pub fn new(em: f32, rem: f32, viewport: (f32, f32)) -> LenEnv {
        LenEnv { em, rem, viewport, container: viewport, used: Cell::new(0), dark: false }
    }

    /// One `unit` in px. `ch` and `ex` are half an em (what CSS says to use
    /// when the font is not measured). Percent and auto have no px size.
    fn px_per(&self, unit: LengthUnit) -> f32 {
        let note = |bit: u8| self.used.set(self.used.get() | bit);
        let (w, h) = self.viewport;
        match unit {
            LengthUnit::Px => 1.0,
            LengthUnit::Em => self.em,
            LengthUnit::Ch | LengthUnit::Ex => self.em * 0.5,
            LengthUnit::Rem => {
                note(Self::REM);
                self.rem
            }
            LengthUnit::Vw | LengthUnit::Vh | LengthUnit::Vmin | LengthUnit::Vmax => {
                note(Self::VIEWPORT);
                match unit {
                    LengthUnit::Vw => w / 100.0,
                    LengthUnit::Vh => h / 100.0,
                    LengthUnit::Vmin => w.min(h) / 100.0,
                    _ => w.max(h) / 100.0,
                }
            }
            LengthUnit::Cqw | LengthUnit::Cqh | LengthUnit::Cqi | LengthUnit::Cqb | LengthUnit::Cqmin | LengthUnit::Cqmax => {
                note(Self::CONTAINER);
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

/// A parsed math expression.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Math {
    Num(f32),
    Len(f32, LengthUnit),
    Add(Box<Math>, Box<Math>),
    Sub(Box<Math>, Box<Math>),
    /// One side is a number (checked by the parser).
    Mul(Box<Math>, Box<Math>),
    /// The right side is a number.
    Div(Box<Math>, Box<Math>),
    Min(Vec<Math>),
    Max(Vec<Math>),
    Clamp(Box<[Math; 3]>),
}

/// The units a sum can hold, in the order of [`Math::coeffs`].
const UNITS: [LengthUnit; 16] = [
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
];

impl Math {
    /// The value of an expression made of numbers only.
    fn number(&self) -> Option<f32> {
        let all = |list: &[Math], pick: fn(f32, f32) -> f32| list.iter().map(Math::number).collect::<Option<Vec<f32>>>()?.into_iter().reduce(pick);
        Some(match self {
            Math::Num(n) => *n,
            Math::Len(..) => return None,
            Math::Add(a, b) => a.number()? + b.number()?,
            Math::Sub(a, b) => a.number()? - b.number()?,
            Math::Mul(a, b) => a.number()? * b.number()?,
            Math::Div(a, b) => a.number()? / b.number()?,
            Math::Min(l) => all(l, f32::min)?,
            Math::Max(l) => all(l, f32::max)?,
            Math::Clamp(c) => c[1].number()?.min(c[2].number()?).max(c[0].number()?),
        })
    }

    /// The expression as a sum of units (one factor per entry of [`UNITS`]);
    /// `None` when it has a `min()`, `max()` or `clamp()` of lengths.
    fn coeffs(&self) -> Option<[f32; 16]> {
        let zip = |a: [f32; 16], b: [f32; 16], f: fn(f32, f32) -> f32| std::array::from_fn(|i| f(a[i], b[i]));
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

    /// The expression over percent and px, for layout.
    fn lower(&self, env: &LenEnv) -> DimExpr {
        let list = |l: &[Math]| l.iter().map(|m| m.lower(env)).collect();
        match self {
            Math::Num(n) => DimExpr::Linear(0.0, *n),
            Math::Len(v, LengthUnit::Percent) => DimExpr::Linear(*v, 0.0),
            Math::Len(v, unit) => DimExpr::Linear(0.0, v * env.px_per(*unit)),
            Math::Add(a, b) => DimExpr::Sum(vec![a.lower(env), b.lower(env)]),
            Math::Sub(a, b) => DimExpr::Sum(vec![a.lower(env), DimExpr::Scale(-1.0, Box::new(b.lower(env)))]),
            Math::Mul(a, b) => match a.number() {
                Some(k) => DimExpr::Scale(k, Box::new(b.lower(env))),
                None => DimExpr::Scale(b.number().unwrap_or(0.0), Box::new(a.lower(env))),
            },
            Math::Div(a, b) => DimExpr::Scale(1.0 / b.number().unwrap_or(1.0), Box::new(a.lower(env))),
            Math::Min(l) => DimExpr::Min(list(l)),
            Math::Max(l) => DimExpr::Max(list(l)),
            Math::Clamp(c) => DimExpr::Clamp(Box::new([c[0].lower(env), c[1].lower(env), c[2].lower(env)])),
        }
    }
}

/// One entry of the expression table.
pub(crate) struct Expr {
    /// The CSS text it was parsed from.
    pub text: Arc<str>,
    math: Math,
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
    table.list.push(Arc::new(Expr { text: text.clone(), math }));
    table.by_text.insert(text, id);
    id
}

/// Parse a length that is a math function or has a unit: `calc(...)`,
/// `min(...)`, `max(...)`, `clamp(...)`, `2em`, `10vw`. Outside a function
/// a value is one term, as in CSS: `30 / 12` and `10px + 2px` are not
/// lengths (a slash between two values separates them, as in
/// `border-radius: 30 / 12`).
pub(crate) fn parse(s: &str) -> Option<Length> {
    if s.trim_start().starts_with('(') {
        return None; // brackets only inside a function
    }
    let mut p = Parser { s: s.as_bytes(), i: 0, depth: 0, terms: 0 };
    let (math, number) = p.term()?;
    p.ws();
    if p.i != p.s.len() {
        return None;
    }
    if number {
        // a plain number is px
        return math.number().filter(|v| v.is_finite()).map(Length::px);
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
                _ => Some(Length { value: intern(s, math) as f32, unit: LengthUnit::Expr, offset: 0.0 }),
            }
        }
        Some(_) => None,
        None => Some(Length { value: intern(s, math) as f32, unit: LengthUnit::Expr, offset: 0.0 }),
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

/// (the expression, it is a plain number)
type Part = (Math, bool);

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

    fn sum(&mut self) -> Option<Part> {
        let (mut a, number) = self.product()?;
        loop {
            self.ws();
            let op = match self.s.get(self.i) {
                Some(&c @ (b'+' | b'-')) => c,
                _ => return Some((a, number)),
            };
            self.i += 1;
            let (b, b_number) = self.product()?;
            if b_number != number {
                return None; // a number plus a length
            }
            a = if op == b'+' { Math::Add(Box::new(a), Box::new(b)) } else { Math::Sub(Box::new(a), Box::new(b)) };
        }
    }

    fn product(&mut self) -> Option<Part> {
        let (mut a, mut number) = self.term()?;
        loop {
            self.ws();
            let op = match self.s.get(self.i) {
                Some(&c @ (b'*' | b'/')) => c,
                _ => return Some((a, number)),
            };
            self.i += 1;
            let (b, b_number) = self.term()?;
            match op {
                b'*' if number || b_number => {
                    number = number && b_number;
                    a = Math::Mul(Box::new(a), Box::new(b));
                }
                b'/' if b_number && b.number().is_some_and(|k| k != 0.0) => a = Math::Div(Box::new(a), Box::new(b)),
                _ => return None, // px * px, or a division by a length or by zero
            }
        }
    }

    /// The arguments of a function, after its `(`: all numbers or all lengths.
    fn args(&mut self) -> Option<(Vec<Math>, bool)> {
        let (first, number) = self.sum()?;
        let mut list = vec![first];
        while self.eat(b',').is_some() {
            let (next, n) = self.sum()?;
            if n != number {
                return None;
            }
            list.push(next);
        }
        self.eat(b')')?;
        Some((list, number))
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
        let name = rest.iter().take_while(|c| c.is_ascii_alphabetic()).count();
        if name > 0 && rest.get(name) == Some(&b'(') {
            let word = rest[..name].to_ascii_lowercase();
            self.i += name + 1;
            let (mut list, number) = self.args()?;
            let math = match &word[..] {
                b"calc" if list.len() == 1 => list.pop()?,
                b"min" => Math::Min(list),
                b"max" => Math::Max(list),
                b"clamp" if list.len() == 3 => {
                    let c = list.pop()?;
                    let b = list.pop()?;
                    Math::Clamp(Box::new([list.pop()?, b, c]))
                }
                _ => return None,
            };
            return Some((math, number));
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
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
            self.i += 1;
        }
        let n: f32 = std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()?;
        let unit_start = self.i;
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'%') {
            self.i += 1;
        }
        let unit = self.s[unit_start..self.i].to_ascii_lowercase();
        let unit = match &unit[..] {
            b"" => return Some((Math::Num(n), true)),
            b"px" => LengthUnit::Px,
            b"%" => LengthUnit::Percent,
            b"em" => LengthUnit::Em,
            b"rem" => LengthUnit::Rem,
            b"vw" => LengthUnit::Vw,
            b"vh" => LengthUnit::Vh,
            b"vmin" => LengthUnit::Vmin,
            b"vmax" => LengthUnit::Vmax,
            b"ch" => LengthUnit::Ch,
            b"ex" => LengthUnit::Ex,
            b"cqw" => LengthUnit::Cqw,
            b"cqh" => LengthUnit::Cqh,
            b"cqi" => LengthUnit::Cqi,
            b"cqb" => LengthUnit::Cqb,
            b"cqmin" => LengthUnit::Cqmin,
            b"cqmax" => LengthUnit::Cqmax,
            _ => return None,
        };
        Some((Math::Len(n, unit), false))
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
        assert_eq!(Length::parse("calc(1px / 0)"), None);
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
}
