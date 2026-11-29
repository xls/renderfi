//! Numbers (Intl.NumberFormat): decimal, percent, currency and unit
//! styles; compact, scientific and engineering notation; digits,
//! grouping, signs and rounding modes.

use crate::decimal::{Decimal, RoundingMode};
use crate::generated::{self as g, k};
use crate::options::Options;
use crate::plural::{Operands, PluralCategory, PluralType};
use crate::{Locale, Width};

/// `style` of Intl.NumberFormat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NumberStyle {
    #[default]
    Decimal,
    Percent,
    Currency,
    Unit,
}

/// `currencyDisplay`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CurrencyDisplay {
    /// `$`, `€`, `CA$` (the default).
    #[default]
    Symbol,
    /// `$` for any dollar.
    NarrowSymbol,
    /// `USD`.
    Code,
    /// `US dollars`.
    Name,
}

/// `notation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Notation {
    #[default]
    Standard,
    /// `1.235E3`.
    Scientific,
    /// `1.235E3`, exponents in steps of 3 (`12.35E3`).
    Engineering,
    /// `1.2K`, `1.2 thousand`.
    Compact,
}

/// `useGrouping`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Grouping {
    /// The locale's own rule (in Polish and Spanish `1234` has no separator).
    #[default]
    Auto,
    Always,
    /// Only with 2 digits in front of the first separator (`12,345`, `1234`).
    Min2,
    Never,
}

/// `signDisplay`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SignDisplay {
    /// A minus for negative numbers, also `-0`.
    #[default]
    Auto,
    Never,
    /// `+` and `-`, also `+0`.
    Always,
    /// `+` and `-`, no sign for 0.
    ExceptZero,
    /// A minus for negative numbers, not for `-0`.
    Negative,
}

/// `roundingPriority`: what wins when fraction and significant digits are both given.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RoundingPriority {
    #[default]
    Auto,
    MorePrecision,
    LessPrecision,
}

/// The options of Intl.NumberFormat. `Default` is `new Intl.NumberFormat(locale)`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NumberOptions {
    pub style: NumberStyle,
    /// An ISO 4217 code (`"EUR"`); needed for the currency style.
    pub currency: Option<String>,
    pub currency_display: CurrencyDisplay,
    /// Negative money in brackets (`($1.00)`) where the locale does that.
    pub accounting: bool,
    /// A unit (`"kilometer"`, `"megabyte-per-second"`); needed for the unit style.
    pub unit: Option<String>,
    pub unit_display: Width,
    pub notation: Notation,
    /// `compactDisplay`: `Short` (`1.2K`) or `Long` (`1.2 thousand`).
    pub compact_display: Width,
    /// `None`: the default of the notation (`Min2` for compact, else `Auto`).
    pub use_grouping: Option<Grouping>,
    pub sign_display: SignDisplay,
    pub minimum_integer_digits: Option<u32>,
    pub minimum_fraction_digits: Option<u32>,
    pub maximum_fraction_digits: Option<u32>,
    pub minimum_significant_digits: Option<u32>,
    pub maximum_significant_digits: Option<u32>,
    pub rounding_priority: RoundingPriority,
    pub rounding_increment: Option<u32>,
    pub rounding_mode: RoundingMode,
    /// `trailingZeroDisplay: "stripIfInteger"`: `5` and not `5.00`.
    pub strip_if_integer: bool,
    /// `numberingSystem` (`"arab"`, `"latn"`...).
    pub numbering_system: Option<String>,
}

