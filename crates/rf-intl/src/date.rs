//! Dates and times (Intl.DateTimeFormat): date and time styles, the
//! component options (weekday, era, year, month, day, hour, minute,
//! second, fractional seconds, time zone name), 12 and 24 hour clocks,
//! time zones, and `formatRange`.
//!
//! A time is a number of milliseconds since 1970-01-01 00:00 UTC, as a
//! JavaScript `Date` holds it. Only the Gregorian calendar is supported.

use crate::generated::{self as g, k};
use crate::locale::HourCycle;
use crate::number::Symbols;
use crate::options::Options;
use crate::tz::TimeZone;
use crate::{Locale, Width};
use std::sync::Arc;

// ---- the calendar ------------------------------------------------------------------

pub fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// Days since 1970-01-01 of a date (proleptic Gregorian).
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The date of a day since 1970-01-01: (year, month 1-12, day 1-31).
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((y + i64::from(m <= 2)) as i32, m, d)
}

/// The parts of a time in a zone.
#[derive(Clone, Debug, PartialEq)]
pub struct Fields {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    /// 0 is Sunday.
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millisecond: u32,
    /// Seconds east of UTC.
    pub offset: i32,
    pub dst: bool,
}

impl Fields {
    /// The parts of `ms` (since 1970 UTC) in `zone`.
    pub fn of(ms: f64, zone: &TimeZone) -> Fields {
        let ms = ms.floor() as i64;
        let secs = ms.div_euclid(1000);
        let z = zone.offset_at(secs);
        let local = ms + i64::from(z.offset) * 1000;
        let days = local.div_euclid(86_400_000);
        let in_day = local.rem_euclid(86_400_000);
        let (year, month, day) = civil_from_days(days);
        Fields {
            year,
            month,
            day,
            weekday: (days + 4).rem_euclid(7) as u32,
            hour: (in_day / 3_600_000) as u32,
            minute: (in_day / 60_000 % 60) as u32,
            second: (in_day / 1000 % 60) as u32,
            millisecond: (in_day % 1000) as u32,
            offset: z.offset,
            dst: z.dst,
        }
    }
}

/// Read a date as JavaScript's `Date.parse` reads ISO text: `2026-03-05`
/// is midnight UTC; `2026-03-05T14:07`, `...:09`, `...:09.123` are in
/// `zone` (the local zone in JavaScript); a `Z` or an offset at the end
/// (`+01:00`) says the zone. Gives milliseconds since 1970 UTC.
pub fn parse_iso(text: &str, zone: &TimeZone) -> Option<f64> {
    let t = text.trim();
    let num = |s: &str| -> Option<i64> { if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) { s.parse().ok() } else { None } };
    let (date, time) = match t.split_once(['T', ' ']) {
        Some((d, tm)) => (d, Some(tm)),
        None => (t, None),
    };
    let mut dp = date.splitn(3, '-');
    let y = num(dp.next()?)?;
    let m = dp.next().map_or(Some(1), num)?;
    let d = dp.next().map_or(Some(1), num)?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let days = days_from_civil(y as i32, m as u32, d as u32);
    let Some(time) = time else { return Some(days as f64 * 86_400_000.0) };
    // the zone at the end
    let (clock, offset) = if let Some(c) = time.strip_suffix(['Z', 'z']) {
        (c, Some(0i64))
    } else if let Some(i) = time.rfind(['+', '-']) {
        let o = &time[i + 1..];
        let digits: String = o.chars().filter(|c| *c != ':').collect();
        let (h, mi) = (num(digits.get(..2)?)?, if digits.len() >= 4 { num(&digits[2..4])? } else { 0 });
        let sign = if time.as_bytes()[i] == b'-' { -1 } else { 1 };
        (&time[..i], Some(sign * (h * 3600 + mi * 60)))
    } else {
        (time, None)
    };
    let mut cp = clock.splitn(3, ':');
    let h = num(cp.next()?)?;
    let mi = cp.next().map_or(Some(0), num)?;
    let (s, ms) = match cp.next() {
        Some(sec) => match sec.split_once('.') {
            Some((s, f)) => (num(s)?, num(&format!("{:0<3}", &f[..f.len().min(3)]))?),
            None => (num(sec)?, 0),
        },
        None => (0, 0),
    };
    if h > 24 || mi > 59 || s > 59 {
        return None;
    }
    let local = days * 86400 + h * 3600 + mi * 60 + s;
    let utc = match offset {
        Some(o) => local - o,
        None => zone.local_to_utc(local),
    };
    Some(utc as f64 * 1000.0 + ms as f64)
}

// ---- options ----------------------------------------------------------------------

/// `dateStyle` and `timeStyle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateStyle {
    Full,
    Long,
    Medium,
    Short,
}

