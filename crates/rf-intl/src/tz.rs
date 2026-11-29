//! Time zones: the offset from UTC of a zone at a point in time.
//!
//! The zones come from the system, not from a table in the program:
//!
//! - Linux and macOS: the tz database files (`/usr/share/zoneinfo`, or
//!   `TZDIR`), TZif version 1 to 4, with the POSIX rule at their end for
//!   the years after the last change in the file.
//! - Windows: the time zone API (`EnumDynamicTimeZoneInformation`,
//!   `GetTimeZoneInformationForYear`) with CLDR's map from IANA names to
//!   Windows names.
//! - The web: the browser's own Intl (imports of the page's loader).
//!
//! `UTC`, `Etc/UTC`, `GMT` and fixed offsets (`+05:30`) need no system data.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// The offset of a zone at one moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneOffset {
    /// Seconds east of UTC (`3600` in Berlin in winter).
    pub offset: i32,
    /// True in summer time.
    pub dst: bool,
}

/// A time zone (`Europe/Berlin`).
#[derive(Debug)]
pub struct TimeZone {
    name: String,
    kind: Kind,
}

#[derive(Debug)]
enum Kind {
    Fixed(i32),
    #[cfg(not(any(windows, target_arch = "wasm32")))]
    Tzif(Tzif),
    #[cfg(windows)]
    Windows(Box<windows::Zone>),
    #[cfg(target_arch = "wasm32")]
    Web,
}

static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<TimeZone>>>>> = OnceLock::new();

/// A test can set the local zone (None: the system's).
static LOCAL_OVERRIDE: Mutex<Option<String>> = Mutex::new(None);

impl TimeZone {
    /// The zone of an IANA name (`"America/New_York"`), `"UTC"` or an
    /// offset (`"+05:30"`). None when the system does not know it.
    pub fn find(name: &str) -> Option<Arc<TimeZone>> {
        let name = name.trim();
        if let Some(z) = fixed(name) {
            return Some(Arc::new(z));
        }
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(z) = cache.lock().ok()?.get(name) {
            return z.clone();
        }
        let z = load(name).map(Arc::new);
        if let Ok(mut c) = cache.lock() {
            c.insert(name.to_string(), z.clone());
        }
        z
    }

    /// UTC.
    pub fn utc() -> Arc<TimeZone> {
        Arc::new(TimeZone { name: "UTC".into(), kind: Kind::Fixed(0) })
    }

    /// The zone of the system (the `TZ` variable, `/etc/localtime`, the
    /// Windows setting, the browser's). UTC when it cannot be found.
    pub fn local() -> Arc<TimeZone> {
        let name = local_name();
        TimeZone::find(&name).unwrap_or_else(TimeZone::utc)
    }

    /// Use this zone as the local one (None: the system's again). For tests
    /// and for apps that show the time of another place everywhere.
    pub fn set_local(name: Option<&str>) {
        if let Ok(mut l) = LOCAL_OVERRIDE.lock() {
            *l = name.map(str::to_string);
        }
    }

    /// The name: `Europe/Berlin`, `UTC`, `+05:30`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The offset at a time (seconds since 1970 UTC).
    pub fn offset_at(&self, unix: i64) -> ZoneOffset {
        match &self.kind {
            Kind::Fixed(o) => ZoneOffset { offset: *o, dst: false },
            #[cfg(not(any(windows, target_arch = "wasm32")))]
            Kind::Tzif(t) => t.offset_at(unix),
            #[cfg(windows)]
            Kind::Windows(z) => z.offset_at(unix),
            #[cfg(target_arch = "wasm32")]
            Kind::Web => web::offset_at(&self.name, unix),
        }
    }

    /// The time in UTC of a wall-clock time in this zone (seconds since
    /// 1970 as if the wall clock were UTC). A time that a change to summer
    /// time skips is moved forward, as JavaScript does.
    pub fn local_to_utc(&self, local: i64) -> i64 {
        let first = self.offset_at(local - i64::from(self.offset_at(local).offset));
        let guess = local - i64::from(first.offset);
        let second = self.offset_at(guess);
        if second.offset == first.offset {
            return guess;
        }
        // in a gap or an overlap: take the earlier offset (the one before the change)
        let before = self.offset_at(local - 86400);
        local - i64::from(before.offset)
    }
}