impl NumberOptions {
    /// Read options as Intl takes them. Err: a value Intl would refuse (a RangeError).
    pub fn from_options(o: &Options) -> Result<NumberOptions, String> {
        let style = o.choice("style", &[("decimal", NumberStyle::Decimal), ("percent", NumberStyle::Percent), ("currency", NumberStyle::Currency), ("unit", NumberStyle::Unit)])?.unwrap_or_default();
        let currency = o.str("currency").filter(|s| !s.is_empty());
        if let Some(c) = &currency
            && (c.len() != 3 || !c.bytes().all(|b| b.is_ascii_alphabetic()))
        {
            return Err(format!("currency is \"{c}\"; it must be a code of 3 letters like \"EUR\""));
        }
        if style == NumberStyle::Currency && currency.is_none() {
            return Err("the currency style needs a currency, like currency: \"EUR\"".into());
        }
        let unit = o.str("unit").filter(|s| !s.is_empty());
        if style == NumberStyle::Unit && unit.is_none() {
            return Err("the unit style needs a unit, like unit: \"kilometer\"".into());
        }
        let grouping = match o.get("useGrouping") {
            None => None,
            Some(crate::options::OptValue::Bool(true)) => Some(Grouping::Always),
            Some(crate::options::OptValue::Bool(false)) => Some(Grouping::Never),
            Some(_) => o.choice("useGrouping", &[("auto", Grouping::Auto), ("always", Grouping::Always), ("min2", Grouping::Min2), ("true", Grouping::Always), ("false", Grouping::Never)])?,
        };
        let digits = |name: &str, min: u32| o.int(name, min, if name.contains("Significant") { 21 } else { 100 });
        Ok(NumberOptions {
            style,
            currency: currency.map(|c| c.to_ascii_uppercase()),
            currency_display: o.choice("currencyDisplay", &[("symbol", CurrencyDisplay::Symbol), ("narrowSymbol", CurrencyDisplay::NarrowSymbol), ("code", CurrencyDisplay::Code), ("name", CurrencyDisplay::Name)])?.unwrap_or_default(),
            accounting: o.choice("currencySign", &[("standard", false), ("accounting", true)])?.unwrap_or(false),
            unit,
            unit_display: o.choice("unitDisplay", Width::NAMES)?.unwrap_or(Width::Short),
            notation: o.choice("notation", &[("standard", Notation::Standard), ("scientific", Notation::Scientific), ("engineering", Notation::Engineering), ("compact", Notation::Compact)])?.unwrap_or_default(),
            compact_display: o.choice("compactDisplay", &[("short", Width::Short), ("long", Width::Long)])?.unwrap_or(Width::Short),
            use_grouping: grouping,
            sign_display: o.choice("signDisplay", &[("auto", SignDisplay::Auto), ("never", SignDisplay::Never), ("always", SignDisplay::Always), ("exceptZero", SignDisplay::ExceptZero), ("negative", SignDisplay::Negative)])?.unwrap_or_default(),
            minimum_integer_digits: o.int("minimumIntegerDigits", 1, 21)?,
            minimum_fraction_digits: digits("minimumFractionDigits", 0)?,
            maximum_fraction_digits: digits("maximumFractionDigits", 0)?,
            minimum_significant_digits: digits("minimumSignificantDigits", 1)?,
            maximum_significant_digits: digits("maximumSignificantDigits", 1)?,
            rounding_priority: o.choice("roundingPriority", &[("auto", RoundingPriority::Auto), ("morePrecision", RoundingPriority::MorePrecision), ("lessPrecision", RoundingPriority::LessPrecision)])?.unwrap_or_default(),
            rounding_increment: match o.int("roundingIncrement", 1, 5000)? {
                Some(n) if [1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000].contains(&n) => Some(n),
                Some(n) => return Err(format!("roundingIncrement is {n}; it must be 1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500 or 5000")),
                None => None,
            },
            rounding_mode: o.choice("roundingMode", RoundingMode::NAMES)?.unwrap_or_default(),
            strip_if_integer: o.choice("trailingZeroDisplay", &[("auto", false), ("stripIfInteger", true)])?.unwrap_or(false),
            numbering_system: o.str("numberingSystem").filter(|s| !s.is_empty()),
        })
    }
}

/// The digits of a numbering system (`"arab"`: `٠١٢٣٤٥٦٧٨٩`). None for one the tables do not have.
pub(crate) fn numbering_system(name: &str) -> Option<&'static str> {
    g::DIGITS.iter().find(|(n, _)| *n == name).map(|(n, _)| *n)
}

fn digits_of(system: &str) -> Option<[char; 10]> {
    let d = g::DIGITS.iter().find(|(n, _)| *n == system)?.1;
    let mut out = ['0'; 10];
    for (i, c) in d.chars().take(10).enumerate() {
        out[i] = c;
    }
    Some(out)
}

/// The digits after the point of a currency (2 for most, 0 for JPY).
pub fn currency_digits(code: &str) -> u32 {
    g::CURRENCY_DIGITS.iter().find(|(c, _)| *c == code).map_or(2, |(_, d)| u32::from(*d))
}

/// The symbols of the numbering system in use.
pub(crate) struct Symbols {
    pub decimal: &'static str,
    pub group: &'static str,
    pub percent: &'static str,
    pub plus: &'static str,
    pub minus: &'static str,
    pub exponential: &'static str,
    pub infinity: &'static str,
    pub nan: &'static str,
    pub per_mille: &'static str,
    pub currency_decimal: &'static str,
    pub currency_group: &'static str,
    /// The digits; None for 0-9.
    pub digits: Option<[char; 10]>,
}

