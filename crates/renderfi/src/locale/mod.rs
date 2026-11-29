//! Numbers and dates as a language writes them.
//!
//! A [`Locale`] is read from `locale.*` lines of the active language table:
//!
//! ```text
//! locale.decimal = ,
//! locale.group = .
//! locale.date = dd.MM.yyyy
//! locale.time = HH:mm
//! locale.months = Januar, Februar, März, ...
//! ```
//!
//! Every key is optional; a missing one keeps the English default (see
//! [`Locale::ENGLISH`]). A value in double quotes keeps its spaces
//! (`locale.group = " "`).
//!
//! Text uses it through placeholders: `{n:number:2}` in a text or a
//! translation, with `text-args="n=1234.5"`, shows `1,234.50` in English
//! and `1.234,50` in German (see [`fill`]). Code uses it through
//! `Ui::locale()`.
//!
//! The calendar math (no time zones) is in [`date`]; date pickers use it too.

pub mod date;

pub use date::{Date, DateTime, Time, Weekday, days_in_month, is_leap_year};

use std::borrow::Cow;
use std::collections::HashMap;

/// How many digits a number shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Digits {
    /// Up to 3 digits after the point, without trailing zeros (`1.5`, `2`, `0.333`).
    Auto,
    /// Exactly this many digits after the point (`Fixed(2)`: `1.50`).
    Fixed(u8),
    /// At most this many significant digits, without trailing zeros
    /// (`Significant(3)`: `1235` -> `1,240`, `0.012345` -> `0.0123`).
    Significant(u8),
}

impl Digits {
    /// Read a placeholder argument: `""` is Auto, `"2"` Fixed(2), `"~3"`
    /// Significant(3). None for anything else.
    pub fn parse(s: &str) -> Option<Digits> {
        let s = s.trim();
        if s.is_empty() {
            return Some(Digits::Auto);
        }
        match s.strip_prefix('~') {
            Some(n) => n.parse().ok().filter(|&n| n > 0).map(Digits::Significant),
            None => s.parse().ok().map(Digits::Fixed),
        }
    }
}

/// How a language writes numbers and dates. Borrowed from a language
/// table, so making one costs a few lookups and no allocation.
#[derive(Clone, Copy, Debug)]
pub struct Locale<'a> {
    /// Between the whole part and the fraction: "." or ",".
    pub decimal: &'a str,
    /// Between groups of digits: ",", ".", " " or "" (no grouping).
    pub group: &'a str,
    /// Digits per group (3).
    pub group_size: usize,
    /// The currency symbol ("$", "€").
    pub currency: &'a str,
    /// Where the symbol goes: `¤` is the symbol and `#` the number ("¤#", "# ¤").
    pub currency_format: &'a str,
    /// Where the percent sign goes: `#` is the number ("#%", "# %").
    pub percent_format: &'a str,
    /// The date pattern (see [`Locale::format_date`]).
    pub date: &'a str,
    /// The time pattern.
    pub time: &'a str,
    /// The pattern for a date with a time.
    pub datetime: &'a str,
    /// The first day of the week in calendars (`locale.first-day`: 1 is
    /// Monday ... 7 is Sunday, as in ISO 8601).
    pub first_day: Weekday,
    months: &'a str,
    months_short: &'a str,
    months_alone: &'a str,
    months_alone_short: &'a str,
    days: &'a str,
    days_short: &'a str,
    days_min: &'a str,
    am: &'a str,
    pm: &'a str,
}

impl Default for Locale<'_> {
    fn default() -> Self {
        Locale::ENGLISH
    }
}