impl DateStyle {
    const NAMES: &[(&'static str, DateStyle)] = &[("full", DateStyle::Full), ("long", DateStyle::Long), ("medium", DateStyle::Medium), ("short", DateStyle::Short)];
    fn index(self) -> usize {
        self as usize
    }
}

/// `"numeric"` or `"2-digit"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Digits {
    Numeric,
    TwoDigit,
}

const DIGITS: &[(&str, Digits)] = &[("numeric", Digits::Numeric), ("2-digit", Digits::TwoDigit)];

/// `month`: a number or a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonthStyle {
    Numeric,
    TwoDigit,
    Long,
    Short,
    Narrow,
}

/// `timeZoneName`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneName {
    /// `PST`, `MEZ`, or `GMT+1` when the locale has no short name.
    Short,
    /// `Pacific Standard Time`.
    Long,
    /// `GMT-8`.
    ShortOffset,
    /// `GMT-08:00`.
    LongOffset,
    /// `PT`.
    ShortGeneric,
    /// `Pacific Time`.
    LongGeneric,
}

/// The options of Intl.DateTimeFormat. `Default` is `new Intl.DateTimeFormat(locale)`:
/// the date with numbers, in the local zone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DateOptions {
    pub date_style: Option<DateStyle>,
    pub time_style: Option<DateStyle>,
    pub weekday: Option<Width>,
    pub era: Option<Width>,
    pub year: Option<Digits>,
    pub month: Option<MonthStyle>,
    pub day: Option<Digits>,
    pub hour: Option<Digits>,
    pub minute: Option<Digits>,
    pub second: Option<Digits>,
    /// 1 to 3 digits of the second's fraction.
    pub fractional_second_digits: Option<u8>,
    pub time_zone_name: Option<ZoneName>,
    pub hour12: Option<bool>,
    pub hour_cycle: Option<HourCycle>,
    /// An IANA zone (`"Europe/Berlin"`), `"UTC"` or an offset; None: the local zone.
    pub time_zone: Option<String>,
    pub numbering_system: Option<String>,
}

impl DateOptions {
    pub fn from_options(o: &Options) -> Result<DateOptions, String> {
        let width = |name: &str| o.choice(name, Width::NAMES);
        let d = DateOptions {
            date_style: o.choice("dateStyle", DateStyle::NAMES)?,
            time_style: o.choice("timeStyle", DateStyle::NAMES)?,
            weekday: width("weekday")?,
            era: width("era")?,
            year: o.choice("year", DIGITS)?,
            month: o.choice("month", &[("numeric", MonthStyle::Numeric), ("2-digit", MonthStyle::TwoDigit), ("long", MonthStyle::Long), ("short", MonthStyle::Short), ("narrow", MonthStyle::Narrow)])?,
            day: o.choice("day", DIGITS)?,
            hour: o.choice("hour", DIGITS)?,
            minute: o.choice("minute", DIGITS)?,
            second: o.choice("second", DIGITS)?,
            fractional_second_digits: o.int("fractionalSecondDigits", 1, 3)?.map(|n| n as u8),
            time_zone_name: o.choice(
                "timeZoneName",
                &[("short", ZoneName::Short), ("long", ZoneName::Long), ("shortOffset", ZoneName::ShortOffset), ("longOffset", ZoneName::LongOffset), ("shortGeneric", ZoneName::ShortGeneric), ("longGeneric", ZoneName::LongGeneric)],
            )?,
            hour12: o.bool("hour12"),
            hour_cycle: o.choice("hourCycle", &[("h11", HourCycle::H11), ("h12", HourCycle::H12), ("h23", HourCycle::H23), ("h24", HourCycle::H24)])?,
            time_zone: o.str("timeZone").filter(|s| !s.is_empty()),
            numbering_system: o.str("numberingSystem").filter(|s| !s.is_empty()),
        };
        if (d.date_style.is_some() || d.time_style.is_some()) && d.has_components() {
            return Err("dateStyle and timeStyle cannot be used with weekday, year, month, day, hour, minute, second or timeZoneName".into());
        }
        if let Some(z) = &d.time_zone
            && TimeZone::find(z).is_none()
        {
            return Err(format!("timeZone \"{z}\" is not a zone this system knows (an IANA name like \"Europe/Berlin\", \"UTC\" or an offset like \"+05:30\")"));
        }
        Ok(d)
    }

    fn has_components(&self) -> bool {
        self.weekday.is_some() || self.era.is_some() || self.year.is_some() || self.month.is_some() || self.day.is_some() || self.has_time() || self.time_zone_name.is_some()
    }

    fn has_time(&self) -> bool {
        self.hour.is_some() || self.minute.is_some() || self.second.is_some() || self.fractional_second_digits.is_some()
    }
}

// ---- skeletons ---------------------------------------------------------------------