impl Locale {
    /// The numbering system: the one asked for (option, `-u-nu-`), else the locale's.
    pub(crate) fn number_system(&self, asked: Option<&str>) -> &'static str {
        asked.and_then(numbering_system).or(self.numbering()).unwrap_or_else(|| {
            let s = self.get(k::NUM_SYSTEM);
            numbering_system(s).unwrap_or("latn")
        })
    }

    pub(crate) fn symbols(&self, system: &str) -> Symbols {
        let key = match system {
            "arab" => k::SYM_ARAB,
            "arabext" => k::SYM_ARABEXT,
            "deva" => k::SYM_DEVA,
            _ => k::SYM_LATN,
        };
        let own = !self.get(key).is_empty();
        let key = if own { key } else { k::SYM_LATN };
        let s = |i: usize| self.item(key, i);
        let (mut decimal, mut group) = (s(0), s(1));
        // a locale without symbols for the Arabic digits: the root's
        let root_arabic = !own && matches!(system, "arab" | "arabext");
        if root_arabic {
            decimal = "\u{66b}";
            group = "\u{66c}";
        }
        let or = |v: &'static str, d: &'static str| if v.is_empty() { d } else { v };
        Symbols {
            decimal,
            group,
            percent: s(2),
            plus: s(3),
            minus: s(4),
            exponential: s(5),
            infinity: s(6),
            nan: s(7),
            per_mille: s(8),
            currency_decimal: if root_arabic { decimal } else { or(s(9), decimal) },
            currency_group: if root_arabic { group } else { or(s(10), group) },
            digits: if system == "latn" { None } else { digits_of(system) },
        }
    }

    /// Format a number as `Intl.NumberFormat(locale, options).format(x)`.
    pub fn format_number(&self, x: f64, o: &NumberOptions) -> String {
        NumberFormat::new(self, o).format(x)
    }

    /// Format a number given as decimal text (`"12345678901234567890.5"`),
    /// exact beyond the 17 digits of an f64 (as `format` with a string in JavaScript).
    pub fn format_decimal_text(&self, text: &str, o: &NumberOptions) -> Option<String> {
        let d = Decimal::parse(text)?;
        let negative = text.trim_start().starts_with('-');
        Some(NumberFormat::new(self, o).format_decimal(d, negative))
    }
}

/// A pattern like `#,##0.00 ¤` or `¤#,##0.00;(¤#,##0.00)`: the text around
/// the number and how digits are grouped.
#[derive(Clone, Debug, Default)]
struct Pattern {
    prefix: String,
    suffix: String,
    /// The negative form, when the pattern has one.
    negative: Option<(String, String)>,
    /// Digits in the first group (3) and in the others (3, or 2 in India).
    primary: usize,
    secondary: usize,
}

fn split_affixes(p: &str) -> (String, String, String) {
    let is_num = |c: char| matches!(c, '#' | '0'..='9' | ',' | '.' | '@' | 'E');
    let mut in_quote = false;
    let (mut start, mut end) = (None, 0);
    for (i, c) in p.char_indices() {
        if c == '\'' {
            in_quote = !in_quote;
            continue;
        }
        if in_quote {
            continue;
        }
        if is_num(c) && (c != 'E' || start.is_some()) {
            if start.is_none() {
                start = Some(i);
            }
            end = i + c.len_utf8();
        } else if start.is_some() {
            break;
        }
    }
    let start = start.unwrap_or(0);
    (p[..start].to_string(), p[start..end].to_string(), p[end..].to_string())
}

impl Pattern {
    fn parse(text: &str) -> Pattern {
        let (pos, neg) = match text.split_once(';') {
            Some((p, n)) => (p, Some(n)),
            None => (text, None),
        };
        let (prefix, number, suffix) = split_affixes(pos);
        let int = number.split('.').next().unwrap_or("");
        let groups: Vec<&str> = int.split(',').collect();
        let (primary, secondary) = match groups.len() {
            0 | 1 => (0, 0),
            2 => (groups[1].len(), groups[1].len()),
            n => (groups[n - 1].len(), groups[n - 2].len()),
        };
        let negative = neg.map(|n| {
            let (p, _, s) = split_affixes(n);
            (p, s)
        });
        Pattern { prefix, suffix, negative, primary, secondary }
    }
}

