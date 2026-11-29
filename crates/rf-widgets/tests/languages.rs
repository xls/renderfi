//! The widgets' words in many languages: the tables in `lang/`, how they
//! sit under the app's tables, and the CLDR names of months and days.

use renderfi::{LocaleChoice, LocaleInfo, language_fallbacks, parse_language};
use rf_widgets::{LANGUAGES, language_text, tree};
use std::collections::{BTreeSet, HashMap};

mod common;
use common::{Test, WidgetTest};

const PAGE: &str = r#"
<box style="flex-direction: column; padding: 10; gap: 8">
  <date-picker id="day" value="2026-11-26" today="2026-11-26" week-start="1" style="width: 150"/>
  <dialog id="ask" title="Ask" modal><dialog-buttons/></dialog>
  <input id="name" text="Cube" style="width: 120"/>
</box>"#;

fn keys(text: &str) -> BTreeSet<String> {
    parse_language(text).into_keys().collect()
}

fn english_keys() -> BTreeSet<String> {
    keys(language_text("en").unwrap())
}

/// The widget's own word for `key` that the UI shows now.
fn word(t: &Test, key: &str) -> String {
    t.ui.translate(key).unwrap_or_else(|| rf_widgets::english_text(key)).to_string()
}

fn open_calendar(t: &mut Test) {
    let button = tree::children(&t.ui, t.by_id("day"))[1];
    t.click(t.center_of(button));
    assert!(t.popup().is_some());
}

/// The month in the title of the open calendar, and the first day name.
fn calendar_names(t: &Test) -> (String, String) {
    let p = t.popup().unwrap();
    let title = tree::find_class(&t.ui, p, "calendar-title").unwrap();
    let month = t.ui.shown_text(tree::children(&t.ui, title)[0]).to_string();
    let grid = tree::find_class(&t.ui, p, "calendar-grid").unwrap();
    let day = tree::children(&t.ui, grid).iter().find(|&&c| t.ui.has_class(c, "calendar-weekday")).map(|&c| t.ui.shown_text(c).to_string()).unwrap();
    (month, day)
}

/// The text the "Today" button of the open calendar shows.
fn today_text(t: &Test) -> String {
    let p = t.popup().unwrap();
    let ty = t.ui.context().registry().find(t.ui.context().intern("calendar-today")).unwrap();
    let mut stack = vec![p];
    while let Some(n) = stack.pop() {
        if tree::is(&t.ui, n, ty) {
            return t.ui.shown_text(n).to_string();
        }
        stack.extend(tree::children(&t.ui, n).iter().copied());
    }
    panic!("no today button")
}

#[test]
fn every_table_has_only_known_keys_and_each_locale_has_every_key() {
    let en = english_keys();
    assert!(en.len() > 50, "{}", en.len());
    assert!(en.iter().all(|k| k.starts_with("rf.")), "the widgets' keys start with rf.");
    for (tag, text) in LANGUAGES {
        // a header comment, then `key = text` lines only
        assert!(text.starts_with("# rf-widgets:"), "{tag}.lang has no header comment");
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            assert!(line.contains(" = "), "{tag}.lang: a line that is not `key = text`: {line}");
        }
        let unknown: Vec<_> = keys(text).difference(&en).cloned().collect();
        assert!(unknown.is_empty(), "{tag}.lang has keys that en.lang does not have: {unknown:?}");
        for (k, v) in parse_language(text) {
            assert!(!v.is_empty(), "{tag}.lang: {k} is empty");
            // the placeholders the widget fills stay
            let english = rf_widgets::english_text(&k);
            for p in renderfi::placeholders(english) {
                assert!(v.contains(&format!("{{{p}}}")), "{tag}.lang: {k} lost the placeholder {{{p}}}");
            }
        }
    }
    // every locale of rf-intl finds every key in a table of its own
    // language, before English
    let mut covered = 0;
    for tag in rf_intl::available_locales() {
        if tag.starts_with("en") {
            continue;
        }
        let chain = language_fallbacks(tag);
        let mut have = BTreeSet::new();
        for t in chain.iter().filter(|t| t.as_str() != "en") {
            if let Some(text) = language_text(t) {
                have.extend(keys(text));
            }
        }
        let missing: Vec<_> = en.difference(&have).cloned().collect();
        assert!(missing.is_empty(), "{tag} (tables {chain:?}) has no text for {missing:?}");
        covered += 1;
    }
    assert!(covered >= 30, "{covered}");
}

#[test]
fn every_key_the_widgets_use_is_in_the_english_table() {
    let en = english_keys();
    let mut used = BTreeSet::new();
    let mut dirs = vec![std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let text = std::fs::read_to_string(&p).unwrap();
                for part in text.split('"').skip(1).step_by(2) {
                    if part.starts_with("rf.") && part.len() > 3 && part.bytes().all(|b| b.is_ascii_lowercase() || b == b'.' || b == b'-') {
                        used.insert(part.to_string());
                    }
                }
            }
        }
    }
    let missing: Vec<_> = used.difference(&en).cloned().collect();
    assert!(missing.is_empty(), "keys in the code that en.lang does not have: {missing:?}");
    assert!(used.len() > 40, "{used:?}");
}

