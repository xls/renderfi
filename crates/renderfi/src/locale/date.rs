//! Gregorian calendar math: dates, times and week days, with no time zones.
//!
//! Days are counted from 1970-01-01 (day 0) with the proleptic Gregorian
//! calendar, so any year works (also before 1582 and before year 1).
//! The conversions are Howard Hinnant's `days_from_civil` and
//! `civil_from_days`: a few integer operations, no tables, no loops.
//!
//! Date pickers, calendars and the `{when:date}` placeholder all use this
//! one copy.

/// A day of the Gregorian calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub year: i32,
    /// 1 to 12.
    pub month: u8,
    /// 1 to the days of the month.
    pub day: u8,
}

/// A date with a time of day (no time zone, no leap seconds).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime {
    pub date: Date,
    /// 0 to 23.
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

/// True for leap years: every 4th year, but not every 100th, but every 400th.
pub fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Days in a month (1 to 12) of a year. 0 for a month outside 1..=12.
pub fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

impl Date {
    /// The date, if it exists (`Date::new(2023, 2, 29)` is None).
    pub fn new(year: i32, month: u8, day: u8) -> Option<Date> {
        (day >= 1 && day <= days_in_month(year, month)).then_some(Date { year, month, day })
    }

    /// The date `days` days after 1970-01-01 (negative: before it).
    pub fn from_days(days: i64) -> Date {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097); // day of the era, 0..=146096
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // year of the era
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // day of the year from March 1
        let mp = (5 * doy + 2) / 153; // month from March, 0..=11
        let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
        let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
        Date { year, month, day }
    }

    /// Days since 1970-01-01 (negative before it).
    pub fn days(self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let m = i64::from(self.month);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// The day of the week: 0 = Monday ... 6 = Sunday (ISO 8601 order).
    pub fn weekday(self) -> u8 {
        // 1970-01-01 was a Thursday (3)
        (self.days() + 3).rem_euclid(7) as u8
    }

    /// The date `n` days later (earlier when `n` is negative).
    pub fn add_days(self, n: i64) -> Date {
        Date::from_days(self.days() + n)
    }

    /// The date `n` months later. The day is kept, or made the last day of
    /// a shorter month (Jan 31 + 1 month = Feb 28 or 29).
    pub fn add_months(self, n: i32) -> Date {
        let m = i64::from(self.year) * 12 + i64::from(self.month) - 1 + i64::from(n);
        let year = m.div_euclid(12) as i32;
        let month = m.rem_euclid(12) as u8 + 1;
        Date { year, month, day: self.day.min(days_in_month(year, month)) }
    }

    /// Day of the year: 1 for January 1.
    pub fn ordinal(self) -> u16 {
        (self.days() - Date { year: self.year, month: 1, day: 1 }.days() + 1) as u16
    }

    /// The ISO 8601 week: (week-based year, week 1 to 53). Week 1 is the
    /// week (Monday to Sunday) with the year's first Thursday.
    pub fn iso_week(self) -> (i32, u8) {
        // the Thursday of this week decides the year
        let thursday = self.add_days(3 - i64::from(self.weekday()));
        let week = (thursday.ordinal() - 1) / 7 + 1;
        (thursday.year, week as u8)
    }

    /// The first day of the month.
    pub fn first_of_month(self) -> Date {
        Date { day: 1, ..self }
    }

    /// Read `yyyy-MM-dd` (the year may have a sign and more digits).
    pub fn parse_iso(s: &str) -> Option<Date> {
        let s = s.trim();
        let (sign, rest) = match s.strip_prefix('-') {
            Some(r) => (-1, r),
            None => (1, s.strip_prefix('+').unwrap_or(s)),
        };
        let mut it = rest.splitn(3, '-');
        let (y, m, d) = (it.next()?, it.next()?, it.next()?);
        let digits = |t: &str, n: usize| t.len() >= n && t.bytes().all(|b| b.is_ascii_digit());
        if !digits(y, 4) || !(digits(m, 2) && m.len() == 2) || !(digits(d, 2) && d.len() == 2) {
            return None;
        }
        Date::new(sign * y.parse::<i32>().ok()?, m.parse().ok()?, d.parse().ok()?)
    }

    /// `yyyy-MM-dd`.
    pub fn to_iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl DateTime {
    /// A date and time, if both are valid.
    pub fn new(date: Date, hour: u8, minute: u8, second: u8) -> Option<DateTime> {
        (hour < 24 && minute < 60 && second < 60).then_some(DateTime { date, hour, minute, second })
    }

    /// From seconds since 1970-01-01 00:00 (Unix time, read as UTC).
    pub fn from_unix(seconds: i64) -> DateTime {
        let (days, s) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
        DateTime { date: Date::from_days(days), hour: (s / 3600) as u8, minute: (s / 60 % 60) as u8, second: (s % 60) as u8 }
    }

    /// Seconds since 1970-01-01 00:00.
    pub fn unix(self) -> i64 {
        self.date.days() * 86_400 + i64::from(self.hour) * 3600 + i64::from(self.minute) * 60 + i64::from(self.second)
    }

    /// Read `yyyy-MM-dd`, `yyyy-MM-ddTHH:mm` or `yyyy-MM-ddTHH:mm:ss` (a
    /// space works instead of `T`; a trailing `Z` is allowed), or a whole
    /// number of Unix seconds.
    pub fn parse(s: &str) -> Option<DateTime> {
        let s = s.trim();
        let s = s.strip_suffix('Z').unwrap_or(s);
        if let Ok(secs) = s.parse::<i64>() {
            return Some(DateTime::from_unix(secs));
        }
        // the date part ends at 'T' or ' ' after the first character (a sign may lead)
        let split = s.char_indices().skip(1).find(|&(_, c)| c == 'T' || c == ' ').map(|(i, _)| i);
        let (date, time) = match split {
            Some(i) => (&s[..i], Some(&s[i + 1..])),
            None => (s, None),
        };
        let date = Date::parse_iso(date)?;
        let Some(time) = time else { return DateTime::new(date, 0, 0, 0) };
        let mut it = time.split(':');
        let mut part = |required: bool| -> Option<u8> {
            match it.next() {
                Some(t) if t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit()) => t.parse().ok(),
                None if !required => Some(0),
                _ => None,
            }
        };
        let (h, m, sec) = (part(true)?, part(true)?, part(false)?);
        if it.next().is_some() {
            return None;
        }
        DateTime::new(date, h, m, sec)
    }

    /// `yyyy-MM-ddTHH:mm:ss`.
    pub fn to_iso(self) -> String {
        format!("{}T{:02}:{:02}:{:02}", self.date.to_iso(), self.hour, self.minute, self.second)
    }
}

