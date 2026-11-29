//! Locale formatting (docs/guide/locale-formatting.md): numbers, dates,
//! relative time, plural forms and lists as JavaScript's Intl writes them,
//! in markup expressions and in Rust, and the locale of the UI.
//!
//!   cargo run --release -p renderfi --example guide_intl   # -> out/guide/intl-*.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::Harness;
use renderfi::{LocaleChoice, LocaleInfo, Row, Ui};

// region: markup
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
// endregion

// region: data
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
// endregion

// region: locale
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
// endregion

// region: rust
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
// endregion

pub fn main() {
    in_rust();
    let mut h = Harness::new(common::base_ui(), ORDER, (440.0, 220.0));
    order_data(&mut h.ui);
    h.png("intl-en");
    let shown = |h: &mut Harness| {
        h.frame();
        let root = h.ui.find("order").unwrap();
        h.ui.text_content(root)
    };
    let en = shown(&mut h);
    assert!(en.contains("3 items for Anna and Ben") && en.contains("€1,234.50") && en.contains("12.5%") && en.contains("2.5 kilograms"), "{en}");
    assert!(en.contains("Mar 5, 2026, 3:07 PM") && en.contains("March 9\u{2009}–\u{2009}12") && en.contains("yesterday, 15K views"), "{en}");
    use_german_formats(&mut h.ui);
    h.png("intl-de");
    let de = shown(&mut h);
    assert!(de.contains("1.234,50\u{a0}€") && de.contains("12,5\u{a0}%") && de.contains("2,5 Kilogramm") && de.contains("gestern, 15.300 views"), "{de}");
    follow_the_system(&mut h.ui);
    assert!(h.ui.take_warnings().is_empty());
}