/// The field type of a pattern letter.
fn field_type(c: char) -> Option<char> {
    Some(match c {
        'G' => 'G',
        'y' | 'Y' | 'u' => 'y',
        'M' | 'L' => 'M',
        'E' | 'c' | 'e' => 'E',
        'd' => 'd',
        'a' | 'b' | 'B' => 'a',
        'h' | 'H' | 'K' | 'k' | 'j' => 'h',
        'm' => 'm',
        's' => 's',
        'S' => 'S',
        'z' | 'v' | 'O' | 'V' | 'Z' | 'x' | 'X' => 'z',
        _ => return None,
    })
}

/// The fields of a skeleton or a pattern: (letter, width), quoted text skipped.
fn fields(p: &str) -> Vec<(char, usize)> {
    let mut out = Vec::new();
    let mut chars = p.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if c == '\'' {
            quoted = !quoted;
            continue;
        }
        if quoted || field_type(c).is_none() {
            continue;
        }
        let mut n = 1;
        while chars.peek() == Some(&c) {
            chars.next();
            n += 1;
        }
        out.push((c, n));
    }
    out
}

/// Is a field of this width a number (not a name)?
fn numeric(t: char, width: usize) -> bool {
    match t {
        'M' => width <= 2,
        'E' | 'G' | 'a' | 'z' => false,
        _ => true,
    }
}

/// How far an available skeleton is from the asked one (None: other fields).
fn distance(asked: &[(char, usize)], avail: &[(char, usize)]) -> Option<usize> {
    let types = |f: &[(char, usize)]| -> Vec<char> { f.iter().filter_map(|(c, _)| field_type(*c)).filter(|t| *t != 'a').collect() };
    let (mut ta, mut tb) = (types(asked), types(avail));
    ta.sort_unstable();
    tb.sort_unstable();
    if ta != tb {
        return None;
    }
    let mut d = 0;
    for &(c, w) in asked {
        let t = field_type(c)?;
        if t == 'a' {
            continue;
        }
        let &(ac, aw) = avail.iter().find(|(x, _)| field_type(*x) == Some(t))?;
        // the hour letter must be the same (h with h, H with H)
        if t == 'h' && hour_class(c) != hour_class(ac) {
            return None;
        }
        if numeric(t, w) != numeric(t, aw) {
            d += 0x100;
        }
        let norm = |t: char, w: usize| if t == 'E' && w <= 3 { 3 } else { w };
        d += norm(t, w).abs_diff(norm(t, aw));
    }
    Some(d)
}

/// 12-hour letters (h, K) or 24-hour letters (H, k).
fn hour_class(c: char) -> bool {
    matches!(c, 'h' | 'K')
}

/// Give the fields of `pattern` the widths asked in `asked`, where the
/// available skeleton `avail` had another width.
fn adjust(pattern: &str, asked: &[(char, usize)], avail: &[(char, usize)], hour_letter: char) -> String {
    let mut out = String::with_capacity(pattern.len() + 4);
    let mut chars = pattern.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if c == '\'' {
            quoted = !quoted;
            out.push(c);
            continue;
        }
        let Some(t) = field_type(c).filter(|_| !quoted) else {
            out.push(c);
            continue;
        };
        let mut n = 1;
        while chars.peek() == Some(&c) {
            chars.next();
            n += 1;
        }
        let want = asked.iter().find(|(x, _)| field_type(*x) == Some(t)).map(|x| x.1);
        let had = avail.iter().find(|(x, _)| field_type(*x) == Some(t)).map(|x| x.1);
        let letter = if t == 'h' && c != 'B' { hour_letter } else { c };
        let width = match (want, had) {
            // a number asked as a name (or the other way): the pattern's own form stays
            (Some(w), Some(h)) if numeric(t, w) != numeric(t, h) || numeric(t, n) != numeric(t, w) => n,
            (Some(w), Some(h)) if w != h && t != 'z' && t != 'a' => {
                if t == 'E' && w <= 3 && n <= 3 {
                    n
                } else {
                    w
                }
            }
            _ => n,
        };
        // a 2-digit hour or minute keeps its 2 digits
        let width = if numeric(t, n) && numeric(t, width) && n == 2 && width == 1 && matches!(t, 'h' | 'm' | 's') { 2 } else { width };
        // 'z' asked: write the asked zone letter
        if t == 'z'
            && let Some(&(zc, zw)) = asked.iter().find(|(x, _)| field_type(*x) == Some('z'))
        {
            for _ in 0..zw {
                out.push(zc);
            }
            continue;
        }
        for _ in 0..width {
            out.push(letter);
        }
    }
    out
}

/// The best available pattern for a skeleton: (pattern, its skeleton).
fn best_match(table: &'static str, asked: &[(char, usize)]) -> Option<(&'static str, Vec<(char, usize)>)> {
    let mut best: Option<(usize, &'static str, &'static str)> = None;
    for e in table.split('|') {
        let Some((skel, pat)) = e.split_once('=') else { continue };
        if let Some(d) = distance(asked, &fields(skel))
            && best.is_none_or(|b| d < b.0)
        {
            best = Some((d, skel, pat));
        }
    }
    let (_, skel, pat) = best?;
    Some((pat, fields(skel)))
}

