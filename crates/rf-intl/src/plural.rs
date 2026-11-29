//! Plural rules (Intl.PluralRules): which form a number takes in a
//! language: `one`, `few`, `other`...
//!
//! The rules are CLDR's, kept as text (`one: i = 1 and v = 0`) and read
//! when a number is checked.

use crate::Locale;
use crate::decimal::Decimal;
use crate::generated as g;

/// A plural form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluralCategory {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl PluralCategory {
    pub const ALL: [PluralCategory; 6] = [PluralCategory::Zero, PluralCategory::One, PluralCategory::Two, PluralCategory::Few, PluralCategory::Many, PluralCategory::Other];

    /// `"one"`, `"few"`... as Intl.PluralRules gives them.
    pub fn name(self) -> &'static str {
        match self {
            PluralCategory::Zero => "zero",
            PluralCategory::One => "one",
            PluralCategory::Two => "two",
            PluralCategory::Few => "few",
            PluralCategory::Many => "many",
            PluralCategory::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<PluralCategory> {
        PluralCategory::ALL.into_iter().find(|c| c.name() == s)
    }
}

/// Cardinal (`1 file`, `2 files`) or ordinal (`1st`, `2nd`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PluralType {
    #[default]
    Cardinal,
    Ordinal,
}

/// The numbers a rule looks at (CLDR's operands) of a number as it is written.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Operands {
    /// The absolute value.
    n: f64,
    /// The whole part.
    i: f64,
    /// Digits after the point, with zeros at the end / without.
    v: f64,
    w: f64,
    /// The digits after the point as a whole number, with / without zeros at the end.
    f: f64,
    t: f64,
    /// The exponent of compact notation (`1.2M`: 6).
    e: f64,
}

impl Operands {
    /// The operands of a number written with `frac` digits after the
    /// point (the zeros at the end count for `v` and `f`).
    pub fn of(d: &Decimal, frac_shown: usize, exponent: i32) -> Operands {
        let (int, frac) = d.to_parts(1, frac_shown);
        let trimmed = frac.trim_end_matches('0');
        let num = |s: &str| if s.is_empty() { 0.0 } else { s.parse::<f64>().unwrap_or(0.0) };
        let i = num(&int);
        Operands { n: i + num(&format!("0.{frac}0")), i, v: frac.len() as f64, w: trimmed.len() as f64, f: num(&frac), t: num(trimmed), e: f64::from(exponent) }
    }

    pub fn from_f64(x: f64) -> Operands {
        let d = Decimal::from_f64(x);
        let frac = d.fraction_len();
        Operands::of(&d, frac, 0)
    }
}

fn rules_for(lang: &str, region: &str, kind: PluralType) -> &'static str {
    let table = match kind {
        PluralType::Cardinal => g::CARDINAL,
        PluralType::Ordinal => g::ORDINAL,
    };
    let with_region = format!("{lang}-{region}");
    table.iter().find(|(l, _)| *l == with_region).or_else(|| table.iter().find(|(l, _)| *l == lang)).map_or("", |(_, r)| r)
}

impl Locale {
    /// The plural form of `n` (Intl.PluralRules `select`), written as
    /// JavaScript writes the number (`1.0` is `1`).
    pub fn plural(&self, n: f64, kind: PluralType) -> PluralCategory {
        self.plural_of(&Operands::from_f64(n), kind)
    }

    pub(crate) fn plural_of(&self, ops: &Operands, kind: PluralType) -> PluralCategory {
        let rules = rules_for(self.language(), self.region(), kind);
        for rule in rules.split("; ") {
            let Some((cat, cond)) = rule.split_once(": ") else { continue };
            if eval(cond, ops) {
                return PluralCategory::parse(cat).unwrap_or(PluralCategory::Other);
            }
        }
        PluralCategory::Other
    }

    /// The forms the language has (`pluralCategories` of resolvedOptions), `other` last.
    pub fn plural_categories(&self, kind: PluralType) -> Vec<PluralCategory> {
        let rules = rules_for(self.language(), self.region(), kind);
        let mut out: Vec<PluralCategory> = rules.split("; ").filter_map(|r| PluralCategory::parse(r.split_once(": ")?.0)).collect();
        out.push(PluralCategory::Other);
        out
    }
}

/// `a or b`, `a and b`, `x % 10 = 1..4, 7`, `x != 1`.
fn eval(cond: &str, o: &Operands) -> bool {
    cond.split(" or ").any(|and| and.split(" and ").all(|rel| relation(rel.trim(), o)))
}