impl<'a> Locale<'a> {
    /// The defaults: English with ISO dates and a 24-hour clock.
    pub const ENGLISH: Locale<'static> = Locale {
        decimal: ".",
        group: ",",
        group_size: 3,
        currency: "$",
        currency_format: "¤#",
        percent_format: "#%",
        date: "yyyy-MM-dd",
        time: "HH:mm",
        datetime: "yyyy-MM-dd HH:mm",
        first_day: Weekday::Mon,
        months: "January, February, March, April, May, June, July, August, September, October, November, December",
        months_short: "Jan, Feb, Mar, Apr, May, Jun, Jul, Aug, Sep, Oct, Nov, Dec",
        months_alone: "January, February, March, April, May, June, July, August, September, October, November, December",
        months_alone_short: "Jan, Feb, Mar, Apr, May, Jun, Jul, Aug, Sep, Oct, Nov, Dec",
        days: "Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday",
        days_short: "Mon, Tue, Wed, Thu, Fri, Sat, Sun",
        days_min: "Mon, Tue, Wed, Thu, Fri, Sat, Sun",
        am: "AM",
        pm: "PM",
    };

    /// Read the `locale.*` keys of a language table. Missing keys keep the
    /// English defaults.
    pub fn from_table(table: &'a HashMap<String, String>) -> Locale<'a> {
        let e = Locale::ENGLISH;
        let get = |key: &str, default: &'a str| -> &'a str {
            match table.get(key) {
                // "..." keeps spaces that the language file would trim
                Some(v) => v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v),
                None => default,
            }
        };
        let num = |key: &str, default: usize| table.get(key).and_then(|v| v.trim().parse().ok()).unwrap_or(default);
        Locale {
            decimal: get("locale.decimal", e.decimal),
            group: get("locale.group", e.group),
            group_size: num("locale.group-size", e.group_size).max(1),
            currency: get("locale.currency", e.currency),
            currency_format: get("locale.currency-format", e.currency_format),
            percent_format: get("locale.percent-format", e.percent_format),
            date: get("locale.date", e.date),
            time: get("locale.time", e.time),
            datetime: get("locale.datetime", e.datetime),
            first_day: Weekday::from_number(num("locale.first-day", 1) as u32),
            months: get("locale.months", e.months),
            months_short: get("locale.months-short", e.months_short),
            // (a table that has only the names inside a date uses them alone too)
            months_alone: get("locale.months-standalone", get("locale.months", e.months_alone)),
            months_alone_short: get("locale.months-standalone-short", get("locale.months-short", e.months_alone_short)),
            days: get("locale.days", e.days),
            days_short: get("locale.days-short", e.days_short),
            days_min: get("locale.days-min", get("locale.days-short", e.days_min)),
            am: get("locale.am", e.am),
            pm: get("locale.pm", e.pm),
        }
    }

    /// The name of a month (1 to 12) inside a date, from `locale.months`
    /// or `locale.months-short`.
    pub fn month_name(&self, month: u32, short: bool) -> &'a str {
        nth(if short { self.months_short } else { self.months }, month.max(1) as usize - 1)
    }

    /// The name of a month that stands alone (a calendar's title), from
    /// `locale.months-standalone` or `locale.months-standalone-short`.
    /// Most languages write it like [`Locale::month_name`]; Russian or
    /// Polish do not (`ноябрь`, but `5 ноября`).
    pub fn month_name_alone(&self, month: u32, short: bool) -> &'a str {
        nth(if short { self.months_alone_short } else { self.months_alone }, month.max(1) as usize - 1)
    }

    /// The shortest name of a week day that still tells the days apart
    /// (the head of a calendar's column: `Mo`, Arabic `إثنين`), from
    /// `locale.days-min`, else `locale.days-short`.
    pub fn day_name_min(&self, day: Weekday) -> &'a str {
        nth(self.days_min, day.number() as usize - 1)
    }

    /// The name of a week day, from `locale.days` or `locale.days-short`
    /// (Monday first).
    pub fn day_name(&self, day: Weekday, short: bool) -> &'a str {
        nth(if short { self.days_short } else { self.days }, day.number() as usize - 1)
    }

    /// "AM" or "PM" (`locale.am`, `locale.pm`).
    pub fn am_pm(&self, pm: bool) -> &'a str {
        if pm { self.pm } else { self.am }
    }

    // ---- numbers ------------------------------------------------------------

    /// `v` with this language's separators: `1,234.5` or `1.234,5`.
    pub fn format_number(&self, v: f64, digits: Digits) -> String {
        let mut out = String::new();
        self.write_number(&mut out, v, digits, true);
        out
    }

    /// Like [`Locale::format_number`] without group separators (for fields
    /// that are edited, like a number-field).
    pub fn format_plain(&self, v: f64, digits: Digits) -> String {
        let mut out = String::new();
        self.write_number(&mut out, v, digits, false);
        out
    }

    /// `v` as a percentage: 0.25 is `25%` (`# %` in German: `25 %`).
    pub fn format_percent(&self, v: f64, digits: Digits) -> String {
        let n = self.format_number(v.abs() * 100.0, digits);
        let sign = if v < 0.0 && n.bytes().any(|b| b.is_ascii_digit() && b != b'0') { "-" } else { "" };
        format!("{sign}{}", self.percent_format.replace('#', &n))
    }

    /// `v` as money: `$1,234.50` or `1.234,50 €`. Auto digits are 2.
    pub fn format_currency(&self, v: f64, digits: Digits) -> String {
        let digits = if digits == Digits::Auto { Digits::Fixed(2) } else { digits };
        let n = self.format_number(v.abs(), digits);
        let sign = if v < 0.0 && n.bytes().any(|b| b.is_ascii_digit() && b != b'0') { "-" } else { "" };
        format!("{sign}{}", self.currency_format.replace('#', &n).replace('¤', self.currency))
    }

    /// Read a number written this way (`1.234,5` in German). Group
    /// separators are skipped; spaces around it are allowed.
    pub fn parse_number(&self, text: &str) -> Option<f64> {
        let mut s = String::with_capacity(text.len());
        let mut rest = text.trim();
        while let Some(c) = rest.chars().next() {
            if !self.group.is_empty() && rest.starts_with(self.group) {
                rest = &rest[self.group.len()..];
            } else if rest.starts_with(self.decimal) {
                s.push('.');
                rest = &rest[self.decimal.len()..];
            } else {
                s.push(if c == '−' { '-' } else { c });
                rest = &rest[c.len_utf8()..];
            }
        }
        s.parse::<f64>().ok().filter(|v| v.is_finite())
    }

    fn write_number(&self, out: &mut String, v: f64, digits: Digits, grouped: bool) {
        if !v.is_finite() {
            out.push_str(if v.is_nan() { "NaN" } else if v > 0.0 { "∞" } else { "-∞" });
            return;
        }
        let plain = plain_digits(v.abs(), digits);
        let (int, frac) = plain.split_once('.').unwrap_or((&plain, ""));
        // no "-0"
        if v < 0.0 && plain.bytes().any(|b| b.is_ascii_digit() && b != b'0') {
            out.push('-');
        }
        let group = if grouped { self.group } else { "" };
        for (i, c) in int.char_indices() {
            if i > 0 && !group.is_empty() && (int.len() - i).is_multiple_of(self.group_size) {
                out.push_str(group);
            }
            out.push(c);
        }
        if !frac.is_empty() {
            out.push_str(self.decimal);
            out.push_str(frac);
        }
    }

    // ---- dates --------------------------------------------------------------

    /// Write a date and time with a pattern. Letters stand for parts, and a
    /// longer run means a longer form:
    ///
    /// | pattern | part |
    /// |---|---|
    /// | `yyyy`, `yy` | year (`2026`, `26`) |
    /// | `M`, `MM`, `MMM`, `MMMM` | month (`3`, `03`, `Mar`, `March`) |
    /// | `LLL`, `LLLL` | the month's name when it stands alone (a calendar's title) |
    /// | `d`, `dd` | day of the month |
    /// | `EEE`, `EEEE` | day of the week (`Thu`, `Thursday`) |
    /// | `EEEEEE` | the shortest name of the day (`Th`, a calendar's column) |
    /// | `H`, `HH` | hour, 0 to 23 |
    /// | `h`, `hh` | hour, 1 to 12 |
    /// | `m`, `mm`, `s`, `ss` | minute, second |
    /// | `a` | AM or PM |
    ///
    /// Text in single quotes is written as it is (`'at'`; `''` is a quote).
    /// Other characters (`-./:, `) are written as they are. Names come from
    /// the language table.
    pub fn format_date(&self, t: &DateTime, pattern: &str) -> String {
        let mut out = String::with_capacity(pattern.len() + 8);
        let mut chars = pattern.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    out.push('\'');
                    continue;
                }
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    out.push(q);
                }
                continue;
            }
            if !matches!(c, 'y' | 'M' | 'L' | 'd' | 'E' | 'H' | 'h' | 'm' | 's' | 'a') {
                out.push(c);
                continue;
            }
            let mut n = 1;
            while chars.peek() == Some(&c) {
                chars.next();
                n += 1;
            }
            let num = |out: &mut String, v: i64, width: usize| {
                use std::fmt::Write;
                let _ = write!(out, "{v:0width$}");
            };
            let (d, t) = (t.date, t.time);
            match c {
                'y' if n == 2 => num(&mut out, i64::from(d.year).rem_euclid(100), 2),
                'y' => num(&mut out, i64::from(d.year), n),
                'M' if n >= 4 => out.push_str(self.month_name(d.month, false)),
                'M' if n == 3 => out.push_str(self.month_name(d.month, true)),
                'M' => num(&mut out, i64::from(d.month), n),
                'L' if n >= 3 => out.push_str(self.month_name_alone(d.month, n == 3)),
                'L' => num(&mut out, i64::from(d.month), n),
                'd' => num(&mut out, i64::from(d.day), n.min(2)),
                'E' if n >= 6 => out.push_str(self.day_name_min(d.weekday())),
                'E' if n >= 4 => out.push_str(self.day_name(d.weekday(), false)),
                'E' => out.push_str(self.day_name(d.weekday(), true)),
                'H' => num(&mut out, i64::from(t.hour), n.min(2)),
                'h' => num(&mut out, i64::from(t.hour12().0), n.min(2)),
                'm' => num(&mut out, i64::from(t.minute), n.min(2)),
                's' => num(&mut out, i64::from(t.second), n.min(2)),
                _ => out.push_str(self.am_pm(t.hour >= 12)),
            }
        }
        out
    }

    /// One value for a placeholder: `kind` is number, percent, currency,
    /// date, time or datetime; `arg` the digits or a date pattern. None if
    /// the kind is unknown or the value does not read as one.
    pub fn format_value(&self, value: &str, kind: &str, arg: &str) -> Option<String> {
        match kind {
            "number" | "percent" | "currency" => {
                let v: f64 = value.trim().parse().ok()?;
                let digits = Digits::parse(arg)?;
                Some(match kind {
                    "number" => self.format_number(v, digits),
                    "percent" => self.format_percent(v, digits),
                    _ => self.format_currency(v, digits),
                })
            }
            "date" | "time" | "datetime" => {
                let t = DateTime::parse(value)?;
                let pattern = match (arg.is_empty(), kind) {
                    (false, _) => arg,
                    (true, "date") => self.date,
                    (true, "time") => self.time,
                    (true, _) => self.datetime,
                };
                Some(self.format_date(&t, pattern))
            }
            _ => None,
        }
    }
}

