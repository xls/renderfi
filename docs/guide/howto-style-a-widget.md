# How to style a built-in widget or skin it

**Goal**: change the look of the widgets of rf-widgets (a button, a slider, a select) for one place, for the whole app, or as a skin file with a dark and a light side.

The reference is [skinning.md](skinning.md); the parts of each widget are listed in [Styling each widget](widgets.md#styling-each-widget).

## Steps

### 1. Find the part

Each widget is made of parts with names: `slider-thumb`, `check-box`, `select::part(arrow)`. Look them up in [Styling each widget](widgets.md#styling-each-widget), or open the inspector (`RF_TOOLS=1`, Ctrl+Shift+I) and point at it.

### 2. Change one thing with a rule

Every CSS property works on every part. Use `::part()` when your rule must win over the default look:

```css
slider-thumb { width: 18; border-radius: 9 }
select::part(arrow) { width: 16; height: 16; background-color: var(--rf-accent, #4a8cff) }
checkbox:checked::part(box) { border-color: var(--rf-accent, #4a8cff) }
```

### 3. Change the theme with variables

The widgets read theme variables with fallbacks (`--rf-accent`, `--rf-field`, `--rf-line`, `--rf-fg`): set them on `:root` (and `.dark`, `.light`) to restyle everything at once.

```css
:root, .dark { --rf-accent: #ff5fa2; --rf-field: #3b2540; --rf-fg: #ffe9f5 }
.light { --rf-accent: #e0347c; --rf-field: #ffffff; --rf-fg: #4a2040 }
```

### 4. Make it a skin file

A skin is one CSS file: variables for both sides, then rules for the parts, icons (`icon: '<svg ...>'` on a part) and metrics. Start from a built-in skin in `crates/rf-widgets/skins` and keep what differs. See [Write a skin](skinning.md#write-a-skin).

### 5. Copy from the showcase

`cargo run --release -p showcase`: choose a skin in the header and edit it; the **Copy CSS** button copies the CSS of that skin, ready to paste into your file. The Skinning demos show `::part()`, variables and icons live. See [showcase.md](showcase.md).

## Check it works

- Open your skin in the gallery: `RF_SKIN_FILE=mine.css cargo run --release -p skins`. It follows the file while you edit it and prints every warning.
- In a test, load the skin and assert that `ui.take_warnings()` is empty. `rf_testkit::low_contrast` finds text that is hard to read in any state ([skinning.md](skinning.md#write-a-skin)).

## Common mistakes

- **Sizes in markup.** A property set as an attribute or from code wins over every stylesheet, so a skin cannot change it. Put sizes in CSS.
- **A `:hover` rule that hides the chosen state.** Write `.selected:hover` too.
- **Fixed colors in a skin.** Use variables, so the dark and the light side both work.
- **A part made of more than one box.** Give it a template (`<component name="slider-thumb-skin" scoped>`): see [A template for a part](skinning.md#a-template-for-a-part).
- **Your own widget does not follow the skin.** Read the theme variables in it: see [How to make a CSS-aware native widget](howto-css-aware-native-widget.md).