/// `UTC`, `GMT`, `Etc/UTC`, `+01:00`, `-0530`.
fn fixed(name: &str) -> Option<TimeZone> {
    let upper = name.to_ascii_uppercase();
    if matches!(upper.as_str(), "UTC" | "GMT" | "ETC/UTC" | "ETC/GMT" | "Z" | "ETC/UCT" | "UCT" | "ETC/ZULU" | "ZULU") {
        return Some(TimeZone { name: "UTC".into(), kind: Kind::Fixed(0) });
    }
    let (sign, rest) = match name.as_bytes().first()? {
        b'+' => (1, &name[1..]),
        b'-' => (-1, &name[1..]),
        _ => return None,
    };
    let digits: String = rest.chars().filter(|c| *c != ':').collect();
    if !(digits.len() == 2 || digits.len() == 4) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let h: i32 = digits[..2].parse().ok()?;
    let m: i32 = if digits.len() == 4 { digits[2..].parse().ok()? } else { 0 };
    if h > 23 || m > 59 {
        return None;
    }
    let canonical = format!("{}{h:02}:{m:02}", if sign < 0 { '-' } else { '+' });
    Some(TimeZone { name: canonical, kind: Kind::Fixed(sign * (h * 3600 + m * 60)) })
}

fn local_name() -> String {
    if let Ok(l) = LOCAL_OVERRIDE.lock()
        && let Some(n) = l.as_ref()
    {
        return n.clone();
    }
    system_local_name().unwrap_or_else(|| "UTC".into())
}

#[cfg(not(any(windows, target_arch = "wasm32")))]
fn system_local_name() -> Option<String> {
    if let Some(tz) = rf_util::env::raw("TZ") {
        let tz = tz.trim_start_matches(':').to_string();
        if !tz.is_empty() {
            return Some(tz.strip_prefix(&format!("{}/", zoneinfo_dir().display())).map(str::to_string).unwrap_or(tz));
        }
    }
    // /etc/localtime -> /usr/share/zoneinfo/Europe/Berlin
    let target = std::fs::read_link("/etc/localtime").ok()?;
    let s = target.to_string_lossy().to_string();
    let i = s.find("zoneinfo/")?;
    Some(s[i + "zoneinfo/".len()..].to_string())
}

#[cfg(windows)]
fn system_local_name() -> Option<String> {
    windows::local_name()
}

#[cfg(target_arch = "wasm32")]
fn system_local_name() -> Option<String> {
    web::local_name()
}

#[cfg(not(any(windows, target_arch = "wasm32")))]
fn zoneinfo_dir() -> std::path::PathBuf {
    if let Some(d) = rf_util::env::raw("TZDIR").filter(|d| !d.is_empty()) {
        return d.into();
    }
    for d in ["/usr/share/zoneinfo", "/var/db/timezone/zoneinfo", "/usr/lib/zoneinfo", "/usr/share/lib/zoneinfo"] {
        if std::path::Path::new(d).is_dir() {
            return d.into();
        }
    }
    "/usr/share/zoneinfo".into()
}

#[cfg(not(any(windows, target_arch = "wasm32")))]
fn load(name: &str) -> Option<TimeZone> {
    if name.is_empty() || name.contains("..") || name.starts_with('/') {
        return None;
    }
    let bytes = std::fs::read(zoneinfo_dir().join(name)).ok()?;
    let t = Tzif::parse(&bytes)?;
    Some(TimeZone { name: name.to_string(), kind: Kind::Tzif(t) })
}

#[cfg(windows)]
fn load(name: &str) -> Option<TimeZone> {
    windows::Zone::find(name).map(|z| TimeZone { name: name.to_string(), kind: Kind::Windows(Box::new(z)) })
}

#[cfg(target_arch = "wasm32")]
fn load(name: &str) -> Option<TimeZone> {
    web::known(name).then(|| TimeZone { name: name.to_string(), kind: Kind::Web })
}

// ---- TZif files ------------------------------------------------------------------

/// A zone read from a TZif file.
#[derive(Debug, Default)]
#[cfg_attr(any(windows, target_arch = "wasm32"), allow(dead_code))]
pub(crate) struct Tzif {
    transitions: Vec<i64>,
    /// The type after each transition.
    index: Vec<u8>,
    /// (offset, dst) of each type.
    types: Vec<(i32, bool)>,
    /// The rule for times after the last transition.
    rule: Option<PosixRule>,
}