// ---- the formatter ------------------------------------------------------------------

/// A formatter made once and used for many times (Intl.DateTimeFormat).
#[derive(Clone, Debug)]
pub struct DateTimeFormat {
    locale: Locale,
    zone: Arc<TimeZone>,
    /// The CLDR pattern (`EEEE, MMMM d, y 'at' h:mm a`).
    pattern: String,
    /// The skeleton asked (for ranges).
    skeleton: Vec<(char, usize)>,
    system: &'static str,
}

impl Locale {
    /// `new Intl.DateTimeFormat(locale, options).format(ms)`.
    pub fn format_date(&self, ms: f64, o: &DateOptions) -> String {
        DateTimeFormat::new(self, o).format(ms)
    }

    /// `formatRange(start, end)`.
    pub fn format_date_range(&self, start: f64, end: f64, o: &DateOptions) -> String {
        DateTimeFormat::new(self, o).format_range(start, end)
    }

    /// The name of a month (1 is January). `standalone`: the form that
    /// stands alone (the title of a calendar: Russian `ноябрь`), else the
    /// form inside a date (`5 ноября`). `Short` is the abbreviation.
    pub fn month_name(&self, month: u32, width: Width, standalone: bool) -> &'static str {
        let key = match (width, standalone) {
            (Width::Long, false) => k::MONTHS_F_WIDE,
            (Width::Short, false) => k::MONTHS_F_ABBR,
            (Width::Narrow, false) => k::MONTHS_F_NARROW,
            (Width::Long, true) => k::MONTHS_S_WIDE,
            (Width::Short, true) => k::MONTHS_S_ABBR,
            (Width::Narrow, true) => k::MONTHS_S_NARROW,
        };
        self.item(key, month.clamp(1, 12) as usize - 1)
    }

    /// The name of a week day: 1 is Monday ... 7 is Sunday (ISO 8601).
    /// `standalone` as for [`Locale::month_name`].
    pub fn day_name(&self, day: u32, width: Width, standalone: bool) -> &'static str {
        let key = match (width, standalone) {
            (Width::Long, false) => k::DAYS_F_WIDE,
            (Width::Short, false) => k::DAYS_F_ABBR,
            (Width::Narrow, false) => k::DAYS_F_NARROW,
            (Width::Long, true) => k::DAYS_S_WIDE,
            (Width::Short, true) => k::DAYS_S_ABBR,
            (Width::Narrow, true) => k::DAYS_S_NARROW,
        };
        // the tables start with Sunday
        self.item(key, day.clamp(1, 7) as usize % 7)
    }

    /// The shortest name of a week day that still tells the days apart
    /// (CLDR's "short" width: `Mo`, `Tu`; the head of a calendar's
    /// column). 1 is Monday ... 7 is Sunday.
    pub fn day_name_min(&self, day: u32, standalone: bool) -> &'static str {
        self.item(if standalone { k::DAYS_S_SHORT } else { k::DAYS_F_SHORT }, day.clamp(1, 7) as usize % 7)
    }

    /// The text of AM (`pm` false) or PM, as `h:mm a` shows it.
    pub fn day_period(&self, pm: bool, width: Width) -> &'static str {
        let key = match width {
            Width::Long => k::AMPM_WIDE,
            Width::Short => k::AMPM_ABBR,
            Width::Narrow => k::AMPM_NARROW,
        };
        self.item(key, usize::from(pm))
    }

    fn hour_cycle_default(&self) -> HourCycle {
        if let Some(hc) = self.hour_cycle() {
            return hc;
        }
        let t = self.get(k::TIME_SHORT);
        let f = fields(t);
        match f.iter().find(|(c, _)| field_type(*c) == Some('h')).map(|x| x.0) {
            Some('h') => HourCycle::H12,
            Some('K') => HourCycle::H11,
            Some('k') => HourCycle::H24,
            _ => HourCycle::H23,
        }
    }
}

