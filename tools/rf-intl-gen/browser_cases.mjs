// Write the expected outputs of rf-intl's tests from a JavaScript engine's
// Intl (the browsers and Node use the same ICU and CLDR):
//
//   node tools/rf-intl-gen/browser_cases.mjs > crates/rf-intl/tests/browser_cases.txt
//
// Use an engine whose ICU has the CLDR version of the tables
// (process.versions.cldr; rf_intl::CLDR_VERSION). Each line is
//   kind <TAB> locale <TAB> value <TAB> value2 or unit <TAB> options <TAB> expected
// with \t, \n and \\ escaped. The test reads the file and formats each
// line with rf-intl.

const LOCALES = ["en", "de", "fr", "es", "it", "pt", "nl", "sv", "da", "nb", "fi", "pl", "cs", "tr", "ru", "uk", "ar", "he", "fa", "hi", "ja", "zh-Hans", "zh-Hant", "ko", "de-AT", "de-CH", "en-GB", "fr-CA", "es-MX", "pt-PT", "ar-EG", "zh-TW", "en-IN"];

const out = [`# from ${process.release.name} ${process.version}, ICU ${process.versions.icu}, CLDR ${process.versions.cldr}, tz ${process.versions.tz}`];
const esc = (s) => String(s).replace(/\\/g, "\\\\").replace(/\t/g, "\\t").replace(/\n/g, "\\n");
const line = (kind, locale, value, extra, options, expected) => out.push([kind, locale, Object.is(value, -0) ? "-0" : value, extra, JSON.stringify(options), expected].map(esc).join("\t"));

// dates: Persian is written in the Gregorian calendar here (rf-intl has no other)
const dateLocale = (l) => (l === "fa" ? "fa-u-ca-gregory" : l);

const numbers = [
  [1234567.891, {}],
  [-1234.5, {}],
  [0.5, {}],
  [-0, {}],
  [1234.5, { maximumFractionDigits: 0 }],
  [0.256, { style: "percent" }],
  [0.256, { style: "percent", minimumFractionDigits: 1 }],
  [1234.5, { style: "currency", currency: "EUR" }],
  [-1234.5, { style: "currency", currency: "USD" }],
  [1234.5, { style: "currency", currency: "JPY" }],
  [1234.5, { style: "currency", currency: "CHF" }],
  [1234.5, { style: "currency", currency: "EUR", currencyDisplay: "code" }],
  [1, { style: "currency", currency: "EUR", currencyDisplay: "name" }],
  [1234.5, { style: "currency", currency: "USD", currencyDisplay: "name" }],
  [5, { style: "currency", currency: "USD", currencyDisplay: "narrowSymbol" }],
  [-5, { style: "currency", currency: "USD", currencySign: "accounting" }],
  [1234, { notation: "compact" }],
  [1234567, { notation: "compact" }],
  [999999, { notation: "compact" }],
  [15300000000, { notation: "compact" }],
  [1234567, { notation: "compact", compactDisplay: "long" }],
  [2000, { notation: "compact", compactDisplay: "long" }],
  [1234567, { notation: "compact", style: "currency", currency: "EUR" }],
  [123456, { notation: "scientific" }],
  [0.00012, { notation: "scientific" }],
  [123456, { notation: "engineering" }],
  [50, { style: "unit", unit: "kilometer-per-hour" }],
  [1, { style: "unit", unit: "liter", unitDisplay: "long" }],
  [16, { style: "unit", unit: "liter", unitDisplay: "long" }],
  [512, { style: "unit", unit: "byte", unitDisplay: "narrow" }],
  [3.5, { style: "unit", unit: "megabyte", unitDisplay: "long" }],
  [21, { style: "unit", unit: "celsius" }],
  [50, { style: "unit", unit: "percent" }],
  [2, { style: "unit", unit: "hour", unitDisplay: "long" }],
  [5, { style: "unit", unit: "megabyte-per-second" }],
  [5, { signDisplay: "always" }],
  [0, { signDisplay: "exceptZero" }],
  [-0.001, { signDisplay: "negative", maximumFractionDigits: 1 }],
  [1234.5678, { maximumSignificantDigits: 3 }],
  [1.5, { minimumFractionDigits: 2 }],
  [2.5, { maximumFractionDigits: 0, roundingMode: "halfEven" }],
  [2.1, { maximumFractionDigits: 0, roundingMode: "ceil" }],
  [-2.5, { maximumFractionDigits: 0, roundingMode: "halfTrunc" }],
  [1.23, { minimumFractionDigits: 2, maximumFractionDigits: 2, roundingIncrement: 5 }],
  [5, { minimumFractionDigits: 2, trailingZeroDisplay: "stripIfInteger" }],
  [7, { minimumIntegerDigits: 3 }],
  [1234, { useGrouping: false }],
  [1234, { useGrouping: "min2" }],
  [12345, {}],
  [1.25, { maximumFractionDigits: 1, maximumSignificantDigits: 2, roundingPriority: "lessPrecision" }],
  [1234.5, { numberingSystem: "arab" }],
  [NaN, {}],
  [-Infinity, {}],
];
for (const l of LOCALES) {
  for (const [v, o] of numbers) line("number", l, v, "", o, new Intl.NumberFormat(l, o).format(v));
}