/// Quotes out (`'.'` is `.`, `''` is `'`); pattern symbols to the locale's.
fn affix(text: &str, sym: &Symbols, sign: &str, currency: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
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
            }
            '%' => out.push_str(sym.percent),
            '‰' => out.push_str(sym.per_mille),
            '-' => out.push_str(sign),
            '¤' => {
                while chars.peek() == Some(&'¤') {
                    chars.next();
                }
                out.push_str(currency);
            }
            c => out.push(c),
        }
    }
    out
}

/// A formatter made once and used for many numbers (Intl.NumberFormat).
pub struct NumberFormat {
    locale: Locale,
    o: NumberOptions,
    system: &'static str,
    // the digit options after ECMA-402 SetNumberFormatDigitOptions
    min_int: usize,
    min_frac: u32,
    max_frac: u32,
    min_sig: u32,
    max_sig: u32,
    /// 0: fraction digits, 1: significant digits, 2: more precision, 3: less precision.
    rounding: u8,
}

/// Is `c` a letter or digit next to the number (a currency like `CHF` gets a space)?
fn alpha_like(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '.')
}

impl NumberFormat {
    pub fn new(locale: &Locale, o: &NumberOptions) -> NumberFormat {
        let o = o.clone();
        let system = locale.number_system(o.numbering_system.as_deref());
        let cdigits = o.currency.as_deref().map_or(2, currency_digits);
        let (mnfd_default, mxfd_default) = match (o.style, o.notation) {
            (NumberStyle::Currency, Notation::Standard) => (cdigits, cdigits),
            (NumberStyle::Percent, _) => (0, 0),
            _ => (0, 3),
        };
        let has_sd = o.minimum_significant_digits.is_some() || o.maximum_significant_digits.is_some();
        let has_fd = o.minimum_fraction_digits.is_some() || o.maximum_fraction_digits.is_some();
        let (mut need_sd, mut need_fd) = (true, true);
        if o.rounding_priority == RoundingPriority::Auto {
            need_sd = has_sd;
            if need_sd || (!has_fd && o.notation == Notation::Compact) {
                need_fd = false;
            }
        }
        let (mut min_sig, mut max_sig) = (1, 21);
        if need_sd && has_sd {
            min_sig = o.minimum_significant_digits.unwrap_or(1);
            max_sig = o.maximum_significant_digits.unwrap_or(21).max(min_sig);
        }
        let (mut min_frac, mut max_frac) = (mnfd_default, mxfd_default);
        if need_fd && has_fd {
            match (o.minimum_fraction_digits, o.maximum_fraction_digits) {
                (None, Some(mx)) => {
                    max_frac = mx;
                    min_frac = mnfd_default.min(mx);
                }
                (Some(mn), None) => {
                    min_frac = mn;
                    max_frac = mxfd_default.max(mn);
                }
                (Some(mn), Some(mx)) => {
                    min_frac = mn;
                    max_frac = mx.max(mn);
                }
                (None, None) => {}
            }
        }
        let rounding = if !need_sd && !need_fd {
            // compact with no digit options: 2 significant digits, or the whole number
            min_frac = 0;
            max_frac = 0;
            min_sig = 1;
            max_sig = 2;
            2
        } else {
            match o.rounding_priority {
                RoundingPriority::Auto => u8::from(has_sd),
                RoundingPriority::MorePrecision => 2,
                RoundingPriority::LessPrecision => 3,
            }
        };
        NumberFormat { locale: locale.clone(), system, min_int: o.minimum_integer_digits.unwrap_or(1) as usize, min_frac, max_frac, min_sig, max_sig, rounding, o }
    }

    pub fn format(&self, x: f64) -> String {
        let negative = x.is_sign_negative() && !x.is_nan();
        if !x.is_finite() {
            let sym = self.locale.symbols(self.system);
            let body = if x.is_nan() { sym.nan } else { sym.infinity };
            return self.finish(body.to_string(), negative && !x.is_nan(), false, PluralCategory::Other, 0, 0, &sym);
        }
        self.format_decimal(Decimal::from_f64(x), negative)
    }

