# Math

`rf-math` shows formulas: a `<math>` element that takes MathML Core or TeX. The layout uses the font's OpenType `MATH` table, as TeX and browsers do, so fractions, roots, limits and big brackets have the right sizes and gaps.

```toml
[dependencies]
rf-math = { path = "path/to/renderfi/crates/rf-math" }
```

Register the type once per `Ui`. This also adds the math font (Latin Modern Math, built into the crate). An app that never calls it has no math font in memory. The call is cheap: the font's bytes are not copied and its tables are only located.

```rust
// from: crates/rf-math/examples/math.rs#register
/// A UI that can show formulas. `register` adds the `math` type and the
/// bundled math font (Latin Modern Math). Call it once per `Ui`.
pub fn ui() -> Ui {
    let mut ui = Ui::with_threads(1);
    rf_math::register(&mut ui).expect("the math type");
    ui
}
```

## In markup

Write TeX in the `tex` attribute, or MathML as the content of the element. A `math` inside a `text` flows in the line like a word, on the baseline of the text.

```rust
// from: crates/rf-math/examples/math.rs#page
/// TeX in an attribute, MathML as content, and formulas in a line of text.
pub const PAGE: &str = r##"
<box class="page">
  <style>
    .page { flex-direction: column; gap: 10; padding: 16; background-color: #ffffff; color: #1a1a1a; font-size: 18; user-select: text }
    .note { font-size: 14 }
    .note math { font-size: 15; color: #0b57d0 }
  </style>
  <math id="quadratic" display="block" tex="x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}"/>
  <math id="series" display="block">
    <munderover><mo>&#x2211;</mo><mrow><mi>n</mi><mo>=</mo><mn>0</mn></mrow><mi>&#x221E;</mi></munderover>
    <mfrac><msup><mi>x</mi><mi>n</mi></msup><mrow><mi>n</mi><mo>!</mo></mrow></mfrac>
    <mo>=</mo>
    <msup><mi>e</mi><mi>x</mi></msup>
  </math>
  <text class="note">Inline: the area is <math id="area" tex="A = \pi r^2"/> and the sum
    <math tex="\sum_{i=1}^n i = \tfrac{n(n+1)}{2}"/> stays in the line.</text>
</box>"##;
```

Run it: `cargo run --release -p rf-math --example math` (writes this page to `out/guide/math.png` and a sheet of formulas to `out/math-dark.png` and `out/math-light.png`).