const t = Date.UTC(2026, 2, 5, 14, 7, 9, 123);
const dates = [
  { dateStyle: "full" },
  { dateStyle: "long" },
  { dateStyle: "medium" },
  { dateStyle: "short" },
  { timeStyle: "short" },
  { timeStyle: "medium" },
  { dateStyle: "long", timeStyle: "short" },
  { dateStyle: "short", timeStyle: "short" },
  { dateStyle: "full", timeStyle: "long" },
  {},
  { weekday: "long", month: "long", day: "numeric" },
  { month: "short", day: "numeric" },
  { year: "numeric", month: "long" },
  { year: "numeric", month: "2-digit", day: "2-digit" },
  { year: "numeric", month: "short", day: "numeric", weekday: "short" },
  { hour: "numeric", minute: "2-digit" },
  { hour: "numeric", minute: "2-digit", second: "2-digit" },
  { hour: "numeric", minute: "2-digit", hour12: true },
  { hour: "numeric", minute: "2-digit", hour12: false },
  { hour: "2-digit", minute: "2-digit" },
  { month: "long" },
  { weekday: "short" },
  { year: "numeric" },
  { year: "numeric", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" },
  { era: "short", year: "numeric" },
];
for (const l of LOCALES) {
  for (const o of dates) line("date", l, t, "", { timeZone: "UTC", ...o }, new Intl.DateTimeFormat(dateLocale(l), { timeZone: "UTC", ...o }).format(t));
}
// zones, names and summer time
const zoneCases = [
  ["en", "America/New_York", { hour: "numeric", minute: "2-digit", timeZoneName: "short" }],
  ["en", "America/Los_Angeles", { timeStyle: "full" }],
  ["en", "Europe/Berlin", { hour: "numeric", timeZoneName: "short" }],
  ["en", "Europe/Berlin", { hour: "numeric", timeZoneName: "long" }],
  ["en", "Asia/Kolkata", { hour: "numeric", minute: "2-digit", timeZoneName: "shortOffset" }],
  ["en", "Asia/Kolkata", { hour: "numeric", minute: "2-digit", timeZoneName: "longOffset" }],
  ["de", "Europe/Berlin", { dateStyle: "full", timeStyle: "full" }],
  ["de", "Europe/Berlin", { hour: "numeric", minute: "2-digit", timeZoneName: "short" }],
  ["fr", "Europe/Paris", { timeStyle: "long" }],
  ["ja", "Asia/Tokyo", { dateStyle: "long", timeStyle: "long" }],
  ["en", "Australia/Sydney", { dateStyle: "medium", timeStyle: "short" }],
  ["en-GB", "Europe/London", { timeStyle: "full" }],
];
const instants = [
  Date.UTC(2026, 2, 29, 0, 59), // Berlin: before summer time
  Date.UTC(2026, 2, 29, 1, 0), // Berlin: summer time
  Date.UTC(2026, 2, 8, 6, 59), // New York: before
  Date.UTC(2026, 2, 8, 7, 0), // New York: summer time
  Date.UTC(2026, 9, 25, 0, 30), // Berlin: the last summer hour
  Date.UTC(2026, 9, 25, 1, 30), // Berlin: back to winter
  Date.UTC(2026, 6, 1, 12, 0),
  Date.UTC(2026, 0, 1, 12, 0),
];
for (const [l, zone, o] of zoneCases) {
  for (const i of instants) line("date", l, i, "", { timeZone: zone, ...o }, new Intl.DateTimeFormat(l, { timeZone: zone, ...o }).format(i));
}

// ranges
const ranges = [
  [Date.UTC(2026, 2, 5, 10), Date.UTC(2026, 2, 9, 10), { dateStyle: "medium" }],
  [Date.UTC(2026, 2, 5, 10), Date.UTC(2026, 3, 2, 10), { dateStyle: "medium" }],
  [Date.UTC(2026, 2, 5, 10), Date.UTC(2027, 3, 2, 10), { dateStyle: "medium" }],
  [Date.UTC(2026, 2, 5, 10), Date.UTC(2026, 2, 9, 10), { month: "short", day: "numeric" }],
  [Date.UTC(2026, 2, 5, 10), Date.UTC(2026, 2, 9, 10), { year: "numeric", month: "long", day: "numeric" }],
  [Date.UTC(2026, 2, 5, 10), Date.UTC(2026, 2, 5, 11, 30), { hour: "numeric", minute: "2-digit" }],
  [Date.UTC(2026, 2, 5, 10), Date.UTC(2026, 2, 5, 15, 30), { hour: "numeric", minute: "2-digit" }],
  [Date.UTC(2026, 2, 5, 10), Date.UTC(2026, 2, 5, 10, 0, 30), { dateStyle: "medium" }],
];
for (const l of ["en", "de", "fr", "es", "ja", "ru", "en-GB"]) {
  for (const [a, b, o] of ranges) line("range", l, a, b, { timeZone: "UTC", ...o }, new Intl.DateTimeFormat(l, { timeZone: "UTC", ...o }).formatRange(a, b));
}

// relative time
const rel = [
  [-1, "day", { numeric: "auto" }],
  [1, "day", { numeric: "auto" }],
  [-2, "day", { numeric: "auto" }],
  [0, "day", { numeric: "auto" }],
  [-3, "day", {}],
  [1, "day", {}],
  [2, "hour", {}],
  [-5, "minute", { style: "short" }],
  [3, "month", { style: "short" }],
  [-1, "week", { numeric: "auto" }],
  [1, "year", { numeric: "auto", style: "narrow" }],
  [-2, "quarter", {}],
  [21, "day", {}],
  [1000, "second", {}],
  [1.5, "hour", {}],
];
for (const l of LOCALES) {
  for (const [v, u, o] of rel) line("relative", l, v, u, o, new Intl.RelativeTimeFormat(l, o).format(v, u));
}

// lists
const lists = [
  [["Anna", "Ben", "Carla"], {}],
  [["Anna", "Ben"], {}],
  [["Anna", "Ben", "Carla", "Dan"], { type: "disjunction" }],
  [["5 lb", "12 oz"], { type: "unit", style: "narrow" }],
  [["Anna", "Ben", "Carla"], { style: "short" }],
];
for (const l of LOCALES) {
  for (const [items, o] of lists) line("list", l, items.join("|"), "", o, new Intl.ListFormat(l, o).format(items));
}
line("list", "es", "Ana|Inés", "", {}, new Intl.ListFormat("es").format(["Ana", "Inés"]));
line("list", "es", "siete|ocho", "", { type: "disjunction" }, new Intl.ListFormat("es", { type: "disjunction" }).format(["siete", "ocho"]));

// plural rules
for (const l of LOCALES) {
  for (const n of [0, 1, 2, 3, 5, 11, 21, 22, 101, 1.5, 0.5]) {
    line("plural", l, n, "", {}, new Intl.PluralRules(l).select(n));
    line("plural", l, n, "", { type: "ordinal" }, new Intl.PluralRules(l, { type: "ordinal" }).select(n));
  }
}

console.log(out.join("\n"));
