//! Language tables: `key = text` for text with a language key (`text-key`,
//! `label-key`, `title-key`, `tooltip-key`, `placeholder-key`).
//!
//! A UI knows any number of languages; one of them is active (or none:
//! every node shows its plain text). Each language remembers where it came
//! from: an asset file ([`Ui::load_language_file`], [`Ui::add_language_file`]),
//! which hot reload follows and tools can write back, or code
//! ([`Ui::set_language`], [`Ui::set_language_text`]).
//!
//! [`Ui::set_translation`] changes one text while the app runs: only the
//! nodes that use the key are laid out again.
//!
//! **Layers.** A library adds the words of its own UI as a
//! [`LanguageLayer`] ([`Ui::add_language_layer`]): rf-widgets adds OK,
//! Cancel, Today and the edit menu in many languages. A layer sits under
//! the app's tables: when the app shows a language, the layer's table of
//! the best tag is under it, key by key, and the app's keys win. The
//! tag falls back like rf-intl's locales (`de-AT` -> `de` -> `en`). The
//! names of months and days and AM/PM (`locale.months`...) come from
//! rf-intl's CLDR data under all of them (Cargo feature `intl`). An app
//! with no table of its own shows the markup's text: English.

use crate::{NodeId, Ui, Value};
use std::collections::HashMap;

/// One language the UI knows.
pub(crate) struct Lang {
    pub code: String,
    pub table: HashMap<String, String>,
    /// The asset file it came from (`None`: from code).
    pub file: Option<String>,
}

/// Language tables that sit under the app's own tables: the words of a
/// library's UI in many languages ([`Ui::add_language_layer`]).
#[derive(Clone, Copy, Debug)]
pub struct LanguageLayer {
    /// The layer's name (`rf-widgets`). A second layer of the same name
    /// takes the place of the first.
    pub name: &'static str,
    /// (tag, `key = text` lines), one per language (`de`, `de-CH`,
    /// `pt-PT`). A table of a region needs only the keys that differ.
    pub tables: &'static [(&'static str, &'static str)],
}

impl LanguageLayer {
    /// The text of the table of `tag` (case does not matter).
    pub fn table(&self, tag: &str) -> Option<&'static str> {
        self.tables.iter().find(|(t, _)| t.eq_ignore_ascii_case(tag)).map(|(_, text)| *text)
    }
}

/// The languages of a UI and which one is active.
#[derive(Default)]
pub(crate) struct Languages {
    pub list: Vec<Lang>,
    pub active: Option<usize>,
    /// The layers under the app's tables.
    pub layers: Vec<LanguageLayer>,
    /// What the active language shows: the CLDR names, the layers' tables
    /// and the app's table on top (made again when one of them changes).
    pub shown: HashMap<String, String>,
    /// The app chose the language (else the best match of the system's languages is shown).
    pub chosen: bool,
    /// The system's languages, the best liked first (rf-app sets them).
    pub system: Vec<String>,
    /// The system's regional format.
    pub system_format: String,
    /// The app's regional format (None: the system's).
    pub format: Option<String>,
}

/// The text of a plural form of `key` (`books.one`, `books.other`) for
/// the `count` of the arguments, in the plural rules of the language.
pub(crate) fn plural_text<'a>(l: ActiveLang<'a>, key: &str, args: &str) -> Option<&'a str> {
    let count = args.split(';').filter_map(|p| p.split_once('=')).find(|(k, _)| k.trim() == "count")?.1.trim();
    let n: f64 = count.parse().ok()?;
    let form = crate::locales::plural_form(l.code, n);
    l.table.get(&format!("{key}.{form}")).or_else(|| l.table.get(&format!("{key}.other"))).map(String::as_str)
}

/// The active language: its code (for its plural rules) and its table.
#[derive(Clone, Copy)]
pub(crate) struct ActiveLang<'a> {
    pub code: &'a str,
    pub table: &'a HashMap<String, String>,
}

impl std::ops::Deref for ActiveLang<'_> {
    type Target = HashMap<String, String>;
    fn deref(&self) -> &Self::Target {
        self.table
    }
}

