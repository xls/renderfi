//! Custom properties that `@property` gives a type (`syntax: "<length>"`):
//! which values fit the type, and how a value moves from one to another
//! in a transition or in keyframes.
//!
//! The cascade (rf-markup) asks [`fits`] for every value such a property
//! gets; a value that does not fit is dropped there. A moving value is
//! read with [`Typed::parse`] and mixed with [`Typed::mix`]; the result is
//! CSS text again, which `var()` puts in the properties that use it.

use rf_core::{LenEnv, Length, LengthUnit};
use rf_markup::{Syntax, SyntaxKind, SyntaxList};

/// Does `value` fit `syntax`? (The check rf-markup is given.)
pub(crate) fn fits(syntax: &Syntax, value: &str) -> bool {
    syntax.is_universal() || Typed::parse(syntax, value, &LenEnv::default()).is_some()
}

/// One value of a typed custom property, read for mixing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Typed {
    items: Vec<Item>,
    /// A list separated by commas (else by spaces).
    commas: bool,
    /// The text it was read from.
    text: String,
}

/// One item of a [`Typed`] value.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Item {
    Number(f32),
    /// Rounded when written.
    Integer(f32),
    /// Percent and px (relative units are px at the node).
    Length(f32, f32),
    /// Degrees.
    Angle(f32),
    /// Seconds.
    Time(f32),
    /// Straight alpha 0xAARRGGBB.
    Color(u32),
    /// A value that fits but does not mix (`min()` of lengths,
    /// `currentColor`): it switches at the half.
    Fixed,
}

impl Typed {
    /// Read `value` as one of the types of `syntax` (the first that fits).
    /// `env` turns `em`, `rem` and the viewport units into px.
    pub(crate) fn parse(syntax: &Syntax, value: &str, env: &LenEnv) -> Option<Typed> {
        let value = value.trim();
        syntax.types.iter().find_map(|part| {
            let commas = part.list == SyntaxList::Commas;
            let items = match part.list {
                SyntaxList::One => vec![item(part.kind, value, env)?],
                SyntaxList::Spaces => value.split_ascii_whitespace().map(|v| item(part.kind, v, env)).collect::<Option<Vec<_>>>()?,
                SyntaxList::Commas => split_commas(value).map(|v| item(part.kind, v.trim(), env)).collect::<Option<Vec<_>>>()?,
            };
            (!items.is_empty()).then(|| Typed { items, commas, text: value.to_string() })
        })
    }

    /// The value `t` of the way from `self` to `to` (0 to 1), as CSS text.
    /// Values that cannot mix (other types, lists of other lengths)
    /// switch at the half, as CSS says.
    pub(crate) fn mix(&self, to: &Typed, t: f32) -> String {
        let pairs = (self.commas == to.commas && self.items.len() == to.items.len()).then(|| self.items.iter().zip(&to.items).map(|(a, b)| mix_item(*a, *b, t)).collect::<Option<Vec<_>>>()).flatten();
        match pairs {
            Some(items) => {
                let texts: Vec<String> = items.iter().map(|i| i.css()).collect();
                texts.join(if self.commas { ", " } else { " " })
            }
            None => if t < 0.5 { &self.text } else { &to.text }.clone(),
        }
    }
}

/// Split on commas outside parentheses.
fn split_commas(s: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0i32;
    s.split(move |c| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        c == ',' && depth == 0
    })
}

/// A number followed by one of `units` (name, factor to the base unit).
fn with_unit(v: &str, units: &[(&str, f32)]) -> Option<f32> {
    let lower = v.to_ascii_lowercase();
    let n = units.iter().find_map(|(u, k)| lower.strip_suffix(u).and_then(|n| n.parse::<f32>().ok()).map(|n| n * k));
    // (a zero needs no unit)
    n.or_else(|| (v.parse::<f32>().ok() == Some(0.0)).then_some(0.0)).filter(|n| n.is_finite())
}

const ANGLES: [(&str, f32); 4] = [("deg", 1.0), ("grad", 0.9), ("rad", 180.0 / std::f32::consts::PI), ("turn", 360.0)];
const TIMES: [(&str, f32); 2] = [("ms", 0.001), ("s", 1.0)];

fn item(kind: SyntaxKind, v: &str, env: &LenEnv) -> Option<Item> {
    Some(match kind {
        SyntaxKind::Number => Item::Number(v.parse::<f32>().ok().filter(|n| n.is_finite())?),
        SyntaxKind::Integer => Item::Integer(v.parse::<i64>().ok()? as f32),
        SyntaxKind::Angle => Item::Angle(with_unit(v, &ANGLES)?),
        SyntaxKind::Time => Item::Time(with_unit(v, &TIMES)?),
        SyntaxKind::Color if v.eq_ignore_ascii_case("currentcolor") => Item::Fixed,
        SyntaxKind::Color => Item::Color(rf_core::value::parse_color(v)?),
        SyntaxKind::Percentage => Item::Length(v.strip_suffix('%')?.trim().parse::<f32>().ok().filter(|n| n.is_finite())?, 0.0),
        SyntaxKind::Length | SyntaxKind::LengthPercentage => {
            let l = Length::parse(v)?;
            let percent = matches!(l.unit, LengthUnit::Percent | LengthUnit::Calc) || (l.unit == LengthUnit::Expr && v.contains('%'));
            if !l.is_number() || (percent && kind == SyntaxKind::Length) {
                return None;
            }
            match l.resolve(env) {
                rf_layout::Dimension::Px(px) => Item::Length(0.0, px),
                rf_layout::Dimension::Percent(p) => Item::Length(p, 0.0),
                rf_layout::Dimension::Calc(p, px) => Item::Length(p, px),
                _ => Item::Fixed,
            }
        }
    })
}

