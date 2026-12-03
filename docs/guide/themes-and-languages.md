# Themes and languages

Both are data that you swap at run time. A theme is a stylesheet of variables. A language is a table of texts. Neither needs a rebuild of the tree.

## Themes

A theme only **sets variables**. The layout and the look use them with `var()`.

```css
/* themes/dark.css */
:root {
  --rf-bg: #1d1f23;
  --rf-panel: #26282d;
  --rf-fg: #d8dbe0;
  --rf-muted: #9aa0aa;
  --rf-accent: #4a8cff;
  --rf-accent-fg: #ffffff;
}
```

```css
/* app.css: the look, written once */
.app { background-color: var(--rf-bg); color: var(--rf-fg) }
.card { background-color: var(--rf-panel) }
.muted { color: var(--rf-muted) }
.btn.primary { background-color: var(--rf-accent); color: var(--rf-accent-fg) }
.link { color: var(--link, var(--rf-accent)) }
```

Load the theme in its own named sheet, and switch it with the same name:

```text
ui.set_stylesheet("theme", dark_css)   first time
ui.set_stylesheet("theme", light_css)  a switch: the sheet keeps its place in the cascade
```

- The widgets' default look (`rf_widgets::STYLE`) reads these names, with fallbacks: `--rf-accent`, `--rf-accent-fg`, `--rf-field`, `--rf-line`, `--rf-fg`, `--rf-muted`, `--rf-button`, `--rf-button-hover`, `--rf-header`, `--rf-panel`, `--rf-popup`, `--rf-tooltip`, `--rf-tooltip-fg`, `--rf-slider-track`, `--rf-slider-thumb`. Define them in your theme and the widgets follow. All of renderfi's variables start with `--rf-`, so a page's own `--accent` or `--bg` does not change a widget: see [the names of the theme variables](skinning.md#the-names-of-the-theme-variables), which also lists the old names.
- A theme switch is a restyle, not a relayout, as long as the variables only hold colors. It is fast.
- A theme sets colors. A **skin** changes the whole look of the widgets (shapes, icons, sizes, fonts) and has a dark and a light side: see [skinning](skinning.md).
- Variables are inherited. You can set `--rf-accent` on one panel to recolor only that panel.
- `var()` does not work in `style="..."`, attributes or `ui.set`. Put such values in a stylesheet and give the node a class.
- A theme can also be a **class** on the root (`.light { --rf-bg: ... }`) if you prefer `ui.set_class(root, "light", true)`.
- Transitions on `background-color` and `color` also animate a theme switch. The widgets' default look avoids that on purpose, so a switch shows at once.
- If a theme stylesheet has an error, `set_stylesheet` returns the problems and the old theme stays.

A theme and a language together:

```rust
// from: crates/renderfi/examples/guide_data.rs#theme-language
const SETTINGS_BAR: &str = r##"
<box class="app">
  <box class="row">
    <text class="title" text-key="title">Library</text>
    <box class="grow"/>
    <button id="theme-btn" class="btn" on-click="theme.toggle"><text text-key="theme">Switch theme</text></button>
    <button id="lang-btn" class="btn" on-click="lang.toggle"><text text-key="lang">Deutsch</text></button>
  </box>
  <box class="card">
    <text text-key="books" text-args={library.args}>0 books</text>
    <input class="field" placeholder="Search..." placeholder-key="search"/>
  </box>
</box>"##;

const EN: &str = "# English\ntitle = Library\ntheme = Switch theme\nlang = Deutsch\nbooks = {count} books on {shelves} shelves\nsearch = Search...\n";
const DE: &str = "# Deutsch\ntitle = Bibliothek\ntheme = Design wechseln\nlang = English\nbooks = {count} Buecher auf {shelves} Regalen\nsearch = Suchen...\n";

pub struct Look {
    pub dark: bool,
    pub german: bool,
}

/// Replace the "theme" sheet. It keeps its place in the cascade, so the
/// widgets and the app sheets stay as they are. Only variables change.
pub fn apply_theme(ui: &mut Ui, dark: bool) {
    ui.set_stylesheet("theme", if dark { THEME_DARK } else { THEME_LIGHT }).unwrap();
}

pub fn apply_language(ui: &mut Ui, german: bool) {
    ui.set_language_text(if german { "de" } else { "en" }, if german { DE } else { EN });
}

pub fn look_action(ui: &mut Ui, look: &mut Look, a: &Action) {
    match &*a.name {
        "theme.toggle" => {
            look.dark = !look.dark;
            apply_theme(ui, look.dark);
        }
        "lang.toggle" => {
            look.german = !look.german;
            apply_language(ui, look.german);
        }
        _ => {}
    }
}
```