impl Languages {
    pub fn active_table(&self) -> Option<ActiveLang<'_>> {
        self.list.get(self.active?).map(|l| ActiveLang { code: &l.code, table: &self.shown })
    }

    pub fn find(&self, code: &str) -> Option<usize> {
        self.list.iter().position(|l| l.code == code)
    }

    /// Put a table in, or replace the one of `code`. Returns its index.
    pub fn put(&mut self, code: &str, table: HashMap<String, String>, file: Option<String>) -> usize {
        match self.find(code) {
            Some(i) => {
                self.list[i].table = table;
                self.list[i].file = file;
                i
            }
            None => {
                self.list.push(Lang { code: code.to_string(), table, file });
                self.list.len() - 1
            }
        }
    }
}

/// What a tool shows about one language ([`Ui::languages`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageInfo {
    pub code: String,
    /// The asset file it came from; `None` when the app gave it in code.
    pub file: Option<String>,
    /// How many keys its table has.
    pub keys: usize,
    pub active: bool,
}

/// Read `key = text` lines (`#` starts a comment, `\n` is a line break).
/// A key that comes twice: the last line wins.
pub fn parse_language(text: &str) -> HashMap<String, String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().replace("\\n", "\n")))
        .collect()
}

/// The names of the `{name}` placeholders of a text, in order, each once
/// (`{n:number:2}` is named `n`).
pub fn placeholders(template: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else { break };
        let name = after[..close].split(':').next().unwrap_or("").trim();
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
        rest = &after[close + 1..];
    }
    out
}

/// The tags to look for a language's table, the most specific first,
/// `en` the last: `de-AT`, `de`, `en`. With rf-intl it falls back like
/// its locales (`zh-TW` -> `zh-Hant`, `es-AR` -> `es-419` -> `es`).
pub fn language_fallbacks(tag: &str) -> Vec<String> {
    let tag = tag.trim().replace('_', "-");
    // the extensions (`-u-...`) do not count
    let tag = tag.split("-u-").next().unwrap_or("").to_string();
    let mut out: Vec<String> = Vec::new();
    let mut push = |t: &str| {
        if !t.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(t)) {
            out.push(t.to_string());
        }
    };
    push(&tag);
    #[cfg(feature = "intl")]
    for t in rf_intl::Locale::new(&tag).fallback_tags().filter(|t| *t != "en") {
        push(t);
    }
    let mut t = tag.as_str();
    while let Some(i) = t.rfind('-') {
        t = &t[..i];
        push(t);
    }
    push("en");
    out
}

/// The `locale.*` names of a locale from rf-intl's CLDR data: months, days, AM and PM.
#[cfg(feature = "intl")]
fn cldr_names(tag: &str, into: &mut HashMap<String, String>) {
    use rf_intl::Width;
    let l = rf_intl::Locale::new(tag);
    let join = |f: &dyn Fn(u32) -> &'static str, n: u32| (1..=n).map(f).collect::<Vec<_>>().join(", ");
    for (key, width, alone) in [("locale.months", Width::Long, false), ("locale.months-short", Width::Short, false), ("locale.months-standalone", Width::Long, true), ("locale.months-standalone-short", Width::Short, true)] {
        into.insert(key.into(), join(&|m| l.month_name(m, width, alone), 12));
    }
    into.insert("locale.days".into(), join(&|d| l.day_name(d, Width::Long, false), 7));
    into.insert("locale.days-short".into(), join(&|d| l.day_name(d, Width::Short, false), 7));
    // a calendar's column is narrow: CLDR's short names, or the narrow
    // ones when a short name is long (Arabic) and the narrow ones differ
    let short: Vec<&str> = (1..=7).map(|d| l.day_name_min(d, true)).collect();
    let narrow: Vec<&str> = (1..=7).map(|d| l.day_name(d, Width::Narrow, true)).collect();
    let distinct = narrow.iter().enumerate().all(|(i, n)| !n.is_empty() && !narrow[..i].contains(n));
    let min = if short.iter().any(|s| s.chars().count() > 3) && distinct { narrow } else { short };
    into.insert("locale.days-min".into(), min.join(", "));
    into.insert("locale.am".into(), l.day_period(false, Width::Short).into());
    into.insert("locale.pm".into(), l.day_period(true, Width::Short).into());
}

