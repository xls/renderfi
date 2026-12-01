//! Lengths that are not a plain sum of percent and px: `min()`, `max()`
//! and `clamp()` with a percentage inside. A [`Dimension::Expr`] names one
//! by its number in a table shared by the whole program, so `Dimension`
//! stays small and `Copy`. Styles that use no such length never come here.
//!
//! The table only grows: an entry stays for the life of the program, so a
//! number always reads its own expression. A style that is kept for a
//! long time (its node is not laid out again) holds only the number, and
//! nothing tells the table that the number is still in use. So no entry
//! is ever dropped or given to another expression. The same expression
//! gets the same entry again, which keeps the table small: an app has a
//! handful, and a window that is resized makes one for each width
//! (`min(90vw, 100%)`), about 100 bytes each.

use crate::Dimension;
use std::collections::HashMap;
use std::sync::RwLock;

/// A length expression over percent and px.
#[derive(Clone, Debug, PartialEq)]
pub enum DimExpr {
    /// percent of the base plus px
    Linear(f32, f32),
    Min(Vec<DimExpr>),
    Max(Vec<DimExpr>),
    /// `clamp(min, value, max)`
    Clamp(Box<[DimExpr; 3]>),
    Sum(Vec<DimExpr>),
    Scale(f32, Box<DimExpr>),
    /// A math function of the CSS values (`round()`, `mod()`, `sin()`
    /// ...), or a product or quotient of two parts that both depend on
    /// the base. Angles are in degrees.
    Fn(MathFn, Vec<DimExpr>),
}

/// The math functions of CSS Values 4 that are not a sum, `min()`,
/// `max()` or `clamp()`. Angles go in and come out in degrees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathFn {
    /// `a * b`
    Mul,
    /// `a / b`
    Div,
    /// `round(mode, a, b)`: `a` to a multiple of `b`.
    Round(RoundMode),
    /// `mod(a, b)`: the remainder with the sign of `b`.
    Mod,
    /// `rem(a, b)`: the remainder with the sign of `a`.
    Rem,
    Abs,
    /// -1, 0 or 1.
    Sign,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Atan2,
    Pow,
    Sqrt,
    Hypot,
    /// `log(a)` is the natural log; `log(a, b)` the log to base `b`.
    Log,
    Exp,
}

/// How `round()` rounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoundMode {
    /// To the nearest multiple; a half goes up (toward +infinity).
    Nearest,
    Up,
    Down,
    ToZero,
}

impl MathFn {
    /// The function of `args` (as many as the function takes; a missing
    /// one is NaN). Follows CSS Values 4: a division by zero is infinite,
    /// `round()` and `mod()` by 0 are NaN.
    pub fn apply(self, args: &[f32]) -> f32 {
        let a = args.first().copied().unwrap_or(f32::NAN);
        let b = args.get(1).copied().unwrap_or(f32::NAN);
        match self {
            MathFn::Mul => a * b,
            MathFn::Div => a / b,
            MathFn::Round(mode) => round(mode, a, b),
            MathFn::Mod => {
                if b == 0.0 || a.is_infinite() {
                    f32::NAN
                } else if b.is_infinite() {
                    // the same sign: a; another sign: NaN (CSS Values 4)
                    if a == 0.0 || (a > 0.0) == (b > 0.0) { a } else { f32::NAN }
                } else {
                    a - b * (a / b).floor()
                }
            }
            MathFn::Rem => {
                if b == 0.0 || a.is_infinite() {
                    f32::NAN
                } else if b.is_infinite() {
                    a
                } else {
                    a % b
                }
            }
            MathFn::Abs => a.abs(),
            MathFn::Sign => {
                if a.is_nan() || a == 0.0 {
                    a
                } else {
                    a.signum()
                }
            }
            MathFn::Sin => a.to_radians().sin(),
            MathFn::Cos => a.to_radians().cos(),
            MathFn::Tan => a.to_radians().tan(),
            MathFn::Asin => a.asin().to_degrees(),
            MathFn::Acos => a.acos().to_degrees(),
            MathFn::Atan => a.atan().to_degrees(),
            MathFn::Atan2 => a.atan2(b).to_degrees(),
            MathFn::Pow => a.powf(b),
            MathFn::Sqrt => a.sqrt(),
            MathFn::Hypot => args.iter().map(|v| v * v).sum::<f32>().sqrt(),
            MathFn::Log if args.len() > 1 => a.ln() / b.ln(),
            MathFn::Log => a.ln(),
            MathFn::Exp => a.exp(),
        }
    }
}

