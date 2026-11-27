//! Lengths that are not a plain sum of percent and px: `min()`, `max()`
//! and `clamp()` with a percentage inside. A [`Dimension::Expr`] names one
//! by its number in a table shared by the whole program, so `Dimension`
//! stays small and `Copy`. Styles that use no such length never come here.
//!
//! The table only grows: one entry per different expression. An app has a
//! handful (a new one appears when, say, `min(90vw, 100%)` meets a new
//! window width).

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
        }
    }

    /// True when the value does not depend on the base.
    fn is_px(&self) -> bool {
        match self {
            DimExpr::Linear(percent, _) => *percent == 0.0,
            DimExpr::Min(l) | DimExpr::Max(l) | DimExpr::Sum(l) => l.iter().all(DimExpr::is_px),
            DimExpr::Clamp(c) => c.iter().all(DimExpr::is_px),
            DimExpr::Scale(_, e) => e.is_px(),
        }
    }

    /// The same expression in its simplest form: sums and scales of linear
    /// parts become one linear part, and anything without a percentage
    /// becomes px.
    pub fn simplify(self) -> DimExpr {
        if self.is_px() {
            return DimExpr::Linear(0.0, self.eval(0.0));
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
    /// The debug text of each expression (floats have no `Hash`).
    by_text: HashMap<String, u32>,
}

static TABLE: RwLock<Option<Table>> = RwLock::new(None);

fn intern(e: DimExpr) -> u32 {
    let text = format!("{e:?}");
    let mut guard = TABLE.write().unwrap_or_else(|p| p.into_inner());
    let table = guard.get_or_insert_default();
    if let Some(&id) = table.by_text.get(&text) {
        return id;
    }
    let id = table.list.len() as u32;
    table.list.push(e);
    table.by_text.insert(text, id);
    id
}

/// The value of expression `id` when 100% is `base` (`None`: no such entry).
pub(crate) fn eval(id: u32, base: f32) -> Option<f32> {
    let guard = TABLE.read().unwrap_or_else(|p| p.into_inner());
    guard.as_ref()?.list.get(id as usize).map(|e| e.eval(base))
}