#[cfg_attr(any(windows, target_arch = "wasm32"), allow(dead_code))]
impl Tzif {
    pub fn parse(b: &[u8]) -> Option<Tzif> {
        if b.len() < 44 || &b[..4] != b"TZif" {
            return None;
        }
        let version = b[4];
        let u32_at = |i: usize| -> Option<usize> { Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize) };
        let counts = |at: usize| -> Option<[usize; 6]> { Some([u32_at(at + 20)?, u32_at(at + 24)?, u32_at(at + 28)?, u32_at(at + 32)?, u32_at(at + 36)?, u32_at(at + 40)?]) };
        let [isut, isstd, leap, time, typ, chars] = counts(0)?;
        let (start, wide) = if version >= b'2' {
            let v1 = 44 + time * 4 + time + typ * 6 + chars + leap * 8 + isstd + isut;
            (v1, true)
        } else {
            (0, false)
        };
        let [isut, isstd, leap, time, typ, chars] = if wide { counts(start)? } else { [isut, isstd, leap, time, typ, chars] };
        let mut at = start + 44;
        let tsize = if wide { 8 } else { 4 };
        let mut transitions = Vec::with_capacity(time);
        for i in 0..time {
            let p = at + i * tsize;
            let v = if wide { i64::from_be_bytes(b.get(p..p + 8)?.try_into().ok()?) } else { i64::from(i32::from_be_bytes(b.get(p..p + 4)?.try_into().ok()?)) };
            transitions.push(v);
        }
        at += time * tsize;
        let index = b.get(at..at + time)?.to_vec();
        at += time;
        let mut types = Vec::with_capacity(typ);
        for i in 0..typ {
            let p = at + i * 6;
            let off = i32::from_be_bytes(b.get(p..p + 4)?.try_into().ok()?);
            types.push((off, *b.get(p + 4)? != 0));
        }
        at += typ * 6 + chars + leap * (tsize + 4) + isstd + isut;
        let rule = if wide {
            let rest = b.get(at..)?;
            let text = std::str::from_utf8(rest).ok()?.trim_matches('\n');
            PosixRule::parse(text)
        } else {
            None
        };
        if types.is_empty() {
            return None;
        }
        Some(Tzif { transitions, index, types, rule })
    }

    pub fn offset_at(&self, t: i64) -> ZoneOffset {
        let n = self.transitions.partition_point(|&x| x <= t);
        if n == self.transitions.len()
            && let Some(rule) = &self.rule
            && (n > 0 || self.transitions.is_empty())
        {
            return rule.offset_at(t);
        }
        let ty = if n == 0 {
            // before the first change: the first type that is not summer time
            self.types.iter().position(|t| !t.1).unwrap_or(0)
        } else {
            self.index[n - 1] as usize
        };
        let (offset, dst) = self.types.get(ty).copied().unwrap_or((0, false));
        ZoneOffset { offset, dst }
    }
}

/// A POSIX TZ rule: `CET-1CEST,M3.5.0,M10.5.0/3`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PosixRule {
    std: i32,
    dst: Option<(i32, RuleDate, i32, RuleDate, i32)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum RuleDate {
    /// Month, week (5: the last), weekday (0: Sunday).
    M(u32, u32, u32),
    /// Day 1 to 365, no Feb 29.
    J(u32),
    /// Day 0 to 365.
    N(u32),
}