impl DateTimeFormat {
    pub fn new(locale: &Locale, o: &DateOptions) -> DateTimeFormat {
        let zone = o.time_zone.as_deref().and_then(TimeZone::find).unwrap_or_else(TimeZone::local);
        let system = locale.number_system(o.numbering_system.as_deref());
        // the hour cycle
        let default = locale.hour_cycle_default();
        let cycle = match (o.hour_cycle, o.hour12) {
            (_, Some(true)) => {
                if matches!(default, HourCycle::H11 | HourCycle::H12) {
                    default
                } else {
                    HourCycle::H12
                }
            }
            (_, Some(false)) => HourCycle::H23,
            (Some(hc), None) => hc,
            (None, None) => default,
        };
        let hour_letter = match cycle {
            HourCycle::H11 => 'K',
            HourCycle::H12 => 'h',
            HourCycle::H23 => 'H',
            HourCycle::H24 => 'k',
        };
        let match_letter = if hour_class(hour_letter) { 'h' } else { 'H' };
        let skeletons = locale.get(k::SKELETONS);
        let resolve = |asked: &[(char, usize)]| -> Option<String> {
            let matching: Vec<(char, usize)> = asked.iter().map(|&(c, w)| if field_type(c) == Some('h') { (match_letter, w) } else { (c, w) }).collect();
            if let Some((pat, avail)) = best_match(skeletons, &matching) {
                return Some(adjust(pat, asked, &avail, hour_letter));
            }
            None
        };
        let (pattern, skeleton) = if o.date_style.is_some() || o.time_style.is_some() {
            let date = o.date_style.map(|s| locale.get(k::DATE_FULL + s.index()).to_string());
            let time = o.time_style.map(|s| {
                let p = locale.get(k::TIME_FULL + s.index());
                // another hour cycle than the pattern's: match its fields with the other hour letter
                let f = fields(p);
                let letter = f.iter().find(|(c, _)| field_type(*c) == Some('h')).map_or(hour_letter, |x| x.0);
                if hour_class(letter) == hour_class(hour_letter) {
                    p.replace(letter, &hour_letter.to_string())
                } else {
                    let asked: Vec<(char, usize)> = f.iter().filter(|(c, _)| field_type(*c) != Some('a')).map(|&(c, w)| if field_type(c) == Some('h') { (hour_letter, w) } else { (c, w) }).collect();
                    resolve(&asked).unwrap_or_else(|| p.to_string())
                }
            });
            let pattern = match (date, time, o.date_style) {
                (Some(d), Some(t), Some(ds)) => {
                    let at = locale.get(k::DTAT_FULL + ds.index());
                    let glue = if at.is_empty() { locale.get(k::DT_FULL + ds.index()) } else { at };
                    glue.replace("{1}", &d).replace("{0}", &t)
                }
                (Some(d), _, _) => d,
                (None, Some(t), _) => t,
                _ => String::new(),
            };
            let skel = fields(&pattern);
            (pattern, skel)
        } else {
            let mut o2 = o.clone();
            if !o.has_components() || (o.time_zone_name.is_some() && !o.has_time() && o.weekday.is_none() && o.era.is_none() && o.year.is_none() && o.month.is_none() && o.day.is_none()) {
                o2.year = Some(Digits::Numeric);
                o2.month = Some(MonthStyle::Numeric);
                o2.day = Some(Digits::Numeric);
            }
            let asked = skeleton_of(&o2, hour_letter);
            let pattern = build(&asked, &resolve, locale);
            (pattern, asked)
        };
        DateTimeFormat { locale: locale.clone(), zone, pattern, skeleton, system }
    }

    /// The CLDR pattern this formatter uses (`resolvedOptions` has no such thing, but tools like it).
    pub fn pattern(&self) -> &str {
        &self.pattern
    }

    /// The zone the times are shown in.
    pub fn time_zone(&self) -> &str {
        self.zone.name()
    }

    pub fn format(&self, ms: f64) -> String {
        if !ms.is_finite() {
            return "Invalid Date".into();
        }
        let f = Fields::of(ms, &self.zone);
        web_spaces(self.write(&self.pattern, &f))
    }

