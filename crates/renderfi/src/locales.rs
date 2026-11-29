//! Which language the UI shows and which locale formats numbers and
//! dates: the system's (rf-app reads them from the platform) unless the
//! app says otherwise.
//!
//! Systems keep two settings, and so does the UI:
//!
//! - the **language** of the texts: the language table that best matches
//!   the system's list of languages (`de-AT` -> `de` -> the markup's own
//!   text), unless the app chose one ([`Ui::set_language`],
//!   [`Ui::use_language`], [`Ui::set_locale`]);
//! - the **format locale** of numbers and dates (`formatNumber`,
//!   `formatDate`... in expressions): the system's regional format, unless
//!   the app chose one.
//!
//! `RF_LANG` (a list, `de-AT,en`) and `RF_LOCALE` (`de-AT`) stand in for
//! the system's values, to try an app in another language. The env
//! signals show the active values: `env.language` and `env.locale`. A
//! handler may write them (`on-click={env.language = "de"}`, `"system"`
//! goes back to the system's value).

use crate::Ui;

/// One choice of [`LocaleInfo`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LocaleChoice {
    /// Leave it as it is.
    #[default]
    Keep,
    /// Follow the system (and its changes while the app runs).
    System,
    /// This locale (a BCP 47 tag like `de-AT`).
    Tag(String),
}

impl LocaleChoice {
    /// `"system"` is [`LocaleChoice::System`], `""` is `Keep`, anything else a tag.
    pub fn parse(s: &str) -> LocaleChoice {
        match s.trim() {
            "" => LocaleChoice::Keep,
            "system" => LocaleChoice::System,
            t => LocaleChoice::Tag(t.to_string()),
        }
    }
}

/// What [`Ui::set_locale`] changes: the language of the texts, the
/// locale of numbers and dates, or both.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocaleInfo {
    /// The language table to show. A tag picks the loaded table that
    /// matches it best (`de-AT` shows `de`).
    pub language: LocaleChoice,
    /// The locale of numbers, dates, plural rules and lists.
    pub format: LocaleChoice,
}

/// The best of `available` for a user who likes `wanted` (best first):
/// the same tag, then the tag's language (`de-AT` -> `de`), then another
/// region of the language (`de` -> `de-CH`). Case does not matter, `_`
/// is `-`. None: nothing matches.
pub fn negotiate_language<'a>(wanted: &[String], available: &'a [String]) -> Option<&'a str> {
    let norm = |s: &str| s.trim().replace('_', "-").to_ascii_lowercase();
    let avail: Vec<String> = available.iter().map(|a| norm(a)).collect();
    for w in wanted {
        let mut w = norm(w);
        // the extensions (`-u-...`) do not count
        if let Some(i) = w.find("-u-") {
            w.truncate(i);
        }
        // the tag, then shorter: de-latn-at -> de-latn -> de
        let mut t = w.as_str();
        loop {
            if let Some(i) = avail.iter().position(|a| a == t) {
                return Some(&available[i]);
            }
            match t.rfind('-') {
                Some(i) => t = &t[..i],
                None => break,
            }
        }
        let lang = w.split('-').next().unwrap_or("");
        if let Some(i) = avail.iter().position(|a| a.split('-').next() == Some(lang)) {
            return Some(&available[i]);
        }
    }
    None
}

/// The plural form (`"one"`, `"few"`, `"other"`...) of `n` in a language.
/// Without the `intl` feature: English (`one` for 1).
pub fn plural_form(language: &str, n: f64) -> &'static str {
    #[cfg(feature = "intl")]
    {
        rf_intl::Locale::new(language).plural(n, rf_intl::PluralType::Cardinal).name()
    }
    #[cfg(not(feature = "intl"))]
    {
        let _ = language;
        if n == 1.0 { "one" } else { "other" }
    }
}