impl PosixRule {
    pub fn parse(s: &str) -> Option<PosixRule> {
        let mut p = s;
        let name = |p: &mut &str| -> Option<()> {
            if let Some(rest) = p.strip_prefix('<') {
                let end = rest.find('>')?;
                *p = &rest[end + 1..];
            } else {
                let n = p.bytes().take_while(u8::is_ascii_alphabetic).count();
                if n < 3 {
                    return None;
                }
                *p = &p[n..];
            }
            Some(())
        };
        // [+-]hh[:mm[:ss]] -> seconds
        let time = |p: &mut &str| -> Option<i32> {
            let mut sign = 1;
            if let Some(r) = p.strip_prefix('-') {
                sign = -1;
                *p = r;
            } else if let Some(r) = p.strip_prefix('+') {
                *p = r;
            }
            let n = p.bytes().take_while(|b| b.is_ascii_digit() || *b == b':').count();
            let (t, rest) = p.split_at(n);
            *p = rest;
            let mut parts = t.split(':').map(|x| x.parse::<i32>().unwrap_or(0));
            let (h, m, s) = (parts.next()?, parts.next().unwrap_or(0), parts.next().unwrap_or(0));
            Some(sign * (h * 3600 + m * 60 + s))
        };
        name(&mut p)?;
        let std = -time(&mut p)?;
        if p.is_empty() {
            return Some(PosixRule { std, dst: None });
        }
        name(&mut p)?;
        let dst_off = if p.starts_with(',') { std + 3600 } else { -time(&mut p)? };
        let date = |p: &mut &str| -> Option<(RuleDate, i32)> {
            *p = p.strip_prefix(',')?;
            let n = p.find([',', '/']).unwrap_or(p.len());
            let (d, rest) = p.split_at(n);
            *p = rest;
            let d = if let Some(m) = d.strip_prefix('M') {
                let v: Vec<u32> = m.split('.').filter_map(|x| x.parse().ok()).collect();
                if v.len() != 3 {
                    return None;
                }
                RuleDate::M(v[0], v[1], v[2])
            } else if let Some(j) = d.strip_prefix('J') {
                RuleDate::J(j.parse().ok()?)
            } else {
                RuleDate::N(d.parse().ok()?)
            };
            let t = if let Some(r) = p.strip_prefix('/') {
                *p = r;
                time(p)?
            } else {
                7200
            };
            Some((d, t))
        };
        let (start, start_t) = date(&mut p)?;
        let (end, end_t) = date(&mut p)?;
        Some(PosixRule { std, dst: Some((dst_off, start, start_t, end, end_t)) })
    }

    pub fn offset_at(&self, t: i64) -> ZoneOffset {
        let Some((dst, start, start_t, end, end_t)) = self.dst else { return ZoneOffset { offset: self.std, dst: false } };
        // the year of the local standard time
        let year = crate::date::civil_from_days((t + i64::from(self.std)).div_euclid(86400)).0;
        let at = |d: RuleDate, time: i32, offset: i32| -> i64 { day_of(year, d) * 86400 + i64::from(time) - i64::from(offset) };
        let s = at(start, start_t, self.std);
        let e = at(end, end_t, dst);
        let in_dst = if s < e { t >= s && t < e } else { !(t >= e && t < s) };
        if in_dst { ZoneOffset { offset: dst, dst: true } } else { ZoneOffset { offset: self.std, dst: false } }
    }
}

/// Days since 1970 of a rule date in a year.
fn day_of(year: i32, d: RuleDate) -> i64 {
    use crate::date::days_from_civil;
    match d {
        RuleDate::J(n) => {
            let leap = crate::date::is_leap(year);
            let n = i64::from(n);
            days_from_civil(year, 1, 1) + n - 1 + i64::from(leap && n >= 60)
        }
        RuleDate::N(n) => days_from_civil(year, 1, 1) + i64::from(n),
        RuleDate::M(m, w, wd) => {
            let first = days_from_civil(year, m, 1);
            // 1970-01-01 was a Thursday (4)
            let first_wd = (first + 4).rem_euclid(7) as u32;
            let mut day = first + i64::from((wd + 7 - first_wd) % 7) + 7 * i64::from(w.saturating_sub(1));
            let next = if m == 12 { days_from_civil(year + 1, 1, 1) } else { days_from_civil(year, m + 1, 1) };
            while day >= next {
                day -= 7;
            }
            day
        }
    }
}

// ---- Windows ------------------------------------------------------------------------

#[cfg(windows)]
mod windows {
    //! The Windows time zone API, by hand (no crates).
    #![allow(non_snake_case, clippy::upper_case_acronyms)]