    /// Round like Intl: gives the digits and how many digits after the point show.
    fn round(&self, mut d: Decimal, negative: bool) -> (Decimal, usize) {
        let mode = self.o.rounding_mode;
        let by_frac = |d: &Decimal| {
            let mut f = d.clone();
            match self.o.rounding_increment {
                Some(inc) if inc > 1 => f.round_increment(self.max_frac, inc, mode, negative),
                _ => f.round_at(-(self.max_frac as i32), mode, negative),
            }
            let shown = f.fraction_len().max(self.min_frac as usize);
            (f, shown, -(self.max_frac as i32))
        };
        let by_sig = |d: &Decimal| {
            let mut s = d.clone();
            s.round_significant(self.max_sig, mode, negative);
            let point = if s.is_zero() { 1 } else { s.point };
            let shown = s.fraction_len().max((self.min_sig as i32 - point).max(0) as usize);
            let magnitude = s.magnitude() - self.max_sig as i32 + 1;
            (s, shown, magnitude)
        };
        let (out, mut shown) = match self.rounding {
            0 => {
                let (f, shown, _) = by_frac(&d);
                (f, shown)
            }
            1 => {
                let (s, shown, _) = by_sig(&d);
                (s, shown)
            }
            more_or_less => {
                let (s, s_shown, s_mag) = by_sig(&d);
                let (f, f_shown, f_mag) = by_frac(&d);
                let take_sig = if more_or_less == 2 { s_mag <= f_mag } else { s_mag > f_mag };
                if take_sig { (s, s_shown) } else { (f, f_shown) }
            }
        };
        d = out;
        if self.o.strip_if_integer && d.fraction_len() == 0 {
            shown = 0;
        }
        (d, shown)
    }

    pub(crate) fn format_decimal(&self, mut d: Decimal, negative: bool) -> String {
        let sym = self.locale.symbols(self.system);
        if self.o.style == NumberStyle::Percent {
            d.shift(2);
        }
        let mut exponent = 0; // scientific
        let mut compact = 0; // compact
        match self.o.notation {
            Notation::Scientific | Notation::Engineering => {
                let step = if self.o.notation == Notation::Engineering { 3 } else { 1 };
                let e = d.magnitude().div_euclid(step) * step;
                let mut m = d.clone();
                m.shift(-e);
                let (r, _) = self.round(m, negative);
                exponent = e;
                if r.magnitude() >= step {
                    exponent += step;
                }
                d.shift(-exponent);
            }
            Notation::Compact => {
                compact = self.compact_exponent(&d, negative);
                d.shift(-compact);
            }
            Notation::Standard => {}
        }
        let (d, frac_shown) = self.round(d, negative);
        let ops = Operands::of(&d, frac_shown, compact);
        let plural = self.locale.plural_of(&ops, PluralType::Cardinal);
        let money = self.o.style == NumberStyle::Currency;
        let (int, frac) = d.to_parts(self.min_int, frac_shown);
        let mut body = self.group(&int, if money { sym.currency_group } else { sym.group });
        if !frac.is_empty() {
            body.push_str(if money { sym.currency_decimal } else { sym.decimal });
            body.push_str(&frac);
        }
        if self.o.notation == Notation::Scientific || self.o.notation == Notation::Engineering {
            body.push_str(sym.exponential);
            if exponent < 0 {
                body.push_str(sym.minus);
            }
            body.push_str(&exponent.unsigned_abs().to_string());
        }
        if let Some(digits) = sym.digits {
            body = body.chars().map(|c| if c.is_ascii_digit() { digits[(c as u8 - b'0') as usize] } else { c }).collect();
        }
        let zero = d.is_zero();
        self.finish(body, negative, zero, plural, compact, d.magnitude() + compact, &sym)
    }

    fn group(&self, int: &str, sep: &str) -> String {
        let pattern = Pattern::parse(self.locale.get(k::PAT_DECIMAL));
        let min_group = match self.o.use_grouping.unwrap_or(if self.o.notation == Notation::Compact { Grouping::Min2 } else { Grouping::Auto }) {
            Grouping::Never => return int.to_string(),
            Grouping::Always => 1,
            Grouping::Min2 => 2,
            Grouping::Auto => self.locale.get(k::NUM_MINGROUP).parse().unwrap_or(1),
        };
        let (primary, secondary) = (pattern.primary, pattern.secondary);
        if primary == 0 || int.len() < primary + min_group {
            return int.to_string();
        }
        let mut cuts = Vec::new();
        let mut at = int.len() - primary;
        cuts.push(at);
        while at > secondary {
            at -= secondary;
            cuts.push(at);
        }
        let mut out = String::new();
        for (i, c) in int.char_indices() {
            if i > 0 && cuts.contains(&i) {
                out.push_str(sep);
            }
            out.push(c);
        }
        out
    }