fn mix_item(a: Item, b: Item, t: f32) -> Option<Item> {
    let l = |x: f32, y: f32| x + (y - x) * t;
    Some(match (a, b) {
        (Item::Number(x), Item::Number(y)) => Item::Number(l(x, y)),
        (Item::Integer(x), Item::Integer(y)) => Item::Integer(l(x, y)),
        (Item::Length(p0, x0), Item::Length(p1, x1)) => Item::Length(l(p0, p1), l(x0, x1)),
        (Item::Angle(x), Item::Angle(y)) => Item::Angle(l(x, y)),
        (Item::Time(x), Item::Time(y)) => Item::Time(l(x, y)),
        (Item::Color(x), Item::Color(y)) => Item::Color(crate::animate::lerp_color(x, y, t)),
        _ => return None,
    })
}

impl Item {
    fn css(self) -> String {
        match self {
            Item::Number(n) => format!("{n}"),
            Item::Integer(n) => format!("{}", n.round() as i64),
            Item::Length(0.0, px) => format!("{px}px"),
            Item::Length(p, 0.0) => format!("{p}%"),
            Item::Length(p, px) if px < 0.0 => format!("calc({p}% - {}px)", -px),
            Item::Length(p, px) => format!("calc({p}% + {px}px)"),
            Item::Angle(d) => format!("{d}deg"),
            Item::Time(s) => format!("{s}s"),
            Item::Color(c) => format!("#{:06x}{:02x}", c & 0xFF_FFFF, c >> 24),
            Item::Fixed => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syntax(s: &str) -> Syntax {
        let (sheet, d) = rf_markup::parse_stylesheet_partial(&format!("@property --x {{ syntax: '{s}'; inherits: true; initial-value: 0 }}"));
        assert!(d.is_empty() || s == "*", "{d:?}");
        sheet.properties.first().map(|p| p.types.clone()).unwrap_or_default()
    }

    #[test]
    fn values_fit_their_syntax() {
        let length = syntax("<length>");
        assert!(fits(&length, "4px") && fits(&length, "2em") && fits(&length, "0") && fits(&length, "calc(1em + 2px)") && fits(&length, "12"));
        assert!(!fits(&length, "50%") && !fits(&length, "red") && !fits(&length, "calc(50% + 2px)") && !fits(&length, "auto"));
        let lp = syntax("<length-percentage>");
        assert!(fits(&lp, "50%") && fits(&lp, "calc(50% - 2px)") && fits(&lp, "3px"));
        assert!(fits(&syntax("<color>"), "rebeccapurple") && fits(&syntax("<color>"), "currentColor") && !fits(&syntax("<color>"), "3px"));
        assert!(fits(&syntax("<angle>"), "0.25turn") && fits(&syntax("<angle>"), "0") && !fits(&syntax("<angle>"), "10"));
        assert!(fits(&syntax("<integer>"), "3") && !fits(&syntax("<integer>"), "3.5"));
        assert!(fits(&syntax("<number>"), "3.5") && fits(&syntax("<percentage>"), "30%") && !fits(&syntax("<percentage>"), "30"));
        assert!(fits(&syntax("<time>"), "200ms") && !fits(&syntax("<time>"), "200"));
        let alt = syntax("<color> | <length>+");
        assert!(fits(&alt, "red") && fits(&alt, "1px 2px 3px") && !fits(&alt, "red blue"));
        assert!(fits(&syntax("<color>#"), "red, rgb(0, 0, 255)") && !fits(&syntax("<color>#"), "red blue"));
        assert!(fits(&syntax("*"), "anything at all"));
    }

    #[test]
    fn values_mix() {
        let env = LenEnv::new(10.0, 16.0, (800.0, 600.0));
        let mix = |s: &str, a: &str, b: &str, t: f32| {
            let s = syntax(s);
            Typed::parse(&s, a, &env).unwrap().mix(&Typed::parse(&s, b, &env).unwrap(), t)
        };
        assert_eq!(mix("<angle>", "0deg", "0.5turn", 0.25), "45deg");
        assert_eq!(mix("<length>", "2em", "40px", 0.5), "30px", "em is the font size of the node");
        assert_eq!(mix("<length-percentage>", "0%", "10px", 0.5), "5px");
        assert_eq!(mix("<length-percentage>", "20%", "10px", 0.5), "calc(10% + 5px)");
        assert_eq!(mix("<color>", "#000000", "#ffffff", 0.5), "#808080ff");
        assert_eq!(mix("<integer>", "1", "4", 0.5), "3");
        assert_eq!(mix("<number>", "1", "2", 0.25), "1.25");
        assert_eq!(mix("<time>", "1s", "500ms", 0.5), "0.75s");
        assert_eq!(mix("<length>+", "1px 2px", "3px 4px", 0.5), "2px 3px");
        assert_eq!(mix("<length>+", "1px 2px", "3px", 0.4), "1px 2px", "lists of other lengths switch at the half");
        assert_eq!(mix("<length>+", "1px 2px", "3px", 0.5), "3px");
        assert_eq!(mix("<color> | <length>", "red", "3px", 0.6), "3px");
    }
}
