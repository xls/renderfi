//! Makes the locale tables of rf-intl from CLDR JSON.
//!
//! ```sh
//! # get cldr-48.0.0-json-full.zip from https://github.com/unicode-org/cldr-json/releases
//! # and unpack it, then:
//! cargo run -p rf-intl-gen -- path/to/cldr-json
//! ```
//!
//! The folder is the one with `cldr-core`, `cldr-numbers-full`,
//! `cldr-dates-full`, `cldr-units-full` and `cldr-misc-full` in it. The
//! tool writes `crates/rf-intl/data/<locale>.txt` (one value per line, in
//! the order of the keys) and `crates/rf-intl/src/generated.rs` (the keys,
//! the locales and the tables that are the same for every locale). Run it
//! again when the list of locales or keys changes, or for a new CLDR.
//!
//! A line of a regional locale (`de-AT`) is empty when the value is the
//! one of its parent (`de`): the parent's value is used. Lists of values
//! are joined with `|`, maps are `key=value|key=value`.

use rf_util::json::Json;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The CLDR version the tables come from (the browsers' ICU uses the same).
const CLDR_VERSION: &str = "48.0.0";

/// The locales, parents before children. `en` is the root: every chain ends there.
const LOCALES: &[&str] = &[
    "en", "en-001", "en-GB", "de", "de-AT", "de-CH", "fr", "fr-CA", "es", "es-419", "es-MX", "it", "pt", "pt-PT", "en-IN", "nl", "sv", "da", "nb", "fi", "pl", "cs", "tr", "ru", "uk", "ar", "ar-EG", "he", "fa", "hi", "ja", "zh", "zh-Hant", "ko",
];

/// The currencies with names and symbols in the tables. Other codes show
/// as the code (as a browser does for a currency it has no name for).
const CURRENCIES: &[&str] = &[
    "USD", "EUR", "GBP", "JPY", "CNY", "CHF", "CAD", "AUD", "NZD", "SEK", "NOK", "DKK", "PLN", "CZK", "HUF", "TRY", "RUB", "UAH", "INR", "ILS", "IRR", "SAR", "AED", "EGP", "KRW", "BRL", "MXN", "HKD", "TWD", "SGD", "ZAR", "THB",
];

/// The units of `style: "unit"`: the simple units of ECMA-402 and three speeds.
const UNITS: &[&str] = &[
    "acre", "bit", "byte", "celsius", "centimeter", "day", "degree", "fahrenheit", "fluid-ounce", "foot", "gallon", "gigabit", "gigabyte", "gram", "hectare", "hour", "inch", "kilobit", "kilobyte", "kilogram", "kilometer", "liter", "megabit", "megabyte", "meter", "microsecond", "mile", "mile-scandinavian", "milliliter", "millimeter", "millisecond", "minute", "month", "nanosecond", "ounce", "percent", "petabyte", "pound", "second", "stone", "terabit", "terabyte", "week", "yard", "year", "kilometer-per-hour", "mile-per-hour", "meter-per-second",
];

/// The units of relative time.
const REL_UNITS: &[&str] = &["year", "quarter", "month", "week", "day", "hour", "minute", "second"];

const WIDTHS: &[&str] = &["long", "short", "narrow"];

/// The metazones with names in the tables (time zone names like "MEZ" or
/// "Pacific Standard Time"). A zone of another metazone shows its offset.
const METAZONES: &[&str] = &[
    "GMT", "Europe_Central", "Europe_Eastern", "Europe_Western", "America_Eastern", "America_Central", "America_Mountain", "America_Pacific", "Alaska", "Hawaii_Aleutian", "Atlantic", "Brasilia", "Japan", "China", "Korea", "India", "Australia_Eastern", "Australia_Central", "Australia_Western", "New_Zealand", "Moscow", "Israel", "Iran", "Arabian", "Gulf", "Africa_Central", "Africa_Eastern", "Africa_Southern",
];

/// The skeletons of `formatRange` with patterns of their own; others use the fallback ("{0} – {1}").
const INTERVAL_SKELETONS: &[&str] = &["d", "y", "M", "MMM", "Md", "MEd", "MMMd", "MMMEd", "yM", "yMd", "yMEd", "yMMM", "yMMMd", "yMMMEd", "yMMMM", "MMMMd", "yMMMMd", "h", "H", "hm", "Hm", "hmv", "Hmv"];

/// Zones with names of their own (not the names of their metazone).
const NAMED_ZONES: &[&str] = &["Etc/UTC", "Europe/London", "Europe/Dublin"];

/// The digits of the numbering systems that `numberingSystem` can ask for.
const NUMBERING_SYSTEMS: &[&str] = &["latn", "arab", "arabext", "deva", "beng", "thai", "hanidec", "fullwide"];

/// The symbols of a numbering system, in this order.
const SYMBOLS: &[&str] = &["decimal", "group", "percentSign", "plusSign", "minusSign", "exponential", "infinity", "nan", "perMille", "currencyDecimal", "currencyGroup", "approximatelySign"];

/// A value that is empty on purpose (an empty line means "the parent's").
const EMPTY: &str = "\u{7f}";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(dir) = args.first() else {
        eprintln!("usage: rf-intl-gen <cldr-json folder>  (see the top of tools/rf-intl-gen/src/main.rs)");
        std::process::exit(2);
    };
    let cldr = Path::new(dir);
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/rf-intl");
    if let Err(e) = run(cldr, &out) {
        eprintln!("rf-intl-gen: {e}");
        std::process::exit(1);
    }
}