/// `round(mode, a, b)` as CSS Values 4 says.
fn round(mode: RoundMode, a: f32, b: f32) -> f32 {
    if b == 0.0 || (a.is_infinite() && b.is_infinite()) || a.is_nan() || b.is_nan() {
        return f32::NAN;
    }
    if a.is_infinite() {
        return a;
    }
    let b = b.abs();
    if b.is_infinite() {
        return match mode {
            RoundMode::Up if a > 0.0 => f32::INFINITY,
            RoundMode::Down if a < 0.0 => f32::NEG_INFINITY,
            _ => 0.0_f32.copysign(a),
        };
    }
    let k = a / b;
    let n = match mode {
        // (a half goes up, as in CSS: round(-2.5) is -2)
        RoundMode::Nearest => (k + 0.5).floor(),
        RoundMode::Up => k.ceil(),
        RoundMode::Down => k.floor(),
        RoundMode::ToZero => k.trunc(),
    };
    n * b
}

/// The largest length a math function gives: an infinite result
/// (`calc(infinity * 1px)`) becomes this, as browsers clamp it.
pub const MATH_MAX: f32 = 3.355_443_2e7;

/// The value of a whole math expression: NaN is 0 and infinity is
/// clamped to [`MATH_MAX`] (CSS Values 4: what a top-level calculation
/// does).
pub fn finish(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(-MATH_MAX, MATH_MAX) }
}

impl DimExpr {
    /// The length in px when 100% is `base`.
    pub fn eval(&self, base: f32) -> f32 {
        let all = |list: &[DimExpr], pick: fn(f32, f32) -> f32| list.iter().map(|e| e.eval(base)).reduce(pick).unwrap_or(0.0);
        match self {
            DimExpr::Linear(percent, px) => base * percent / 100.0 + px,
            DimExpr::Min(list) => all(list, f32::min),
            DimExpr::Max(list) => all(list, f32::max),
            // as in CSS: the minimum wins over the maximum
            DimExpr::Clamp(c) => c[1].eval(base).min(c[2].eval(base)).max(c[0].eval(base)),
            DimExpr::Sum(list) => list.iter().map(|e| e.eval(base)).sum(),
            DimExpr::Scale(k, e) => k * e.eval(base),
            DimExpr::Fn(f, args) => {
                let mut values = [0.0f32; 4];
                if args.len() <= values.len() {
                    for (v, e) in values.iter_mut().zip(args) {
                        *v = e.eval(base);
                    }
                    f.apply(&values[..args.len()])
                } else {
                    f.apply(&args.iter().map(|e| e.eval(base)).collect::<Vec<f32>>())
                }
            }
        }
    }

    /// True when the value does not depend on the base.
    fn is_px(&self) -> bool {
        match self {
            DimExpr::Linear(percent, _) => *percent == 0.0,
            DimExpr::Min(l) | DimExpr::Max(l) | DimExpr::Sum(l) => l.iter().all(DimExpr::is_px),
            DimExpr::Clamp(c) => c.iter().all(DimExpr::is_px),
            DimExpr::Scale(_, e) => e.is_px(),
            DimExpr::Fn(_, l) => l.iter().all(DimExpr::is_px),
        }
    }

