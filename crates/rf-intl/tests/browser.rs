//! rf-intl against a browser's Intl: every line of browser_cases.txt (made
//! by tools/rf-intl-gen/browser_cases.mjs from Node's Intl, which is the
//! ICU and CLDR of the browsers) is formatted again and compared.

#![cfg(feature = "locales")]

use rf_intl::{FormatKind, FormatRequest, Options, format};

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn number(s: &str) -> f64 {
    match s {
        "NaN" => f64::NAN,
        "Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ => s.parse().unwrap(),
    }
}

/// Cases where rf-intl knowingly differs from the browsers (see the
/// gaps in docs/guide/locale-formatting.md). Each is `kind locale value options`.
const KNOWN: &[&str] = &[
    // ICU's own data joins a date and a time in traditional Chinese with a
    // space (CLDR's pattern has none)
    "date zh-Hant 1772719629123  {\"timeZone\":\"UTC\",\"dateStyle\":\"long\",\"timeStyle\":\"short\"}",
    "date zh-Hant 1772719629123  {\"timeZone\":\"UTC\",\"dateStyle\":\"short\",\"timeStyle\":\"short\"}",
    "date zh-Hant 1772719629123  {\"timeZone\":\"UTC\",\"dateStyle\":\"full\",\"timeStyle\":\"long\"}",
    "date zh-Hant 1772719629123  {\"timeZone\":\"UTC\",\"year\":\"numeric\",\"month\":\"short\",\"day\":\"numeric\",\"hour\":\"numeric\",\"minute\":\"2-digit\"}",
    "date zh-TW 1772719629123  {\"timeZone\":\"UTC\",\"dateStyle\":\"long\",\"timeStyle\":\"short\"}",
    "date zh-TW 1772719629123  {\"timeZone\":\"UTC\",\"dateStyle\":\"short\",\"timeStyle\":\"short\"}",
    "date zh-TW 1772719629123  {\"timeZone\":\"UTC\",\"dateStyle\":\"full\",\"timeStyle\":\"long\"}",
    "date zh-TW 1772719629123  {\"timeZone\":\"UTC\",\"year\":\"numeric\",\"month\":\"short\",\"day\":\"numeric\",\"hour\":\"numeric\",\"minute\":\"2-digit\"}",
    // ICU writes these Japanese ranges with numbers only
    "range ja 1772704800000 1773050400000 {\"timeZone\":\"UTC\",\"month\":\"short\",\"day\":\"numeric\"}",
    "range ja 1772704800000 1773050400000 {\"timeZone\":\"UTC\",\"year\":\"numeric\",\"month\":\"long\",\"day\":\"numeric\"}",
    // Arabic digits in Swedish and Norwegian: ICU keeps the locale's space as the group separator
    "number sv 1234.5  {\"numberingSystem\":\"arab\"}",
    "number nb 1234.5  {\"numberingSystem\":\"arab\"}",
];

#[test]
fn same_as_the_browsers() {
    let text = include_str!("browser_cases.txt");
    let mut failures = Vec::new();
    let mut count = 0;
    for line in text.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        let f: Vec<String> = line.split('\t').map(unescape).collect();
        let [kind, locale, value, extra, options, expected] = &f[..] else { panic!("bad line {line}") };
        let id = format!("{kind} {locale} {value} {extra} {options}");
        if KNOWN.iter().any(|k| id.starts_with(k)) {
            continue;
        }
        count += 1;
        let opts = Options::parse(options).unwrap();
        let items: Vec<&str> = if kind == "list" { value.split('|').collect() } else { Vec::new() };
        let (kind, v, v2, unit) = match kind.as_str() {
            "number" => (FormatKind::Number, number(value), 0.0, ""),
            "date" => (FormatKind::Date, number(value), 0.0, ""),
            "range" => (FormatKind::DateRange, number(value), number(extra), ""),
            "relative" => (FormatKind::RelativeTime, number(value), 0.0, extra.as_str()),
            "list" => (FormatKind::List, 0.0, 0.0, ""),
            "plural" => (FormatKind::Plural, number(value), 0.0, ""),
            other => panic!("unknown kind {other}"),
        };
        let got = format(&FormatRequest { kind, locale, value: v, value2: v2, unit, items: &items, options: &opts });
        match got {
            Ok(g) if g == *expected => {}
            other => failures.push(format!("{id}\n    want {expected:?}\n    got  {other:?}")),
        }
    }
    assert!(count > 1000, "too few cases: {count}");
    if !failures.is_empty() {
        let n = failures.len();
        failures.truncate(400);
        panic!("{n} of {count} cases differ from the browsers:\n{}", failures.join("\n"));
    }
}