/// The `n`th entry of a comma-separated list, trimmed ("" if missing).
fn nth(list: &str, n: usize) -> &str {
    list.split(',').nth(n).map_or("", str::trim)
}

/// `v` (not negative, finite) as ASCII digits with a '.' point.
fn plain_digits(v: f64, digits: Digits) -> String {
    // halves round away from zero (format! alone rounds 0.5 to even)
    let fixed = |n: u8| {
        let f = 10f64.powi(i32::from(n.min(15)));
        let r = (v * f).round() / f;
        format!("{:.*}", usize::from(n), if r.is_finite() { r } else { v })
    };
    match digits {
        Digits::Fixed(n) => fixed(n),
        Digits::Auto => trim_zeros(fixed(3)),
        Digits::Significant(n) => {
            if v == 0.0 {
                return "0".into();
            }
            // scientific notation rounds right: "1.24e3"
            let sci = format!("{v:.*e}", usize::from(n.max(1)) - 1);
            let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
            let exp: i32 = exp.parse().unwrap_or(0);
            let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
            let point = 1 + exp; // digits before the point
            let s = if point <= 0 {
                format!("0.{}{digits}", "0".repeat((-point) as usize))
            } else if point as usize >= digits.len() {
                format!("{digits}{}", "0".repeat(point as usize - digits.len()))
            } else {
                format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
            };
            trim_zeros(s)
        }
    }
}