fn read(path: &Path) -> Result<Json, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Json::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn s(j: &Json) -> String {
    j.as_str().unwrap_or("").to_string()
}

/// Check that a value can go into a line of the table.
fn clean(v: &str, seps: &[char]) -> String {
    assert!(!v.contains('\n'), "a value with a line break: {v:?}");
    for c in seps {
        assert!(!v.contains(*c), "a value with the separator {c:?}: {v:?}");
    }
    v.to_string()
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    items.into_iter().map(|v| clean(&v, &['|'])).collect::<Vec<_>>().join("|")
}

/// A `key=value|...` map. A plural form with the value of the `other`
/// form is left out: the reader falls back to `other`.
fn map(pairs: impl IntoIterator<Item = (String, String)>) -> String {
    let pairs: Vec<(String, String)> = pairs.into_iter().collect();
    let same_as_other = |k: &str, v: &str| {
        ["zero", "one", "two", "few", "many"].iter().any(|c| {
            k.strip_suffix(c).is_some_and(|stem| pairs.iter().any(|(k2, v2)| v2 == v && k2.strip_suffix("other") == Some(stem)))
        })
    };
    pairs.iter().filter(|(k, v)| !v.is_empty() && !same_as_other(k, v)).map(|(k, v)| format!("{}={}", clean(k, &['|', '=']), clean(v, &['|']))).collect::<Vec<_>>().join("|")
}

/// `count-one` -> `one`; the plural forms of an object with keys `<prefix>-count-<form>`.
fn counts(j: &Json, prefix: &str) -> Vec<(String, String)> {
    j.pairs().iter().filter_map(|(k, v)| k.strip_prefix(prefix)?.strip_prefix("-count-").map(|c| (c.to_string(), s(v)))).collect()
}

struct Locale {
    numbers: Json,
    currencies: Json,
    units: Json,
    greg: Json,
    fields: Json,
    zones: Json,
    lists: Json,
}

fn load(cldr: &Path, tag: &str) -> Result<Locale, String> {
    let main = |pkg: &str, file: &str| -> Result<Json, String> {
        let j = read(&cldr.join(pkg).join("main").join(tag).join(file))?;
        Ok(j.get("main").get(tag).clone())
    };
    let numbers = main("cldr-numbers-full", "numbers.json")?.get("numbers").clone();
    let currencies = main("cldr-numbers-full", "currencies.json")?.get("numbers").get("currencies").clone();
    let units = main("cldr-units-full", "units.json")?.get("units").clone();
    let greg = main("cldr-dates-full", "ca-gregorian.json")?.get("dates").get("calendars").get("gregorian").clone();
    let fields = main("cldr-dates-full", "dateFields.json")?.get("dates").get("fields").clone();
    let zones = main("cldr-dates-full", "timeZoneNames.json")?.get("dates").get("timeZoneNames").clone();
    let lists = main("cldr-misc-full", "listPatterns.json")?.get("listPatterns").clone();
    Ok(Locale { numbers, currencies, units, greg, fields, zones, lists })
}