impl Ui {
    // ---- the layers -------------------------------------------------------------

    /// Put a library's language tables under the app's tables (or replace
    /// the layer of the same name). When the app shows a language, the
    /// layer's table of the best tag is under the app's table: the app's
    /// keys win. rf-widgets adds its words this way when it is installed.
    pub fn add_language_layer(&mut self, layer: &LanguageLayer) {
        match self.languages.layers.iter_mut().find(|l| l.name == layer.name) {
            Some(l) => *l = *layer,
            None => self.languages.layers.push(*layer),
        }
        self.refresh_shown_language();
        self.frame.invalidate();
    }

    /// The layers under the app's tables, in the order they came.
    pub fn language_layers(&self) -> &[LanguageLayer] {
        &self.languages.layers
    }

    /// The tag whose tables and names the active language shows: the
    /// format locale when it is of the same language (`de-AT` for a
    /// table `de`), else the code of the active table.
    pub(crate) fn shown_language_tag(&self) -> Option<String> {
        let code = self.language()?;
        let format = self.format_locale();
        let lang = |t: &str| t.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
        Some(if lang(&format) == lang(code) && format.len() > code.len() { format } else { code.to_string() })
    }

    /// Make the table the active language shows again: the CLDR names,
    /// then each layer from `en` to the most specific tag, then the app's
    /// table. Runs when the language, a table, a layer or the format
    /// locale changes; never per frame.
    pub(crate) fn refresh_shown_language(&mut self) {
        let Some(i) = self.languages.active else {
            self.languages.shown = HashMap::new();
            return;
        };
        let tag = self.shown_language_tag().unwrap_or_default();
        let app = &self.languages.list[i].table;
        let mut shown = HashMap::with_capacity(app.len() + 96);
        #[cfg(feature = "intl")]
        {
            cldr_names(&tag, &mut shown);
            // an app that names the months (days) names them alone (in a calendar) too
            for (key, alone) in [("locale.months", "locale.months-standalone"), ("locale.months-short", "locale.months-standalone-short"), ("locale.days-short", "locale.days-min")] {
                if app.contains_key(key) && !app.contains_key(alone) {
                    shown.remove(alone);
                }
            }
        }
        if !self.languages.layers.is_empty() {
            let chain = language_fallbacks(&tag);
            for layer in &self.languages.layers {
                for t in chain.iter().rev() {
                    if let Some(text) = layer.table(t) {
                        shown.extend(parse_language(text));
                    }
                }
            }
        }
        shown.extend(app.iter().map(|(k, v)| (k.clone(), v.clone())));
        self.languages.shown = shown;
    }

    // ---- the languages ----------------------------------------------------------

    /// Use `table` (key -> text) for text nodes with a `text-key`. The
    /// language is from code: tools cannot write its changes to a file.
    pub fn set_language(&mut self, code: &str, table: HashMap<String, String>) {
        let i = self.languages.put(code, table, None);
        self.languages.active = Some(i);
        self.languages.chosen = true;
        self.refresh_shown_language();
        self.frame.invalidate();
    }

    /// Like [`Ui::set_language`], from `key = value` lines (`#` starts a comment).
    pub fn set_language_text(&mut self, code: &str, text: &str) {
        self.set_language(code, parse_language(text));
    }

    /// Back to the plain `text` of every node. The languages stay known.
    pub fn clear_language(&mut self) {
        self.languages.active = None;
        self.languages.chosen = true;
        self.refresh_shown_language();
        self.frame.invalidate();
    }

    /// The code of the active language.
    pub fn language(&self) -> Option<&str> {
        self.languages.active.map(|i| self.languages.list[i].code.as_str())
    }

