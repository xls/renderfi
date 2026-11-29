//! The words the widgets show (OK, Cancel, Today, the edit menu, the find
//! bar...), as language keys `rf.*` with a table per language.
//!
//! The tables are the files `crates/rf-widgets/lang/<tag>.lang`, in the
//! binary. [`crate::install`] puts them under the app's own tables as a
//! language layer ([`renderfi::Ui::add_language_layer`]): when the app
//! shows a language (the system's, or one it chose), the widgets speak it
//! too, and a key in the app's table wins. An app adds a language with one
//! `.lang` file of its own; it needs no code for the widgets' words.
//!
//! Every text node a widget makes has a `text-key` and the English text,
//! so without a language the widgets show English.
//!
//! Month and day names, AM and PM are not `rf.*` keys: they are the
//! `locale.*` keys of `renderfi::locale` (`locale.months`,
//! `locale.days-short`, `locale.am`...), which come from rf-intl's CLDR
//! data for the language. `{d:date}` placeholders read them too, and an
//! app's table can change them.

/// The widgets' tables: (tag, `key = text` lines), one per language. A
/// table of a region (`de-CH`, `pt-PT`) has only the keys that differ.
/// Without the Cargo feature `languages`: English only.
#[cfg(feature = "languages")]
pub const LANGUAGES: &[(&str, &str)] = &[
    ("en", include_str!("../../lang/en.lang")),
    ("en-001", include_str!("../../lang/en-001.lang")),
    ("ar", include_str!("../../lang/ar.lang")),
    ("cs", include_str!("../../lang/cs.lang")),
    ("da", include_str!("../../lang/da.lang")),
    ("de", include_str!("../../lang/de.lang")),
    ("de-CH", include_str!("../../lang/de-CH.lang")),
    ("es", include_str!("../../lang/es.lang")),
    ("es-419", include_str!("../../lang/es-419.lang")),
    ("fa", include_str!("../../lang/fa.lang")),
    ("fi", include_str!("../../lang/fi.lang")),
    ("fr", include_str!("../../lang/fr.lang")),
    ("he", include_str!("../../lang/he.lang")),
    ("hi", include_str!("../../lang/hi.lang")),
    ("it", include_str!("../../lang/it.lang")),
    ("ja", include_str!("../../lang/ja.lang")),
    ("ko", include_str!("../../lang/ko.lang")),
    ("nb", include_str!("../../lang/nb.lang")),
    ("nl", include_str!("../../lang/nl.lang")),
    ("pl", include_str!("../../lang/pl.lang")),
    ("pt", include_str!("../../lang/pt.lang")),
    ("pt-PT", include_str!("../../lang/pt-PT.lang")),
    ("ru", include_str!("../../lang/ru.lang")),
    ("sv", include_str!("../../lang/sv.lang")),
    ("tr", include_str!("../../lang/tr.lang")),
    ("uk", include_str!("../../lang/uk.lang")),
    ("zh", include_str!("../../lang/zh.lang")),
    ("zh-Hant", include_str!("../../lang/zh-Hant.lang")),
];

/// The widgets' tables: English only (the Cargo feature `languages` is off).
#[cfg(not(feature = "languages"))]
pub const LANGUAGES: &[(&str, &str)] = &[("en", include_str!("../../lang/en.lang"))];

/// The language layer of the widgets, which [`crate::install`] adds.
pub const LAYER: renderfi::LanguageLayer = renderfi::LanguageLayer { name: "rf-widgets", tables: LANGUAGES };

/// The text of the widgets' table of `tag` (`de`, `pt-PT`), as `key =
/// text` lines, to read or to start a table of your own. Only the tags of
/// [`LANGUAGES`]; a region falls back by itself at run time.
pub fn language_text(tag: &str) -> Option<&'static str> {
    LAYER.table(tag)
}

/// The English text of a key (the text a widget shows without a language).
pub fn english(key: &str) -> &'static str {
    LANGUAGES[0].1.lines().filter_map(|l| l.split_once(" = ")).find(|(k, _)| *k == key).map_or("", |(_, v)| v)
}

/// Set a text node to show `key` (the English text without a table).
pub(crate) fn set_text(ui: &mut renderfi::Ui, node: renderfi::NodeId, key: &str) -> Result<(), renderfi::Error> {
    ui.set(node, renderfi::atoms::TEXT_KEY, key)?;
    ui.set(node, renderfi::atoms::TEXT, english(key))
}

/// Set a text node to show part of a date the language's way: `pattern`
/// is a `renderfi::locale` date pattern (`LLLL` the month's name, `EEE`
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
    fn english_has_the_keys() {
        assert_eq!(english("rf.today"), "Today");
        assert_eq!(english("rf.code.match-of"), "{i} of {n}");
        assert_eq!(english("no.such.key"), "");
        assert!(language_text("en").is_some());
    }
}