/// Every key of a locale with its value, in table order.
fn entries(l: &Locale, is_korean: bool) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut put = |k: &str, v: String| out.push((k.to_string(), v));
    let n = &l.numbers;
    let system = s(n.get("defaultNumberingSystem"));
    put("num.system", system.clone());
    put("num.mingroup", s(n.get("minimumGroupingDigits")));
    for sys in ["latn", "arab", "arabext", "deva"] {
        let sym = n.get(&format!("symbols-numberSystem-{sys}"));
        put(&format!("sym.{sys}"), if sym.is_null() { String::new() } else { list(SYMBOLS.iter().map(|k| s(sym.get(k)))) });
    }
    let dec = n.get(&format!("decimalFormats-numberSystem-{system}"));
    let cur = n.get(&format!("currencyFormats-numberSystem-{system}"));
    put("pat.decimal", s(dec.get("standard")));
    put("pat.percent", s(n.get(&format!("percentFormats-numberSystem-{system}")).get("standard")));
    put("pat.sci", s(n.get(&format!("scientificFormats-numberSystem-{system}")).get("standard")));
    put("pat.currency", s(cur.get("standard")));
    put("pat.currency.alpha", s(cur.get("standard-alphaNextToNumber")));
    put("pat.currency.nocur", s(cur.get("standard-noCurrency")));
    put("pat.accounting", s(cur.get("accounting")));
    put("pat.accounting.alpha", s(cur.get("accounting-alphaNextToNumber")));
    // compact: `<zeros>:<count>=<pattern>`
    let compact = |j: &Json| map(j.pairs().iter().filter(|(k, _)| !k.contains("-alt-")).map(|(k, v)| {
        let (num, count) = k.split_once("-count-").unwrap_or((k, "other"));
        (format!("{}:{count}", num.len() - 1), s(v))
    }));
    // (a numbering system without compact patterns uses the ones of latn)
    let dec_latn = n.get("decimalFormats-numberSystem-latn");
    let cur_latn = n.get("currencyFormats-numberSystem-latn");
    let or_latn = |a: &Json, b: &Json| if a.is_null() { b.clone() } else { a.clone() };
    put("compact.short", compact(&or_latn(dec.get("short").get("decimalFormat"), dec_latn.get("short").get("decimalFormat"))));
    put("compact.long", compact(&or_latn(dec.get("long").get("decimalFormat"), dec_latn.get("long").get("decimalFormat"))));
    put("compact.currency", compact(&or_latn(cur.get("short").get("standard"), cur_latn.get("short").get("standard"))));
    put("curfmt.spacing", s(cur.get("currencySpacing").get("beforeCurrency").get("insertBetween")));
    put("curfmt.unitpat", map(counts(cur, "unitPattern")));

    // dates
    let g = &l.greg;
    let names = |what: &str, ctx: &str, width: &str, keys: &[&str]| list(keys.iter().map(|k| s(g.get(what).get(ctx).get(width).get(k))));
    let months: Vec<String> = (1..=12).map(|m| m.to_string()).collect();
    let months: Vec<&str> = months.iter().map(String::as_str).collect();
    let days = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
    for (ctx, c) in [("format", "f"), ("stand-alone", "s")] {
        for (width, w) in [("abbreviated", "abbr"), ("wide", "wide"), ("narrow", "narrow")] {
            put(&format!("months.{c}.{w}"), names("months", ctx, width, &months));
        }
        for (width, w) in [("abbreviated", "abbr"), ("wide", "wide"), ("narrow", "narrow"), ("short", "short")] {
            put(&format!("days.{c}.{w}"), names("days", ctx, width, &days));
        }
    }
    for (width, w) in [("abbreviated", "abbr"), ("wide", "wide"), ("narrow", "narrow")] {
        // Korean: the browsers' ICU writes 오전/오후 for `a` (CLDR has AM/PM there)
        let width = if is_korean && width == "abbreviated" { "wide" } else { width };
        put(&format!("ampm.{w}"), names("dayPeriods", "format", width, &["am", "pm"]));
    }
    for (key, w) in [("eraAbbr", "abbr"), ("eraNames", "wide"), ("eraNarrow", "narrow")] {
        put(&format!("eras.{w}"), list(["0", "1"].iter().map(|k| s(g.get("eras").get(key).get(k)))));
    }
    for style in ["full", "long", "medium", "short"] {
        put(&format!("date.{style}"), s(g.get("dateFormats").get(style)));
    }
    for style in ["full", "long", "medium", "short"] {
        put(&format!("time.{style}"), s(g.get("timeFormats").get(style)));
    }
    for style in ["full", "long", "medium", "short"] {
        put(&format!("dt.{style}"), s(g.get("dateTimeFormats").get(style)));
    }
    for style in ["full", "long", "medium", "short"] {
        put(&format!("dtat.{style}"), s(g.get("dateTimeFormats-atTime").get("standard").get(style)));
    }
    let avail = g.get("dateTimeFormats").get("availableFormats");
    // (no flexible day periods: Intl asks for `B` only with the dayPeriod option)
    put("skeletons", map(avail.pairs().iter().filter(|(k, _)| !k.contains("-alt-") && !k.contains("-count-") && !k.contains('B')).map(|(k, v)| (k.clone(), s(v)))));
    let iv = g.get("dateTimeFormats").get("intervalFormats");
    let mut ivs = Vec::new();
    for (skel, diffs) in iv.pairs().iter().filter(|(k, _)| INTERVAL_SKELETONS.contains(&k.as_str())) {
        for (diff, pat) in diffs.pairs() {
            if !diff.contains("-alt-") {
                ivs.push((format!("{skel}:{diff}"), s(pat)));
            }
        }
    }
    put("intervals", map(ivs));
    put("interval.fallback", s(iv.get("intervalFormatFallback")));

    // time zones
    let z = &l.zones;
    put("tz.gmt", s(z.get("gmtFormat")));
    put("tz.gmtzero", s(z.get("gmtZeroFormat")));
    put("tz.hour", s(z.get("hourFormat")));
    let zone_names = |j: &Json| list([("long", "standard"), ("long", "daylight"), ("long", "generic"), ("short", "standard"), ("short", "daylight"), ("short", "generic")].iter().map(|(w, t)| s(j.get(w).get(t))));
    for zone in NAMED_ZONES {
        let mut j = z.get("zone");
        for part in zone.split('/') {
            j = j.get(part);
        }
        put(&format!("zone.{zone}"), zone_names(j));
    }

    // lists
    for (kind, k) in [("standard", "and"), ("or", "or"), ("unit", "unit")] {
        for (wsuffix, w) in [("", "long"), ("-short", "short"), ("-narrow", "narrow")] {
            let p = l.lists.get(&format!("listPattern-type-{kind}{wsuffix}"));
            put(&format!("list.{k}.{w}"), list(["start", "middle", "end", "2"].iter().map(|x| s(p.get(x)))));
        }
    }
    put("unit.per", list(WIDTHS.iter().map(|w| s(l.units.get(w).get("per").get("compoundUnitPattern")))));

    // the keys with a list of names
    for code in CURRENCIES {
        let c = l.currencies.get(code);
        // (left out when it is the fallback: the symbol is the code, the
        // narrow symbol the symbol, the `other` name the name)
        let (symbol, narrow, name) = (s(c.get("symbol")), s(c.get("symbol-alt-narrow")), s(c.get("displayName")));
        let mut v = Vec::new();
        if symbol != *code {
            v.push(("symbol".to_string(), symbol.clone()));
        }
        if narrow != symbol {
            v.push(("narrow".to_string(), narrow));
        }
        v.push(("name".to_string(), name.clone()));
        v.extend(counts(c, "displayName").into_iter().filter(|(k, val)| k != "other" || *val != name));
        put(&format!("cur.{code}"), map(v));
    }
    for unit in UNITS {
        // a width that CLDR leaves out is the wider one (narrow -> short -> long)
        let mut wider = Json::Null;
        for w in WIDTHS {
            let all = l.units.get(w);
            let mut j = all.pairs().iter().find(|(k, _)| k.split_once('-').is_some_and(|(_, u)| u == *unit)).map(|(_, v)| v.clone()).unwrap_or_default();
            assert!(!j.is_null() || *w != "long", "no unit {unit}");
            if j.get("unitPattern-count-other").is_null() {
                j = wider.clone();
            }
            wider = j.clone();
            let mut v = counts(&j, "unitPattern");
            v.push(("per".into(), s(j.get("perUnitPattern"))));
            put(&format!("unit.{unit}.{w}"), map(v));
        }
    }
    for unit in REL_UNITS {
        for w in WIDTHS {
            let key = if *w == "long" { unit.to_string() } else { format!("{unit}-{w}") };
            let f = l.fields.get(&key);
            let mut v: Vec<(String, String)> = Vec::new();
            for (k, val) in f.pairs() {
                if let Some(n) = k.strip_prefix("relative-type-") {
                    v.push((n.to_string(), s(val)));
                }
            }
            for (k, c) in counts(f.get("relativeTime-type-future"), "relativeTimePattern") {
                v.push((format!("f.{k}"), c));
            }
            for (k, c) in counts(f.get("relativeTime-type-past"), "relativeTimePattern") {
                v.push((format!("p.{k}"), c));
            }
            put(&format!("rel.{unit}.{w}"), map(v));
        }
    }
    for mz in METAZONES {
        put(&format!("mz.{mz}"), zone_names(z.get("metazone").get(mz)));
    }
    out
}