fn env_list(name: &str) -> Option<Vec<String>> {
    let v = rf_util::env::text(name)?;
    let list: Vec<String> = v.split([',', ':', ' ']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect();
    (!list.is_empty()).then_some(list)
}

impl Ui {
    /// What the system says: the languages (best liked first) and the
    /// regional format. rf-app's `AppWindow` gives them from the platform
    /// when it opens and when the user changes them. Without that (tests,
    /// headless) the system has none.
    pub fn set_system_locales(&mut self, languages: &[String], format: &str) {
        let before = (self.format_locale(), self.languages.active);
        self.languages.system = languages.to_vec();
        self.languages.system_format = format.to_string();
        self.follow_system_language();
        if (self.format_locale(), self.languages.active) != before {
            self.refresh_shown_language();
            self.frame.invalidate();
        }
    }

    /// The system's languages, best liked first (`RF_LANG` when it is set).
    pub fn system_locales(&self) -> Vec<String> {
        env_list("RF_LANG").unwrap_or_else(|| self.languages.system.clone())
    }

    /// The system's regional format (`RF_LOCALE` when it is set; else
    /// the first language of the system). Empty when the system says nothing.
    pub fn system_format_locale(&self) -> String {
        if let Some(l) = rf_util::env::text("RF_LOCALE") {
            return l;
        }
        if !self.languages.system_format.is_empty() {
            return self.languages.system_format.clone();
        }
        self.system_locales().into_iter().next().unwrap_or_default()
    }

    /// Choose the language of the texts and the locale of numbers and
    /// dates, or go back to the system's ([`LocaleChoice::System`]).
    /// Err: a language tag that no loaded table matches.
    pub fn set_locale(&mut self, info: &LocaleInfo) -> Result<(), String> {
        let before = (self.format_locale(), self.languages.active);
        match &info.language {
            LocaleChoice::Keep => {}
            LocaleChoice::System => {
                self.languages.chosen = false;
                self.follow_system_language();
            }
            LocaleChoice::Tag(tag) => {
                let codes = self.language_codes();
                let code = negotiate_language(std::slice::from_ref(tag), &codes).ok_or_else(|| format!("no loaded language matches '{tag}' (known: {})", codes.join(", ")))?.to_string();
                self.use_language(&code)?;
            }
        }
        match &info.format {
            LocaleChoice::Keep => {}
            LocaleChoice::System => self.languages.format = None,
            LocaleChoice::Tag(tag) => self.languages.format = Some(tag.clone()),
        }
        if (self.format_locale(), self.languages.active) != before {
            self.refresh_shown_language();
            self.frame.invalidate();
        }
        Ok(())
    }

    /// The locale that numbers and dates are written in now (a BCP 47 tag):
    /// the app's choice, else the system's regional format, else the
    /// language of the UI, else `en`. `env.locale` in expressions.
    pub fn format_locale(&self) -> String {
        if let Some(f) = &self.languages.format {
            return f.clone();
        }
        let system = self.system_format_locale();
        if !system.is_empty() {
            return system;
        }
        self.language().unwrap_or("en").to_string()
    }

    /// True while the UI shows the language that best matches the
    /// system's (the app did not choose one).
    pub fn language_follows_system(&self) -> bool {
        !self.languages.chosen
    }

    /// Show the table that best matches the system's languages (when the app did not choose).
    pub(crate) fn follow_system_language(&mut self) {
        if self.languages.chosen {
            return;
        }
        let codes = self.language_codes();
        let wanted = self.system_locales();
        let best = negotiate_language(&wanted, &codes).and_then(|c| self.languages.find(c));
        // (a system that says nothing keeps what is shown)
        if (best.is_some() || !wanted.is_empty()) && best != self.languages.active {
            self.languages.active = best;
            self.refresh_shown_language();
            self.frame.invalidate();
        }
    }

    /// A write of `env.language` or `env.locale` (a handler, `set_data`,
    /// rfWriteSignals): the same as [`Ui::set_locale`]. Err: why not.
    pub(crate) fn write_env_locale(&mut self, path: &str, value: &crate::Value) -> Result<(), String> {
        let text = crate::expr::text(value);
        let choice = if matches!(value, crate::Value::Null) { LocaleChoice::System } else { LocaleChoice::parse(&text) };
        let info = if path == "env.language" { LocaleInfo { language: choice, ..Default::default() } } else { LocaleInfo { format: choice, ..Default::default() } };
        self.set_locale(&info)
    }

    /// The locale of [`Ui::format_locale`], ready to format with rf-intl.
    #[cfg(feature = "intl")]
    pub fn intl_locale(&self) -> rf_intl::Locale {
        rf_intl::Locale::new(&self.format_locale())
    }
}

/// Is `path` one of the env signals an app may write (`env.language`, `env.locale`)?
pub(crate) fn is_locale_signal(path: &str) -> bool {
    path == "env.language" || path == "env.locale"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn negotiation_falls_back() {
        let have = s(&["en", "de", "fr-CA", "pt-BR"]);
        assert_eq!(negotiate_language(&s(&["de-AT", "en"]), &have), Some("de"));
        assert_eq!(negotiate_language(&s(&["de_AT"]), &have), Some("de"));
        assert_eq!(negotiate_language(&s(&["fr"]), &have), Some("fr-CA"));
        assert_eq!(negotiate_language(&s(&["pt-PT"]), &have), Some("pt-BR"));
        assert_eq!(negotiate_language(&s(&["ja", "fr-FR"]), &have), Some("fr-CA"));
        assert_eq!(negotiate_language(&s(&["ja"]), &have), None);
        assert_eq!(negotiate_language(&s(&["EN-us"]), &have), Some("en"));
        assert_eq!(negotiate_language(&s(&["de-AT-u-nu-latn"]), &have), Some("de"));
        assert_eq!(negotiate_language(&[], &have), None);
    }

    #[test]
    fn the_system_the_app_and_back() {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box><text id="t" text-key="hello">Hello</text></box>"#).unwrap();
        ui.set_root(root).unwrap();
        let t = ui.find("t").unwrap();
        ui.set_language_text("de", "hello = Hallo");
        ui.set_language_text("fr", "hello = Bonjour");
        // set_language chose; go back to the system's
        ui.set_locale(&LocaleInfo { language: LocaleChoice::System, ..Default::default() }).unwrap();
        ui.set_system_locales(&s(&["de-AT", "en-US"]), "en-GB");
        assert_eq!(ui.language(), Some("de"));
        assert_eq!(ui.shown_text(t), "Hallo");
        assert_eq!(ui.format_locale(), "en-GB");
        assert!(ui.language_follows_system());
        // the user changes the system's languages: the UI follows
        ui.set_system_locales(&s(&["fr-CH"]), "fr-CH");
        assert_eq!(ui.shown_text(t), "Bonjour");
        assert_eq!(ui.format_locale(), "fr-CH");
        // a language nothing matches: the markup's own text
        ui.set_system_locales(&s(&["ja-JP"]), "ja-JP");
        assert_eq!(ui.language(), None);
        assert_eq!(ui.shown_text(t), "Hello");
        // the app chooses: the system's changes do not move it
        ui.set_locale(&LocaleInfo { language: LocaleChoice::Tag("de-CH".into()), format: LocaleChoice::Tag("de-CH".into()) }).unwrap();
        ui.set_system_locales(&s(&["fr"]), "fr-FR");
        assert_eq!(ui.language(), Some("de"));
        assert_eq!(ui.format_locale(), "de-CH");
        assert!(!ui.language_follows_system());
        assert!(ui.set_locale(&LocaleInfo { language: LocaleChoice::Tag("ko".into()), ..Default::default() }).is_err());
        // back to the system
        ui.set_locale(&LocaleInfo { language: LocaleChoice::System, format: LocaleChoice::System }).unwrap();
        assert_eq!(ui.language(), Some("fr"));
        assert_eq!(ui.format_locale(), "fr-FR");
        // (in the same test: the variables are the process's)
        env_variables_stand_in_for_the_system();
    }

    /// The format functions of expressions, in the locale of env.locale.
    #[cfg(feature = "intl-locales")]
    #[test]
    fn expressions_format_in_the_locale() {
        use crate::Row;
        let mut ui = Ui::with_threads(1);
        let root = ui
            .load_markup(
                r##"<box>
  <text id="a">{formatNumber(price, {style: "currency", currency: cur})}</text>
  <text id="b">{formatDate(when, {dateStyle: "medium", timeZone: "UTC"})}</text>
  <text id="c">{relativeTime(-1, "day", {numeric: "auto"})} / {relativeTime(3, "hours")}</text>
  <text id="d">{plural(n)}, {plural(n, {one: "# file", other: "# files"})}, {plural(2, {type: "ordinal"})}, {plural(n, "item", "items")}</text>
  <text id="e">{formatList(people, "name")}</text>
  <text id="f">{formatNumber(0.5, {style: "percent", locale: "fr"})} {formatDateRange("2026-03-05", "2026-03-09", {month: "short", day: "numeric", timeZone: "UTC"})}</text>
  <text id="g">{env.locale} {env.language}</text>
</box>"##,
            )
            .unwrap();
        ui.set_root(root).unwrap();
        // (the format locale of the app: other tests set RF_LOCALE for a while)
        ui.set_locale(&LocaleInfo { format: LocaleChoice::Tag("en".into()), ..Default::default() }).unwrap();
        ui.set_data("price", 1234.5);
        ui.set_data("cur", "EUR");
        ui.set_data("when", 1772719629123.0);
        ui.set_data("n", 1);
        ui.set_list("people", vec![Row::new("1").with("name", "Anna"), Row::new("2").with("name", "Ben"), Row::new("3").with("name", "Carla")]);
        let shown = |ui: &mut Ui, id: &str| {
            ui.update(800.0, 600.0);
            let n = ui.find(id).unwrap();
            ui.shown_text(n)
        };
        assert_eq!(shown(&mut ui, "a"), "€1,234.50");
        assert_eq!(shown(&mut ui, "b"), "Mar 5, 2026");
        assert_eq!(shown(&mut ui, "c"), "yesterday / in 3 hours");
        assert_eq!(shown(&mut ui, "d"), "one, 1 file, two, item");
        assert_eq!(shown(&mut ui, "e"), "Anna, Ben, and Carla");
        assert_eq!(shown(&mut ui, "f"), "50\u{a0}% Mar 5\u{2009}–\u{2009}9");
        assert_eq!(shown(&mut ui, "g"), "en ");
        // another locale: every format follows
        ui.set_locale(&LocaleInfo { format: LocaleChoice::Tag("de-AT".into()), ..Default::default() }).unwrap();
        ui.set_data("n", 3);
        assert_eq!(shown(&mut ui, "a"), "€\u{a0}1.234,50");
        assert_eq!(shown(&mut ui, "b"), "05.03.2026");
        assert_eq!(shown(&mut ui, "c"), "gestern / in 3 Stunden");
        assert_eq!(shown(&mut ui, "d"), "other, 3 files, other, items");
        assert_eq!(shown(&mut ui, "e"), "Anna, Ben und Carla");
        assert_eq!(shown(&mut ui, "g"), "de-AT ");
        // a handler writes env.locale and env.language
        ui.set_language_text("de", "x = y");
        ui.set_data("env.language", "en-x-none");
        assert!(ui.take_warnings().iter().any(|w| w.contains("no loaded language matches")));
        ui.set_data("env.locale", "de");
        assert_eq!(shown(&mut ui, "g"), "de de");
        // an option Intl refuses: null and a warning, the app goes on
        let bad = ui.load_markup(r#"<text id="h">{formatNumber(1, {style: "currency"})}</text>"#).unwrap();
        ui.append_child(root, bad).unwrap();
        assert_eq!(shown(&mut ui, "h"), "");
    }

    /// Plural forms in language tables: `key.one`, `key.other` and the `count` argument.
    #[cfg(feature = "intl-locales")]
    #[test]
    fn language_tables_have_plural_forms() {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box><text id="t" text-key="files" text-args={args}>files</text></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.set_language_text("ru", "files.one = {count} файл\nfiles.few = {count} файла\nfiles.many = {count} файлов\nfiles.other = {count} файла");
        let t = ui.find("t").unwrap();
        for (n, want) in [("1", "1 файл"), ("3", "3 файла"), ("5", "5 файлов"), ("21", "21 файл"), ("1.5", "1.5 файла")] {
            ui.set_data("args", format!("count={n}"));
            ui.update(400.0, 100.0);
            assert_eq!(ui.shown_text(t), want);
        }
        ui.set_language_text("en", "files.one = one file\nfiles.other = {count} files");
        ui.set_data("args", "count=1");
        ui.update(400.0, 100.0);
        assert_eq!(ui.shown_text(t), "one file");
    }

    fn env_variables_stand_in_for_the_system() {
        let mut ui = Ui::with_threads(1);
        ui.set_language_text("en", "x = y");
        ui.set_language_text("de", "x = z");
        ui.set_locale(&LocaleInfo { language: LocaleChoice::System, ..Default::default() }).unwrap();
        rf_util::env::set("RF_LANG", Some("de-AT, en"));
        rf_util::env::set("RF_LOCALE", Some("de-AT"));
        ui.set_system_locales(&s(&["en-US"]), "en-US");
        assert_eq!(ui.system_locales(), ["de-AT", "en"]);
        assert_eq!(ui.language(), Some("de"));
        assert_eq!(ui.format_locale(), "de-AT");
        rf_util::env::set("RF_LANG", None);
        rf_util::env::set("RF_LOCALE", None);
        ui.set_system_locales(&s(&["en-US"]), "en-US");
        assert_eq!(ui.language(), Some("en"));
        assert_eq!(ui.format_locale(), "en-US");
    }
}
