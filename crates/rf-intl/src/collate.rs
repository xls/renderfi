//! Sorting text (Intl.Collator), the basics: letters before accents
//! before case, numbers by value with `numeric`, and the letters some
//! languages sort after `z` (Swedish `å ä ö`, Danish `æ ø å`, Spanish
//! `ñ` after `n`...). It is not the full Unicode Collation Algorithm:
//! scripts other than Latin, Greek and Cyrillic sort by code point.

use crate::Locale;
use crate::options::Options;
use std::cmp::Ordering;

/// `sensitivity` of Intl.Collator: which differences count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Sensitivity {
    /// Only the letters: `a = á = A`.
    Base,
    /// Letters and accents: `a = A`, `a != á`.
    Accent,
    /// Letters and case: `a = á`, `a != A`.
    Case,
    /// Everything (the default for sorting).
    #[default]
    Variant,
}

/// The options of Intl.Collator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct CollatorOptions {
    pub sensitivity: Sensitivity,
    /// `"2" < "10"`.
    pub numeric: bool,
    /// `caseFirst: "upper"`: `A` before `a` (the default is lower first).
    pub upper_first: bool,
    /// Skip spaces and punctuation.
    pub ignore_punctuation: bool,
}

impl CollatorOptions {
    pub fn from_options(o: &Options) -> Result<CollatorOptions, String> {
        Ok(CollatorOptions {
            sensitivity: o.choice("sensitivity", &[("base", Sensitivity::Base), ("accent", Sensitivity::Accent), ("case", Sensitivity::Case), ("variant", Sensitivity::Variant)])?.unwrap_or_default(),
            numeric: o.bool("numeric").unwrap_or(false),
            upper_first: o.choice("caseFirst", &[("upper", true), ("lower", false), ("false", false)])?.unwrap_or(false),
            ignore_punctuation: o.bool("ignorePunctuation").unwrap_or(false),
        })
    }
}

/// The base letter and the accent of a Latin letter with a mark (`é` -> `e`, 1).
fn decompose(c: char) -> (char, u8) {
    const TABLE: &[(&str, char)] = &[
        ("àáâãäåāăą", 'a'),
        ("çćĉċč", 'c'),
        ("ďđ", 'd'),
        ("èéêëēĕėęě", 'e'),
        ("ĝğġģ", 'g'),
        ("ĥħ", 'h'),
        ("ìíîïĩīĭįı", 'i'),
        ("ĵ", 'j'),
        ("ķ", 'k'),
        ("ĺļľŀł", 'l'),
        ("ñńņňŉ", 'n'),
        ("òóôõöøōŏő", 'o'),
        ("ŕŗř", 'r'),
        ("śŝşšș", 's'),
        ("ţťŧț", 't'),
        ("ùúûüũūŭůűų", 'u'),
        ("ŵ", 'w'),
        ("ýÿŷ", 'y'),
        ("źżž", 'z'),
        ("ё", 'е'),
        ("й", 'и'),
        ("ї", 'і'),
    ];
    for (set, base) in TABLE {
        if let Some(i) = set.chars().position(|x| x == c) {
            return (*base, i as u8 + 1);
        }
    }
    (c, 0)
}

/// Letters that are letters of their own in a language, sorted after
/// `after` (`'z'`: after z), with their order there.
fn tailoring(lang: &str) -> &'static [(char, char)] {
    match lang {
        "sv" | "fi" => &[('å', 'z'), ('ä', 'z'), ('ö', 'z')],
        "da" | "nb" | "nn" | "no" => &[('æ', 'z'), ('ø', 'z'), ('å', 'z')],
        "es" => &[('ñ', 'n')],
        "pl" => &[('ą', 'a'), ('ć', 'c'), ('ę', 'e'), ('ł', 'l'), ('ń', 'n'), ('ó', 'o'), ('ś', 's'), ('ź', 'z'), ('ż', 'z')],
        "cs" => &[('č', 'c'), ('ř', 'r'), ('š', 's'), ('ž', 'z')],
        "tr" => &[('ç', 'c'), ('ğ', 'g'), ('ı', 'h'), ('ö', 'o'), ('ş', 's'), ('ü', 'u')],
        _ => &[],
    }
}

/// One element of the sort key: (primary weight, accent, case).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Weight(u64, u8, u8);