    /// `formatRange(start, end)`: `Mar 5 – 9, 2026`.
    pub fn format_range(&self, start: f64, end: f64) -> String {
        if !start.is_finite() || !end.is_finite() {
            return "Invalid Date".into();
        }
        let (a, b) = (Fields::of(start, &self.zone), Fields::of(end, &self.zone));
        let (sa, sb) = (self.format(start), self.format(end));
        if sa == sb {
            return sa;
        }
        // the largest field that differs
        let diff = if a.year != b.year {
            'y'
        } else if a.month != b.month {
            'M'
        } else if a.day != b.day {
            'd'
        } else if (a.hour < 12) != (b.hour < 12) {
            'a'
        } else if a.hour != b.hour {
            'H'
        } else {
            'm'
        };
        let fallback = || self.locale.get(k::INTERVAL_FALLBACK).replace("{0}", &sa).replace("{1}", &sb);
        let has = |t: char| self.skeleton.iter().any(|(c, _)| field_type(*c) == Some(t));
        // a difference in a field the format does not show, bigger than the ones it shows
        let shown_diff = match diff {
            'y' if has('y') => 'y',
            'M' if has('M') => 'M',
            'd' if has('d') => 'd',
            'a' if has('h') => if self.pattern.contains('h') || self.pattern.contains('K') { 'a' } else { 'H' },
            'H' if has('h') => if self.pattern.contains('h') || self.pattern.contains('K') { 'h' } else { 'H' },
            'm' if has('m') => 'm',
            _ => return fallback(),
        };
        if has('s') || has('S') || has('z') && diff != 'y' && diff != 'M' && diff != 'd' {
            return fallback();
        }
        let table = self.locale.get(k::INTERVALS);
        let pattern_letter = self.pattern.chars().find(|c| matches!(c, 'h' | 'H' | 'K' | 'k')).unwrap_or('h');
        let match_letter = if hour_class(pattern_letter) { 'h' } else { 'H' };
        let asked: Vec<(char, usize)> = self.skeleton.iter().filter(|(c, _)| field_type(*c) != Some('a')).map(|&(c, w)| if field_type(c) == Some('h') { (match_letter, w) } else { (c, w) }).collect();
        // the interval skeletons with this difference
        let mut best: Option<(usize, String, &str)> = None;
        for e in table.split('|') {
            let Some((key, pat)) = e.split_once('=') else { continue };
            let Some((skel, d)) = key.split_once(':') else { continue };
            let d = d.chars().next().unwrap_or(' ');
            let want = match shown_diff {
                'a' => 'a',
                'h' | 'H' => 'h',
                other => other,
            };
            let dn = if d == 'H' { 'h' } else { d };
            if dn != want && !(want == 'a' && dn == 'h' && !table.contains(&format!("{skel}:a="))) {
                continue;
            }
            if let Some(dist) = distance(&asked, &fields(skel))
                && best.as_ref().is_none_or(|b| dist < b.0)
            {
                best = Some((dist, skel.to_string(), pat));
            }
        }
        let Some((_, skel, pat)) = best else { return fallback() };
        let pat = adjust(pat, &asked, &fields(&skel), pattern_letter);
        // the second half starts at the first field letter that comes again
        let mut seen = String::new();
        let mut cut = pat.len();
        let mut quoted = false;
        for (i, c) in pat.char_indices() {
            if c == '\'' {
                quoted = !quoted;
                continue;
            }
            if quoted {
                continue;
            }
            if let Some(t) = field_type(c) {
                let prev = pat[..i].chars().last();
                if prev != Some(c) {
                    if seen.contains(t) {
                        cut = i;
                        break;
                    }
                    seen.push(t);
                }
            }
        }
        // the text between the halves belongs to the first one
        let (first, second) = pat.split_at(cut);
        web_spaces(format!("{}{}", self.write(first, &a), self.write(second, &b)))
    }

