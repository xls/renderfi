//! The words the widgets show (OK, Cancel, Today, the edit menu), as language keys with
//! English and German tables.
//!
//! Every text node a widget makes has a `text-key` and the English text, so
//! without a language table the widgets show English. To translate them,
//! add a table's lines to the app's own table:
//!
//! ```no_run
//! # let mut ui = renderfi::Ui::new();
//! let app_de = "menu.file = Datei";
//! ui.set_language_text("de", &format!("{}\n{app_de}", rf_widgets::LANG_DE));
//! ```
//!
//! Month and day names, AM and PM are not `rf.*` keys: they are the
//! `locale.*` keys of `renderfi::locale` (`locale.months`,
//! `locale.days-short`, `locale.am`, ...), which `{d:date}` placeholders
//! read too. So one line of a language table changes both. The tables
//! here have them, in the same format; the English ones are the engine's
//! defaults.

/// The English texts, as `key = text` lines (for `Ui::set_language_text`).
pub const LANG_EN: &str = "\
rf.ok = OK
rf.cancel = Cancel
rf.close = Close
rf.today = Today
rf.week.short = Wk
rf.edit.undo = Undo
rf.edit.redo = Redo
rf.edit.cut = Cut
rf.edit.copy = Copy
rf.edit.paste = Paste
rf.edit.select-all = Select All
locale.months = January, February, March, April, May, June, July, August, September, October, November, December
locale.months-short = Jan, Feb, Mar, Apr, May, Jun, Jul, Aug, Sep, Oct, Nov, Dec
locale.days = Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday
locale.days-short = Mon, Tue, Wed, Thu, Fri, Sat, Sun
locale.am = AM
locale.pm = PM
";

/// The German texts.
pub const LANG_DE: &str = "\
rf.ok = OK
rf.cancel = Abbrechen
rf.close = Schließen
rf.today = Heute
rf.week.short = KW
rf.edit.undo = Rückgängig
rf.edit.redo = Wiederholen
rf.edit.cut = Ausschneiden
rf.edit.copy = Kopieren
rf.edit.paste = Einfügen
rf.edit.select-all = Alles auswählen
locale.months = Januar, Februar, März, April, Mai, Juni, Juli, August, September, Oktober, November, Dezember
locale.months-short = Jan., Feb., März, Apr., Mai, Juni, Juli, Aug., Sept., Okt., Nov., Dez.
locale.days = Montag, Dienstag, Mittwoch, Donnerstag, Freitag, Samstag, Sonntag
locale.days-short = Mo., Di., Mi., Do., Fr., Sa., So.
locale.am = AM
locale.pm = PM
";

/// The English text of a key (the text a widget shows without a table).
pub fn english(key: &str) -> &'static str {
    LANG_EN.lines().filter_map(|l| l.split_once(" = ")).find(|(k, _)| *k == key).map_or("", |(_, v)| v)
}

/// Set a text node to show `key` (the English text without a table).
pub(crate) fn set_text(ui: &mut renderfi::Ui, node: renderfi::NodeId, key: &str) -> Result<(), renderfi::Error> {
    ui.set(node, renderfi::atoms::TEXT_KEY, key)?;
    ui.set(node, renderfi::atoms::TEXT, english(key))
}

/// Set a text node to show part of a date the language's way: `pattern`
/// is a `renderfi::locale` date pattern (`MMMM` the month's name, `EEE`
/// the short day name). It is a `text-args` placeholder, so the names
/// come from the `locale.*` keys and follow a language switch by
/// themselves.
pub(crate) fn set_date_text(ui: &mut renderfi::Ui, node: renderfi::NodeId, pattern: &str, date: renderfi::locale::Date) -> Result<(), renderfi::Error> {
    ui.set(node, renderfi::atoms::TEXT_KEY, renderfi::Value::Null)?;
    ui.set(node, renderfi::atoms::TEXT, format!("{{d:date:{pattern}}}"))?;
    ui.set(node, renderfi::atoms::TEXT_ARGS, format!("d={date}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_tables_have_the_same_keys() {
        let keys = |t: &str| t.lines().filter_map(|l| l.split_once(" = ")).map(|(k, _)| k.to_string()).collect::<Vec<_>>();
        assert_eq!(keys(LANG_EN), keys(LANG_DE));
        assert_eq!(english("rf.today"), "Today");
    }

    #[test]
    fn english_names_are_the_engine_defaults() {
        use renderfi::locale::{Locale, Weekday};
        let table = LANG_EN.lines().filter_map(|l| l.split_once(" = ")).map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let (en, default) = (Locale::from_table(&table), Locale::ENGLISH);
        for short in [false, true] {
            for m in 1..=12 {
                assert_eq!(en.month_name(m, short), default.month_name(m, short));
            }
            for d in 1..=7 {
                assert_eq!(en.day_name(Weekday::from_number(d), short), default.day_name(Weekday::from_number(d), short));
            }
            assert_eq!(en.am_pm(short), default.am_pm(short));
        }
    }
}
