# Locale formatting: numbers, dates, plurals, lists

renderfi writes numbers, money, units, dates and times, relative times, plural forms and lists the way JavaScript's `Intl` writes them. The data comes from CLDR, the same data the browsers use. A port of a web app keeps its output text for text.

It is the crate `rf-intl`. In renderfi it is the Cargo feature `intl-locales` (on by default): the functions of expressions, the plural forms of language tables, and `rfFormat` in the C API.

## From Intl to renderfi

| JavaScript | markup expression | Rust (`rf_intl`) | C API |
|---|---|---|---|
| `new Intl.NumberFormat(l, o).format(x)` | `formatNumber(x, {...})` | `Locale::format_number` | `rfFormat`, `RF_FORMAT_NUMBER` |
| `new Intl.DateTimeFormat(l, o).format(d)` | `formatDate(d, {...})` | `Locale::format_date` | `RF_FORMAT_DATE` |
| `.formatRange(a, b)` | `formatDateRange(a, b, {...})` | `Locale::format_date_range` | `RF_FORMAT_DATE_RANGE` |
| `new Intl.RelativeTimeFormat(l, o).format(v, unit)` | `relativeTime(v, "day", {...})` | `Locale::format_relative` | `RF_FORMAT_RELATIVE_TIME` |
| `new Intl.PluralRules(l, o).select(n)` | `plural(n)`, `plural(n, {type: "ordinal"})` | `Locale::plural` | `RF_FORMAT_PLURAL` |
| `new Intl.ListFormat(l, o).format(items)` | `formatList(list, "field", {...})` | `Locale::format_list` | `RF_FORMAT_LIST` |
| `new Intl.Collator(l, o).compare(a, b)` | (sort in code) | `Locale::compare`, `Locale::sort` | |
| `navigator.language` | `env.locale` | `Ui::format_locale` | `rfGetSignal("env.locale")` |

The options are Intl's own, with the same names and values: `{style: "currency", currency: "EUR"}`, `{dateStyle: "medium", timeZone: "Europe/Berlin"}`. A value that Intl refuses (a `RangeError` in JavaScript) gives `null` in an expression, with one warning, and an error in Rust and C.

## In markup

```rust
// from: crates/renderfi/examples/guide_intl.rs#markup
/// An order summary. Every value is formatted in `env.locale`, the format
/// locale of the UI; `{locale: "ja"}` in the options would pick another.
pub const ORDER: &str = r##"
<box id="order" style="flex-direction: column; gap: 6; padding: 14; background-color: #1d1f23; color: #d8dbe0; font-size: 14">
  <text style="font-weight: bold">{plural(items, {one: "# item", other: "# items"})} for {formatList(buyers, "name")}</text>
  <text>Total: {formatNumber(total, {style: "currency", currency: currency})}</text>
  <text>Saved: {formatNumber(discount, {style: "percent", maximumFractionDigits: 1})}</text>
  <text>Weight: {formatNumber(weight, {style: "unit", unit: "kilogram", unitDisplay: "long"})}</text>
  <text>Ordered: {formatDate(ordered, {dateStyle: "medium", timeStyle: "short", timeZone: "Europe/Berlin"})}</text>
  <text>Delivery: {formatDateRange(from, to, {month: "long", day: "numeric", timeZone: "UTC"})}</text>
  <text>Shipped {relativeTime(-1, "day", {numeric: "auto"})}, {formatNumber(views, {notation: "compact"})} views</text>
</box>"##;
```

```rust
// from: crates/renderfi/examples/guide_intl.rs#data
/// The values are plain numbers and texts: the markup formats them.
pub fn order_data(ui: &mut Ui) {
    ui.set_data("items", 3);
    ui.set_data("total", 1234.5);
    ui.set_data("currency", "EUR");
    ui.set_data("discount", 0.125);
    ui.set_data("weight", 2.5);
    ui.set_data("ordered", 1772719629000.0); // ms since 1970, like Date.getTime()
    ui.set_data("from", "2026-03-09"); // or ISO text, like new Date("2026-03-09")
    ui.set_data("to", "2026-03-12");
    ui.set_data("views", 15300);
    ui.set_list("buyers", vec![Row::new("1").with("name", "Anna"), Row::new("2").with("name", "Ben")]);
}
```