### Reading a variable in code

Code that draws with theme colors (a canvas drawing, a chart, a terminal palette) can ask for a variable: `ui.css_var(node, "--rf-accent")` is the text of the custom property in effect at `node` (`Some("#4a8cff")`), as written in the stylesheet, after the last update. `ui.context().convert(...)` turns the text into a typed value.
Draw again when the theme changes: a new theme changes the answer.

```rust
// from: crates/renderfi/examples/guide_api.rs#api-style
/// Classes, stylesheets, themes, icons and languages.
pub fn classes_and_stylesheets() {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box><text id="t" class="item">Hello</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let t = ui.find("t").unwrap();

    ui.add_class(t, "selected").unwrap();
    assert!(ui.has_class(t, "selected") && ui.has_class(t, "item"));
    assert!(ui.toggle_class(t, "selected").is_ok_and(|on| !on)); // returns the new state
    ui.set_class(t, "selected", true).unwrap(); // add or remove by a flag
    assert_eq!(ui.find_by_class("selected"), [t]); // tree order

    // named stylesheets, in cascade order. The same name again replaces the sheet and keeps its place.
    ui.set_stylesheet("theme", ":root { --rf-accent: #4a8cff }").unwrap();
    ui.set_stylesheet("app", ".selected { color: var(--rf-accent) }").unwrap();
    ui.set_stylesheet("theme", ":root { --rf-accent: #ffa040 }").unwrap(); // a theme switch
    assert_eq!(ui.stylesheet_names().collect::<Vec<_>>(), ["theme", "app"]);
    assert!(ui.set_stylesheet("app", ".a { color: ").is_err()); // nothing changes on errors
    ui.remove_stylesheet("app");
    ui.update(200.0, 100.0);
    // a variable in effect at a node, as text: for code that draws with theme colors
    assert_eq!(ui.css_var(root, "--rf-accent"), Some("#ffa040"));
    assert_eq!(ui.css_var(root, "--missing"), None);

    // icons for <svg src="name"/>, and a language for text-key
    ui.add_svg("dot", r#"<svg viewBox="0 0 8 8"><circle cx="4" cy="4" r="3" fill="currentColor"/></svg>"#).unwrap();
    ui.set_language_text("de", "# comments start with #\ngreeting = Hallo\n");
    assert_eq!(ui.language(), Some("de"));
    ui.clear_language();
    ui.update(200.0, 100.0);
    assert!(ui.take_warnings().is_empty());
}
```

## Languages

A language is a table of `key = value` lines.

```text
# lang/de.lang
title = Bibliothek
theme = Design wechseln
books = {count} Buecher auf {shelves} Regalen
search = Suchen...
note = Zeile eins\nZeile zwei
```

- A line starts a comment with `#`. Empty lines are ignored. The first `=` splits the line. `\n` in a value is a new line.
- `ui.set_language_text(code, text)` uses a table from text. `ui.set_language(code, HashMap)` takes a map. `ui.clear_language()` goes back to the plain text of every node. `ui.language()` is the active code.
- The markup keeps the default text (usually English). The table replaces it when it has the key. A missing key shows the plain text, so an incomplete translation still works.
- Switching the language restyles and relays out the tree (texts have other widths).

Keys are set with `-key` attributes:

| attribute | on | translates |
|---|---|---|
| `text-key` | `text`, `option`, `checkbox`, `toggle`, `number-field`, `menu-item` | the text |
| `text-args` | the same | placeholder values, see below |
| `placeholder-key` | `input` | the placeholder |
| `title-key` | `menu`, `dock-panel` | the title |
| `tooltip-key` | widgets and `button` | the tooltip |
| `label-key` | any node | the accessible name |