fn relation(rel: &str, o: &Operands) -> bool {
    let (lhs, rhs, negate) = if let Some((l, r)) = rel.split_once("!=") {
        (l, r, true)
    } else if let Some((l, r)) = rel.split_once('=') {
        (l, r, false)
    } else {
        return false;
    };
    let lhs = lhs.trim();
    let (name, modulo) = match lhs.split_once('%') {
        Some((n, m)) => (n.trim(), m.trim().parse::<f64>().ok()),
        None => (lhs, None),
    };
    let mut x = match name {
        "n" => o.n,
        "i" => o.i,
        "v" => o.v,
        "w" => o.w,
        "f" => o.f,
        "t" => o.t,
        "c" | "e" => o.e,
        _ => return false,
    };
    if let Some(m) = modulo {
        x %= m;
    }
    let hit = rhs.split(',').any(|item| {
        let item = item.trim();
        match item.split_once("..") {
            Some((a, b)) => {
                let (a, b) = (a.trim().parse::<f64>().unwrap_or(f64::NAN), b.trim().parse::<f64>().unwrap_or(f64::NAN));
                x.fract() == 0.0 && x >= a && x <= b
            }
            None => item.parse::<f64>().is_ok_and(|v| v == x),
        }
    });
    hit != negate
}

#[cfg(test)]
mod tests {
    use super::*;
    use PluralCategory::*;

    #[test]
    fn english() {
        let en = Locale::new("en");
        assert_eq!(en.plural(1.0, PluralType::Cardinal), One);
        assert_eq!(en.plural(0.0, PluralType::Cardinal), Other);
        assert_eq!(en.plural(1.5, PluralType::Cardinal), Other);
        let ord: Vec<&str> = [1.0, 2.0, 3.0, 4.0, 11.0, 12.0, 13.0, 21.0, 22.0, 23.0, 101.0, 111.0].iter().map(|&n| en.plural(n, PluralType::Ordinal).name()).collect();
        assert_eq!(ord, ["one", "two", "few", "other", "other", "other", "other", "one", "two", "few", "one", "other"]);
        assert_eq!(en.plural_categories(PluralType::Cardinal), [One, Other]);
    }

    // Expected values from Intl.PluralRules (Node 26, ICU 78, CLDR 48).
    #[cfg(feature = "locales")]
    #[test]
    fn per_locale() {
        let check = |tag: &str, kind: PluralType, cases: &[(f64, PluralCategory)]| {
            let l = Locale::new(tag);
            for &(n, want) in cases {
                assert_eq!(l.plural(n, kind), want, "{tag} {n} {kind:?}");
            }
        };
        use PluralType::*;
        check("de", Cardinal, &[(1.0, One), (0.0, Other), (2.0, Other), (1.5, Other)]);
        check("fr", Cardinal, &[(0.0, One), (1.0, One), (1.5, One), (2.0, Other), (1e6, Many)]);
        check("ru", Cardinal, &[(1.0, One), (2.0, Few), (5.0, Many), (11.0, Many), (21.0, One), (22.0, Few), (1.5, Other)]);
        check("uk", Cardinal, &[(1.0, One), (3.0, Few), (7.0, Many), (0.5, Other)]);
        check("pl", Cardinal, &[(1.0, One), (2.0, Few), (5.0, Many), (22.0, Few), (25.0, Many), (1.5, Other)]);
        check("cs", Cardinal, &[(1.0, One), (3.0, Few), (5.0, Other), (1.5, Many)]);
        check("ar", Cardinal, &[(0.0, Zero), (1.0, One), (2.0, Two), (3.0, Few), (11.0, Many), (100.0, Other), (103.0, Few)]);
        check("he", Cardinal, &[(1.0, One), (2.0, Two), (3.0, Other), (20.0, Other)]);
        check("ja", Cardinal, &[(1.0, Other), (2.0, Other)]);
        check("pt", Cardinal, &[(0.0, One), (1.0, One), (2.0, Other), (1e6, Many)]);
        check("pt-PT", Cardinal, &[(0.0, Other), (1.0, One), (2.0, Other)]);
        check("hi", Cardinal, &[(0.0, One), (1.0, One), (2.0, Other)]);
        check("fr", Ordinal, &[(1.0, One), (2.0, Other)]);
        check("it", Ordinal, &[(8.0, Many), (11.0, Many), (80.0, Many), (800.0, Many), (1.0, Other)]);
        check("sv", Ordinal, &[(1.0, One), (2.0, One), (3.0, Other), (11.0, Other), (21.0, One)]);
        check("es", Cardinal, &[(1.0, One), (2.0, Other), (1e6, Many)]);
    }
}