fn weights(s: &str, lang: &str, o: &CollatorOptions) -> Vec<Weight> {
    let tail = tailoring(lang);
    let mut out = Vec::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if o.numeric && c.is_ascii_digit() {
            // a run of digits is one weight: its value (leading zeros skipped)
            let start = i - 1;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let run: String = chars[start..i].iter().collect::<String>();
            let digits = run.trim_start_matches('0');
            let value: u64 = digits.parse().unwrap_or(u64::MAX >> 8);
            out.push(Weight((2u64 << 56) | value.min((1 << 48) - 1), 0, 0));
            continue;
        }
        let lower: char = c.to_lowercase().next().unwrap_or(c);
        let upper = lower != c;
        let case = if upper != o.upper_first { 1 } else { 0 };
        if c.is_whitespace() || (!c.is_alphanumeric() && c.is_ascii()) || matches!(c, '–' | '—' | '“' | '”' | '‘' | '’' | '«' | '»' | '¿' | '¡') {
            if o.ignore_punctuation {
                continue;
            }
            out.push(Weight((1u64 << 56) | u64::from(c as u32), 0, case));
            continue;
        }
        if c.is_ascii_digit() {
            out.push(Weight((2u64 << 56) | u64::from(c as u32 - '0' as u32), 0, case));
            continue;
        }
        // a letter of its own in this language: after its base letter's group
        if let Some(pos) = tail.iter().position(|(x, _)| *x == lower) {
            let after = tail[pos].1;
            out.push(Weight((3u64 << 56) | (u64::from(after as u32) << 8) | (pos as u64 + 1), 0, case));
            continue;
        }
        let (base, accent) = decompose(lower);
        let (base, accent) = match base {
            'ß' => ('s', 1),
            'æ' => ('a', 9),
            'ø' => ('o', 9),
            _ => (base, accent),
        };
        // Hangul before Han, as in the root collation
        let cp = base as u32;
        let script_cp = if (0xAC00..=0xD7AF).contains(&cp) { cp - 0xAC00 + 0x3100 } else { cp };
        out.push(Weight((3u64 << 56) | (u64::from(script_cp) << 8), accent, case));
    }
    out
}

impl Locale {
    /// Compare two texts for sorting (Intl.Collator `compare`).
    pub fn compare(&self, a: &str, b: &str, o: &CollatorOptions) -> Ordering {
        let mut o = *o;
        o.numeric |= self.numeric_collation();
        let (wa, wb) = (weights(a, self.language(), &o), weights(b, self.language(), &o));
        let primary = wa.iter().map(|w| w.0).cmp(wb.iter().map(|w| w.0));
        if primary != Ordering::Equal || o.sensitivity == Sensitivity::Base {
            return primary;
        }
        if o.sensitivity != Sensitivity::Case {
            let accents = wa.iter().map(|w| w.1).cmp(wb.iter().map(|w| w.1));
            if accents != Ordering::Equal || o.sensitivity == Sensitivity::Accent {
                return accents;
            }
        }
        wa.iter().map(|w| w.2).cmp(wb.iter().map(|w| w.2))
    }

    /// Sort texts in place with [`Locale::compare`].
    pub fn sort<S: AsRef<str>>(&self, items: &mut [S], o: &CollatorOptions) {
        items.sort_by(|a, b| self.compare(a.as_ref(), b.as_ref(), o));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(tag: &str, items: &[&str], o: CollatorOptions) -> Vec<String> {
        let mut v: Vec<String> = items.iter().map(|s| s.to_string()).collect();
        Locale::new(tag).sort(&mut v, &o);
        v
    }

    // Expected orders from Intl.Collator (Node 26).
    #[test]
    fn orders() {
        let d = CollatorOptions::default();
        assert_eq!(sorted("en", &["b", "A", "a", "á", "B"], d), ["a", "A", "á", "b", "B"]);
        assert_eq!(sorted("en", &["item10", "item2", "item1"], CollatorOptions { numeric: true, ..d }), ["item1", "item2", "item10"]);
        assert_eq!(sorted("en", &["item10", "item2", "item1"], d), ["item1", "item10", "item2"]);
        assert_eq!(sorted("de", &["Zebra", "Äpfel", "Apfel", "Bär"], d), ["Apfel", "Äpfel", "Bär", "Zebra"]);
        assert_eq!(sorted("sv", &["ö", "z", "å", "ä", "a"], d), ["a", "z", "å", "ä", "ö"]);
        assert_eq!(sorted("es", &["ñu", "nz", "oa"], d), ["nz", "ñu", "oa"]);
        let en = Locale::new("en");
        assert_eq!(en.compare("a", "A", &CollatorOptions { sensitivity: Sensitivity::Base, ..d }), Ordering::Equal);
        assert_eq!(en.compare("a", "á", &CollatorOptions { sensitivity: Sensitivity::Base, ..d }), Ordering::Equal);
        assert_eq!(en.compare("a", "á", &CollatorOptions { sensitivity: Sensitivity::Accent, ..d }), Ordering::Less);
        assert_eq!(en.compare("a", "A", &CollatorOptions { upper_first: true, ..d }), Ordering::Greater);
        assert_eq!(Locale::new("en-u-kn-true").compare("2", "10", &d), Ordering::Less);
    }
}