    /// Fill a pattern with the parts of a time.
    fn write(&self, pattern: &str, f: &Fields) -> String {
        let l = &self.locale;
        let sym = l.symbols(self.system);
        let mut out = String::with_capacity(pattern.len() + 16);
        let mut chars = pattern.chars().peekable();
        let num = |out: &mut String, v: i64, width: usize| {
            let s = format!("{:0width$}", v);
            push_digits(out, &s, &sym);
        };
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
            if field_type(c).is_none() {
                out.push(c);
                continue;
            }
            let mut n = 1;
            while chars.peek() == Some(&c) {
                chars.next();
                n += 1;
            }
            let (era, year) = if f.year <= 0 { (0, 1 - f.year) } else { (1, f.year) };
            match c {
                'G' => out.push_str(l.item(if n == 4 { k::ERAS_WIDE } else if n == 5 { k::ERAS_NARROW } else { k::ERAS_ABBR }, era)),
                'y' | 'u' | 'Y' => {
                    if n == 2 {
                        num(&mut out, i64::from(year).rem_euclid(100), 2)
                    } else {
                        num(&mut out, i64::from(year), n)
                    }
                }
                'M' | 'L' => {
                    let m = f.month as usize - 1;
                    let fmt = c == 'M';
                    match n {
                        1 | 2 => num(&mut out, i64::from(f.month), n),
                        3 => out.push_str(l.item(if fmt { k::MONTHS_F_ABBR } else { k::MONTHS_S_ABBR }, m)),
                        4 => out.push_str(l.item(if fmt { k::MONTHS_F_WIDE } else { k::MONTHS_S_WIDE }, m)),
                        _ => out.push_str(l.item(if fmt { k::MONTHS_F_NARROW } else { k::MONTHS_S_NARROW }, m)),
                    }
                }
                'E' | 'c' | 'e' => {
                    let d = f.weekday as usize;
                    let fmt = c != 'c';
                    let key = match n {
                        4 => if fmt { k::DAYS_F_WIDE } else { k::DAYS_S_WIDE },
                        5 => if fmt { k::DAYS_F_NARROW } else { k::DAYS_S_NARROW },
                        6 => if fmt { k::DAYS_F_SHORT } else { k::DAYS_S_SHORT },
                        _ => if fmt { k::DAYS_F_ABBR } else { k::DAYS_S_ABBR },
                    };
                    out.push_str(l.item(key, d));
                }
                'd' => num(&mut out, i64::from(f.day), n.min(2)),
                'a' | 'b' | 'B' => {
                    let key = match n {
                        4 => k::AMPM_WIDE,
                        5 => k::AMPM_NARROW,
                        _ => k::AMPM_ABBR,
                    };
                    out.push_str(l.item(key, usize::from(f.hour >= 12)));
                }
                'h' => num(&mut out, i64::from(if f.hour.is_multiple_of(12) { 12 } else { f.hour % 12 }), n.min(2)),
                'K' => num(&mut out, i64::from(f.hour % 12), n.min(2)),
                'H' => num(&mut out, i64::from(f.hour), n.min(2)),
                'k' => num(&mut out, i64::from(if f.hour == 0 { 24 } else { f.hour }), n.min(2)),
                'm' => num(&mut out, i64::from(f.minute), n.min(2)),
                's' => num(&mut out, i64::from(f.second), n.min(2)),
                'S' => {
                    let s = format!("{:03}", f.millisecond);
                    push_digits(&mut out, &s[..n.min(3)], &sym);
                }
                _ => out.push_str(&self.zone_name(c, n, f)),
            }
        }
        out
    }

    fn zone_name(&self, c: char, n: usize, f: &Fields) -> String {
        let l = &self.locale;
        let gmt = |long: bool| -> String {
            if f.offset == 0 {
                return l.get(k::TZ_GMTZERO).to_string();
            }
            let (sign, a) = (f.offset < 0, f.offset.unsigned_abs());
            let (h, m) = (a / 3600, a / 60 % 60);
            let hour_format = l.get(k::TZ_HOUR);
            let part = hour_format.split(';').nth(usize::from(sign)).unwrap_or("+HH:mm");
            let text = if long {
                part.replace("HH", &format!("{h:02}")).replace("mm", &format!("{m:02}"))
            } else {
                let p = part.replace(":mm", if m == 0 { "" } else { ":mm" }).replace("mm", if m == 0 { "" } else { "mm" });
                p.replace("HH", &h.to_string()).replace("H", &h.to_string()).replace("mm", &format!("{m:02}"))
            };
            let sym = l.symbols(self.system);
            let mut t = String::new();
            push_digits(&mut t, &text, &sym);
            l.get(k::TZ_GMT).replace("{0}", &t)
        };
        let name = self.zone.name();
        let name = if name == "UTC" { "Etc/UTC" } else { name };
        let own = g::NAMED_ZONES.iter().position(|z| *z == name).map(|i| l.get(g::ZONE_BASE + i));
        let meta = g::ZONE_METAZONE.binary_search_by(|(z, _)| (*z).cmp(name)).ok().map(|i| g::ZONE_METAZONE[i].1).and_then(|mz| g::METAZONES.iter().position(|m| *m == mz)).map(|i| l.get(g::MZ_BASE + i));
        // long std, long dst, long generic, short std, short dst, short generic
        let field = |v: Option<&'static str>, i: usize| v.map(|v| v.split('|').nth(i).unwrap_or("")).filter(|s| !s.is_empty());
        let pick = |i: usize| field(own, i).or_else(|| field(meta, i));
        match (c, n) {
            ('z', 4) => pick(if f.dst { 1 } else { 0 }).map_or_else(|| gmt(true), str::to_string),
            ('z', _) => pick(if f.dst { 4 } else { 3 }).map_or_else(|| gmt(false), str::to_string),
            ('v', 4) => pick(2).or_else(|| pick(if f.dst { 1 } else { 0 })).map_or_else(|| gmt(true), str::to_string),
            ('v', _) => pick(5).or_else(|| pick(if f.dst { 4 } else { 3 })).map_or_else(|| gmt(false), str::to_string),
            ('O', 4) => gmt(true),
            ('V', _) => self.zone.name().to_string(),
            _ => gmt(false),
        }
    }
}

/// The browsers write a narrow no-break space of CLDR (`2:07\u{202f}PM`)
/// as a plain space, so pages that compare or parse the text keep working.
fn web_spaces(s: String) -> String {
    if s.contains('\u{202f}') { s.replace('\u{202f}', " ") } else { s }
}

fn push_digits(out: &mut String, s: &str, sym: &Symbols) {
    match sym.digits {
        Some(d) => out.extend(s.chars().map(|c| if c.is_ascii_digit() { d[(c as u8 - b'0') as usize] } else { c })),
        None => out.push_str(s),
    }
}