```html
<box style="flex-direction: column; gap: 6; padding: 8">
  <text text-key="title" style="font-weight: bold">Library</text>
  <text text-key="books" text-args={library.args}>0 books</text>
  <text text-key="shelves" text-args="count=18">18 shelves</text>
  <input placeholder="Search..." placeholder-key="search" style="height: 24"/>
  <button tooltip="Switch theme" tooltip-key="tip.theme" label-key="theme"><text text-key="theme">Theme</text></button>
</box>
```

**Placeholders.** `{name}` in a translation is replaced from `text-args`, written as `name=value; other=value`. Bind it to data to update it: `text-args={library.args}` and `ui.set_data("library.args", "count=1204; shelves=18")`.
Word order can differ per language: `{count} books on {shelves} shelves` and `{shelves} Regale mit {count} Buechern` use the same arguments.

**Numbers and dates.** A placeholder can say how to write its value: `{total:currency}`, `{n:number:2}`, `{part:percent}`, `{when:date}`, `{when:time}`. The `locale.*` lines of the table say how the language writes them (`locale.decimal = ,`, `locale.date = dd.MM.yyyy`, month and day names), so `total=1234.5` shows `$1,234.50` in English and `1.234,50 €` in German. See [App kit](app-kit.md#numbers-and-dates). `ui.locale()` gives the same formats to code, `ui.translate(key)` one text of the table, and `ui.shown_text(node)` what a text node shows.

**Plural forms.** Give a key one line per form (`books.one = {count} book`, `books.other = {count} books`) and the number as the argument `count`: the plural rules of the language pick the line. See [Plural forms in language tables](locale-formatting.md#plural-forms-in-language-tables). For numbers, money and dates that follow the locale everywhere (also outside language tables), use the format functions of expressions: [Locale formatting](locale-formatting.md).

**Which language shows.** Without a choice of the app, the UI shows the table that best matches the system's languages (`de-AT` shows `de`), and follows the system when the user changes it. `set_language`, `use_language` and `load_language_file` choose; `ui.set_locale` chooses or goes back to the system: [The locale of the UI](locale-formatting.md#the-locale-of-the-ui).

### The widgets' words

The widgets have words of their own: OK, Cancel, Close, Today, the edit menu, the find bar of the code editor, the names of the calendar. You do not translate them. `rf_widgets::install` puts the widgets' tables under the app's tables, and they follow the app's language:

- **Adding a language is adding one file.** Add `lang/fr.lang` to the app with your own texts. When the UI shows French (the system's language, or `use_language`, `set_language`, `load_language_file`), the widgets show French too. You write no code for it, and the C API and the bindings need no call either.
- **Your key wins.** A key in your table (`rf.today = Ce jour`) wins over the widgets' key, one key at a time.
- **Regions fall back** the way rf-intl's locales do: `de-AT` -> `de` -> `en`, `es-AR` -> `es-419` -> `es`, `zh-TW` -> `zh-Hant`. The tag is the format locale when it is of the same language, so a table `de` on a Swiss system shows the widgets' `de-CH` words.
- **Month and day names, AM and PM** (`locale.months`, `locale.days-short`, `locale.am`...) come from CLDR (rf-intl) for the language, not from a table. Your table can still set them.
- **An app with no table** shows the markup's text: English.
- The widgets have tables for the 34 locales of rf-intl (24 languages, with regions where the words differ), in `crates/rf-widgets/lang/<tag>.lang`. `rf_widgets::language_text("fr")` gives one as text, to read or to start your own. The Cargo feature `languages` of rf-widgets (on by default) has them; without it the widgets speak English.
- A library of your own does the same with `ui.add_language_layer(&LanguageLayer { name, tables })`.

```rust
// from: crates/renderfi/examples/guide_data.rs#widget-words
/// The widgets speak the app's language: `rf_widgets::install` puts their
/// words (OK, Cancel, Today, the edit menu...) under the app's tables. A
/// new language is one file of the app; a key of the app's own wins.
pub fn widget_words(ui: &mut Ui) {
    rf_widgets::install(ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    // lang/fr.lang of the app: its own texts, and one widget word it wants otherwise
    ui.set_language_text("fr", "title = Bibliothèque\nrf.today = Ce jour");
    assert_eq!(ui.translate("rf.cancel"), Some("Annuler")); // from the widgets' table
    assert_eq!(ui.translate("rf.today"), Some("Ce jour")); // the app's key wins
    assert_eq!(ui.locale().month_name(3, false), "mars"); // month names from CLDR
    // the widgets' table, to read it or to start a table of your own
    assert!(rf_widgets::language_text("fr").unwrap().contains("rf.ok = OK"));
}
```

**Files.** A good layout is the one of `examples/modeler/`:

```text
app.rfml          the markup, with English text and text-key attributes
app.css           layout and look, with var()
themes/dark.css   variables
themes/light.css  variables
lang/en.lang      the English table (the same texts as in the markup)
lang/de.lang
icons/*.svg       each file becomes <svg src="name"/>
```

```rust
// from: crates/renderfi/examples/guide_data.rs#app-files
/// An app kept as files, like examples/modeler: `app.rfml` (markup), `app.css`, `themes/<name>.css`,
/// `lang/<code>.lang` and `icons/<name>.svg` (each becomes `<svg src="name"/>`). `files` is a
/// folder (`DirAssets`) or the bundle in the binary (`BundleAssets`, see assets.md).
pub fn load_app(ui: &mut Ui, files: impl AssetSource, name: &str, theme: &str, lang: &str) -> Result<NodeId, String> {
    ui.set_assets(files);
    for path in ui.asset_list("icons") {
        let icon_name = path.trim_start_matches("icons/").trim_end_matches(".svg").to_string();
        let svg = String::from_utf8(ui.read_asset(&path).unwrap_or_default()).map_err(|e| format!("{path}: {e}"))?;
        ui.add_svg(&icon_name, &svg).map_err(|e| format!("{path}: {e:?}"))?;
    }
    // sheets apply in the order they were added: widgets, then the app, then the theme variables
    // (variables work from any sheet, but a theme is easy to swap when it has its own slot)
    ui.set_stylesheet("widgets", rf_widgets::STYLE).map_err(|e| format!("{e:?}"))?;
    ui.set_stylesheet_file("app", &format!("{name}.css"))?;
    ui.set_stylesheet_file("theme", &format!("themes/{theme}.css"))?;
    ui.load_language_file(lang, &format!("lang/{lang}.lang"))?;
    let root = ui.load_markup_file(&format!("{name}.rfml")).map_err(|problems| problems.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n"))?;
    ui.set_root(root).map_err(|e| e.to_string())?;
    Ok(root)
}
```

### Language files, and more than one language

A language that comes from a file keeps its file. Use files when you want to change the texts while the app runs:

| Call | What it does |
|---|---|
| `ui.load_language_file("de", "lang/de.lang")` | Reads the file and shows the language. |
| `ui.add_language_file("ar", "lang/ar.lang")` | Reads the file, but the language on show stays. |
| `ui.use_language("ar")` | Shows a language that is loaded already. |
| `ui.languages()` | Every loaded language: code, file, number of keys, and which one is on show. |
| `ui.language_table("de")`, `ui.language_file_of("de")` | The table and the file of one language. |

- **Hot reload.** When a language file changes on disk (`RF_ASSETS_DIR`, or `DirAssets`), the table loads again. This is true for every loaded language, also the ones not on show.
- **Languages from code** (`set_language`, `set_language_text`, a table from `include_str!`) have no file. They work the same way, but tools cannot write their changes back. The layout editor offers an export for them (see below).
- The modeler loads every file of `lang/` this way: English is on show, German and Arabic are loaded beside it. **L** switches the language, and so does the Lang tab of the inspector.

### Change a text while the app runs

`ui.set_translation("de", "menu.file", Some("Ablage"))` changes one text of a table. If that language is on show, every node that uses the key shows the new text at once. Only those nodes are laid out again (about 30 µs in the modeler). A `locale.*` key relays out everything, because numbers and dates can be anywhere. `None` takes the key out. The file is not changed.

To find where a key is used, call `ui.key_usage("menu.file")`. It gives every node and the key attribute it uses (`text-key`, `label-key`...). `ui.language_keys(node)` gives the keys of one node.

**From the inspector.** You can edit translations in the running app:

- **Props.** Select a text that has a language key. The field shows the text of the language on show, and the line under it says `editing translation 'menu.file' (en)`. Type and press Enter: the text of the key changes in that language, and every node with the key follows. A text with `{placeholders}` shows them marked. If your text drops a placeholder that the markup passes (`text-args`), you get a warning. **Edit only this node** removes the key from that one node and gives it the text as its own.
- **Lang tab.** It shows the key of the selected node in every loaded language side by side (en, de, ar). You can edit each one. A language that does not have the key is marked. Below it is a list of all keys, with a search, a switch for only the keys of the selected subtree, and a mark on keys that some language does not have. The button at the top switches the app's language.

In the [layout editor](editing-layouts.md#translations), these changes are also written to the language files. The diff shows them, and you can save, undo and redo them.

Fonts: the bundled fonts are Noto Sans, Noto Sans Bold and Noto Sans Mono (the `default-fonts` feature). They have no Arabic or Hebrew letters (see below). Scripts that need more shaping (Indic) are not supported yet.

## Right-to-left languages

Arabic and Hebrew UIs run from right to left. Two things are needed.

**1. A font with the letters.** Add font files to the fallback chain, or call `ui.enable_system_fonts()`.

```rust
// from: crates/renderfi/examples/guide_rtl.rs#fonts
/// The built-in fonts have no Arabic or Hebrew letters. Add fonts that have
/// them and put them in the fallback chain: then every text can use them.
/// (Or call `ui.enable_system_fonts()` to use the fonts of the machine.)
pub fn add_fonts(ui: &mut Ui, files: &[&std::path::Path]) -> std::io::Result<()> {
    let fonts = ui.fonts_mut();
    let mut chain = fonts.fallbacks().to_vec();
    for path in files {
        let font = Font::from_bytes(std::fs::read(path)?).map_err(|e| std::io::Error::other(format!("{}: {e:?}", path.display())))?;
        chain.push(fonts.add(font));
    }
    fonts.set_fallbacks(chain);
    Ok(())
}
```

An Arabic font must have the joining forms as plain OpenType features (`init`, `medi`, `fina` as single substitutions, with lam-alef as a ligature in `rlig`) and mark anchors (`mark`, `mkmk`). Noto Sans Arabic UI is made this way. Fonts that build each letter from a body and separate dots (the newer Noto Sans Arabic, Noto Naskh Arabic, Noto Kufi Arabic) and Nastaliq fonts are not supported yet: their letters come out unjoined. System fonts can be of either kind, so ship a font that works. Hebrew fonts have no such limit.

**2. `dir="rtl"` on the root.** Rows, grids, text and the widgets mirror. Nothing else in the markup changes. Picture: `rtl-settings`.

```rust
// from: crates/renderfi/examples/guide_rtl.rs#form
/// `dir="rtl"` on the root is all a right-to-left UI needs: rows run from
/// right to left, text starts at the right, and the widgets mirror.
const FORM: &str = r##"
<box id="app" class="app" dir="rtl">
  <text class="title">الإعدادات</text>
  <box class="card">
    <box id="name-row" class="row"><text id="name-label" class="label">الاسم</text>
      <input id="name" class="field grow" placeholder="اسمك"/></box>
    <box class="row"><text class="label">الصوت</text>
      <slider id="volume" class="grow" max="100" step="1" value="25" on-change="volume"/></box>
    <checkbox id="notify" checked>إظهار الإشعارات</checkbox>
    <toggle id="autosave">حفظ تلقائي</toggle>
  </box>
  <box class="row">
    <box class="grow"/>
    <button id="cancel" class="btn"><text>إلغاء</text></button>
    <button id="save" class="btn primary"><text>حفظ</text></button>
  </box>
</box>"##;

fn settings_form() {
    let mut h = Harness::new(rtl_ui(), FORM, (420.0, 260.0));
    let rect = |h: &Harness, id: &str| h.ui.layout(h.ui.find(id).unwrap()).unwrap().rect;
    // the label is right of its field, and the first button is the right one
    assert!(rect(&h, "name-label").x > rect(&h, "name").x);
    assert!(rect(&h, "cancel").x > rect(&h, "save").x);
    // a slider grows from the right: a press near its left end is a high value
    let track = rect(&h, "volume");
    h.click_at((track.x + 10.0, track.y + track.height / 2.0), renderfi::PointerButton::Primary);
    let volume = h.ui.find("volume").unwrap();
    assert!(slider::value(&h.ui, volume) > 90.0);
    // and the Left key makes it bigger still
    h.press_on("volume", Key::Left);
    assert_eq!(slider::value(&h.ui, volume), 100.0);
    h.png("rtl-settings");
    // one attribute turns it back
    let app = h.ui.find("app").unwrap();
    h.ui.set(app, "dir", "ltr").unwrap();
    h.frame();
    assert!(rect(&h, "name-label").x < rect(&h, "name").x);
}
```

What mirrors, and what does not:

| part | with `dir="rtl"` |
|---|---|
| flex rows, grid columns, text alignment | start at the right ([CSS: right to left](css.md#right-to-left)) |
| checkbox, toggle, radio, menu items, tree rows | the box, the arrow and the indent are at the right of the text |
| slider, progress | grow from the right. Left and Right keys follow the screen: Left makes a slider bigger |
| popups (select, menu, combo box) | line up with the right edge of their anchor; side popups open to the left |
| scroll bars | at the left edge |
| `left`, `right`, `margin: t r b l`, `padding: t r b l`, `transform` | stay as written: use the `-inline-start` and `-inline-end` properties |
| canvases, charts, the timeline's time axis, 3D views | stay as drawn |

The widget rules for this are `[dir=rtl] ...` rules in `rf_widgets::STYLE`. They need the `dir` attribute on the root (or on a node above the widget): `direction: rtl` from CSS mirrors the layout, but not those rules. A widget reads the direction when it is built or changed, so set `dir` before the first frame, or change a value after you switch it.

**Mixed text** needs nothing: each line is put in visual order when it is laid out. Offsets count characters in the order they are typed, so `ui.selection()`, the caret and the accessibility text interface do not change. Picture: `rtl-mixed-text`.

```rust
// from: crates/renderfi/examples/guide_rtl.rs#mixed
/// Text keeps the order it is typed in. Each line is put in visual order
/// when it is laid out, so offsets (the caret, a selection) count
/// characters in typing order.
const MIXED: &str = r##"
<box class="app" style="font-size: 16">
  <text>The word שלום means hello, and سلام too.</text>
  <text style="direction: rtl">هذا نص عربي مع كلمة English في وسطه.</text>
  <text style="unicode-bidi: plaintext">שלום: this line starts with Hebrew, so it starts at the right.</text>
  <input id="field" class="field" text="abc אבג def"/>
</box>"##;

fn mixed_text() {
    let mut h = Harness::new(rtl_ui(), MIXED, (460.0, 190.0));
    let field = h.ui.find("field").unwrap();
    h.click("field");
    // Home is the start of the text; Right moves on in typing order
    let none = Modifiers::default();
    h.press(Key::Home, none);
    for _ in 0..5 {
        h.press(Key::Right, none);
    }
    // "abc ", then one Hebrew letter (two bytes): the caret is inside the Hebrew word
    assert_eq!(h.ui.selection(), Some((field, 6, 6)));
    // Shift+Right selects the next two letters, wherever they are drawn
    let shift = Modifiers { shift: true, ..none };
    h.press(Key::Right, shift);
    h.press(Key::Right, shift);
    assert_eq!(h.ui.selected_text().as_deref(), Some("בג"));
    h.png("rtl-mixed-text");
}
```

In a text field:

- Left and Right move the caret in typing order (Right goes on in the text, so it moves to the left inside a Hebrew word). Home and End go to the start and the end of the line on screen.
- A click puts the caret at the nearest letter edge. Where the direction changes, one place on screen stands for two places in the text; the caret is shown where text in the paragraph's direction would go on.
- A selection across a direction change is drawn in several pieces.
- A field for text in any language: `unicode-bidi: plaintext`, so each paragraph starts at the side of its first letter.
