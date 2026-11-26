//! Calendar math: the Gregorian calendar (also before 1582, as ISO 8601
//! does), leap years, weekdays, ISO week numbers, month grids, and ISO 8601
//! text (`2026-11-26`, `14:05:30`). No time zones: a date is a day on the
//! calendar.
//!
//! This is the one copy: the date and time pickers (rf-widgets, which
//! re-exports it as `rf_widgets::date`) and the `{when:date}` placeholders
//! of the language tables use it.
//!
//! ```
//! use renderfi::locale::date::{Date, Weekday};
//! let d = Date::parse("2024-02-28").unwrap();
//! assert_eq!(d.add_days(1).to_string(), "2024-02-29"); // a leap year
//! assert_eq!(d.weekday(), Weekday::Wed);
//! assert_eq!(Date::new(2021, 1, 3).unwrap().iso_week(), (2020, 53));
//! ```

use std::fmt;

/// A day of the week. `Mon` is 1 and `Sun` is 7, as in ISO 8601.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Weekday {
    Mon = 1,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Weekday {
    /// From 1 (Monday) to 7 (Sunday); 0 is Sunday too. Other numbers wrap.
    pub fn from_number(n: u32) -> Weekday {
        const ALL: [Weekday; 7] = [Weekday::Sun, Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu, Weekday::Fri, Weekday::Sat];
        ALL[(n % 7) as usize]
    }

    /// 1 (Monday) to 7 (Sunday).
    pub fn number(self) -> u32 {
        self as u32
    }

    /// The day after this one.
    pub fn next(self) -> Weekday {
        Weekday::from_number(self.number() + 1)
    }
}

/// A day of the Gregorian calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Date {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    /// 1 to the days of the month.
    pub day: u32,
}

/// True for leap years: every 4th year, but not every 100th, but every 400th.
pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// The number of days in a month (1 to 12) of a year.
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

impl Date {
    /// None when the month or day does not exist.
    pub fn new(year: i32, month: u32, day: u32) -> Option<Date> {
        (day >= 1 && day <= days_in_month(year, month)).then_some(Date { year, month, day })
    }

    /// Days since 1970-01-01 (negative before it).
    pub fn to_days(self) -> i64 {
        // Howard Hinnant's days_from_civil: years start in March, so the
        // leap day is the last day of the year
        let y = self.year as i64 - (self.month <= 2) as i64;
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let m = self.month as i64;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + self.day as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// The date `days` after 1970-01-01.
    pub fn from_days(days: i64) -> Date {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = (yoe + era * 400 + (month <= 2) as i64) as i32;
        Date { year, month, day }
    }

    /// The day of the week.
    pub fn weekday(self) -> Weekday {
        // 1970-01-01 was a Thursday
        Weekday::from_number((self.to_days() + 4).rem_euclid(7) as u32)
    }

    /// `n` days later (earlier when negative).
    pub fn add_days(self, n: i64) -> Date {
        Date::from_days(self.to_days() + n)
    }

    /// `n` months later (earlier when negative). The day is kept, or made
    /// the last day of the month when that month is shorter (Jan 31 + 1
    /// month = Feb 28 or 29).
    pub fn add_months(self, n: i32) -> Date {
        let m = self.year as i64 * 12 + self.month as i64 - 1 + n as i64;
        let (year, month) = (m.div_euclid(12) as i32, m.rem_euclid(12) as u32 + 1);
        Date { year, month, day: self.day.min(days_in_month(year, month)) }
    }

    /// The first day of this month.
    pub fn first_of_month(self) -> Date {
        Date { day: 1, ..self }
    }

    /// 1 for January 1st.
    pub fn day_of_year(self) -> u32 {
        (self.to_days() - Date { year: self.year, month: 1, day: 1 }.to_days()) as u32 + 1
    }

    /// The ISO 8601 week: (week-numbering year, week 1 to 53). Weeks start
    /// on Monday; week 1 has the year's first Thursday.
    pub fn iso_week(self) -> (i32, u32) {
        // the Thursday of this week decides the year
        let thursday = self.add_days(4 - self.weekday().number() as i64);
        (thursday.year, (thursday.day_of_year() - 1) / 7 + 1)
    }

    /// The first day shown in a month grid: the `week_start` day on or
    /// before the 1st of this month.
    pub fn grid_start(self, week_start: Weekday) -> Date {
        let first = self.first_of_month();
        let back = (first.weekday().number() + 7 - week_start.number()) % 7;
        first.add_days(-(back as i64))
    }

    /// The 42 days (6 weeks of 7) a month calendar shows, starting with a
    /// `week_start` day. Days of the months before and after fill the gaps.
    pub fn month_grid(self, week_start: Weekday) -> [Date; 42] {
        let start = self.grid_start(week_start).to_days();
        std::array::from_fn(|i| Date::from_days(start + i as i64))
    }

    /// Parse `YYYY-MM-DD` (ISO 8601 calendar date; the year has 4 digits).
    pub fn parse(s: &str) -> Option<Date> {
        let s = s.trim();
        let b = s.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return None;
        }
        let num = |r: std::ops::Range<usize>| -> Option<u32> { s.get(r).filter(|t| t.bytes().all(|c| c.is_ascii_digit()))?.parse().ok() };
        Date::new(num(0..4)? as i32, num(5..7)?, num(8..10)?)
    }