/// "1.500" -> "1.5", "2.000" -> "2".
fn trim_zeros(s: String) -> String {
    if !s.contains('.') {
        return s;
    }
    let t = s.trim_end_matches('0').trim_end_matches('.');
    t.to_string()
}

/// Fill `{name}` placeholders of a text from `args` (`name=value; other=value`).
///
/// A placeholder can say how to write its value: `{name:kind}` or
/// `{name:kind:arg}`.
///
/// | placeholder | value | English | German |
/// |---|---|---|---|
/// | `{n:number}` | `1234.5` | `1,234.5` | `1.234,5` |
/// | `{n:number:2}` | `1234.5` | `1,234.50` | `1.234,50` |
/// | `{n:number:~2}` | `1234.5` | `1,200` | `1.200` |
/// | `{p:percent}` | `0.25` | `25%` | `25 %` |
/// | `{c:currency}` | `9.5` | `$9.50` | `9,50 €` |
/// | `{d:date}` | `2026-11-26` | `11/26/2026` | `26.11.2026` |
/// | `{d:time}` | `2026-11-26T14:05` | `2:05 PM` | `14:05` |
/// | `{d:datetime}` | `2026-11-26T14:05` | both | both |
/// | `{d:date:EEEE, d MMMM}` | `2026-11-26` | `Thursday, 26 November` | `Donnerstag, 26 November` |
///
/// (English and German as the modeler's language files set them.)
/// Numbers in `args` are written with a '.' point; dates as
/// `yyyy-MM-dd`, `yyyy-MM-ddTHH:mm[:ss]` or Unix seconds. A placeholder
/// whose name is not in `args`, or whose value does not read, is left as
/// it is (the raw value is shown).
pub fn fill<'t>(template: &'t str, args: &str, locale: &Locale) -> Cow<'t, str> {
    if args.is_empty() || !template.contains('{') {
        return Cow::Borrowed(template);
    }
    let lookup = |name: &str| args.split(';').filter_map(|p| p.split_once('=')).find(|(k, _)| k.trim() == name).map(|(_, v)| v.trim());
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else { break };
        let inner = &after[..close];
        let mut parts = inner.splitn(3, ':');
        let name = parts.next().unwrap_or("").trim();
        let (kind, arg) = (parts.next().map(str::trim), parts.next().unwrap_or(""));
        match lookup(name) {
            Some(v) => match kind {
                Some(kind) => match locale.format_value(v, kind, arg) {
                    Some(s) => out.push_str(&s),
                    None => out.push_str(v),
                },
                None => out.push_str(v),
            },
            None => {
                out.push('{');
                out.push_str(inner);
                out.push('}');
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn german() -> HashMap<String, String> {
        [
            ("locale.decimal", ","),
            ("locale.group", "."),
            ("locale.currency", "€"),
            ("locale.currency-format", "# ¤"),
            ("locale.percent-format", "# %"),
            ("locale.date", "dd.MM.yyyy"),
            ("locale.time", "HH:mm"),
            ("locale.datetime", "dd.MM.yyyy HH:mm"),
            ("locale.months", "Januar, Februar, März, April, Mai, Juni, Juli, August, September, Oktober, November, Dezember"),
            ("locale.days", "Montag, Dienstag, Mittwoch, Donnerstag, Freitag, Samstag, Sonntag"),
            ("locale.days-short", "Mo, Di, Mi, Do, Fr, Sa, So"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    #[test]
    fn numbers() {
        let en = Locale::ENGLISH;
        let table = german();
        let de = Locale::from_table(&table);
        assert_eq!(en.format_number(1234567.891, Digits::Auto), "1,234,567.891");
        assert_eq!(de.format_number(1234567.891, Digits::Auto), "1.234.567,891");
        assert_eq!(en.format_number(1234.5, Digits::Fixed(2)), "1,234.50");
        assert_eq!(de.format_number(-1234.5, Digits::Fixed(0)), "-1.235");
        assert_eq!(en.format_number(-0.0001, Digits::Fixed(2)), "0.00");
        assert_eq!(en.format_number(2.0, Digits::Auto), "2");
        assert_eq!(en.format_number(999.0, Digits::Auto), "999");
        assert_eq!(en.format_number(1234.5, Digits::Significant(2)), "1,200");
        assert_eq!(en.format_number(9.99, Digits::Significant(2)), "10");
        assert_eq!(en.format_number(0.012345, Digits::Significant(3)), "0.0123");
        assert_eq!(de.format_number(4.56789, Digits::Significant(3)), "4,57");
        assert_eq!(en.format_plain(1234.5, Digits::Fixed(1)), "1234.5");
        assert_eq!(en.format_percent(0.256, Digits::Auto), "25.6%");
        assert_eq!(de.format_percent(0.25, Digits::Fixed(1)), "25,0 %");
        assert_eq!(en.format_currency(-1234.5, Digits::Auto), "-$1,234.50");
        assert_eq!(de.format_currency(9.5, Digits::Auto), "9,50 €");
        assert_eq!(en.format_number(f64::INFINITY, Digits::Auto), "∞");
        assert_eq!(de.parse_number(" 1.234,5 "), Some(1234.5));
        assert_eq!(en.parse_number("-1,234.5"), Some(-1234.5));
        assert_eq!(en.parse_number("abc"), None);
        assert_eq!(Digits::parse("~3"), Some(Digits::Significant(3)));
        assert_eq!(Digits::parse("x"), None);
    }

    #[test]
    fn dates() {
        let table = german();
        let de = Locale::from_table(&table);
        let en = Locale::ENGLISH;
        let t = DateTime::parse("2026-03-05T14:07:09").unwrap();
        assert_eq!(de.format_date(&t, de.date), "05.03.2026");
        assert_eq!(en.format_date(&t, "MMMM d, yyyy 'at' h:mm a"), "March 5, 2026 at 2:07 PM");
        assert_eq!(de.format_date(&t, "EEEE, d. MMMM yy"), "Donnerstag, 5. März 26");
        assert_eq!(de.format_date(&t, "EEE HH:mm:ss"), "Do 14:07:09");
        assert_eq!(en.format_date(&t, "''yy hh"), "'26 02");
        let midnight = DateTime::parse("2026-03-05").unwrap();
        assert_eq!(en.format_date(&midnight, "h a"), "12 AM");
    }

    #[test]
    fn placeholders() {
        let table = german();
        let de = Locale::from_table(&table);
        let en = Locale::ENGLISH;
        let args = "n=1234.5; when=2026-11-26T09:30; p=0.5; name=Cube";
        assert_eq!(fill("{name}: {n:number:2}", args, &en), "Cube: 1,234.50");
        assert_eq!(fill("{name}: {n:number:2}", args, &de), "Cube: 1.234,50");
        assert_eq!(fill("{when:date} {when:time}", args, &de), "26.11.2026 09:30");
        assert_eq!(fill("{when:date:d MMM}", args, &en), "26 Nov");
        assert_eq!(fill("{when:datetime}", args, &en), "2026-11-26 09:30");
        assert_eq!(fill("{p:percent}", args, &de), "50 %");
        // unknown names stay; values that do not read are shown raw
        assert_eq!(fill("{missing} {name:number}", args, &en), "{missing} Cube");
        assert_eq!(fill("no braces", args, &en), "no braces");
        assert!(matches!(fill("x {name}", "", &en), Cow::Borrowed(_)));
    }

    #[test]
    fn text_args_follow_the_language() {
        let mut ui = crate::Ui::new();
        let root = ui
            .load_markup(r#"<box><text id="t" text-key="stats" text-args="n=1234.5; d=2026-11-26">{n:number:1} on {d:date}</text></box>"#)
            .unwrap();
        ui.set_root(root).unwrap();
        let t = ui.find("t").unwrap();
        assert_eq!(ui.shown_text(t), "1,234.5 on 2026-11-26");
        ui.set_language_text("de", "locale.decimal = ,\nlocale.group = .\nlocale.date = dd.MM.yyyy\nstats = {n:number:2} am {d:date}\n");
        assert_eq!(ui.shown_text(t), "1.234,50 am 26.11.2026");
        assert_eq!(ui.locale().decimal, ",");
        assert_eq!(ui.translate("stats"), Some("{n:number:2} am {d:date}"));
        assert_eq!(ui.translate("nope"), None);
        ui.update(400.0, 100.0);
        assert!(ui.take_warnings().is_empty());
    }
}