    /// The exponent of compact notation (3 for `1.2K`), as ECMA-402 ComputeExponent.
    fn compact_exponent(&self, d: &Decimal, negative: bool) -> i32 {
        if d.is_zero() {
            return 0;
        }
        let m = d.magnitude();
        let e = self.exponent_for(m);
        let mut x = d.clone();
        x.shift(-e);
        let (r, _) = self.round(x, negative);
        if r.is_zero() || r.magnitude() == m - e {
            return e;
        }
        self.exponent_for(m + 1)
    }

    fn compact_table(&self) -> &'static str {
        if self.o.style == NumberStyle::Currency && self.o.currency_display != CurrencyDisplay::Name {
            self.locale.get(k::COMPACT_CURRENCY)
        } else if self.o.compact_display == Width::Long && !self.locale.get(k::COMPACT_LONG).is_empty() {
            self.locale.get(k::COMPACT_LONG)
        } else {
            self.locale.get(k::COMPACT_SHORT)
        }
    }

    /// The compact pattern for a power of ten and a plural form (`"0K"`); None below 1000.
    fn compact_pattern(&self, magnitude: i32, plural: PluralCategory) -> Option<&'static str> {
        let table = self.compact_table();
        let mut best: Option<i32> = None;
        for e in table.split('|') {
            let Some((key, _)) = e.split_once('=') else { continue };
            let p: i32 = key.split(':').next().unwrap_or("0").parse().unwrap_or(0);
            if p <= magnitude && best.is_none_or(|b| p > b) {
                best = Some(p);
            }
        }
        let p = best?;
        let pat = crate::locale::map_get(table, &format!("{p}:{}", plural.name())).or_else(|| crate::locale::map_get(table, &format!("{p}:other")))?;
        (pat != "0").then_some(pat)
    }

    fn exponent_for(&self, magnitude: i32) -> i32 {
        match self.compact_pattern(magnitude, PluralCategory::Other) {
            None => 0,
            Some(p) => {
                let table = self.compact_table();
                // the key of the pattern: the largest power <= magnitude
                let key = table.split('|').filter_map(|e| e.split_once(':')?.0.parse::<i32>().ok()).filter(|&k| k <= magnitude).max().unwrap_or(0);
                let zeros = p.chars().filter(|&c| c == '0').count() as i32;
                key - zeros + 1
            }
        }
    }

    /// The sign, the pattern around the number, the currency or the unit.
    #[allow(clippy::too_many_arguments)]
    fn finish(&self, body: String, negative: bool, zero: bool, plural: PluralCategory, compact: i32, magnitude: i32, sym: &Symbols) -> String {
        let o = &self.o;
        let sign = match o.sign_display {
            SignDisplay::Auto => negative.then_some(sym.minus),
            SignDisplay::Never => None,
            SignDisplay::Always => Some(if negative { sym.minus } else { sym.plus }),
            SignDisplay::ExceptZero => (!zero).then_some(if negative { sym.minus } else { sym.plus }),
            SignDisplay::Negative => (negative && !zero).then_some(sym.minus),
        };
        // the number in its compact pattern ("0K" -> "1.2K")
        let mut number = body;
        let mut compact_has_currency = false;
        if o.notation == Notation::Compact
            && compact > 0
            && let Some(p) = self.compact_pattern(magnitude, plural)
        {
            let (pre, _, post) = split_affixes(p);
            compact_has_currency = p.contains('¤');
            let cur = if compact_has_currency { self.currency_symbol() } else { String::new() };
            let (mut a, mut b) = (affix(&pre, sym, "-", &cur), affix(&post, sym, "-", &cur));
            let spacing = self.locale.get(k::CURFMT_SPACING);
            if !cur.is_empty() && a.ends_with(cur.as_str()) && alpha_like(cur.chars().last()) {
                a.push_str(spacing);
            }
            if !cur.is_empty() && b.starts_with(cur.as_str()) && alpha_like(cur.chars().next()) {
                b.insert_str(0, spacing);
            }
            number = format!("{a}{number}{b}");
            if compact_has_currency {
                number = number.replace("\u{a0}\u{a0}", "\u{a0}");
            }
        }
        let pattern_text = match o.style {
            NumberStyle::Percent => self.locale.get(k::PAT_PERCENT),
            NumberStyle::Unit if self.percent_unit() => self.locale.get(k::PAT_PERCENT),
            NumberStyle::Currency if o.currency_display != CurrencyDisplay::Name && !compact_has_currency => {
                let (std, alpha) = if o.accounting { (k::PAT_ACCOUNTING, k::PAT_ACCOUNTING_ALPHA) } else { (k::PAT_CURRENCY, k::PAT_CURRENCY_ALPHA) };
                let std = self.locale.get(std);
                let symbol = self.currency_symbol();
                let (pre, _, post) = split_affixes(std.split(';').next().unwrap_or(""));
                let next_to = (pre.ends_with('¤') && alpha_like(symbol.chars().last())) || (post.starts_with('¤') && alpha_like(symbol.chars().next()));
                let alpha = self.locale.get(alpha);
                if next_to && !alpha.is_empty() { alpha } else { std }
            }
            _ => self.locale.get(k::PAT_DECIMAL),
        };
        let pattern = Pattern::parse(pattern_text);
        let currency = if o.style == NumberStyle::Currency && o.currency_display != CurrencyDisplay::Name && !compact_has_currency { self.currency_symbol() } else { String::new() };
        let spacing = self.locale.get(k::CURFMT_SPACING);
        let (prefix, suffix) = match (sign, &pattern.negative) {
            (None, _) => (affix(&pattern.prefix, sym, sym.minus, &currency), affix(&pattern.suffix, sym, sym.minus, &currency)),
            (Some(s), Some((np, ns))) if np.contains('-') || ns.contains('-') || s == sym.minus => (affix(np, sym, s, &currency), affix(ns, sym, s, &currency)),
            (Some(s), _) => (format!("{s}{}", affix(&pattern.prefix, sym, s, &currency)), affix(&pattern.suffix, sym, s, &currency)),
        };
        // a space between a currency of letters and the number
        let mut prefix = prefix;
        let mut suffix = suffix;
        if !currency.is_empty() {
            if prefix.ends_with(currency.as_str()) && alpha_like(currency.chars().last()) {
                prefix.push_str(spacing);
            }
            if suffix.starts_with(currency.as_str()) && alpha_like(currency.chars().next()) {
                suffix.insert_str(0, spacing);
            }
        }
        let text = format!("{prefix}{number}{suffix}");
        match o.style {
            NumberStyle::Currency if o.currency_display == CurrencyDisplay::Name => {
                let code = o.currency.as_deref().unwrap_or("");
                let name = self.currency_name(code, plural);
                let pat = self.locale.entry(k::CURFMT_UNITPAT, plural.name()).or_else(|| self.locale.entry(k::CURFMT_UNITPAT, "other")).unwrap_or("{0} {1}");
                pat.replace("{0}", &text).replace("{1}", &name)
            }
            NumberStyle::Unit if self.percent_unit() => text,
            NumberStyle::Unit => self.unit(&text, plural),
            _ => text,
        }
    }

    /// The unit "percent", short or narrow: written with the percent pattern (as ICU does).
    fn percent_unit(&self) -> bool {
        self.o.unit.as_deref() == Some("percent") && self.o.unit_display != Width::Long
    }

    fn currency_entry(&self, code: &str, name: &str) -> Option<&'static str> {
        let i = g::CURRENCIES.iter().position(|c| *c == code)?;
        self.locale.entry(g::CURRENCY_BASE + i, name)
    }

    fn currency_symbol(&self) -> String {
        let code = self.o.currency.as_deref().unwrap_or("");
        match self.o.currency_display {
            CurrencyDisplay::Code => code.to_string(),
            CurrencyDisplay::NarrowSymbol => self.currency_entry(code, "narrow").or_else(|| self.currency_entry(code, "symbol")).unwrap_or(code).to_string(),
            _ => self.currency_entry(code, "symbol").unwrap_or(code).to_string(),
        }
    }

    fn currency_name(&self, code: &str, plural: PluralCategory) -> String {
        self.currency_entry(code, plural.name()).or_else(|| self.currency_entry(code, "other")).or_else(|| self.currency_entry(code, "name")).unwrap_or(code).to_string()
    }

    fn unit_pattern(&self, unit: &str, plural: PluralCategory) -> Option<(&'static str, Option<&'static str>)> {
        let i = g::UNITS.iter().position(|u| *u == unit)?;
        let w = match self.o.unit_display {
            Width::Long => 0,
            Width::Short => 1,
            Width::Narrow => 2,
        };
        let key = g::UNIT_BASE + 3 * i + w;
        let pat = self.locale.entry(key, plural.name()).or_else(|| self.locale.entry(key, "other"))?;
        Some((pat, self.locale.entry(key, "per")))
    }

    fn unit(&self, number: &str, plural: PluralCategory) -> String {
        let unit = self.o.unit.as_deref().unwrap_or("");
        if let Some((pat, _)) = self.unit_pattern(unit, plural) {
            return pat.replace("{0}", number);
        }
        // a compound unit: "megabyte-per-second"
        if let Some((a, b)) = unit.split_once("-per-")
            && let Some((pa, _)) = self.unit_pattern(a, plural)
        {
            let first = pa.replace("{0}", number);
            if let Some((_, Some(per))) = self.unit_pattern(b, PluralCategory::One) {
                return per.replace("{0}", &first);
            }
            if let Some((pb, _)) = self.unit_pattern(b, PluralCategory::One) {
                let name = pb.replace("{0}", "").trim().to_string();
                let w = match self.o.unit_display {
                    Width::Long => 0,
                    Width::Short => 1,
                    Width::Narrow => 2,
                };
                let compound = self.locale.item(k::UNIT_PER, w);
                return compound.replace("{0}", &first).replace("{1}", &name);
            }
        }
        format!("{number} {unit}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(tag: &str, x: f64, opts: &str) -> String {
        let o = NumberOptions::from_options(&Options::parse(opts).unwrap()).unwrap();
        Locale::new(tag).format_number(x, &o)
    }

    #[test]
    fn english() {
        assert_eq!(f("en", 1234567.891, ""), "1,234,567.891");
        assert_eq!(f("en", -0.0, ""), "-0");
        assert_eq!(f("en", 0.256, "{style: 'percent'}"), "26%");
        assert_eq!(f("en", 1234.5, "{style: 'currency', currency: 'USD'}"), "$1,234.50");
        assert_eq!(f("en", -1234.5, "{style: 'currency', currency: 'USD', currencySign: 'accounting'}"), "($1,234.50)");
        assert_eq!(f("en", 1234.5, "{style: 'currency', currency: 'EUR', currencyDisplay: 'code'}"), "EUR\u{a0}1,234.50");
        assert_eq!(f("en", 1234.5, "{style: 'currency', currency: 'EUR', currencyDisplay: 'name'}"), "1,234.50 euros");
        assert_eq!(f("en", 1234567.0, "{notation: 'compact'}"), "1.2M");
        assert_eq!(f("en", 1234567.0, "{notation: 'compact', compactDisplay: 'long'}"), "1.2 million");
        assert_eq!(f("en", 999999.0, "{notation: 'compact'}"), "1M");
        assert_eq!(f("en", 123456.0, "{notation: 'scientific'}"), "1.235E5");
        assert_eq!(f("en", 123456.0, "{notation: 'engineering'}"), "123.456E3");
        assert_eq!(f("en", 5.0, "{style: 'unit', unit: 'kilometer-per-hour'}"), "5 km/h");
        assert_eq!(f("en", 16.0, "{style: 'unit', unit: 'liter', unitDisplay: 'long'}"), "16 liters");
        assert_eq!(f("en", 1.0, "{style: 'unit', unit: 'liter', unitDisplay: 'long'}"), "1 liter");
        assert_eq!(f("en", 5.0, "{signDisplay: 'always'}"), "+5");
        assert_eq!(f("en", 0.0, "{signDisplay: 'exceptZero'}"), "0");
        assert_eq!(f("en", 1.5, "{minimumFractionDigits: 2}"), "1.50");
        assert_eq!(f("en", 1234.5678, "{maximumSignificantDigits: 3}"), "1,230");
        assert_eq!(f("en", 2.5, "{maximumFractionDigits: 0, roundingMode: 'halfEven'}"), "2");
        assert_eq!(f("en", 1.23, "{maximumFractionDigits: 2, minimumFractionDigits: 2, roundingIncrement: 5}"), "1.25");
        assert_eq!(f("en", 7.0, "{minimumIntegerDigits: 3}"), "007");
        assert_eq!(f("en", 1234.0, "{useGrouping: false}"), "1234");
        assert_eq!(f("en", f64::NAN, ""), "NaN");
        assert_eq!(f("en", f64::NEG_INFINITY, ""), "-∞");
        assert!(NumberOptions::from_options(&Options::parse("{style: 'currency'}").unwrap()).is_err());
    }
}