    /// Today in UTC, from the system clock.
    pub fn today() -> Date {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        Date::from_days(secs.div_euclid(86_400))
    }
}

/// `YYYY-MM-DD`.
impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// A time of day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Time {
    /// 0 to 23.
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl Time {
    /// None when a part is out of range.
    pub fn new(hour: u32, minute: u32, second: u32) -> Option<Time> {
        (hour < 24 && minute < 60 && second < 60).then_some(Time { hour, minute, second })
    }

    /// Parse `HH:MM` or `HH:MM:SS` (ISO 8601, 24 hours).
    pub fn parse(s: &str) -> Option<Time> {
        let mut parts = s.trim().split(':');
        let mut num = || -> Option<u32> { parts.next().filter(|t| t.len() == 2 && t.bytes().all(|c| c.is_ascii_digit()))?.parse().ok() };
        let (h, m) = (num()?, num()?);
        let sec = match parts.next() {
            None => 0,
            Some(t) if t.len() == 2 && t.bytes().all(|c| c.is_ascii_digit()) => t.parse().ok()?,
            Some(_) => return None,
        };
        Time::new(h, m, sec)
    }

    /// `HH:MM`, or `HH:MM:SS` when `seconds` is set.
    pub fn format(self, seconds: bool) -> String {
        if seconds { format!("{:02}:{:02}:{:02}", self.hour, self.minute, self.second) } else { format!("{:02}:{:02}", self.hour, self.minute) }
    }

    /// The hour on a 12-hour clock (1 to 12) and true for PM.
    pub fn hour12(self) -> (u32, bool) {
        let h = self.hour % 12;
        (if h == 0 { 12 } else { h }, self.hour >= 12)
    }
}

/// A date with a time of day (no time zone).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DateTime {
    pub date: Date,
    pub time: Time,
}

impl DateTime {
    pub fn new(date: Date, time: Time) -> DateTime {
        DateTime { date, time }
    }

    /// From seconds since 1970-01-01 00:00 (Unix time, read as UTC).
    pub fn from_unix(seconds: i64) -> DateTime {
        let (days, s) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400) as u32);
        DateTime { date: Date::from_days(days), time: Time { hour: s / 3600, minute: s / 60 % 60, second: s % 60 } }
    }

    /// Seconds since 1970-01-01 00:00.
    pub fn unix(self) -> i64 {
        let t = self.time;
        self.date.to_days() * 86_400 + i64::from(t.hour * 3600 + t.minute * 60 + t.second)
    }

    /// Read `YYYY-MM-DD`, `YYYY-MM-DDTHH:MM` or `YYYY-MM-DDTHH:MM:SS` (a
    /// space works instead of `T`; a trailing `Z` is allowed), or a whole
    /// number of Unix seconds.
    pub fn parse(s: &str) -> Option<DateTime> {
        let s = s.trim();
        let s = s.strip_suffix('Z').unwrap_or(s);
        if let Ok(secs) = s.parse::<i64>() {
            return Some(DateTime::from_unix(secs));
        }
        match s.get(..10).zip(s.get(10..)) {
            Some((date, "")) => Some(DateTime { date: Date::parse(date)?, time: Time::default() }),
            Some((date, rest)) if rest.starts_with(['T', ' ']) => Some(DateTime { date: Date::parse(date)?, time: Time::parse(&rest[1..])? }),
            _ => None,
        }
    }
}

/// `YYYY-MM-DDTHH:MM:SS`.
impl fmt::Display for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}T{}", self.date, self.time.format(true))
    }
}

