---
name: skin-a-ui
description: Give a renderfi UI its look with theme variables, widget parts, dark and light sides and platform skins. Use when you theme an app, restyle a widget, write a skin CSS file, add dark or light mode, or make a custom widget follow the skin.
---

# Skin a UI

Everything about the look is CSS. A **theme** is a set of CSS variables. A **skin** is a stylesheet that gives every widget a whole look. Both can change while the app runs.

Read [skinning.md](../../../docs/guide/skinning.md) and [themes-and-languages.md](../../../docs/guide/themes-and-languages.md). The list of every widget's parts, states, icons and metrics is "Styling each widget" in [widgets.md](../../../docs/guide/widgets.md#styling-each-widget).

**The names.** Every variable that renderfi and its widgets read or set starts with `--rf-` (`--rf-accent`, `--rf-bg`, `--rf-code-keyword`, `--rf-scrollbar-size`). A page's own `--accent` or `--bg` never changes a widget. Before gap 562 the names had no prefix: an old name is now the same name with `rf-` after the two dashes. The full list of old names is in "The names of the theme variables" in [skinning.md](../../../docs/guide/skinning.md#the-names-of-the-theme-variables). `accent-color` (CSS) colors the filled parts of the checkbox, radio, toggle, slider and progress, as in browsers.

## Steps

1. **Start with a built-in skin**: `skin::set(&mut ui, Skin::Harbor)`, or `widgets.use_platform_skin(&mut ui)` for the skin of the running system. Call it before you add the app's own stylesheets, so the app's rules win.
2. **Use the theme variables** in the app's own CSS (`var(--rf-bg)`, `var(--rf-fg)`, `var(--rf-accent)`, `var(--rf-panel)`, `var(--rf-line)`). Then the app follows every skin and both sides.
3. **Change single things** with rules on part names in the app's stylesheet.
4. **Write a skin of your own** only when the whole look differs. Start from a file in `crates/rf-widgets/skins`. The default look is always under your skin, so a skin only says what differs.
5. **Check every widget in both sides** with the gallery, headless.

## The built-in skins

| skin | look | 
|---|---|
| `Skin::Default` | the default look |
| `Skin::Harbor` | looks like macOS (AppKit metrics, glass menus); the platform skin on macOS |
| `Skin::Slate` | looks like Windows 11 (Fluent metrics, acrylic menus); the platform skin on Windows |
| `Skin::Mono` | flat, square, monospace |
| `Skin::Tokyo` | the Tokyo Night colors: navy, soft blue and purple, a gentle glow; Tokyo Night Day on the light side |
| `Skin::LiquidGlass` | the look of macOS 26: Harbor's sheet with one more on top; menus, sheets, toasts and bars are the glass material (`material: liquid-glass`, the `--rf-glass-*` variables) |

The skins use no images of an operating system; they name its fonts, which apply with system fonts on. `Harbor` and `Slate` take the system's accent color from `--rf-system-accent`: `ui.set_system_accent(accent)` sets it, and rf-app does it for you. `RF_SKIN=harbor` picks one in the showcase and the skins app.

## Theme variables, dark and light

A skin sets its variables for the dark side on `:root, .dark` and for the light side on `.light`. `skin::set_scheme(&mut ui, Scheme::Light)` puts the class on the root. The class also works on any node, so one window can show both sides.

```css
:root, .dark { --rf-bg: #1d1f23; --rf-panel: #26282d; --rf-fg: #d8dbe0; --rf-muted: #9aa0aa; --rf-accent: #4a8cff; --rf-line: #3a3d44 }
.light { --rf-bg: #f2f3f5; --rf-panel: #ffffff; --rf-fg: #22252a; --rf-muted: #636a75; --rf-accent: #2f6fe0; --rf-line: #c9cdd4 }
.page { background-color: var(--rf-bg); color: var(--rf-fg) }
.card { background-color: var(--rf-panel); border-width: 1px; border-color: var(--rf-line); border-radius: 8px }
.card .note { color: var(--rf-muted) }
.card a { color: var(--rf-accent) }
```

To follow the system, use `@media (prefers-color-scheme: dark)` in CSS, or read `platform.appearance()` and call `set_scheme`. `RF_COLOR_SCHEME=light` forces a side for a test.

`var()` works in stylesheets and `<style>` only. In code, `ui.css_var(node, "--rf-accent")` reads a variable.

## Parts

A part is a node that a widget makes, with its own type name (`slider-thumb`) or a part name. The names are a public interface. Style a part like any node, or with `widget::part(name)` when your rule must win.

```css
slider-track { height: 4; border-radius: 2; background-color: var(--rf-line, #3a3d44) }
slider-thumb { width: 18; border-radius: 9; box-shadow: 0 1px 2px rgba(0, 0, 0, 0.3) }
slider:focus-visible slider-thumb { box-shadow: 0 0 0 3px #3a95ff80 }
checkbox:checked check-box { background-color: var(--rf-accent, #4a8cff) }
select::part(arrow) { width: 16; height: 16; border-radius: 4; background-color: var(--rf-accent, #4a8cff) }
```

