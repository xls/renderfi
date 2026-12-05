//! Locale formatting like JavaScript's `Intl`, for renderfi apps and for
//! any Rust program:
//!
//! | Intl | here |
//! |---|---|
//! | `Intl.NumberFormat` | [`Locale::format_number`], [`NumberFormat`] |
//! | `Intl.DateTimeFormat` | [`Locale::format_date`], [`Locale::format_date_range`], [`DateTimeFormat`] |
//! | `Intl.RelativeTimeFormat` | [`Locale::format_relative`] |
//! | `Intl.PluralRules` | [`Locale::plural`] |
//! | `Intl.ListFormat` | [`Locale::format_list`] |
//! | `Intl.Collator` | [`Locale::compare`], [`Locale::sort`] |
//!
//! ```
//! use rf_intl::{Locale, NumberOptions, Options};
//! let o = NumberOptions::from_options(&Options::parse("{style: 'currency', currency: 'EUR'}").unwrap()).unwrap();
//! assert_eq!(Locale::new("en").format_number(1234.5, &o), "€1,234.50");
//! ```
//!
//! The tables are made from CLDR (the data of the browsers' ICU) by
//! `tools/rf-intl-gen`. English is always in; the `locales` feature adds
//! about 30 more (see [`available_locales`]). A tag the tables do not
//! know falls back to its language and then to English.
//!
//! [`format()`] is the one entry point that the C API and the markup
//! expressions use: a kind, a locale, values and options as text.

mod collate;
mod date;
mod decimal;
#[rustfmt::skip]
mod generated;
mod list;
mod locale;
mod number;
mod options;
mod plural;
mod relative;
pub mod tz;

pub use collate::{CollatorOptions, Sensitivity};
pub use date::{DateOptions, DateStyle, DateTimeFormat, Digits, Fields, MonthStyle, ZoneName, civil_from_days, days_from_civil, is_leap, parse_iso};
pub use decimal::RoundingMode;
pub use generated::CLDR_VERSION;
pub use list::{ListOptions, ListType};
pub use locale::{HourCycle, Locale, available_locales};
pub use number::{CurrencyDisplay, Grouping, Notation, NumberFormat, NumberOptions, NumberStyle, RoundingPriority, SignDisplay, currency_digits};
pub use options::{OptValue, Options};
pub use plural::{PluralCategory, PluralType};
pub use relative::{RelativeOptions, RelativeUnit};
pub use tz::TimeZone;

/// How long a text is: `long` ("March"), `short` ("Mar"), `narrow` ("M").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Width {
    Long,
    #[default]
    Short,
    Narrow,
}

impl Width {
    pub const NAMES: &[(&'static str, Width)] = &[("long", Width::Long), ("short", Width::Short), ("narrow", Width::Narrow)];
}

/// What [`format()`] makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatKind {
    /// `value` as Intl.NumberFormat writes it.
    Number,
    /// `value` (ms since 1970 UTC) as Intl.DateTimeFormat writes it.
    Date,
    /// `value` to `value2` (`formatRange`).
    DateRange,
    /// `value` of `unit` from now (Intl.RelativeTimeFormat): "in 3 days".
    RelativeTime,
    /// The plural form of `value` (Intl.PluralRules `select`): "one", "few"...
    Plural,
    /// `items` joined (Intl.ListFormat).
    List,
}

/// One formatting job for [`format()`].
#[derive(Clone, Debug)]
pub struct FormatRequest<'a> {
    pub kind: FormatKind,
    /// A BCP 47 tag (`"de-AT"`); empty is English.
    pub locale: &'a str,
    pub value: f64,
    /// The end of a date range.
    pub value2: f64,
    /// The unit of a relative time (`"day"`).
    pub unit: &'a str,
    pub items: &'a [&'a str],
    pub options: &'a Options,
}

/// Format one value. Err: an option Intl would refuse, with the reason.
pub fn format(r: &FormatRequest) -> Result<String, String> {
    let l = Locale::new(r.locale);
    Ok(match r.kind {
        FormatKind::Number => l.format_number(r.value, &NumberOptions::from_options(r.options)?),
        FormatKind::Date => l.format_date(r.value, &DateOptions::from_options(r.options)?),
        FormatKind::DateRange => l.format_date_range(r.value, r.value2, &DateOptions::from_options(r.options)?),
        FormatKind::RelativeTime => {
            let unit = RelativeUnit::parse(r.unit).ok_or_else(|| format!("unit is \"{}\"; it must be one of: year, quarter, month, week, day, hour, minute, second", r.unit))?;
            l.format_relative(r.value, unit, &RelativeOptions::from_options(r.options)?)
        }
        FormatKind::Plural => {
            let kind = r.options.choice("type", &[("cardinal", PluralType::Cardinal), ("ordinal", PluralType::Ordinal)])?.unwrap_or_default();
            l.plural(r.value, kind).name().to_string()
        }
        FormatKind::List => l.format_list(r.items, &ListOptions::from_options(r.options)?),
    })
}