fn parent_of(tag: &str, explicit: &BTreeMap<String, String>) -> Option<String> {
    if tag == "en" {
        return None;
    }
    let mut t = tag.to_string();
    loop {
        let next = match explicit.get(&t) {
            Some(p) if p == "root" => "en".to_string(),
            Some(p) => p.clone(),
            None => match t.rsplit_once('-') {
                Some((head, _)) => head.to_string(),
                None => "en".to_string(),
            },
        };
        if LOCALES.contains(&next.as_str()) {
            return Some(next);
        }
        t = next;
    }
}

fn run(cldr: &Path, out: &Path) -> Result<(), String> {
    let supp = |name: &str| read(&cldr.join("cldr-core/supplemental").join(format!("{name}.json"))).map(|j| j.get("supplemental").clone());
    let parents_json = supp("parentLocales")?;
    let mut explicit = BTreeMap::new();
    for (k, v) in parents_json.get("parentLocales").get("parentLocale").pairs() {
        explicit.insert(k.clone(), s(v));
    }

    let mut tables: BTreeMap<&str, Vec<(String, String)>> = BTreeMap::new();
    for tag in LOCALES {
        tables.insert(tag, entries(&load(cldr, tag)?, tag.starts_with("ko")));
    }
    let keys: Vec<String> = tables["en"].iter().map(|(k, _)| k.clone()).collect();
    for (tag, t) in &tables {
        assert_eq!(t.len(), keys.len(), "{tag}: another number of keys");
    }

    // the data files: a line per key, empty when the parent has the same value
    let data_dir = out.join("data");
    std::fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    let mut total = 0;
    for tag in LOCALES {
        let parent = parent_of(tag, &explicit);
        let mut text = String::new();
        for (i, (_, v)) in tables[tag].iter().enumerate() {
            // (the CLDR files are resolved: the parent's value is the one its chain gives)
            let inherited = parent.as_ref().map(|pt| &tables[pt.as_str()][i].1);
            let previous = if i > 0 { Some(&tables[tag][i - 1].1) } else { None };
            let line = match inherited {
                Some(pv) if pv == v => String::new(),
                // `^`: the value of the line before (narrow units are often the short ones)
                _ if !v.is_empty() && previous == Some(v) => "^".to_string(),
                _ if v.is_empty() => if parent.is_some() { EMPTY.to_string() } else { String::new() },
                _ => v.clone(),
            };
            text.push_str(&line);
            text.push('\n');
        }
        total += text.len();
        std::fs::write(data_dir.join(format!("{tag}.txt")), text).map_err(|e| e.to_string())?;
    }

    // generated.rs
    let mut g = String::new();
    let _ = writeln!(g, "// Made by tools/rf-intl-gen from CLDR {CLDR_VERSION}. Do not edit: run the tool again.");
    let _ = writeln!(g, "#![allow(dead_code)]\n");
    let _ = writeln!(g, "/// The CLDR version of the tables.\npub const CLDR_VERSION: &str = \"{CLDR_VERSION}\";\n");
    let _ = writeln!(g, "/// The number of lines (keys) of a locale table.\npub(crate) const KEY_COUNT: usize = {};\n", keys.len());
    let _ = writeln!(g, "/// The line of each fixed key.\npub(crate) mod k {{");
    for (i, key) in keys.iter().enumerate() {
        if ["cur.", "unit.", "rel.", "mz.", "zone."].iter().any(|p| key.starts_with(p)) && key != "unit.per" {
            continue;
        }
        let _ = writeln!(g, "    pub const {}: usize = {i};", key.replace(['.', '-'], "_").to_uppercase());
    }
    let _ = writeln!(g, "}}\n");
    let first = |prefix: &str| keys.iter().position(|k| k.starts_with(prefix) && k != "unit.per").unwrap();
    let strs = |v: &[&str]| v.iter().map(|x| format!("{x:?}")).collect::<Vec<_>>().join(", ");
    let _ = writeln!(g, "/// The currencies with names: the line of `CURRENCIES[i]` is `CURRENCY_BASE + i`.\npub(crate) const CURRENCY_BASE: usize = {};\npub(crate) const CURRENCIES: &[&str] = &[{}];\n", first("cur."), strs(CURRENCIES));
    let _ = writeln!(g, "/// The units: the line of `UNITS[i]` is `UNIT_BASE + 3 * i` (+ 0 long, 1 short, 2 narrow).\npub(crate) const UNIT_BASE: usize = {};\npub(crate) const UNITS: &[&str] = &[{}];\n", first("unit."), strs(UNITS));
    let _ = writeln!(g, "/// The units of relative time: line `REL_BASE + 3 * i` (+ 0 long, 1 short, 2 narrow).\npub(crate) const REL_BASE: usize = {};\npub(crate) const REL_UNITS: &[&str] = &[{}];\n", first("rel."), strs(REL_UNITS));
    let _ = writeln!(g, "/// Metazones with names: line `MZ_BASE + i`.\npub(crate) const MZ_BASE: usize = {};\npub(crate) const METAZONES: &[&str] = &[{}];\n", first("mz."), strs(METAZONES));
    let _ = writeln!(g, "/// Zones with names of their own: line `ZONE_BASE + i`.\npub(crate) const ZONE_BASE: usize = {};\npub(crate) const NAMED_ZONES: &[&str] = &[{}];\n", first("zone."), strs(NAMED_ZONES));

    let _ = writeln!(g, "/// One locale table: its tag, its parent and its lines.\npub(crate) struct Table {{\n    pub tag: &'static str,\n    pub parent: Option<&'static str>,\n    pub lines: &'static str,\n}}\n");
    let _ = writeln!(g, "/// The locales. Only English is in without the `locales` feature.\npub(crate) const TABLES: &[Table] = &[");
    for tag in LOCALES {
        let parent = parent_of(tag, &explicit);
        if *tag != "en" {
            let _ = writeln!(g, "    #[cfg(feature = \"locales\")]");
        }
        let _ = writeln!(g, "    Table {{ tag: {tag:?}, parent: {parent:?}, lines: include_str!(\"../data/{tag}.txt\") }},");
    }
    let _ = writeln!(g, "];\n");

    // plural rules
    let langs: Vec<&str> = LOCALES.to_vec();
    for (kind, name, doc) in [("plurals-type-cardinal", "CARDINAL", "cardinal"), ("plurals-type-ordinal", "ORDINAL", "ordinal")] {
        let file = if kind.contains("ordinal") { "ordinals" } else { "plurals" };
        let j = supp(file)?;
        let rules = j.get(kind);
        let _ = writeln!(g, "/// The {doc} plural rules (`category: condition; ...`, CLDR syntax without samples).\npub(crate) const {name}: &[(&str, &str)] = &[");
        for (lang, r) in rules.pairs() {
            if !langs.contains(&lang.as_str()) {
                continue;
            }
            let text = r.pairs().iter().filter_map(|(k, v)| {
                let cat = k.strip_prefix("pluralRule-count-")?;
                let cond = s(v).split('@').next().unwrap_or("").trim().to_string();
                (cat != "other").then(|| format!("{cat}: {cond}"))
            }).collect::<Vec<_>>().join("; ");
            let feature = if lang == "en" { "" } else { "#[cfg(feature = \"locales\")] " };
            let _ = writeln!(g, "    {feature}({lang:?}, {text:?}),");
        }
        let _ = writeln!(g, "];\n");
    }

    // regional locales without a table whose parent has one (`es-AR` -> `es-419`)
    let mut parents = Vec::new();
    for (child, parent) in &explicit {
        if LOCALES.contains(&parent.as_str()) && !LOCALES.contains(&child.as_str()) && LOCALES.iter().any(|l| child.starts_with(&format!("{l}-"))) {
            parents.push(format!("({child:?}, {parent:?})"));
        }
    }
    let _ = writeln!(g, "/// Regional locales whose parent is not the language (`es-AR` -> `es-419`).\npub(crate) const PARENT_LOCALES: &[(&str, &str)] = &[{}];\n", parents.join(", "));

    // currencies with other than 2 digits
    let cd = supp("currencyData")?;
    let mut digits = Vec::new();
    for (code, f) in cd.get("currencyData").get("fractions").pairs() {
        let d = s(f.get("_digits"));
        if code != "DEFAULT" && d != "2" {
            digits.push(format!("({code:?}, {d})"));
        }
    }
    let _ = writeln!(g, "/// Currencies with other than 2 digits after the point.\npub(crate) const CURRENCY_DIGITS: &[(&str, u8)] = &[{}];\n", digits.join(", "));

    // numbering systems
    let ns = supp("numberingSystems")?;
    let _ = writeln!(g, "/// The digits of the numbering systems.\npub(crate) const DIGITS: &[(&str, &str)] = &[");
    for sys in NUMBERING_SYSTEMS {
        let _ = writeln!(g, "    ({sys:?}, {:?}),", s(ns.get("numberingSystems").get(sys).get("_digits")));
    }
    let _ = writeln!(g, "];\n");

    // likely regions of the languages, and the first day of the week
    let likely = supp("likelySubtags")?;
    let mut regions = Vec::new();
    for tag in LOCALES {
        if tag.contains('-') {
            continue;
        }
        let full = s(likely.get("likelySubtags").get(tag));
        let region = full.rsplit('-').next().unwrap_or("US").to_string();
        regions.push(format!("({tag:?}, {region:?})"));
    }
    let _ = writeln!(g, "/// The likely region of a language (`de` is spoken in `DE`).\npub(crate) const LIKELY_REGION: &[(&str, &str)] = &[{}];\n", regions.join(", "));
    let week = supp("weekData")?;
    let mut first_days = Vec::new();
    for (region, day) in week.get("weekData").get("firstDay").pairs() {
        let d = s(day);
        if d != "mon" && !region.contains('-') {
            first_days.push(format!("{region}:{}", &d[..2]));
        }
    }
    let _ = writeln!(g, "/// Regions whose week does not start on Monday (`US:su`: Sunday).\npub(crate) const FIRST_DAY: &str = {:?};\n", first_days.join(" "));

    // zones -> metazones (the metazone a zone uses now)
    let mzj = supp("metaZones")?;
    let mut zone_mz = Vec::new();
    fn walk(j: &Json, path: &str, out: &mut Vec<(String, String)>) {
        match j {
            Json::Arr(items) => {
                for it in items {
                    let u = it.get("usesMetazone");
                    if u.get("_to").is_null() {
                        out.push((path.to_string(), s(u.get("_mzone"))));
                    }
                }
            }
            Json::Obj(pairs) => {
                for (k, v) in pairs {
                    let p = if path.is_empty() { k.clone() } else { format!("{path}/{k}") };
                    walk(v, &p, out);
                }
            }
            _ => {}
        }
    }
    walk(mzj.get("metaZones").get("metazoneInfo").get("timezone"), "", &mut zone_mz);
    zone_mz.retain(|(_, m)| METAZONES.contains(&m.as_str()));
    zone_mz.sort();
    let _ = writeln!(g, "/// The metazone each zone uses now (only the metazones with names), sorted by zone.\npub(crate) const ZONE_METAZONE: &[(&str, &str)] = &[");
    for (z, m) in &zone_mz {
        let _ = writeln!(g, "    ({z:?}, {m:?}),");
    }
    let _ = writeln!(g, "];\n");

    // Windows zone names <-> IANA zones
    let wz = supp("windowsZones")?;
    let _ = writeln!(g, "/// Windows time zones and the IANA zones of each (`(windows, territory, zones)`).\n#[cfg(windows)]\npub(crate) const WINDOWS_ZONES: &[(&str, &str, &str)] = &[");
    for m in wz.get("windowsZones").get("mapTimezones").items() {
        let z = m.get("mapZone");
        let _ = writeln!(g, "    ({:?}, {:?}, {:?}),", s(z.get("_other")), s(z.get("_territory")), s(z.get("_type")));
    }
    let _ = writeln!(g, "];");

    let path: PathBuf = out.join("src/generated.rs");
    std::fs::write(&path, g).map_err(|e| e.to_string())?;
    println!("rf-intl-gen: {} locales, {} keys, {} bytes of tables; wrote {} and data/*.txt", LOCALES.len(), keys.len(), total, path.display());
    Ok(())
}
