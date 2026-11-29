//! A locale: a language tag (`de-AT`), the tables it reads and the
//! extensions it asks for (`-u-nu-arab`, `-u-hc-h23`).

use crate::generated::{self as g, KEY_COUNT, TABLES};
use std::sync::OnceLock;

/// The start of each line of each table, made the first time a table is read.
static LINES: [OnceLock<Box<[u32]>>; TABLES.len()] = [const { OnceLock::new() }; TABLES.len()];

/// The text of line `key` of table `t`.
fn line(t: usize, key: usize) -> &'static str {
    let text = TABLES[t].lines;
    let starts = LINES[t].get_or_init(|| {
        let mut v = Vec::with_capacity(KEY_COUNT + 1);
        v.push(0u32);
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                v.push(i as u32 + 1);
            }
        }
        v.into_boxed_slice()
    });
    match (starts.get(key), starts.get(key + 1)) {
        (Some(&a), Some(&b)) => &text[a as usize..b as usize - 1],
        _ => "",
    }
}

fn table_index(tag: &str) -> Option<usize> {
    TABLES.iter().position(|t| t.tag == tag)
}

/// A clock with 12 or 24 hours (`hourCycle` of Intl).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HourCycle {
    /// 0 to 11 (`K`).
    H11,
    /// 1 to 12 (`h`).
    H12,
    /// 0 to 23 (`H`).
    H23,
    /// 1 to 24 (`k`).
    H24,
}