    use super::ZoneOffset;
    use crate::generated::WINDOWS_ZONES;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct SYSTEMTIME {
        wYear: u16,
        wMonth: u16,
        wDayOfWeek: u16,
        wDay: u16,
        wHour: u16,
        wMinute: u16,
        wSecond: u16,
        wMilliseconds: u16,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct TIME_ZONE_INFORMATION {
        Bias: i32,
        StandardName: [u16; 32],
        StandardDate: SYSTEMTIME,
        StandardBias: i32,
        DaylightName: [u16; 32],
        DaylightDate: SYSTEMTIME,
        DaylightBias: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) struct DYNAMIC_TIME_ZONE_INFORMATION {
        Bias: i32,
        StandardName: [u16; 32],
        StandardDate: SYSTEMTIME,
        StandardBias: i32,
        DaylightName: [u16; 32],
        DaylightDate: SYSTEMTIME,
        DaylightBias: i32,
        TimeZoneKeyName: [u16; 128],
        DynamicDaylightTimeDisabled: u8,
    }

    impl std::fmt::Debug for DYNAMIC_TIME_ZONE_INFORMATION {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "DYNAMIC_TIME_ZONE_INFORMATION({})", wide(&self.TimeZoneKeyName))
        }
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDynamicTimeZoneInformation(info: *mut DYNAMIC_TIME_ZONE_INFORMATION) -> u32;
        fn GetTimeZoneInformationForYear(year: u16, dynamic: *const DYNAMIC_TIME_ZONE_INFORMATION, info: *mut TIME_ZONE_INFORMATION) -> i32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn EnumDynamicTimeZoneInformation(index: u32, info: *mut DYNAMIC_TIME_ZONE_INFORMATION) -> u32;
    }

    fn zeroed<T: Copy>() -> T {
        // SAFETY: the structs are plain data; all zeros is a valid value
        unsafe { std::mem::zeroed() }
    }

    fn wide(w: &[u16]) -> String {
        let n = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..n])
    }

    #[derive(Debug)]
    pub(super) struct Zone {
        info: DYNAMIC_TIME_ZONE_INFORMATION,
    }

    impl Zone {
        /// The Windows zone of an IANA name (through CLDR's windowsZones).
        pub fn find(iana: &str) -> Option<Zone> {
            let key = WINDOWS_ZONES.iter().find(|(_, _, zones)| zones.split(' ').any(|z| z == iana)).map(|(w, _, _)| *w)?;
            let mut i = 0;
            loop {
                let mut info: DYNAMIC_TIME_ZONE_INFORMATION = zeroed();
                // SAFETY: info is a valid, writable struct of the right size
                if unsafe { EnumDynamicTimeZoneInformation(i, &mut info) } != 0 {
                    return None;
                }
                if wide(&info.TimeZoneKeyName) == key {
                    return Some(Zone { info });
                }
                i += 1;
            }
        }

        pub fn offset_at(&self, unix: i64) -> ZoneOffset {
            let std_off = -self.info.Bias * 60;
            let year = crate::date::civil_from_days((unix + i64::from(std_off)).div_euclid(86400)).0;
            let mut tzi: TIME_ZONE_INFORMATION = zeroed();
            // SAFETY: both pointers are valid structs of the right size
            if unsafe { GetTimeZoneInformationForYear(year.clamp(1601, 30827) as u16, &self.info, &mut tzi) } == 0 {
                return ZoneOffset { offset: std_off, dst: false };
            }
            let std = -(tzi.Bias + tzi.StandardBias) * 60;
            let dst = -(tzi.Bias + tzi.DaylightBias) * 60;
            if tzi.DaylightDate.wMonth == 0 || tzi.StandardDate.wMonth == 0 {
                return ZoneOffset { offset: std, dst: false };
            }
            let at = |d: &SYSTEMTIME, offset: i32| -> i64 {
                let rule = super::RuleDate::M(u32::from(d.wMonth), u32::from(d.wDay), u32::from(d.wDayOfWeek));
                super::day_of(year, rule) * 86400 + i64::from(d.wHour) * 3600 + i64::from(d.wMinute) * 60 + i64::from(d.wSecond) - i64::from(offset)
            };
            let s = at(&tzi.DaylightDate, std);
            let e = at(&tzi.StandardDate, dst);
            let in_dst = if s < e { unix >= s && unix < e } else { !(unix >= e && unix < s) };
            if in_dst { ZoneOffset { offset: dst, dst: true } } else { ZoneOffset { offset: std, dst: false } }
        }
    }

    /// The IANA name of the zone Windows is set to.
    pub fn local_name() -> Option<String> {
        let mut info: DYNAMIC_TIME_ZONE_INFORMATION = zeroed();
        // SAFETY: info is a valid, writable struct
        if unsafe { GetDynamicTimeZoneInformation(&mut info) } == u32::MAX {
            return None;
        }
        let key = wide(&info.TimeZoneKeyName);
        WINDOWS_ZONES.iter().find(|(w, t, _)| *w == key && *t == "001").map(|(_, _, z)| z.split(' ').next().unwrap_or("UTC").to_string())
    }
}

// ---- the web ------------------------------------------------------------------------

