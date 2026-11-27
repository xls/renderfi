//! Lengths that are not a plain sum of percent and px: `min()`, `max()`
//! and `clamp()` with a percentage inside. A [`Dimension::Expr`] names one
//! by its number in a table shared by the whole program, so `Dimension`
//! stays small and `Copy`. Styles that use no such length never come here.
//!
//! The table holds at most [`CAPACITY`] expressions. A full table makes
//! room by dropping the one used least recently (to lay out or to make a
//! style): an app has a handful, but a window that is resized again and
//! again makes a new one for each width (`min(90vw, 100%)`). A number
//! names an entry and the version of its slot, so a number from a dropped
//! entry never reads another expression: it reads as nothing (`auto`).

use crate::Dimension;
use std::collections::HashMap;
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};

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

/// The most expressions the table holds.
pub const CAPACITY: usize = 4096;
/// The low bits of a number are the slot, the others its version.
const SLOT_BITS: u32 = 12;
const _: () = assert!(CAPACITY == 1 << SLOT_BITS);

struct Entry {
    expr: DimExpr,
    /// The debug text (floats have no `Hash`).
    text: String,
    /// The number of this entry: slot and version.
    id: u32,
    /// When it was last used (a tick of `CLOCK`).
    used: AtomicU64,
}

#[derive(Default)]
struct Table {
    list: Vec<Entry>,
    by_text: HashMap<String, u32>,
}

static TABLE: RwLock<Option<Table>> = RwLock::new(None);
static CLOCK: AtomicU64 = AtomicU64::new(0);

fn tick() -> u64 {
    CLOCK.fetch_add(1, Ordering::Relaxed)
}

impl Table {
    fn intern(&mut self, e: DimExpr) -> u32 {
        let text = format!("{e:?}");
        if let Some(&id) = self.by_text.get(&text) {
            self.list[(id as usize) & (CAPACITY - 1)].used.store(tick(), Ordering::Relaxed);
            return id;
        }
        let used = AtomicU64::new(tick());
        if self.list.len() < CAPACITY {
            let id = self.list.len() as u32;
            self.list.push(Entry { expr: e, text: text.clone(), id, used });
            self.by_text.insert(text, id);
            return id;
        }
        // full: the slot used least recently gets the next version
        let slot = (0..CAPACITY).min_by_key(|&k| self.list[k].used.load(Ordering::Relaxed)).unwrap_or(0);
        let old = &self.list[slot];
        self.by_text.remove(&old.text);
        let id = (old.id >> SLOT_BITS).wrapping_add(1) << SLOT_BITS | slot as u32;
        self.list[slot] = Entry { expr: e, text: text.clone(), id, used };
        self.by_text.insert(text, id);
        id
    }

    fn eval(&self, id: u32, base: f32) -> Option<f32> {
        let e = self.list.get((id as usize) & (CAPACITY - 1)).filter(|e| e.id == id)?;
        e.used.store(tick(), Ordering::Relaxed);
        Some(e.expr.eval(base))
    }
}

fn intern(e: DimExpr) -> u32 {
    TABLE.write().unwrap_or_else(|p| p.into_inner()).get_or_insert_default().intern(e)
}

/// The value of expression `id` when 100% is `base` (`None`: no such
/// entry, or one that was dropped).
pub(crate) fn eval(id: u32, base: f32) -> Option<f32> {
    TABLE.read().unwrap_or_else(|p| p.into_inner()).as_ref()?.eval(id, base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_drops_the_expression_used_least_recently() {
        let mut t = Table::default();
        let expr = |k: usize| DimExpr::Min(vec![DimExpr::Linear(100.0, 0.0), DimExpr::Linear(0.0, 1.0e6 + k as f32)]);
        let keep = t.intern(expr(0));
        let gone = t.intern(expr(1));
        // many more than fit; the first one is used all the time
        for k in 2..CAPACITY * 2 {
            t.intern(expr(k));
            assert_eq!(t.eval(keep, 50.0), Some(50.0));
        }
        assert_eq!(t.list.len(), CAPACITY);
        assert_eq!(t.eval(gone, 50.0), None, "dropped: it reads as nothing, not as another expression");
        let again = t.intern(expr(1));
        assert_ne!(again, gone, "made again, it has a new number");
        assert_eq!((t.eval(again, 50.0), t.intern(expr(1))), (Some(50.0), again));
    }
}