impl From<Date> for DateTime {
    /// Midnight at the start of the day.
    fn from(date: Date) -> DateTime {
        DateTime { date, time: Time::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Date {
        Date::parse(s).unwrap()
    }

    #[test]
    fn known_dates() {
        assert_eq!(Date::from_days(0), d("1970-01-01"));
        assert_eq!(d("2000-03-01").to_days(), 11_017);
        assert_eq!(d("1969-12-31").to_days(), -1);
        assert_eq!(d("0001-01-01").weekday(), Weekday::Mon);
        assert_eq!(d("1970-01-01").weekday(), Weekday::Thu);
        assert_eq!(d("2000-01-01").weekday(), Weekday::Sat);
        assert_eq!(d("2026-11-26").weekday(), Weekday::Thu);
        assert_eq!(d("1582-10-15").weekday(), Weekday::Fri);
        // every day of four centuries goes there and back
        for n in -146_097..146_097 {
            assert_eq!(Date::from_days(n).to_days(), n);
        }
    }

    #[test]
    fn leap_years() {
        assert!(is_leap_year(2024) && is_leap_year(2000) && is_leap_year(1600));
        assert!(!is_leap_year(2023) && !is_leap_year(1900) && !is_leap_year(2100));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(1900, 2), 28);
        assert_eq!(Date::new(2023, 2, 29), None);
        assert_eq!(d("2024-02-28").add_days(1), d("2024-02-29"));
        assert_eq!(d("2023-02-28").add_days(1), d("2023-03-01"));
        assert_eq!(d("2024-12-31").day_of_year(), 366);
    }

    #[test]
    fn months() {
        assert_eq!(d("2024-01-31").add_months(1), d("2024-02-29"));
        assert_eq!(d("2023-01-31").add_months(1), d("2023-02-28"));
        assert_eq!(d("2024-03-15").add_months(-3), d("2023-12-15"));
        assert_eq!(d("2024-03-15").add_months(12), d("2025-03-15"));
    }

    #[test]
    fn iso_weeks() {
        assert_eq!(d("2021-01-03").iso_week(), (2020, 53));
        assert_eq!(d("2021-01-04").iso_week(), (2021, 1));
        assert_eq!(d("2026-11-26").iso_week(), (2026, 48));
        assert_eq!(d("2024-12-30").iso_week(), (2025, 1));
        assert_eq!(d("2015-12-31").iso_week(), (2015, 53));
    }

    #[test]
    fn month_grids() {
        // November 2026 starts on a Sunday
        let g = d("2026-11-10").month_grid(Weekday::Mon);
        assert_eq!((g[0], g[6], g[41]), (d("2026-10-26"), d("2026-11-01"), d("2026-12-06")));
        let g = d("2026-11-10").month_grid(Weekday::Sun);
        assert_eq!((g[0], g[29]), (d("2026-11-01"), d("2026-11-30")));
        // February 2021 fills exactly four weeks from Monday the 1st
        assert_eq!(d("2021-02-01").month_grid(Weekday::Mon)[0], d("2021-02-01"));
    }

    #[test]
    fn iso_text() {
        assert_eq!(d("2026-01-05").to_string(), "2026-01-05");
        for bad in ["2026-1-05", "2026-13-01", "2026-02-30", "26-01-01", "2026/01/01", "abcd-ef-gh", ""] {
            assert_eq!(Date::parse(bad), None, "{bad}");
        }
        assert_eq!(Time::parse("09:05"), Some(Time { hour: 9, minute: 5, second: 0 }));
        assert_eq!(Time::parse("23:59:59").unwrap().format(true), "23:59:59");
        assert_eq!(Time::parse("24:00"), None);
        assert_eq!(Time::parse("9:05"), None);
        assert_eq!(Time::new(0, 30, 0).unwrap().hour12(), (12, false));
        assert_eq!(Time::new(13, 0, 0).unwrap().hour12(), (1, true));
    }
    #[test]
    fn date_times() {
        let t = DateTime::parse("2026-11-26T14:05").unwrap();
        assert_eq!((t.date, t.time), (d("2026-11-26"), Time { hour: 14, minute: 5, second: 0 }));
        assert_eq!(DateTime::parse("2026-11-26 14:05:09Z").unwrap().time.second, 9);
        assert_eq!(DateTime::parse("2026-11-26").unwrap().time, Time::default());
        assert_eq!(DateTime::parse("0").unwrap().to_string(), "1970-01-01T00:00:00");
        assert_eq!(DateTime::parse("1764165909").unwrap().to_string(), "2025-11-26T14:05:09");
        for bad in ["2026-13-01", "2026-02-30T10:00", "2026-11-26T25:00", "2026-11-26T14", "2026-11-26X14:00", "x"] {
            assert_eq!(DateTime::parse(bad), None, "{bad}");
        }
        let before = DateTime::parse("1969-12-31T23:59:59").unwrap();
        assert_eq!(before.unix(), -1);
        assert_eq!(DateTime::from_unix(-1), before);
    }
}