#[cfg(target_arch = "wasm32")]
mod web {
    //! The browser's zones, through imports of the page's loader (web/renderfi.js).
    use super::ZoneOffset;

    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        /// The offset in minutes east of UTC of a zone at a time (ms since
        /// 1970), from Intl.DateTimeFormat; NaN for a zone the browser does not know.
        fn rf_tz_offset(name: *const u8, len: usize, unix_ms: f64) -> f64;
        /// The browser's zone name into `buf`; gives its length.
        fn rf_tz_local(buf: *mut u8, cap: usize) -> usize;
    }

    fn minutes(name: &str, unix: i64) -> f64 {
        // SAFETY: the pointer and length describe a valid UTF-8 text
        unsafe { rf_tz_offset(name.as_ptr(), name.len(), unix as f64 * 1000.0) }
    }

    pub fn known(name: &str) -> bool {
        !minutes(name, 0).is_nan()
    }

    pub fn offset_at(name: &str, unix: i64) -> ZoneOffset {
        let m = minutes(name, unix);
        let offset = if m.is_nan() { 0 } else { (m * 60.0) as i32 };
        // summer time: more than the smaller of January's and July's offsets
        let year = crate::date::civil_from_days(unix.div_euclid(86400)).0;
        let jan = minutes(name, crate::date::days_from_civil(year, 1, 1) * 86400);
        let jul = minutes(name, crate::date::days_from_civil(year, 7, 1) * 86400);
        ZoneOffset { offset, dst: m > jan.min(jul) }
    }

    pub fn local_name() -> Option<String> {
        let mut buf = [0u8; 128];
        // SAFETY: the buffer is writable for its length
        let n = unsafe { rf_tz_local(buf.as_mut_ptr(), buf.len()) }.min(buf.len());
        std::str::from_utf8(&buf[..n]).ok().map(str::to_string).filter(|s| !s.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_rules() {
        let r = PosixRule::parse("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        // 2026-03-29 01:00 UTC: summer time starts in Berlin
        assert_eq!(r.offset_at(1774746000 - 1), ZoneOffset { offset: 3600, dst: false });
        assert_eq!(r.offset_at(1774746000), ZoneOffset { offset: 7200, dst: true });
        // 2026-10-25 01:00 UTC: it ends
        assert_eq!(r.offset_at(1792890000 - 1), ZoneOffset { offset: 7200, dst: true });
        assert_eq!(r.offset_at(1792890000), ZoneOffset { offset: 3600, dst: false });
        // the south: Sydney has summer time in January
        let s = PosixRule::parse("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        assert!(s.offset_at(1767225600).dst);
        assert!(!s.offset_at(1782864000).dst);
        assert_eq!(PosixRule::parse("<+0530>-5:30").unwrap().offset_at(0).offset, 19800);
        assert_eq!(PosixRule::parse("EST5EDT,M3.2.0,M11.1.0").unwrap().offset_at(0).offset, -18000);
    }

    #[test]
    fn fixed_zones() {
        assert_eq!(TimeZone::find("UTC").unwrap().offset_at(0).offset, 0);
        assert_eq!(TimeZone::find("+05:30").unwrap().offset_at(0).offset, 19800);
        assert_eq!(TimeZone::find("-0800").unwrap().name(), "-08:00");
        assert!(TimeZone::find("Mars/Base").is_none());
    }

    /// The system's tz database (skipped when it has no Berlin).
    #[cfg(not(any(windows, target_arch = "wasm32")))]
    #[test]
    fn system_zones_around_dst() {
        let Some(berlin) = TimeZone::find("Europe/Berlin") else { return };
        assert_eq!(berlin.offset_at(1774746000 - 1).offset, 3600);
        assert_eq!(berlin.offset_at(1774746000).offset, 7200);
        assert_eq!(berlin.offset_at(0).offset, 3600);
        let ny = TimeZone::find("America/New_York").unwrap();
        // 2026-03-08 07:00 UTC: 2 AM in New York becomes 3 AM
        assert_eq!(ny.offset_at(1772953200 - 1).offset, -18000);
        assert_eq!(ny.offset_at(1772953200).offset, -14400);
        // a time in the gap (2:30 AM) moves forward; one in the overlap takes the first
        let local = crate::date::days_from_civil(2026, 3, 8) * 86400 + 2 * 3600 + 1800;
        assert_eq!(ny.local_to_utc(local), local + 18000);
        let kolkata = TimeZone::find("Asia/Kolkata").unwrap();
        assert_eq!(kolkata.offset_at(1_800_000_000).offset, 19800);
        // far in the future: the POSIX rule at the end of the file
        assert_eq!(berlin.offset_at(4_102_444_800 + 180 * 86400).offset, 7200);
    }
}