| what a widget shows | how a skin changes it |
|---|---|
| a part | normal CSS on the part's name; every property works |
| an icon | the `icon` property on the icon's part: inline SVG in single quotes, a registered name, or `url(file.svg)` |
| a metric that the widget's code reads (a row height, a delay) | a CSS property of the widget or a CSS variable |
| the paint of a native widget (data grid, code editor) | CSS variables on the widget, its font and its `color` |
| a part that needs more than one box | a template: a component with the part's type name and `-skin` at the end |

Components of your own have the same hooks: `part="name"` on a node of the template, and `my-card::part(name)` from outside. See [components.md](../../../docs/guide/components.md#scoped-style).

## A skin of your own

```rust
// from: crates/renderfi/examples/guide_skins.rs#own-skin
/// A skin is CSS: variables for both sides, rules for the parts, icons and
/// metrics. This one is small; the built-in ones in crates/rf-widgets/skins
/// are complete.
const CANDY: &str = r##"
:root, .dark { --rf-bg: #2b1b2e; --rf-fg: #ffe9f5; --rf-accent: #ff5fa2; --rf-accent-fg: #2b1b2e; --rf-field: #3b2540; --rf-line: #6d4a73;
               --rf-button: #4a2f50; --rf-button-hover: #5b3a62; --rf-muted: #c9a7c4 }
.light { --rf-bg: #fff3f9; --rf-fg: #4a2040; --rf-accent: #e0347c; --rf-accent-fg: #ffffff; --rf-field: #ffffff; --rf-line: #e6bcd3;
         --rf-button: #ffd9ea; --rf-button-hover: #ffc4de; --rf-muted: #8a5a78 }
:root, .dark, .light { color: var(--rf-fg) }

/* parts: plain CSS on the part names */
button { height: 26; padding: 0 14; border-radius: 13; background-color: var(--rf-button) }
button.primary { background-color: var(--rf-accent); color: var(--rf-accent-fg) }
button:focus-visible { box-shadow: 0 0 0 3px var(--rf-accent) }
check-box { width: 18; height: 18; border-radius: 9 }

/* icons: the `icon` property replaces the picture of a part */
.check-mark { width: 12; height: 12;
  icon: '<svg viewBox="0 0 12 12"><path d="M6 10 L1.5 5.2 A2.6 2.6 0 0 1 6 2.8 A2.6 2.6 0 0 1 10.5 5.2 Z" fill="currentColor"/></svg>' }

/* metrics: sizes are CSS too */
slider { height: 22 }
slider-thumb { width: 22; border-radius: 11 }
slider-rail { right: 22 }

/* what the widgets' code needs to know is a variable */
:root { --rf-tooltip-delay: 200ms; --rf-scrollbar-size: 8 }
"##;

pub fn own_skin(h: &mut Harness) {
    skin::set_css(&mut h.ui, CANDY).expect("the skin parses");
    h.frame();
    let part = |ui: &Ui, id: &str, ty: &str| find_type(ui, ui.find(id).unwrap(), ty).unwrap();
    assert_eq!(h.ui.layout(part(&h.ui, "strength", "slider-thumb")).unwrap().rect.width, 22.0);
    assert_eq!(h.ui.layout(part(&h.ui, "shadows", "check-box")).unwrap().style.paint.border_radius, 9.0);
    assert_eq!(tree::var_number(&h.ui, h.ui.find("apply").unwrap(), "--rf-tooltip-delay", 0.5), 0.2);
    h.png("skin-own");
}
```

| call | use |
|---|---|
| `skin::set_css(&mut ui, css)` | a skin as text |
| `skin::set_file(&mut ui, path)` | a skin from an asset file. With an asset folder it loads again when the file changes |
| `RF_SKIN_FILE=mine.css` with the skins app | edit a skin while you see every widget |

## A native widget that follows the skin

A native widget paints in code, so it must read its look from CSS variables: its own variable first, then the theme's, then a fixed value. `rf_widgets::skin::Kept` keeps the parsed values and reads them again only when the variables at the node changed. The example is the region `native-skin` of `crates/renderfi/examples/guide_skins.rs`.

## Check a skin without a window

```sh
cargo run --release -p rf-widgets --example skins      # every widget in every skin, as pictures in out/
cargo test --release -p rf-widgets --test skins        # the skins' tests
cargo test --release -p renderfi --test guide example_skins
```

`rf-testkit` has a text contrast check: see "Text contrast" in [testing.md](../../../docs/guide/testing.md#text-contrast). Do not open the gallery window as an agent.

## Rules

- Never put a color in a widget's code or in `style="..."` when a theme variable fits. Use `var(--name, fallback)`.
- A skin has no code. If a look needs code, the widget lacks a part, a metric or a variable: add that hook to the widget instead.
- Part names do not change. A new part gets a name and a row in "Styling each widget".
- Both sides: every color that a skin sets for the dark side has a value for the light side.
- The "open" state is the class `.open`, not a pseudo-class.
- The built-in skins use a small paint model on purpose. A skin of your own may use all of CSS.