    /// Make a language that the UI knows the active one.
    pub fn use_language(&mut self, code: &str) -> Result<(), String> {
        let i = self.languages.find(code).ok_or_else(|| format!("no language '{code}' is loaded (known: {})", self.language_codes().join(", ")))?;
        self.languages.chosen = true;
        if self.languages.active != Some(i) {
            self.languages.active = Some(i);
            self.refresh_shown_language();
            self.frame.invalidate();
        }
        Ok(())
    }

    /// The codes of the languages the UI knows, in the order they came.
    pub fn language_codes(&self) -> Vec<String> {
        self.languages.list.iter().map(|l| l.code.clone()).collect()
    }

    /// Every language the UI knows: code, file, size, and whether it is active.
    pub fn languages(&self) -> Vec<LanguageInfo> {
        let active = self.languages.active;
        self.languages.list.iter().enumerate().map(|(i, l)| LanguageInfo { code: l.code.clone(), file: l.file.clone(), keys: l.table.len(), active: active == Some(i) }).collect()
    }

    /// The table of a language the UI knows.
    pub fn language_table(&self, code: &str) -> Option<&HashMap<String, String>> {
        self.languages.find(code).map(|i| &self.languages.list[i].table)
    }

    /// The asset file a language came from (`None`: from code, or unknown).
    pub fn language_file_of(&self, code: &str) -> Option<&str> {
        self.languages.find(code).and_then(|i| self.languages.list[i].file.as_deref())
    }

    /// The asset file of the active language, when it came from one.
    pub fn language_file(&self) -> Option<&str> {
        self.languages.active.and_then(|i| self.languages.list[i].file.as_deref())
    }

    /// The text of `key` in the active language (the app's table, else a
    /// layer's, see [`Ui::add_language_layer`]). None when no language is
    /// set or no table has the key.
    pub fn translate(&self, key: &str) -> Option<&str> {
        self.languages.active_table()?.table.get(key).map(String::as_str)
    }