impl HourCycle {
    pub fn parse(s: &str) -> Option<HourCycle> {
        Some(match s {
            "h11" => HourCycle::H11,
            "h12" => HourCycle::H12,
            "h23" => HourCycle::H23,
            "h24" => HourCycle::H24,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            HourCycle::H11 => "h11",
            HourCycle::H12 => "h12",
            HourCycle::H23 => "h23",
            HourCycle::H24 => "h24",
        }
    }
}

/// A locale ready to format: made from a BCP 47 tag like `de`, `de-AT`,
/// `zh-TW` or `ar-EG-u-nu-arab`. A tag the tables do not know falls back
/// to its language, then to English (`de-AT` -> `de` -> English), so a
/// locale is never missing.
#[derive(Clone, Debug)]
pub struct Locale {
    tag: String,
    language: String,
    region: Option<String>,
    /// Tables to read, the most specific first; English is the last.
    chain: Vec<u8>,
    numbering: Option<&'static str>,
    hour_cycle: Option<HourCycle>,
    numeric_collation: bool,
}

impl Default for Locale {
    fn default() -> Self {
        Locale::new("en")
    }
}

impl PartialEq for Locale {
    fn eq(&self, other: &Self) -> bool {
        self.tag == other.tag
    }
}

impl Locale {
    /// The locale of a tag. `_` works as `-`; case does not matter.
    pub fn new(tag: &str) -> Locale {
        let tag = tag.trim().replace('_', "-");
        let mut language = String::from("en");
        let (mut script, mut region) = (None::<String>, None::<String>);
        let mut explicit_script = false;
        let (mut numbering, mut hour_cycle, mut numeric_collation) = (None, None, false);
        let mut parts = tag.split('-').filter(|p| !p.is_empty());
        if let Some(l) = parts.next()
            && (2..=3).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_alphabetic())
        {
            language = l.to_ascii_lowercase();
        }
        let rest: Vec<&str> = parts.collect();
        let mut i = 0;
        while i < rest.len() {
            let p = rest[i];
            if p.len() == 1 {
                // an extension: -u-<key>-<value>...
                if p.eq_ignore_ascii_case("u") {
                    let mut j = i + 1;
                    while j + 1 < rest.len() && rest[j].len() == 2 {
                        let (key, value) = (rest[j].to_ascii_lowercase(), rest[j + 1].to_ascii_lowercase());
                        match key.as_str() {
                            "nu" => numbering = crate::number::numbering_system(&value),
                            "hc" => hour_cycle = HourCycle::parse(&value),
                            "kn" => numeric_collation = value != "false",
                            _ => {}
                        }
                        j += 2;
                    }
                }
                break;
            }
            if p.len() == 4 && p.bytes().all(|b| b.is_ascii_alphabetic()) && script.is_none() && region.is_none() {
                let mut s = p.to_ascii_lowercase();
                s[..1].make_ascii_uppercase();
                script = Some(s);
                explicit_script = true;
            } else if (p.len() == 2 && p.bytes().all(|b| b.is_ascii_alphabetic())) || (p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit())) {
                region = Some(p.to_ascii_uppercase());
            }
            i += 1;
        }
        // Chinese: the script from the region
        if language == "zh" && script.is_none() {
            script = Some(if matches!(region.as_deref(), Some("TW" | "HK" | "MO")) { "Hant".into() } else { "Hans".into() });
        }
        let mut candidates: Vec<String> = Vec::new();
        let (s, r) = (script.as_deref(), region.as_deref());
        if let (Some(s), Some(r)) = (s, r) {
            candidates.push(format!("{language}-{s}-{r}"));
        }
        if let Some(r) = r {
            candidates.push(format!("{language}-{r}"));
        }
        if let Some(s) = s {
            candidates.push(format!("{language}-{s}"));
        }
        candidates.push(language.clone());
        let mut chain: Vec<u8> = Vec::new();
        for c in &candidates {
            // zh-Hans is the table "zh"
            let c = if c == "zh-Hans" { "zh" } else { c.as_str() };
            let start = table_index(c).or_else(|| g::PARENT_LOCALES.iter().find(|(child, _)| *child == c).and_then(|(_, p)| table_index(p)));
            if let Some(mut t) = start {
                loop {
                    chain.push(t as u8);
                    match TABLES[t].parent.and_then(table_index) {
                        Some(p) => t = p,
                        None => break,
                    }
                }
                break;
            }
        }
        if chain.last() != Some(&0) {
            chain.push(0);
        }
        let mut canonical = language.clone();
        if let Some(s) = &script
            && explicit_script
        {
            canonical.push('-');
            canonical.push_str(s);
        }
        if let Some(r) = &region {
            canonical.push('-');
            canonical.push_str(r);
        }
        Locale { tag: canonical, language, region, chain, numbering, hour_cycle, numeric_collation }
    }

    /// The tag, in its usual case (`de-AT`, `zh-Hant-TW`).
    pub fn tag(&self) -> &str {
        &self.tag
    }

    /// The language (`de`).
    pub fn language(&self) -> &str {
        &self.language
    }

    /// The region of the tag (`AT`), or the likely region of the language.
    pub fn region(&self) -> &str {
        match &self.region {
            Some(r) => r,
            None => g::LIKELY_REGION.iter().find(|(l, _)| *l == self.language).map_or("US", |(_, r)| r),
        }
    }

    /// The tag of the table the locale reads first (`de` for `de-LU`).
    pub fn data_tag(&self) -> &'static str {
        TABLES[self.chain[0] as usize].tag
    }

    /// The tags of the tables the locale reads, the most specific first;
    /// `en` is the last (`de-AT`, `de`, `en`; `zh-TW`: `zh-Hant`, `en`).
    /// Other data of the locale, like the words of a widget library, can
    /// fall back the same way.
    pub fn fallback_tags(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.chain.iter().map(|&t| TABLES[t as usize].tag)
    }

    /// True for the languages written from right to left (Arabic, Hebrew, Persian, Urdu...).
    pub fn is_rtl(&self) -> bool {
        matches!(self.language.as_str(), "ar" | "he" | "fa" | "ur" | "ps" | "sd" | "ug" | "yi" | "dv" | "ckb")
    }

    /// The first day of the week: 1 is Monday ... 7 is Sunday (ISO 8601).
    pub fn first_day(&self) -> u32 {
        let r = self.region();
        let day = g::FIRST_DAY.split(' ').find_map(|e| e.strip_prefix(r)?.strip_prefix(':'));
        match day {
            Some("su") => 7,
            Some("sa") => 6,
            Some("fr") => 5,
            _ => 1,
        }
    }

    /// The numbering system asked for with `-u-nu-` (None: the locale's own).
    pub fn numbering(&self) -> Option<&'static str> {
        self.numbering
    }

    /// The hour cycle asked for with `-u-hc-`.
    pub fn hour_cycle(&self) -> Option<HourCycle> {
        self.hour_cycle
    }

    /// `-u-kn-true`: compare numbers in text by their value.
    pub fn numeric_collation(&self) -> bool {
        self.numeric_collation
    }

    /// The value of a key: the first table of the chain that has it.
    pub(crate) fn get(&self, key: usize) -> &'static str {
        self.get_from(0, key)
    }

    /// The value of a key from the `start`th table of the chain on.
    fn get_from(&self, start: usize, key: usize) -> &'static str {
        for (i, &t) in self.chain.iter().enumerate().skip(start) {
            let v = line(t as usize, key);
            if v == "\u{7f}" {
                return "";
            }
            if v == "^" {
                // the value of the line before, in this table
                return self.get_from(i, key - 1);
            }
            if !v.is_empty() {
                return v;
            }
        }
        ""
    }

    /// The `n`th item of a `|` list key.
    pub(crate) fn item(&self, key: usize, n: usize) -> &'static str {
        self.get(key).split('|').nth(n).unwrap_or("")
    }

    /// The value of `name` in a `name=value|...` map key.
    pub(crate) fn entry(&self, key: usize, name: &str) -> Option<&'static str> {
        map_get(self.get(key), name)
    }
}