In English this shows `3 items for Anna and Ben`, `Total: €1,234.50`, `Saved: 12.5%`, `Ordered: Mar 5, 2026, 3:07 PM`, `Delivery: March 9 – 12`, `Shipped yesterday, 15K views`. With the format locale `de-DE`: `Total: 1.234,50 €`, `Saved: 12,5 %`, `Shipped gestern, 15.300 views`.

- **The options object** `{name: value}` is only allowed as the last value of these functions. The values may be expressions: `{currency: order.currency}`.
- **A time** is a number of milliseconds since 1970-01-01 UTC (`Date.getTime()` in JavaScript), or ISO text. As in JavaScript, `"2026-03-09"` is midnight UTC, and `"2026-03-09T10:30"` is in the local time zone.
- **The locale** is `env.locale` (below). `{locale: "ja"}` in the options formats one value in another locale.
- **`plural`** has three forms: `plural(n)` gives the form (`"one"`, `"few"`, `"other"`...), `plural(n, {one: "# file", other: "# files"})` picks the text of the form (`#` is the number, written in the locale), and `plural(n, "file", "files")` is the old two-form way.
- **`formatList(list, "field")`** joins a field of the rows of a list.
- A format function runs when a value it reads changes, like every expression: an idle app formats nothing.

```html
<box style="flex-direction: column; gap: 4">
  <text>{formatNumber(size, {style: "unit", unit: "megabyte", maximumFractionDigits: 1})}</text>
  <text>{formatNumber(score, {notation: "compact", compactDisplay: "long"})}</text>
  <text>{formatDate(now, {weekday: "long", hour: "numeric", minute: "2-digit"})}</text>
  <text>{place}{plural(place, {type: "ordinal", one: "st", two: "nd", few: "rd", other: "th"})}</text>
</box>
```

## The locale of the UI

Systems keep two settings, and so does the UI:

| setting | what it does | from the system | the app's choice | in expressions |
|---|---|---|---|---|
| the **language** | which language table the texts come from | the system's list of languages, best liked first | `ui.use_language`, `ui.set_locale` | `env.language` |
| the **format locale** | how numbers, dates, plural forms and lists are written | the regional format | `ui.set_locale` | `env.locale` |

The UI shows the language table that best matches the system's languages: the same tag, then its language (`de-AT` -> `de`), then another region of the language (`pt-PT` -> `pt-BR`). When nothing matches, the markup's own text shows. A call of `set_language`, `use_language` or `load_language_file` is the app's choice, and the system's language no longer moves it.

```rust
// from: crates/renderfi/examples/guide_intl.rs#locale
/// The language of the texts and the locale of numbers and dates follow the
/// system (rf-app gives them to the UI). An app that has its own setting
/// sets them, or goes back to the system's.
pub fn use_german_formats(ui: &mut Ui) {
    ui.set_locale(&LocaleInfo { format: LocaleChoice::Tag("de-DE".into()), ..Default::default() }).unwrap();
    assert_eq!(ui.format_locale(), "de-DE");
}

pub fn follow_the_system(ui: &mut Ui) {
    ui.set_locale(&LocaleInfo { language: LocaleChoice::System, format: LocaleChoice::System }).unwrap();
}
```