    /// How the active language writes numbers and dates (its `locale.*`
    /// keys; English without a language). See [`crate::locale`].
    pub fn locale(&self) -> crate::locale::Locale<'_> {
        self.languages.active_table().map(|l| crate::locale::Locale::from_table(l.table)).unwrap_or_default()
    }

    /// The text a node shows: its `text-key` translated (else its `text`),
    /// with the `text-args` placeholders filled in.
    pub fn shown_text(&self, node: NodeId) -> String {
        crate::frame::resolve_text(&self.ctx, node, self.languages.active_table()).into_owned()
    }

    /// A table read from a file: kept with its file (hot reload, tools
    /// write back). `activate`: it becomes the active language.
    pub(crate) fn put_language_file(&mut self, code: &str, text: &str, path: &str, activate: bool) {
        let i = self.languages.put(code, parse_language(text), Some(path.to_string()));
        if activate {
            self.languages.active = Some(i);
            self.languages.chosen = true;
        } else if !self.languages.chosen {
            // a new table may match the system's languages better
            self.follow_system_language();
        }
        if activate || self.languages.active == Some(i) {
            self.refresh_shown_language();
            self.frame.invalidate();
        }
    }

    /// True when language `code` came from the asset file `path`.
    pub(crate) fn language_is_from(&self, code: &str, path: &str) -> bool {
        self.languages.find(code).is_some_and(|i| self.languages.list[i].file.as_deref() == Some(path))
    }

    // ---- one text at a time -----------------------------------------------------

    /// Change the text of `key` in language `code` while the app runs
    /// (`None` takes the key out). When `code` is the active language,
    /// every node that uses the key shows the new text: only those nodes
    /// are laid out again. The file the language came from is not
    /// changed (the layout editor of rf-editor writes it).
    pub fn set_translation(&mut self, code: &str, key: &str, text: Option<&str>) -> Result<(), String> {
        let i = self.languages.find(code).ok_or_else(|| format!("no language '{code}' is loaded (known: {})", self.language_codes().join(", ")))?;
        let table = &mut self.languages.list[i].table;
        let changed = match text {
            Some(t) if table.get(key).map(String::as_str) == Some(t) => false,
            Some(t) => {
                table.insert(key.to_string(), t.to_string());
                true
            }
            None => table.remove(key).is_some(),
        };
        if !changed || self.languages.active != Some(i) {
            return Ok(());
        }
        self.refresh_shown_language();
        if key.starts_with("locale.") {
            // how numbers and dates are written: any text may show them
            self.frame.invalidate();
            return Ok(());
        }
        for (node, _) in self.key_usage(key) {
            self.ctx.mark_layout_dirty(node);
        }
        Ok(())
    }

    /// The language key properties set on `node`: (`text-key`, the key)...
    /// A key property is a property `<name>-key` beside a property
    /// `<name>` of the node's type (`text-key` beside `text`).
    pub fn language_keys(&self, node: NodeId) -> Vec<(String, String)> {
        let ctx = &self.ctx;
        let (Some(n), Some(info)) = (ctx.node(node), ctx.type_info(node)) else { return Vec::new() };
        let mut out = Vec::new();
        for (atom, value) in &n.props {
            let Value::String(key) = value else { continue };
            let Some(name) = ctx.atom_name(*atom) else { continue };
            let Some(stem) = name.strip_suffix("-key") else { continue };
            if key.is_empty() || ctx.lookup_atom(stem).is_none_or(|a| info.property(a).is_none()) {
                continue;
            }
            out.push((name.to_string(), key.to_string()));
        }
        out
    }

    /// The language key of property `name` of `node` (its sister
    /// property `<name>-key`), whether the active language has it or not.
    /// Returns the key property's name and the key.
    pub fn language_key_of(&self, node: NodeId, name: &str) -> Option<(String, String)> {
        let key_prop = format!("{name}-key");
        self.language_keys(node).into_iter().find(|(p, _)| *p == key_prop)
    }

    /// The nodes that use language key `key`, in tree order, with the
    /// key property (`text-key`, `label-key`...).
    pub fn key_usage(&self, key: &str) -> Vec<(NodeId, String)> {
        let mut out = Vec::new();
        for n in self.ctx.tree().iter() {
            // (most nodes set no string property that ends in -key: the cheap test first)
            if !n.props.iter().any(|(_, v)| matches!(v, Value::String(s) if &**s == key)) {
                continue;
            }
            out.extend(self.language_keys(n.id).into_iter().filter(|(_, k)| k == key).map(|(p, _)| (n.id, p)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_named_once() {
        assert_eq!(placeholders("{name} selected · {verts} vertices, {name}"), ["name", "verts"]);
        assert_eq!(placeholders("{n:number:2} of {total}"), ["n", "total"]);
        assert!(placeholders("no { place").is_empty());
    }

    #[test]
    fn a_translation_changes_every_node_with_the_key() {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box><text id="a" text-key="menu.file">File</text><box><text id="b" text-key="menu.file">File</text></box><text id="c" text-key="menu.edit">Edit</text><input id="d" placeholder-key="menu.file"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.set_language_text("de", "menu.file = Datei\nmenu.edit = Bearbeiten");
        ui.update(400.0, 200.0);
        let (a, b, c, d) = (ui.find("a").unwrap(), ui.find("b").unwrap(), ui.find("c").unwrap(), ui.find("d").unwrap());
        let width = |ui: &Ui, n| ui.layout(n).unwrap().text.as_ref().unwrap().width;
        let before = width(&ui, a);
        let used: Vec<NodeId> = ui.key_usage("menu.file").into_iter().map(|(n, _)| n).collect();
        assert_eq!(used, [a, b, d]);
        ui.set_translation("de", "menu.file", Some("Datei und mehr")).unwrap();
        ui.update(400.0, 200.0);
        assert_eq!((ui.shown_text(a).as_str(), ui.shown_text(b).as_str(), ui.shown_text(c).as_str()), ("Datei und mehr", "Datei und mehr", "Bearbeiten"));
        assert!(width(&ui, a) > before, "the longer text is laid out again");
        assert!(ui.dump_tree().contains("shown=\"Datei und mehr\""));
        // a language that is not active changes its table only
        ui.set_language_text("en", "menu.file = File");
        ui.set_translation("de", "menu.edit", Some("Ändern")).unwrap();
        assert_eq!(ui.language_table("de").unwrap()["menu.edit"], "Ändern");
        assert_eq!(ui.shown_text(c), "Edit");
        ui.use_language("de").unwrap();
        assert_eq!(ui.shown_text(c), "Ändern");
        assert!(ui.set_translation("fr", "x", Some("y")).is_err());
        assert_eq!(ui.language_codes(), ["de", "en"]);
        assert!(ui.languages().iter().all(|l| l.file.is_none()));
    }

    const LIB: LanguageLayer = LanguageLayer { name: "lib", tables: &[("en", "lib.ok = OK\nlib.close = Close"), ("de", "lib.ok = OK\nlib.close = Schließen"), ("de-CH", "lib.close = Schliessen")] };

    #[test]
    fn a_layer_sits_under_the_apps_table() {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box><text id="ok" text-key="lib.ok">OK</text><text id="x" text-key="lib.close">Close</text><text id="d"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.add_language_layer(&LIB);
        let (x, d) = (ui.find("x").unwrap(), ui.find("d").unwrap());
        ui.set(d, "text", "{d:date:LLLL}, {d:date:EEE}").unwrap();
        ui.set(d, "text-args", "d=2026-03-02").unwrap();
        // no table of the app: the markup's English
        assert_eq!((ui.shown_text(x).as_str(), ui.shown_text(d).as_str()), ("Close", "March, Mon"));
        // the app's table of de-AT: the layer's de under it
        ui.set_language_text("de-AT", "app.title = Programm");
        assert_eq!(ui.shown_text(x), "Schließen");
        assert_eq!(ui.translate("lib.ok"), Some("OK"));
        // the app's key wins
        ui.set_language_text("de-CH", "lib.ok = Gut");
        assert_eq!((ui.translate("lib.ok"), ui.shown_text(x).as_str()), (Some("Gut"), "Schliessen"));
        // a language the layer does not have: its English
        ui.set_language_text("eo", "");
        assert_eq!(ui.shown_text(x), "Close");
        // the app's table stays its own
        assert_eq!(ui.language_table("de-CH").unwrap().len(), 1);
        assert_eq!(language_fallbacks("de-AT-u-nu-latn"), ["de-AT", "de", "en"]);
        assert_eq!(language_fallbacks("en"), ["en"]);
    }

    /// The names of months and days, AM and PM come from CLDR; the app's keys win.
    #[cfg(feature = "intl-locales")]
    #[test]
    fn names_come_from_cldr() {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box><text id="d"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        let d = ui.find("d").unwrap();
        ui.set(d, "text", "{d:date:LLLL} / {d:date:d MMMM} / {d:date:EEEE} {d:date:a}").unwrap();
        ui.set(d, "text-args", "d=2026-11-26T15:00").unwrap();
        ui.set_language_text("ru", "");
        assert_eq!(ui.shown_text(d), "ноябрь / 26 ноября / четверг PM");
        ui.set_language_text("ar", "");
        assert_eq!(ui.shown_text(d), "نوفمبر / 26 نوفمبر / الخميس م");
        ui.set_language_text("de", "locale.pm = nachm.\nlocale.months = A, B, C, D, E, F, G, H, I, J, Kmonat, L");
        assert_eq!(ui.shown_text(d), "Kmonat / 26 Kmonat / Donnerstag nachm.");
        ui.clear_language();
        assert_eq!(ui.shown_text(d), "November / 26 November / Thursday PM");
    }

    #[test]
    fn language_keys_need_a_sister_property() {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box id="r" label-key="k.label" on-key="go"><text id="t" text-key="k.text"/></box>"#).unwrap();
        let t = ui.find("t").unwrap();
        assert_eq!(ui.language_keys(root), [("label-key".to_string(), "k.label".to_string())]);
        assert_eq!(ui.language_key_of(t, "text"), Some(("text-key".into(), "k.text".into())));
        assert_eq!(ui.language_key_of(t, "label"), None);
    }
}