impl From<Date> for DateTime {
    /// Midnight at the start of the day.
    fn from(date: Date) -> DateTime {
        DateTime { date, hour: 0, minute: 0, second: 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_round_trip() {
        assert_eq!(Date::from_days(0), Date { year: 1970, month: 1, day: 1 });
        assert_eq!(Date::new(2000, 3, 1).unwrap().days(), 11_017);
        assert_eq!(Date::from_days(-1), Date { year: 1969, month: 12, day: 31 });
        // every day over 1200 years, around both era changes
        let start = Date::new(1500, 1, 1).unwrap().days();
        let mut prev = Date::from_days(start - 1);
        for d in start..start + 1200 * 366 {
            let date = Date::from_days(d);
            assert_eq!(date.days(), d);
            assert!(Date::new(date.year, date.month, date.day).is_some(), "{date:?}");
            assert_eq!(prev.add_days(1), date);
            prev = date;
        }
        assert_eq!(Date::from_days(Date::new(-44, 3, 15).unwrap().days()), Date { year: -44, month: 3, day: 15 });
    }

    #[test]
    fn calendar_rules() {
        assert!(is_leap_year(2000) && is_leap_year(2024) && !is_leap_year(1900) && !is_leap_year(2023));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2023, 2), 28);
        assert_eq!(days_in_month(2023, 13), 0);
        assert!(Date::new(2023, 2, 29).is_none() && Date::new(2023, 4, 31).is_none() && Date::new(2023, 0, 1).is_none());
        // 2026-11-26 is a Thursday; 2000-01-01 a Saturday
        assert_eq!(Date::new(2026, 11, 26).unwrap().weekday(), 3);
        assert_eq!(Date::new(2000, 1, 1).unwrap().weekday(), 5);
        assert_eq!(Date::new(2024, 1, 31).unwrap().add_months(1), Date::new(2024, 2, 29).unwrap());
        assert_eq!(Date::new(2024, 1, 31).unwrap().add_months(-2), Date::new(2023, 11, 30).unwrap());
        assert_eq!(Date::new(2024, 12, 15).unwrap().add_months(1), Date::new(2025, 1, 15).unwrap());
        assert_eq!(Date::new(2024, 12, 31).unwrap().ordinal(), 366);
        // ISO weeks: 2021-01-03 is in week 53 of 2020, 2024-12-30 in week 1 of 2025
        assert_eq!(Date::new(2021, 1, 3).unwrap().iso_week(), (2020, 53));
        assert_eq!(Date::new(2024, 12, 30).unwrap().iso_week(), (2025, 1));
        assert_eq!(Date::new(2026, 11, 26).unwrap().iso_week(), (2026, 48));
    }

    #[test]
    fn parse_and_unix() {
        let d = DateTime::parse("2026-11-26T14:05").unwrap();
        assert_eq!((d.date, d.hour, d.minute, d.second), (Date::new(2026, 11, 26).unwrap(), 14, 5, 0));
        assert_eq!(DateTime::parse("2026-11-26 14:05:09Z").unwrap().second, 9);
        assert_eq!(DateTime::parse("2026-11-26").unwrap().hour, 0);
        assert_eq!(DateTime::parse("0").unwrap().to_iso(), "1970-01-01T00:00:00");
        assert_eq!(DateTime::parse("1764165909").unwrap().to_iso(), "2025-11-26T14:05:09");
        for bad in ["2026-13-01", "2026-02-30", "26-11-26", "2026-11-26T25:00", "2026-11-26T14", "2026-1-2", "x"] {
            assert!(DateTime::parse(bad).is_none(), "{bad}");
        }
        let t = DateTime::parse("1969-12-31T23:59:59").unwrap();
        assert_eq!(t.unix(), -1);
        assert_eq!(DateTime::from_unix(-1), t);
        assert_eq!(Date::parse_iso("-0044-03-15"), Date::new(-44, 3, 15));
    }
}