    /// The same expression in its simplest form: sums and scales of linear
    /// parts become one linear part, and anything without a percentage
    /// becomes px.
    pub fn simplify(self) -> DimExpr {
        if self.is_px() {
            return DimExpr::Linear(0.0, finish(self.eval(0.0)));
        }
        match self {
            DimExpr::Sum(list) => {
                let list: Vec<DimExpr> = list.into_iter().map(DimExpr::simplify).collect();
                let mut sum = (0.0, 0.0);
                for e in &list {
                    match e {
                        DimExpr::Linear(p, v) => sum = (sum.0 + p, sum.1 + v),
                        _ => return DimExpr::Sum(list),
                    }
                }
                DimExpr::Linear(sum.0, sum.1)
            }
            DimExpr::Scale(k, e) => match e.simplify() {
                DimExpr::Linear(p, v) => DimExpr::Linear(k * p, k * v),
                e => DimExpr::Scale(k, Box::new(e)),
            },
            DimExpr::Min(l) => DimExpr::Min(l.into_iter().map(DimExpr::simplify).collect()),
            DimExpr::Max(l) => DimExpr::Max(l.into_iter().map(DimExpr::simplify).collect()),
            DimExpr::Clamp(c) => DimExpr::Clamp(Box::new(c.map(DimExpr::simplify))),
            DimExpr::Fn(f, l) => DimExpr::Fn(f, l.into_iter().map(DimExpr::simplify).collect()),
            e => e,
        }
    }

    /// The dimension for this expression: px, percent or calc when it is
    /// that simple, else an entry of the table.
    pub fn dimension(self) -> Dimension {
        match self.simplify() {
            DimExpr::Linear(percent, px) => Dimension::from_linear(percent, px),
            e => Dimension::Expr(intern(e)),
        }
    }
}

#[derive(Default)]
struct Table {
    list: Vec<DimExpr>,
    /// The number of each expression, by its debug text (floats have no `Hash`).
    by_text: HashMap<String, u32>,
}

static TABLE: RwLock<Option<Table>> = RwLock::new(None);

impl Table {
    fn intern(&mut self, e: DimExpr) -> u32 {
        let text = format!("{e:?}");
        if let Some(&id) = self.by_text.get(&text) {
            return id;
        }
        let id = self.list.len() as u32;
        self.list.push(e);
        self.by_text.insert(text, id);
        id
    }

    fn eval(&self, id: u32, base: f32) -> Option<f32> {
        Some(finish(self.list.get(id as usize)?.eval(base)))
    }
}

fn intern(e: DimExpr) -> u32 {
    TABLE.write().unwrap_or_else(|p| p.into_inner()).get_or_insert_default().intern(e)
}

/// The value of expression `id` when 100% is `base` (`None`: no such
/// entry).
pub fn eval(id: u32, base: f32) -> Option<f32> {
    TABLE.read().unwrap_or_else(|p| p.into_inner()).as_ref()?.eval(id, base)
}

/// A copy of expression `id` of the table (`None`: no such entry).
pub fn expr_of(id: u32) -> Option<DimExpr> {
    TABLE.read().unwrap_or_else(|p| p.into_inner()).as_ref()?.list.get(id as usize).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_keeps_every_expression() {
        let mut t = Table::default();
        let expr = |k: usize| DimExpr::Min(vec![DimExpr::Linear(100.0, 0.0), DimExpr::Linear(0.0, 1.0e6 + k as f32)]);
        // the first one is never used while many others are made
        let first = t.intern(DimExpr::Min(vec![DimExpr::Linear(50.0, 0.0), DimExpr::Linear(0.0, 30.0)]));
        let ids: Vec<u32> = (0..20_000).map(|k| t.intern(expr(k))).collect();
        assert_eq!(t.eval(first, 40.0), Some(20.0), "an old entry still reads its own expression");
        assert_eq!(t.eval(ids[7], 50.0), Some(50.0));
        // the same expression is the same entry, and the table does not grow
        assert_eq!((t.intern(expr(7)), t.list.len()), (ids[7], 20_001));
        assert_eq!(t.eval(20_001, 50.0), None, "no such entry");
    }
}
