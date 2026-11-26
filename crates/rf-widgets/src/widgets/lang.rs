//! The words the widgets show (OK, Cancel, month and day names), as
//! language keys with English and German tables.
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

/// The English texts, as `key = text` lines (for `Ui::set_language_text`).
pub const LANG_EN: &str = "\
rf.ok = OK
rf.cancel = Cancel
rf.close = Close
rf.today = Today
rf.am = AM
rf.pm = PM
rf.month.1 = January
rf.month.2 = February
rf.month.3 = March
rf.month.4 = April
rf.month.5 = May
rf.month.6 = June
rf.month.7 = July
rf.month.8 = August
rf.month.9 = September
rf.month.10 = October
rf.month.11 = November
rf.month.12 = December
rf.weekday.short.1 = Mo
rf.weekday.short.2 = Tu
rf.weekday.short.3 = We
rf.weekday.short.4 = Th
rf.weekday.short.5 = Fr
rf.weekday.short.6 = Sa
rf.weekday.short.7 = Su
rf.week.short = Wk
";

/// The German texts.
pub const LANG_DE: &str = "\
rf.ok = OK
rf.cancel = Abbrechen
rf.close = Schließen
rf.today = Heute
rf.am = AM
rf.pm = PM
rf.month.1 = Januar
rf.month.2 = Februar
rf.month.3 = März
rf.month.4 = April
rf.month.5 = Mai
rf.month.6 = Juni
rf.month.7 = Juli
rf.month.8 = August
rf.month.9 = September
rf.month.10 = Oktober
rf.month.11 = November
rf.month.12 = Dezember
rf.weekday.short.1 = Mo
rf.weekday.short.2 = Di
rf.weekday.short.3 = Mi
rf.weekday.short.4 = Do
rf.weekday.short.5 = Fr
rf.weekday.short.6 = Sa
rf.weekday.short.7 = So
rf.week.short = KW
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_tables_have_the_same_keys() {
        let keys = |t: &str| t.lines().filter_map(|l| l.split_once(" = ")).map(|(k, _)| k.to_string()).collect::<Vec<_>>();
        assert_eq!(keys(LANG_EN), keys(LANG_DE));
        assert_eq!(english("rf.month.11"), "November");
    }
}