/// The skeleton of the component options.
fn skeleton_of(o: &DateOptions, hour_letter: char) -> Vec<(char, usize)> {
    let mut s = Vec::new();
    let w = |w: Width| match w {
        Width::Long => 4,
        Width::Short => 3,
        Width::Narrow => 5,
    };
    if let Some(e) = o.era {
        s.push(('G', match e {
            Width::Long => 4,
            Width::Short => 1,
            Width::Narrow => 5,
        }));
    }
    if let Some(y) = o.year {
        s.push(('y', if y == Digits::TwoDigit { 2 } else { 1 }));
    }
    if let Some(m) = o.month {
        s.push(('M', match m {
            MonthStyle::Numeric => 1,
            MonthStyle::TwoDigit => 2,
            MonthStyle::Short => 3,
            MonthStyle::Long => 4,
            MonthStyle::Narrow => 5,
        }));
    }
    if let Some(e) = o.weekday {
        s.push(('E', w(e)));
    }
    if let Some(d) = o.day {
        s.push(('d', if d == Digits::TwoDigit { 2 } else { 1 }));
    }
    if let Some(h) = o.hour {
        s.push((hour_letter, if h == Digits::TwoDigit { 2 } else { 1 }));
    }
    if let Some(m) = o.minute {
        s.push(('m', if m == Digits::TwoDigit { 2 } else { 1 }));
    }
    if let Some(sec) = o.second {
        s.push(('s', if sec == Digits::TwoDigit { 2 } else { 1 }));
    }
    if let Some(n) = o.fractional_second_digits {
        s.push(('S', usize::from(n)));
    }
    if let Some(z) = o.time_zone_name {
        s.push(match z {
            ZoneName::Short => ('z', 1),
            ZoneName::Long => ('z', 4),
            ZoneName::ShortOffset => ('O', 1),
            ZoneName::LongOffset => ('O', 4),
            ZoneName::ShortGeneric => ('v', 1),
            ZoneName::LongGeneric => ('v', 4),
        });
    }
    s
}

/// The pattern for a skeleton: one available pattern, or a date pattern
/// and a time pattern joined, with the zone and the fraction of a second added.
type Resolve<'a> = dyn Fn(&[(char, usize)]) -> Option<String> + 'a;

fn build(asked: &[(char, usize)], resolve: &Resolve, l: &Locale) -> String {
    let frac = asked.iter().find(|(c, _)| *c == 'S').map(|x| x.1);
    let zone = asked.iter().find(|(c, _)| field_type(*c) == Some('z')).copied();
    let base: Vec<(char, usize)> = asked.iter().filter(|(c, _)| *c != 'S').copied().collect();
    let add_frac = |p: String| -> String {
        let Some(n) = frac else { return p };
        let dec = l.symbols(l.number_system(None)).decimal;
        match p.rfind('s') {
            Some(i) => format!("{}{}{}{}", &p[..i + 1], dec, "S".repeat(n), &p[i + 1..]),
            None => p,
        }
    };
    if let Some(p) = resolve(&base) {
        return add_frac(p);
    }
    let no_zone: Vec<(char, usize)> = base.iter().filter(|(c, _)| field_type(*c) != Some('z')).copied().collect();
    let with_zone = |p: String| -> String {
        match zone {
            Some((c, n)) if !no_zone.is_empty() => format!("{p} {}", c.to_string().repeat(n)),
            Some((c, n)) => c.to_string().repeat(n),
            None => p,
        }
    };
    if zone.is_some()
        && let Some(p) = resolve(&no_zone)
    {
        return with_zone(add_frac(p));
    }
    let date: Vec<(char, usize)> = no_zone.iter().filter(|(c, _)| "GyMEd".contains(field_type(*c).unwrap_or(' '))).copied().collect();
    let time: Vec<(char, usize)> = no_zone.iter().filter(|(c, _)| "ahms".contains(field_type(*c).unwrap_or(' '))).copied().collect();
    let piece = |f: &[(char, usize)]| -> String {
        if f.is_empty() {
            return String::new();
        }
        resolve(f).unwrap_or_else(|| f.iter().map(|(c, n)| c.to_string().repeat(*n)).collect::<Vec<_>>().join(" "))
    };
    let (dp, tp) = (piece(&date), add_frac(piece(&time)));
    let joined = match (dp.is_empty(), tp.is_empty()) {
        (false, false) => {
            let mw = date.iter().find(|(c, _)| *c == 'M').map_or(0, |x| x.1);
            let has_e = date.iter().any(|(c, _)| *c == 'E');
            let style = if mw == 4 && has_e { 0 } else if mw == 4 { 1 } else if mw == 3 { 2 } else { 3 };
            let at = l.get(k::DTAT_FULL + style);
            let glue = if at.is_empty() { l.get(k::DT_FULL + style) } else { at };
            glue.replace("{1}", &dp).replace("{0}", &tp)
        }
        (false, true) => dp,
        _ => tp,
    };
    with_zone(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_math() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11017);
        assert_eq!(civil_from_days(11017), (2000, 3, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        for d in [-800_000, -1, 0, 59, 365 * 30, 2_932_896] {
            let (y, m, dd) = civil_from_days(d);
            assert_eq!(days_from_civil(y, m, dd), d);
        }
        let utc = TimeZone::utc();
        assert_eq!(parse_iso("2026-03-05", &utc), Some(1772668800000.0));
        assert_eq!(parse_iso("2026-03-05T14:07:09.5Z", &utc), Some(1772719629500.0));
        assert_eq!(parse_iso("2026-03-05T15:07:09+01:00", &utc), Some(1772719629000.0));
        assert_eq!(parse_iso("not a date", &utc), None);
    }
}
