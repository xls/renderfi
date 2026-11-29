//! Relative time (Intl.RelativeTimeFormat): "in 3 days", "2 hours ago",
//! and with `numeric: "auto"` "yesterday", "next week".

use crate::generated as g;
use crate::number::NumberOptions;
use crate::options::Options;
use crate::plural::PluralType;
use crate::{Locale, Width};

/// The unit of a relative time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelativeUnit {
    Year,
    Quarter,
    Month,
    Week,
    Day,
    Hour,
    Minute,
    Second,
}

impl RelativeUnit {
    /// `"day"` or `"days"` (as Intl takes both).
    pub fn parse(s: &str) -> Option<RelativeUnit> {
        let s = s.strip_suffix('s').unwrap_or(s);
        Some(match s {
            "year" => RelativeUnit::Year,
            "quarter" => RelativeUnit::Quarter,
            "month" => RelativeUnit::Month,
            "week" => RelativeUnit::Week,
            "day" => RelativeUnit::Day,
            "hour" => RelativeUnit::Hour,
            "minute" => RelativeUnit::Minute,
            "second" => RelativeUnit::Second,
            _ => return None,
        })
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// The options of Intl.RelativeTimeFormat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RelativeOptions {
    /// `numeric: "auto"`: "yesterday" for -1 day (else "1 day ago").
    pub auto: bool,
    /// `style`: long ("in 3 months"), short ("in 3 mo."), narrow.
    pub style: Width,
}

impl Default for RelativeOptions {
    fn default() -> Self {
        RelativeOptions { auto: false, style: Width::Long }
    }
}

impl RelativeOptions {
    pub fn from_options(o: &Options) -> Result<RelativeOptions, String> {
        Ok(RelativeOptions { auto: o.choice("numeric", &[("always", false), ("auto", true)])?.unwrap_or(false), style: o.choice("style", Width::NAMES)?.unwrap_or(Width::Long) })
    }
}

impl Locale {
    /// `Intl.RelativeTimeFormat(locale, options).format(value, unit)`.
    pub fn format_relative(&self, value: f64, unit: RelativeUnit, o: &RelativeOptions) -> String {
        let w = match o.style {
            Width::Long => 0,
            Width::Short => 1,
            Width::Narrow => 2,
        };
        let key = g::REL_BASE + 3 * unit.index() + w;
        if o.auto && value.fract() == 0.0 && value.abs() <= 2.0 {
            let name = if value == 0.0 && value.is_sign_negative() { "0".to_string() } else { format!("{}", value as i64) };
            if let Some(text) = self.entry(key, &name) {
                return text.to_string();
            }
        }
        let past = value < 0.0 || (value == 0.0 && value.is_sign_negative());
        let n = value.abs();
        let number = self.format_number(n, &NumberOptions::default());
        let plural = self.plural_of(&crate::plural::Operands::from_f64((n * 1000.0).round() / 1000.0), PluralType::Cardinal);
        let dir = if past { "p" } else { "f" };
        let pat = self.entry(key, &format!("{dir}.{}", plural.name())).or_else(|| self.entry(key, &format!("{dir}.other"))).unwrap_or("{0}");
        pat.replace("{0}", &number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(tag: &str, v: f64, unit: &str, opts: &str) -> String {
        let o = RelativeOptions::from_options(&Options::parse(opts).unwrap()).unwrap();
        Locale::new(tag).format_relative(v, RelativeUnit::parse(unit).unwrap(), &o)
    }

    #[test]
    fn english() {
        assert_eq!(r("en", -3.0, "day", ""), "3 days ago");
        assert_eq!(r("en", 2.0, "hours", ""), "in 2 hours");
        assert_eq!(r("en", 1.0, "day", ""), "in 1 day");
        assert_eq!(r("en", -1.0, "day", "{numeric: 'auto'}"), "yesterday");
        assert_eq!(r("en", 1.0, "week", "{numeric: 'auto'}"), "next week");
        assert_eq!(r("en", 0.0, "year", "{numeric: 'auto'}"), "this year");
        assert_eq!(r("en", -0.0, "second", ""), "0 seconds ago");
        assert_eq!(r("en", 1000.0, "day", ""), "in 1,000 days");
        assert_eq!(r("en", 3.0, "month", "{style: 'short'}"), "in 3 mo.");
    }
}
