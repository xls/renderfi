# Themes and languages

Both are data that you swap at run time. A theme is a stylesheet of variables. A language is a table of texts. Neither needs a rebuild of the tree.

## Themes

A theme only **sets variables**. The layout and the look use them with `var()`.

```css
/* themes/dark.css */
:root {
  --bg: #1d1f23;
  --panel: #26282d;
  --fg: #d8dbe0;
  --muted: #9aa0aa;
  --accent: #4a8cff;
  --accent-fg: #ffffff;
}
```

```css
/* app.css: the look, written once */
.app { background-color: var(--bg); color: var(--fg) }
.card { background-color: var(--panel) }
.muted { color: var(--muted) }
.btn.primary { background-color: var(--accent); color: var(--accent-fg) }
.link { color: var(--link, var(--accent)) }
```

Load the theme in its own named sheet, and switch it with the same name:

```text
ui.set_stylesheet("theme", dark_css)   first time
ui.set_stylesheet("theme", light_css)  a switch: the sheet keeps its place in the cascade
```

- The widgets' default look (`rf_widgets::STYLE`) reads these names, with fallbacks: `--accent`, `--accent-fg`, `--field`, `--line`, `--fg`, `--muted`, `--button`, `--button-hover`, `--header`, `--panel`, `--popup`, `--tooltip`, `--tooltip-fg`, `--slider-track`, `--slider-thumb`. Define them in your theme and the widgets follow.
- A theme switch is a restyle, not a relayout, as long as the variables only hold colors. It is fast.
- Variables are inherited. You can set `--accent` on one panel to recolor only that panel.
- `var()` does not work in `style="..."`, attributes or `ui.set`. Put such values in a stylesheet and give the node a class.
- A theme can also be a **class** on the root (`.light { --bg: ... }`) if you prefer `ui.set_class(root, "light", true)`.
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

Code that draws with theme colors (a canvas drawing, a chart, a terminal palette) can ask for a variable: `ui.css_var(node, "--accent")` is the text of the custom property in effect at `node` (`Some("#4a8cff")`), as written in the stylesheet, after the last update. `ui.context().convert(...)` turns the text into a typed value.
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
    ui.set_stylesheet("theme", ":root { --accent: #4a8cff }").unwrap();
    ui.set_stylesheet("app", ".selected { color: var(--accent) }").unwrap();
    ui.set_stylesheet("theme", ":root { --accent: #ffa040 }").unwrap(); // a theme switch
    assert_eq!(ui.stylesheet_names().collect::<Vec<_>>(), ["theme", "app"]);
    assert!(ui.set_stylesheet("app", ".a { color: ").is_err()); // nothing changes on errors
    ui.remove_stylesheet("app");
    ui.update(200.0, 100.0);
    // a variable in effect at a node, as text: for code that draws with theme colors
    assert_eq!(ui.css_var(root, "--accent"), Some("#ffa040"));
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

**Plural forms** are not built in. Use two keys (`books.one`, `books.many`) and pick the key in the app, or write the number into the text.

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
/// `lang/<code>.lang` and `icons/<name>.svg` (each becomes `<svg src="name"/>`).
pub fn load_app(ui: &mut Ui, dir: &Path, name: &str, theme: &str, lang: &str) -> Result<NodeId, String> {
    let read = |rel: String| std::fs::read_to_string(dir.join(&rel)).map_err(|e| format!("{rel}: {e}"));
    for icon in std::fs::read_dir(dir.join("icons")).into_iter().flatten().flatten() {
        let path = icon.path();
        let icon_name = path.file_stem().unwrap().to_string_lossy().to_string();
        let svg = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        ui.add_svg(&icon_name, &svg).map_err(|e| format!("{}: {e:?}", path.display()))?;
    }
    // sheets apply in the order they were added: widgets, then the app, then the theme variables
    // (variables work from any sheet, but a theme is easy to swap when it has its own slot)
    ui.set_stylesheet("widgets", rf_widgets::STYLE).map_err(|e| format!("{e:?}"))?;
    ui.set_stylesheet("app", &read(format!("{name}.css"))?).map_err(|e| format!("{name}.css: {e:?}"))?;
    ui.set_stylesheet("theme", &read(format!("themes/{theme}.css"))?).map_err(|e| format!("{theme}.css: {e:?}"))?;
    ui.set_language_text(lang, &read(format!("lang/{lang}.lang"))?);
    let root = ui.load_markup(&read(format!("{name}.rfml"))?).map_err(|problems| problems.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n"))?;
    ui.set_root(root).map_err(|e| e.to_string())?;
    Ok(root)
}
```

Fonts: the bundled fonts are Noto Sans, Noto Sans Bold and Noto Sans Mono (the `default-fonts` feature). Text in scripts that need shaping (Arabic, Indic) and right-to-left text are not supported yet.