| attribute | meaning |
|---|---|
| `tex` | the formula as TeX math (what is between the dollar signs). When it is set, the content is not used |
| content | the formula as MathML: the elements inside `<math>`. It is kept as written in the `text` property |
| `display="block"` | a formula on its own line: display style, centred in the width of its parent |
| `math-style` | `normal` (display style: big operators, limits above and below, roomy fractions) or `compact` (inline style). Default `auto`: `normal` for a block, `compact` in a line |
| `math-font` | the family name of another math font (see [Fonts](#fonts)) |
| `alttext` | the text for screen readers, instead of the spoken form made from the formula |

In an attribute, markup rules apply: write `&amp;` for the `&` of a matrix, or set `tex` from code. Inside the element MathML is read by `rf-math`, with its entities (`&alpha;`, `&#x2211;`, `&InvisibleTimes;`).

A mistake does not hide the formula. Bad TeX shows the message in red in place of the formula. A wrong MathML element shows an error box at its place and the rest of the formula around it. The message is also the node's name for screen readers.

## Looks

The formula takes `color` and `font-size` from CSS, like text. A math font looks smaller than a text font of the same size (its letters are lower), so text with formulas often gives them a slightly bigger size:

```css
.doc { font-size: 14 }
.doc math { font-size: 16; color: #0b57d0 }
/* every formula under .report in display style, in another math font */
.report { --rf-math-style: normal; --rf-math-font: "STIX Two Math" }
```

`math-style` and `math-font` are properties of the node: set them as attributes, in `style="..."` or from code. A stylesheet reaches them through the variables `--rf-math-style` and `--rf-math-font`, which are inherited, as `math-style` is in CSS. The property on the node wins over the variable.

Colours inside a formula come from the source: `\color{red}`, `\textcolor{#0b57d0}{x}` and `mathcolor`.

### Fonts

The font a formula uses, first match:

1. `math-font` on the node, else `--rf-math-font`: a family name. The font must be in `ui.fonts()` (or installed, with `ui.enable_system_fonts()`) and have a `MATH` table.
2. The node's `font-family`, when it names a font with a `MATH` table.
3. The font the type was registered with.

To use your own font instead of the bundled one:

```rust
// from: crates/rf-math/examples/math.rs#own-font
/// Use the app's own math font (any OpenType font with a MATH table, for
/// example STIX Two Math) instead of the bundled one. With the Cargo
/// feature `bundled-font` turned off, no font is built into the program.
pub fn ui_with_font(font_file: Vec<u8>) -> Result<Ui, String> {
    let font = Font::from_bytes(font_file).map_err(|e| format!("{e:?}"))?;
    if font.math().is_none() {
        return Err("the font has no MATH table".into());
    }
    let mut ui = Ui::with_threads(1);
    let id = ui.fonts_mut().add(font);
    rf_math::register_with_font(&mut ui, id).map_err(|e| e.to_string())?;
    Ok(ui)
}
```

The bundled font is Latin Modern Math (734 KB, GUST Font License; see `crates/rf-math/fonts/README.md`). `rf-math = { ..., default-features = false }` leaves it out of the program. Characters the math font lacks (text in another script inside `\text{}`) come from the UI's fallback fonts.

## What is supported

**MathML Core:** `mrow`, `mi` (one letter is italic, a word upright), `mn`, `mo`, `mtext`, `mspace`, `mfrac` (`linethickness`), `msqrt`, `mroot`, `msub`, `msup`, `msubsup`, `munder`, `mover`, `munderover` (`accent`, `accentunder`), `mmultiscripts`, `mtable` / `mtr` / `mtd` (`columnalign`, `columnspacing`, `rowspacing`), `mpadded`, `mphantom`, `mstyle`, `menclose` (`box`, `roundedbox`, `top`, `bottom`, `left`, `right`, and the four strikes), `merror`, `semantics`. On any element: `displaystyle`, `scriptlevel`, `mathvariant`, `mathcolor`, `mathsize`. On `mo`: `form`, `lspace`, `rspace`, `stretchy`, `symmetric`, `largeop`, `movablelimits`, `minsize`, `maxsize`.

Operators follow the operator dictionary: the form (prefix, infix, postfix) comes from the place in the row, and with it the space around the operator and whether it stretches, is big in display style or takes limits. Fences stretch to cover their row. Letters in an alphabet (`mathvariant`, `\mathbb`) are the characters of the Mathematical Alphanumeric Symbols block.

**TeX:**

| | |
|---|---|
| structure | `^`, `_`, `'`, `{}`, `\frac`, `\dfrac`, `\tfrac`, `\binom`, `\sqrt`, `\sqrt[n]{}`, `\overset`, `\underset`, `\stackrel`, `\xrightarrow[below]{above}`, `\xleftarrow` |
| delimiters | `\left ... \middle ... \right` with `( ) [ ] \{ \} | \| \langle \rangle \lceil \rceil \lfloor \rfloor .`, and `\big`, `\Big`, `\bigg`, `\Bigg` (also with `l`, `r`, `m`) |
| big operators | `\sum`, `\prod`, `\coprod`, `\int`, `\iint`, `\iiint`, `\oint`, `\bigcup`, `\bigcap`, `\bigvee`, `\bigwedge`, `\bigoplus`, `\bigotimes`, with `\limits` and `\nolimits` |
| functions | `\sin`, `\cos`, `\tan`, `\log`, `\ln`, `\exp`, `\lim`, `\max`, `\min`, `\sup`, `\inf`, `\det`, `\gcd` and more, `\operatorname{name}`, `\bmod`, `\pmod` |
| letters and signs | Greek (`\alpha` ... `\Omega`, `\varepsilon`, `\varphi` ...), `\infty`, `\partial`, `\nabla`, `\hbar`, `\ell`, `\forall`, `\exists`, `\emptyset`, dots, and the usual relations, binary operators and arrows (`\leq`, `\neq`, `\approx`, `\in`, `\subset`, `\times`, `\cdot`, `\pm`, `\to`, `\Rightarrow`, `\mapsto` ...), `\not` |
| alphabets and text | `\mathbf`, `\mathit`, `\mathrm`, `\mathbb`, `\mathcal`, `\mathscr`, `\mathfrak`, `\mathsf`, `\mathtt`, `\boldsymbol`, `\text`, `\textbf`, `\textit` |
| accents | `\hat`, `\bar`, `\vec`, `\tilde`, `\dot`, `\ddot`, `\acute`, `\grave`, `\breve`, `\check`, `\mathring`, `\widehat`, `\widetilde`, `\overline`, `\underline`, `\overrightarrow`, `\overleftarrow`, `\overbrace`, `\underbrace` |
| environments | `matrix`, `pmatrix`, `bmatrix`, `Bmatrix`, `vmatrix`, `Vmatrix`, `smallmatrix`, `array`, `cases`, `aligned` (`align`, `split`), `gathered` |
| spaces and styles | `\,` `\:` `\;` `\!` `\quad` `\qquad` `\hspace{1em}`, `\displaystyle`, `\textstyle`, `\scriptstyle`, `\color`, `\textcolor`, `\phantom`, `\hphantom`, `\vphantom`, `\boxed`, `\cancel` |

TeX and MathML parse into the same tree (`rf_math::Node`), so both look the same.

## In Markdown

`rf-markdown` shows `$...$` as a formula in the line and `$$...$$` as one in display style; `$$` on a line of its own starts a block that ends at the next `$$`. The rules of pandoc keep prices as text: a formula does not start or end at a space, and no digit follows its end, so `It costs $5 and $6` has no formula. Write `\$` for a dollar sign. The viewer registers `math` with the first formula it meets, so a document without math loads no math font. The feature `math` of `rf-markdown` (on by default) can be turned off: formulas then show as their TeX source.

## From code

`tex` and the MathML content (`text`) are properties: set or bind them. Only the changed formula is parsed and laid out again.

```rust
// from: crates/rf-math/examples/math.rs#edit
/// Change a formula from code: only this formula is parsed and laid out
/// again. Returns its spoken text (what a screen reader says).
pub fn set_radius_formula(ui: &mut Ui, tex: &str) -> String {
    let area = ui.find("area").expect("the node");
    ui.set(area, "tex", tex).expect("tex is a property of math");
    ui.update(640.0, 240.0);
    ui.accessible_name(area)
}
```

### Selection and copy

A formula is selected as a whole, like an image in text. The engine does it, with the rules of text: `user-select` on the formula or above it decides. Selection is opt-in (`user-select: text` on the page, or the HTML preset, which sets it on `:root`); with `none`, or with nothing set, a press does nothing. Where it is allowed, a press selects the formula, a drag over a line selects it with the text around it, and Select All takes it too. The highlight is the one of selected text (`::selection`). Ctrl+C and the Copy of the edit menu copy it with no app code. An app that serves the clipboard itself asks for the selection:

```rust
// from: crates/rf-math/examples/math.rs#copy
/// The formulas of this page can be selected: `user-select: text` on the
/// page opts in (the HTML preset sets it on `:root`). A press selects a
/// formula as a whole, a drag selects it with the text around it. Ctrl+C
/// copies by itself. An app that serves the clipboard itself asks for the
/// selection: a formula alone gives its source as text (TeX) and MathML
/// as HTML.
pub fn copy(ui: &mut Ui) -> Option<Clip> {
    ui.copy_selection()
}
```

For a formula alone, the text is the source as written (TeX, or the MathML of the element) and the HTML is a `<math>` element that browsers and office programs take. In a selection with text around it, the formula is its source on a line of its own. Formulas are not Tab stops. The widget has no code for any of this: it says that it is selected as a whole and what a copy gives ([native-widgets.md](native-widgets.md#what-the-engine-does-for-every-widget)).

### Screen readers

The node has the role `math` and a spoken form of the formula as its name: "fraction a over b end fraction", "sum from i equals 1 to n of i squared", "square root of x end root". The words name where a part starts and ends, so nested formulas can be followed. Set `alttext` for your own text. The text is English.

### The layout engine alone

The parsers and the layout need no `Ui`: an app that draws by itself gets the glyphs and rules of a formula.

```rust
// from: crates/rf-math/examples/math.rs#engine
/// The layout engine without a UI: TeX (or MathML) to a tree, the tree to
/// glyphs and rules. Returns (width, height above the baseline, depth
/// below it, glyphs) at a font size.
pub fn measure(tex: &str, font_size: f32) -> Result<(f32, f32, f32, usize), rf_math::ParseError> {
    let tree = rf_math::tex::parse(tex)?;
    let mut fonts = renderfi::FontCollection::new();
    let font = fonts.add(rf_math::bundled_font());
    let layout = rf_math::layout(&tree, &fonts, font, font_size, true, &mut Metrics::default());
    let glyphs = layout.items.iter().filter(|i| matches!(i, Item::Glyph { .. })).count();
    Ok((layout.width, layout.ascent, layout.descent, glyphs))
}
```

Also: `rf_math::mathml::parse` and `rf_math::mathml::write` (a tree as MathML text), `rf_math::speak` (the spoken form), and `Font::math()` in `rf-text` (the `MATH` table: constants, italic corrections, accent positions, glyph variants and assemblies).

## Editing formulas

Give a formula `editable` and it is an equation editor, like MathQuill or the equation editor of a word processor. It is opt-in: a formula without `editable` is shown and selected as a whole, as before.

```rust
// from: crates/rf-math/examples/math.rs#editor
/// An equation editor: `editable` on a formula, a toolbar of boxes with
/// `on-click` (with rf-widgets: buttons), and the formula bound to a
/// signal as MathML.
pub const EDITOR: &str = r##"
<box class="editor">
  <style>
    .editor { flex-direction: column; gap: 8; padding: 16; background-color: #ffffff; color: #1a1a1a }
    .tools { flex-direction: row; gap: 4 }
    .tool { padding: 4 8; border-width: 1; border-color: #c0c4cc; border-radius: 4 }
    .tool.on { background-color: #0b57d0; color: #ffffff }
    .eq { font-size: 28; padding: 12; border-width: 1; border-color: #c0c4cc; border-radius: 6 }
  </style>
  <box class="tools">
    <box class="tool" id="frac" on-click="eq.frac"><text>a/b</text></box>
    <box class="tool" id="sqrt" on-click="eq.sqrt"><text>√</text></box>
    <box class="tool" id="matrix" on-click="eq.matrix"><text>Matrix</text></box>
    <box class="tool" id="undo" on-click="eq.undo"><text>Undo</text></box>
  </box>
  <math id="eq" class="eq" editable="true" display="block" text={bind note.formula} on-input="eq.input" on-selectionchange="eq.moved"/>
</box>"##;
```

The caret moves through the structure of the formula, not through characters:

| keys and the mouse | what they do |
|---|---|
| Left, Right | to the next place: into a numerator, a denominator, a superscript, a subscript, a radicand and its index, the limits of a sum, the cells of a matrix, the inside of parentheses, and out again |
| Up, Down | between numerator and denominator, base and scripts, limits and base, rows of a matrix |
| Home, End | the start and the end of the row the caret is in |
| Shift with an arrow, Shift+Home, Shift+End | select. A selection is always whole parts of one row: past the end of a numerator the whole fraction is selected |
| a click, a drag, Shift+click | the caret at the nearest place; a drag selects from where it started |
| Backspace | after a part: into it from the right. An empty template, script or denominator goes; at the start of a part (a root, parentheses, a numerator) the part is taken apart and its content stays |
| Delete | the same to the right |
| Ctrl+M | a 2 x 2 matrix |
| Ctrl+C, X, V, A, Z, Y | the clipboard, Select All, undo and redo (Cmd on macOS) |

Typing makes the parts of the formula:

| type | you get |
|---|---|
| letters, digits | identifiers (`mi`, italic) and numbers (`mn`; the digits of a number are one `mn` in the MathML) |
| `+ - * = < > , !` | operators with the right spaces; `<=`, `>=`, `!=`, `->` and `+-` join into `≤ ≥ ≠ → ±` |
| `/` | a fraction: the operand before the caret (the items back to an operator) or the selection is the numerator |
| `^`, `_` | a superscript or a subscript on the item before the caret; on a sum: its limits |
| `(`, `[`, `{` | fences that grow with what is in them, around the selection; the closing sign steps out |
| `sqrt`, `sum`, `int`, `prod`, `pi`, `theta`, and `sin`, `cos`, `log`, `ln`, `exp`, `lim`, `max` ... | what they name: a root, a big operator with places for its limits, a letter, a function |
| `\` and a name, then a space or Enter | any TeX name: `\alpha`, `\leq`, `\infty`, `\frac`, `\matrix`. Escape drops it |

An empty place shows as a small open box to type into.

### Commands and the toolbar

`rf_math::edit` runs a command, like a button of a toolbar: insert text or a symbol, TeX, a fraction, a root, a script, parentheses, a matrix with rows and columns, add or remove a row or a column, delete, select all, undo and redo, and replace the formula with MathML. Each one is one undo step (typed text joins one step until a template or a move). `rf_math::edit_state` says what a toolbar shows: undo and redo, a selection, the part the caret is in, the size of the matrix and the cell.

```rust
// from: crates/rf-math/examples/math.rs#editor-toolbar
/// A toolbar button: one command on the formula, like `execCommand`. The
/// button took the focus, so the formula gets it back.
pub fn on_editor_action(ui: &mut Ui, name: &str) {
    let Some(eq) = ui.find("eq") else { return };
    let command = match name {
        "eq.frac" => Command::Fraction,
        "eq.sqrt" => Command::SquareRoot,
        "eq.matrix" => Command::Matrix { rows: 2, cols: 2 },
        "eq.undo" => Command::Undo,
        // the formula changed or the caret moved: the toolbar follows
        "eq.input" | "eq.moved" => return sync_editor_toolbar(ui, eq),
        _ => return,
    };
    rf_math::edit(ui, eq, &command);
    ui.focus(Some(eq));
    sync_editor_toolbar(ui, eq);
}

/// The buttons show where the caret is (in a fraction? in a matrix?).
pub fn sync_editor_toolbar(ui: &mut Ui, eq: renderfi::NodeId) {
    let Some(state) = rf_math::edit_state(ui, eq) else { return };
    for (id, on) in [("frac", state.structure == Structure::Fraction), ("matrix", state.structure == Structure::Matrix)] {
        if let Some(n) = ui.find(id) {
            let _ = ui.set_class(n, "on", on);
        }
    }
    if let Some(n) = ui.find("undo") {
        let _ = ui.set(n, "disabled", !state.can_undo);
    }
}
```

C: `rfEnableMath` registers the type; set the bool property `editable`; `rfMathEdit` with an `RfMathEditInfo` runs a command (`RF_MATH_COMMAND_FRACTION`, `RF_MATH_COMMAND_MATRIX` with `rows` and `columns` ...); `rfMathGetEditState` fills an `RfMathEditState`.

### The content, the actions, the clipboard

- Each edit writes the formula back to its source: `text` as MathML, or `tex` when the formula came from TeX. `text={bind path}` binds the formula to a signal in both directions; when the app writes the signal, the formula follows and the undo history starts over.
- `on-beforeinput` and `on-input` send their actions after each edit (the payload is the inputType: `insertText`, `insertFraction`, `insertSuperscript`, `deleteContentBackward`, `historyUndo` ...), `on-selectionchange` when the caret moves. `rf_math::set_before_input` sets a callback that sees each edit first and can cancel it.
- Copy gives the selection twice: its linear form (TeX) as text and MathML as HTML. A paste takes MathML or TeX; other text is typed. Tests use the fake clipboard (`take_clipboard_requests`, `paste`).
- An input method's composition shows gray at the caret and goes in as typed text when it commits; `Ui::ime_area` is at the caret.
- The node takes typed text (`takes_text`), takes the focus with a click or Tab, and shows the focus ring when the keyboard gave it the focus. The cursor over it is `text`.
- Screen readers: the node has the role `math` and the spoken formula as its name. Inside it, a text box has the linear form as its value, and a status line says where the caret is: "in the denominator, after 2".
- The model works without a `Ui`: `rf_math::edit::Editor` (the caret, the selection, typing, commands, undo, the TeX and MathML forms) and `rf_math::layout_edit` with `edit::Geometry` (where each row and caret place is).

## How fast

Each formula is one node. It is parsed when its source changes and laid out when the source, the font, the font size or the style changes. Its drawing is kept by the engine: a frame that shows it again shares the kept commands and makes none. A new colour paints it again without a new layout.

Measured with `cargo run --release -p rf-math --example math` (11 display formulas of the sheet at 18 px, release, Ryzen):

| step | time |
|---|---|
| `rf_math::register` (the type and the font) | 5 µs |
| parse TeX, per formula | 3 µs |
| layout, per formula: the first time / again (glyph boxes kept) | 11 µs / 4 µs |
| first frame of the sheet (19 formulas and 13 lines of text): update, display list | 0.7 ms, 0.03 ms |
| a frame with nothing new | 0.1 µs |
| redraw: a new display list, no formula changed | 6 µs (no formula is painted) |
| one formula edited: update and display list | 17 µs (one formula is painted) |

## Limits

- A formula that is not `editable` is selected as a whole: it is not part of a text selection inside it. Text fields cannot hold a formula.
- The editor edits what it can show: `mmultiscripts`, `mphantom` and the text of `mtext` are one item each; TeX that the writer cannot say (the attributes of an `mo`, `mpadded`) is left out of the linear form.
- A stylesheet sets `math-style` and `math-font` through the variables `--rf-math-style` and `--rf-math-font`, not as properties (native widgets do not see sheet values of their own properties).
- The font's script forms (`ssty`) are not used; scripts are the normal glyphs made smaller. Primes are drawn at full size instead.
- A formula does not break across lines. `\\` works only inside environments.
- `mtable` is basic: no row or column lines, no spans, no per-cell alignment. `menclose` has no `circle`, `longdiv` or `radical`.
- No `\newcommand`, no `\tag` or equation numbers, no `\substack`.
- Right-to-left math is not supported.
- A font without a `MATH` table can be forced with `register_with_font`: it uses the numbers of Latin Modern Math and nothing stretches.