- **The system's values.** rf-app's `AppWindow` reads them when a window opens and again when the user changes them while the app runs (Windows `WM_SETTINGCHANGE`, macOS `NSCurrentLocaleDidChangeNotification`, the page's `languagechange`). `rf_platform::system_locales()` gives them to code; `ui.system_locales()` and `ui.system_format_locale()` give what the UI has.

  | system | languages | regional format |
  |---|---|---|
  | Linux | `LANGUAGE` (a list), else `LC_ALL`, `LC_MESSAGES`, `LANG` | `LC_ALL`, `LC_TIME`, `LC_NUMERIC`, `LANG` |
  | Windows | `GetUserPreferredUILanguages` | `GetUserDefaultLocaleName` |
  | macOS | `CFLocaleCopyPreferredLanguages` | `CFLocaleCopyCurrent` |
  | the web | `navigator.languages` | `navigator.language` |

  POSIX names become BCP 47 tags: `de_AT.UTF-8@euro` is `de-AT`. The headless backend has no system locales, so tests give the same text on every machine; `Platform::inject_locales` pretends a change.
- **Without a system value** (tests, a `Ui` without rf-app) the format locale is the language of the UI, else `en`.
- **`RF_LANG=de-AT,en`** and **`RF_LOCALE=de-AT`** stand in for the system's values, to try an app in another language without a change of the system ([environment.md](environment.md)).
- **From markup**, a handler writes `env.language` or `env.locale`; `"system"` goes back to the system's value:

```html
<box style="gap: 6">
  <button on-click={env.language = "de"}><text>Deutsch</text></button>
  <button on-click={env.language = "system"}><text>System</text></button>
  <button on-click={env.locale = "en-GB"}><text>UK dates</text></button>
</box>
```

## Plural forms in language tables

A key with plural forms has one line per form, and the text gets the number as the argument `count`. The plural rules of the language pick the line; a missing form uses `other`.

```text
# lang/ru.lang
files.one = {count} файл
files.few = {count} файла
files.many = {count} файлов
files.other = {count} файла
```

```html
<text text-key="files" text-args={files.args}>files</text>
```

With `files.args` set to `count=3` this shows `3 файла`, with `count=5` `5 файлов`. English needs `one` and `other`; Arabic has six forms (`zero`, `one`, `two`, `few`, `many`, `other`); Japanese only `other`. This is the i18next layout (`key_one`, `key_other`) with a dot.

## In Rust

`rf-intl` works without a `Ui`. The options are typed structs, or Intl's options from text (the same parser the C API uses).

```rust
// from: crates/renderfi/examples/guide_intl.rs#rust
/// The same formats in Rust, with rf-intl (no Ui needed).
pub fn in_rust() {
    use rf_intl::{DateOptions, DateStyle, Locale, NumberOptions, NumberStyle, Options, PluralType};
    let de = Locale::new("de-AT");
    let money = NumberOptions { style: NumberStyle::Currency, currency: Some("EUR".into()), ..Default::default() };
    assert_eq!(de.format_number(1234.5, &money), "€\u{a0}1.234,50");
    // the options as Intl takes them, from text (the C API and bindings do this)
    let compact = NumberOptions::from_options(&Options::parse("{notation: 'compact'}").unwrap()).unwrap();
    assert_eq!(Locale::new("en").format_number(1_234_567.0, &compact), "1.2M");
    let date = DateOptions { date_style: Some(DateStyle::Long), time_zone: Some("UTC".into()), ..Default::default() };
    assert_eq!(Locale::new("fr").format_date(1772719629000.0, &date), "5 mars 2026");
    assert_eq!(Locale::new("en").plural(2.0, PluralType::Ordinal).name(), "two");
}
```

`NumberFormat` and `DateTimeFormat` are made once and format many values. `rf_intl::format(&FormatRequest)` is the one entry point the C API uses. `ui.intl_locale()` gives the format locale of a `Ui` as an `rf_intl::Locale`.

## From C, C++, Python and Swift

`rfFormat` takes an `RfFormatInfo`: a kind, a locale (NULL: the context's), the values and Intl's options as text (a JavaScript object or JSON). The text it gives is valid until the next call. `rfSetLocale` takes an `RfLocaleInfo` with a language and a format locale: a tag, `"system"`, or NULL to keep it.

```python
# from: examples/python/intl.py#intl
def show_formats(ui):
    """Intl's options are keyword arguments; the locale is the context's (env.locale)."""
    assert ui.locale.format_number(1234.5, style="currency", currency="EUR") == "€1,234.50"
    assert ui.locale.format_number(1234567, notation="compact", locale="de") == "1,2 Mio."
    t = datetime.datetime(2026, 3, 5, 14, 7, tzinfo=datetime.timezone.utc)
    assert ui.locale.format_date(t, dateStyle="long", timeZone="UTC") == "March 5, 2026"
    assert ui.locale.relative_time(-1, "day", numeric="auto") == "yesterday"
    assert ui.locale.plural(2, type="ordinal") == "two"
    assert ui.locale.format_list(["Anna", "Ben", "Carla"]) == "Anna, Ben, and Carla"
    # numbers and dates in French from now on (the texts keep their language)
    ui.locale.set(rf.RfLocaleInfo(format="fr-FR"))
    assert ui.locale.format_number(0.5, style="percent") == "50 %"
    ui.locale.set(rf.RfLocaleInfo(format="system"))
```

C++ has `rf::formatNumber(ui, 1234.5, "{style: 'currency', currency: 'EUR'}")`, `rf::formatDate`, `rf::formatDateRange`, `rf::relativeTime`, `rf::plural` and `rf::formatList`; Swift has the same as methods of `Context` (`try ui.formatNumber(x, options: "...")`, times in seconds since 1970). Without the `intl` feature `rfFormat` returns `RF_ERROR_FEATURE_NOT_PRESENT` (`RF_FEATURE_INTL_BIT`).

## Time zones

`timeZone` takes an IANA name (`"America/New_York"`), `"UTC"`, or an offset (`"+05:30"`); without it the time is shown in the local zone, as in JavaScript. The zones come from the system, so they follow its updates and the program carries no zone table:

| system | zones |
|---|---|
| Linux, macOS | the tz database files (`/usr/share/zoneinfo`, or `TZDIR`), with the rule at the end of each file for later years; the local zone is `TZ` or `/etc/localtime` |
| Android | the zone files packed in one `tzdata` file, read where Android's C library reads it (the tzdata module `/apex/com.android.tzdata/etc/tz/tzdata`, then `/system/usr/share/zoneinfo/tzdata`; before Android 12 first the updates in `/data/misc/zoneinfo/current`); the local zone is `TZ` or the system property `persist.sys.timezone` |
| iOS | the tz database files, else the data of `NSTimeZone`; the local zone is `TZ` or `NSTimeZone.localTimeZone` |
| Windows | the time zone API, with CLDR's table of IANA and Windows names |
| the web | the browser's Intl (the page's loader) |

Summer time is right on both sides of a change: the tests check New York, Berlin and Sydney around their changes. `rf_intl::TimeZone::set_local` sets the local zone for tests. Zone names (`timeZoneName: "short"`) come from CLDR for the common zones (`PST`, `MEZ`, `Central European Standard Time`); other zones show their offset (`GMT+5:30`).

## Locales, data and size

The tables hold 34 locales: `en` (with `en-001`, `en-GB`, `en-IN`), `de` (`de-AT`, `de-CH`), `fr` (`fr-CA`), `es` (`es-419`, `es-MX`), `it`, `pt` (`pt-PT`), `nl`, `sv`, `da`, `nb`, `fi`, `pl`, `cs`, `tr`, `ru`, `uk`, `ar` (`ar-EG`), `he`, `fa`, `hi`, `ja`, `zh` (Simplified), `zh-Hant` and `ko`. Another tag falls back: `de-LU` -> `de`, `es-AR` -> `es-419`, `zh-TW` -> `zh-Hant`, `xx` -> English. Regional tables keep only what differs from their parent.

- **Digits.** `ar-EG` and `fa` write Arabic and Persian digits, as the browsers do. `-u-nu-arab` in the tag or `numberingSystem: "arab"` asks for other digits (`latn`, `arab`, `arabext`, `deva`, `beng`, `thai`, `hanidec`, `fullwide`).
- **Right to left.** The marks CLDR puts in Arabic, Hebrew and Persian numbers (`‎-1,234.5`, `؜-١٬٢٣٤`) are kept. `Locale::is_rtl` tells the direction.
- **Size.** The tables are about 360 KB of text, behind the feature `intl-locales`; `intl` alone has English only. `scripts/check_features.sh size` measures the builds ([slim-builds.md](slim-builds.md)).
- **New data.** `tools/rf-intl-gen` makes the tables from CLDR JSON: get `cldr-48.0.0-json-full.zip` from the cldr-json releases on GitHub, unpack it, and run `cargo run -p rf-intl-gen -- path/to/cldr-json`. The list of locales, currencies, units and zone names is at the top of the tool. `node tools/rf-intl-gen/browser_cases.mjs > crates/rf-intl/tests/browser_cases.txt` writes the expected texts of the tests from a JavaScript engine's Intl (use one with the same CLDR version).

## What differs from a browser

- **Only the Gregorian calendar.** Persian (`fa`) dates are Gregorian here; a browser writes the Persian calendar by default. Other calendars (`islamic`, `buddhist`, `japanese`) are not there.
- **Not there:** `formatToParts`, `Intl.DisplayNames`, `Intl.Segmenter`, `Intl.DurationFormat`, the `dayPeriod` option ("in the morning"), compound units other than `X-per-Y`, number ranges.
- **Zone names** exist for about 30 common metazones; a zone outside them shows its offset. Generic names fall back to the specific ones, not to "Germany Time".
- **Collation** is the basics: letters, then accents, then case, numbers by value with `numeric: true`, and the letters some languages sort apart (Swedish `å ä ö`, Danish `æ ø å`, Spanish `ñ`, Polish, Czech, Turkish). Other scripts sort by code point. It is not the full Unicode Collation Algorithm.
- A few texts of the browsers' ICU differ from CLDR (traditional Chinese joins a date and a time with a space; some Japanese ranges): `crates/rf-intl/tests/browser.rs` lists them.

## From date-fns, dayjs and moment

| library | renderfi |
|---|---|
| `format(d, "PP")` (date-fns), `dayjs(d).format("LL")`, `moment(d).format("LL")` | `formatDate(d, {dateStyle: "medium"})` or `"long"` |
| `format(d, "p")`, `format(d, "Pp")` | `formatDate(d, {timeStyle: "short"})`, `{dateStyle: "medium", timeStyle: "short"}` |
| `format(d, "EEEE, d MMMM")` | `formatDate(d, {weekday: "long", day: "numeric", month: "long"})` (the locale orders the parts) |
| `formatDistanceToNow(d)`, `dayjs(d).fromNow()`, `moment(d).fromNow()` | compute the difference in code (a signal), then `relativeTime(-3, "day")`; `{numeric: "auto"}` for "yesterday" |
| `formatInTimeZone(d, tz, ...)`, `dayjs.tz` | `{timeZone: "Europe/Berlin"}` in the options |
| `numeral(x).format("0,0.00")`, `toLocaleString()` | `formatNumber(x, {minimumFractionDigits: 2, maximumFractionDigits: 2})` |
| `i18next` `t("key", {count})` | language tables with `key.one`, `key.other` and `text-args="count=..."` |

A pattern string of date-fns or moment (`"dd.MM.yyyy"`) has no Intl form: pick the style or the parts it shows. For a fixed pattern that must not follow the locale, `{d:date:dd.MM.yyyy}` placeholders of language tables still work ([app-kit.md](app-kit.md#numbers-and-dates)).