/// The value of `name` in a `name=value|...` map.
pub(crate) fn map_get<'a>(map: &'a str, name: &str) -> Option<&'a str> {
    map.split('|').find_map(|e| e.strip_prefix(name)?.strip_prefix('='))
}

/// The tags of the locales with tables in this build.
pub fn available_locales() -> Vec<&'static str> {
    TABLES.iter().map(|t| t.tag).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_fall_back() {
        let l = Locale::new("de_at");
        assert_eq!(l.tag(), "de-AT");
        #[cfg(feature = "locales")]
        {
            assert_eq!(l.data_tag(), "de-AT");
            assert_eq!(Locale::new("de-LU").data_tag(), "de");
            assert_eq!(Locale::new("es-AR").data_tag(), "es-419");
            assert_eq!(Locale::new("zh-TW").data_tag(), "zh-Hant");
            assert_eq!(Locale::new("zh-TW").tag(), "zh-TW");
            assert_eq!(Locale::new("zh-Hant").tag(), "zh-Hant");
            assert_eq!(Locale::new("zh-CN").data_tag(), "zh");
            assert_eq!(Locale::new("pt-BR").data_tag(), "pt");
            assert_eq!(Locale::new("en-AU").data_tag(), "en-001");
        }
        assert_eq!(Locale::new("xx").data_tag(), "en");
        assert_eq!(Locale::new("").tag(), "en");
        assert_eq!(Locale::new("en-US").first_day(), 7);
        assert_eq!(Locale::new("de").first_day(), 1);
        assert_eq!(Locale::new("ar-EG-u-nu-arab").numbering(), Some("arab"));
        assert_eq!(Locale::new("en-u-hc-h23").hour_cycle(), Some(HourCycle::H23));
        assert!(Locale::new("he").is_rtl());
    }

    #[test]
    fn names_and_fallback_tags() {
        use crate::Width;
        let en = Locale::new("en");
        assert_eq!((en.month_name(1, Width::Long, false), en.month_name(12, Width::Short, true)), ("January", "Dec"));
        assert_eq!((en.day_name(1, Width::Long, false), en.day_name(7, Width::Short, false)), ("Monday", "Sun"));
        assert_eq!((en.day_period(false, Width::Short), en.day_period(true, Width::Short)), ("AM", "PM"));
        assert_eq!(Locale::new("xx").fallback_tags().collect::<Vec<_>>(), ["en"]);
        #[cfg(feature = "locales")]
        {
            let ru = Locale::new("ru");
            assert_eq!((ru.month_name(11, Width::Long, false), ru.month_name(11, Width::Long, true)), ("ноября", "ноябрь"));
            assert_eq!(Locale::new("de").day_name(7, Width::Short, false), "So.");
            assert_eq!(Locale::new("de-AT").fallback_tags().collect::<Vec<_>>(), ["de-AT", "de", "en"]);
            assert_eq!(Locale::new("zh-TW").fallback_tags().collect::<Vec<_>>(), ["zh-Hant", "en"]);
        }
    }
}