#[test]
fn an_app_without_tables_shows_english() {
    let mut t = Test::open(PAGE);
    assert_eq!(t.ui.language(), None);
    open_calendar(&mut t);
    assert_eq!(calendar_names(&t), ("November".into(), "Mon".into()));
    assert_eq!(today_text(&t), "Today");
    // the system says German, but the app has no table: English stays
    t.ui.set_system_locales(&["de-DE".to_string()], "de-DE");
    t.update();
    assert_eq!(today_text(&t), "Today");
}

#[test]
fn the_widgets_follow_the_apps_language_and_the_apps_keys_win() {
    let mut t = Test::open(PAGE);
    // an app with German and French tables of its own, without widget words
    t.ui.set_language_text("fr", "app.title = Mon programme");
    t.ui.set_language_text("de", "app.title = Mein Programm\nrf.today = Jetzt");
    open_calendar(&mut t);
    assert_eq!(today_text(&t), "Jetzt", "the app's key wins");
    assert_eq!(word(&t, "rf.cancel"), "Abbrechen", "the widgets' key under it");
    assert_eq!(calendar_names(&t), ("November".into(), "Mo.".into()));
    // switching at run time: the words and the names follow
    t.ui.use_language("fr").unwrap();
    t.update();
    assert_eq!(today_text(&t), "Aujourd’hui");
    assert_eq!(calendar_names(&t), ("novembre".into(), "lu".into()));
    assert_eq!(word(&t, "rf.cancel"), "Annuler");
    // the app's table changes while it runs
    t.ui.set_translation("fr", "rf.today", Some("Ce jour")).unwrap();
    t.update();
    assert_eq!(today_text(&t), "Ce jour");
    t.ui.set_translation("fr", "rf.today", None).unwrap();
    t.update();
    assert_eq!(today_text(&t), "Aujourd’hui");
    // no language: the markup's English
    t.ui.clear_language();
    t.update();
    assert_eq!(today_text(&t), "Today");
    assert_eq!(calendar_names(&t), ("November".into(), "Mon".into()));
}

#[test]
fn a_region_falls_back_to_its_language() {
    let mut t = Test::open(PAGE);
    // an app table for Austria: the widgets have no de-AT table, de shows
    t.ui.set_language_text("de-AT", "app.title = Mein Programm");
    assert_eq!(word(&t, "rf.close"), "Schließen");
    // CLDR has the Austrian month name
    assert_eq!(t.ui.locale().month_name(1, false), "Jänner");
    // a table of the app for de, on a system in Switzerland: the widgets' de-CH words
    t.ui.set_language_text("de", "app.title = Mein Programm");
    t.ui.set_locale(&LocaleInfo { format: LocaleChoice::Tag("de-CH".into()), ..Default::default() }).unwrap();
    assert_eq!(word(&t, "rf.close"), "Schliessen");
    assert_eq!(word(&t, "rf.cancel"), "Abbrechen", "the rest from de");
    // a language the widgets do not have: English words
    t.ui.set_language_text("eo", "app.title = Mia programo");
    assert_eq!(t.ui.translate("rf.close"), Some("Close"));
    // the system picks the app's table, and the widgets follow it
    t.ui.set_locale(&LocaleInfo { language: LocaleChoice::System, format: LocaleChoice::System }).unwrap();
    t.ui.set_system_locales(&["pt-PT".to_string()], "pt-PT");
    t.ui.set_language_text("pt-PT", "app.title = O meu programa");
    t.ui.set_locale(&LocaleInfo { language: LocaleChoice::System, ..Default::default() }).unwrap();
    assert_eq!(t.ui.language(), Some("pt-PT"));
    assert_eq!(word(&t, "rf.edit.undo"), "Anular");
    assert_eq!(word(&t, "rf.edit.redo"), "Refazer", "from pt");
}

#[test]
fn a_date_picker_in_arabic_shows_arabic_names() {
    let mut t = Test::open(PAGE);
    t.ui.set_language_text("ar", "app.title = برنامجي");
    open_calendar(&mut t);
    let (month, day) = calendar_names(&t);
    assert_eq!(month, "نوفمبر");
    assert_eq!(day, "ن", "the narrow name: the short ones are too long for a column");
    assert_eq!(today_text(&t), "اليوم");
    // an app that names the months itself keeps its names
    t.ui.set_translation("ar", "locale.months", Some("كانون الثاني, شباط, آذار, نيسان, أيار, حزيران, تموز, آب, أيلول, تشرين الأول, تشرين الثاني, كانون الأول")).unwrap();
    t.update();
    assert_eq!(calendar_names(&t).0, "تشرين الثاني");
}

#[test]
fn the_find_and_edit_words_are_keys() {
    let mut t = Test::open(PAGE);
    t.ui.set_language_text("ja", "");
    let table: HashMap<String, String> = parse_language(language_text("ja").unwrap());
    for key in ["rf.edit.copy", "rf.code.no-results", "rf.calendar", "rf.password.show"] {
        assert_eq!(t.ui.translate(key), Some(table[key].as_str()), "{key}");
    }
    assert_eq!(t.ui.translate("rf.close"), Some("閉じる"));
}
