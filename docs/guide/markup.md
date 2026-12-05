# Markup

Markup is the way to write the UI tree. It looks like HTML. It has no logic of its own, and renderfi runs no code: a `<script>` section goes to a script host of the app ([script sections](#script-sections)).
Every element makes one node, and every attribute sets one property of that node.
Anything markup can do, code can do with `Ui::add` and `Ui::set` (see [the Rust API by example](#the-same-tree-in-code)).

- Load it with `Ui::load_markup(src) -> Result<NodeId, Vec<Diagnostic>>`.
- Make the result the window content with `ui.set_root(root)`.
- On any error nothing is created, and you get all problems, each as `line:col: message`.

## Shape of a document

- Exactly one root element. Wrap several in a `<box>`.
- Tag names are node type names. Unknown names are errors with a suggestion.
- Attribute names are property names. Unknown names are errors with a suggestion.
- Attribute values are quoted (`"` or `'`), or `{path}` for a data binding, or missing (a flag).
- A flag is `true`: `<checkbox checked/>`. A string `"false"` is `false`.
- `<style>` holds CSS. Its rules apply to the whole UI, not only to this markup. `<style scoped>` inside a `<component>` applies to the component only.
- `<component name="..." scoped>` defines a reusable piece of UI, used by its name: see [Components](components.md). It does not count as the root.
- `<!-- comments -->`, and the entities `&amp; &lt; &gt; &quot; &apos; &nbsp; &#NN; &#xNN;`.
- `<script type="...">` holds code for a script host of the app: see [Script sections](#script-sections). It makes no node.
- No `<!DOCTYPE>`, no bare `&`, no unquoted values.

```html
<box id="app" class="panel" style="flex-direction: column; padding: 16; gap: 8">
  <style>
    .panel { background-color: #1d1f23 }
    text { color: #e6e6e6 }
  </style>
  <!-- A comment. -->
  <text>Fish &amp; chips</text>
  Loose text in a container becomes its own text node.
</box>
```

White space follows HTML. Runs of space, tab and newline become one space. Space-only text between elements is dropped, except between two sibling elements.
Text at the start and the end of a parent is trimmed.

## Node types

The built-in types:

| type | what it is | extra attributes |
|---|---|---|
| `box` | A rectangle that lays out its children. Like a `div`. | none |
| `text` | A run of text. Wraps to its width. | `text`, `text-key`, `text-args`, `size-text` |
| `input` | A one-line text field (a `text`). | `placeholder`, `placeholder-key`, `on-change`, `on-submit`, `password`, `autofilled` (filled in by autofill, CSS `:autofill`, until the user edits it: [Autofill](autofill.md)), and the validation rules `required`, `min-length`, `max-length`, `pattern`, `min`, `max`, `validate` |
| `span`, `b`, `code` | Rich text pieces inside a `text`. `b` is bold, `code` is mono. | `text` |
| `textarea` | A multi-line text field (an `input`). | `tab-inserts`, `rows` and `cols` (its size when CSS sets none), plus the attributes of `input` |
| `svg` | A vector image (an SVG subset). | `src`, `placeholder`, `icon`, `on-load`, `on-error` |
| `image` | Pixels the app provides, or an image file. | `src`, `fit`, `playing`, `placeholder`, `on-load`, `on-error` |
| `include` | Markup from another file, put in its place. | `src`, `on-load`, `on-error` |
| `canvas` | A drawing the app makes in code. | `src` |
| `splitter` | A bar you drag to resize another node. | `resizes`, `axis`, `invert` |
| `repeat` | Builds its children once per row of a data list; a virtual list builds only the rows in view. | `each`, `item-size`, `virtual`, `estimate-size` |
| `backdrop` | A box in the top layer that covers the window under the node inside it (a modal dialog) and centers it. CSS styles it as `x::backdrop`. It is transparent until a rule gives it a look. | none |

Every node also has `slot` and `part`, for [components](components.md): `slot` names the slot of a component a child goes in, `part` marks a node inside a component's template that outside CSS can style with `card::part(name)`.

[rf-widgets](widgets.md) adds `button`, `select`, `option`, `slider`, `checkbox`, `toggle`, `number-field`, `color-picker`, `menu-bar`, `menu`, `menu-item`, `context-menu`, `time-ruler`, `dock`, `dock-split`, `dock-area` and `dock-panel`.
Install them before you load markup that uses them (`Widgets::install(&mut ui, &WidgetsInfo::default())`).

Every type has the properties of `box` (below). Types are matched by their exact name in CSS: the rule `text { ... }` does not match an `input`.

### box

```html
<box style="flex-direction: row; gap: 8; padding: 8; background-color: #26282d; border-radius: 6">
  <box style="width: 40; height: 40; background-color: #4a8cff"/>
  <box style="flex-grow: 1; height: 40; background-color: #383b42"/>
</box>
```

### text and rich text

`text` shows its `text` property. Content in the tag is the same thing.
Inside, `<span>`, `<b>`, `<i>` and `<code>` are pieces of rich text (with the HTML preset also `<strong>`, `<em>`, `<a>` and the rest). A piece can have its own `color`, `font-size`, `font-weight`, `font-style`, `font-family` and `letter-spacing` (pixels added after each character). Pieces nest: `<b>bold <i>bold italic</i></b>`; a piece inside another inherits its look, as on the web. A bold or italic face comes from the family when it has one (see [Fonts, emoji and other scripts](css.md#fonts-emoji-and-other-scripts)), else it is made from the regular face.

```html
<text style="font-size: 14">Plain, <b>bold</b>, <i>italic</i>, <code>mono</code>, <span style="color: #ffa040">orange</span>
  and <span style="font-weight: bold; font-style: italic">bold italic</span>.</text>
```

Emoji and text in any script can go straight into the markup. With only the built-in fonts they show as empty boxes: call `ui.enable_system_fonts()` (see [Fonts, emoji and other scripts](css.md#fonts-emoji-and-other-scripts)).

```html
<text>Done 🎉 Three files saved, one skipped ⚠️. 日本語, 한국어, Ελληνικά.</text>
```

Any other child of a `text` flows in the text like a word (HTML `inline-block`). It can be a box, an `svg`, an `image` or a widget. A box can also be inside a piece (`<span>`): it flows where it stands.

A `text` inside a `text` with `display: inline` is a piece of the outer text, like a span: its text, its pieces and its boxes flow in the outer lines and break across them. With any other `display` it is a box in the line. A piece with an `on-click` (or another handler) takes the pointer: a click on any of its letters, on any line, is a click on it, and it can take the focus. This is how a link that breaks across lines stays one link.
A line breaks next to it only where the text can break. `vertical-align` (`baseline`, `middle`, `top`, `bottom`) says where it sits on the line.

```html
<text>Press <box style="padding: 0 5; border-radius: 3; background-color: #383b42; vertical-align: middle">Ctrl+S</box> to save.</text>
```

A formula is such a child too: `<text>The area is <math tex="A = \pi r^2"/>.</text>` (the `math` type of `rf-math`, see [math.md](math.md)). It sits on the baseline of the text.

Not supported: boxes inside an `input`, and a caret or selection around a box.

Translated text uses `text-key`. See [themes and languages](themes-and-languages.md).

`size-text` holds lines of text that are not shown: the node is at least as wide as each of them, when its width comes from its text. A select's text uses it to be as wide as its widest option, as in browsers.

### input

A one-line field. It has a caret, selection, typing, Backspace/Delete, word moves with Ctrl, Home/End, Shift to extend, mouse click and drag.
The typed text is its `text` property. The app owns the clipboard (`ui.selected_text()`, `ui.insert_text()`). See [the app loop](app-loop.md#clipboard).

```html
<input id="name" placeholder="Your name" on-change="name.edit" on-submit="name.done" style="height: 24; padding: 0 6; background-color: #1b1d21"/>
```

- `on-change` sends an action after each edit. `on-submit` sends one on Enter.
- Clicking or tabbing to an input starts editing with all text selected.
- To read it: `ui.get(node, atoms::TEXT)`. To set it: `ui.set(node, atoms::TEXT, "...")`. This is fine while the user is typing in it: the caret moves back inside the new text.
- `password` shows every character as a dot (•). The `text` is unchanged. `ui.selected_text()` gives nothing for it, so a password is never copied, and screen readers hear dots. Ctrl+Left/Right go to the ends, and input methods are off. The tools show dots too: the tree dump, the inspector, rf-testkit's reports, and the signals that the field's text reads (their value in the signal list and the change log). The `password-field` widget adds a show/hide button.
- `readonly`: the user can select and copy the text but not change it (typing, pasting, cutting and undo do nothing). Code can still set it.
- Validation rules, checked inside a `form` by `rf-app-kit` ([App kit](app-kit.md#form-validation)): `required` (not empty), `min-length` and `max-length` (characters; typing and pasting stop at `max-length`), `pattern` (the whole text matches a small regex subset), `min` and `max` (the text is a number in this range, written as text, like `min="0.5"`), `step` (the number is `min`, or 0, plus a whole number of steps), and `validate` (validators the app registered, by name).

```html
<input id="zip" required pattern="\d{5}" min-length="5" max-length="5" style="height: 24"/>
```

### textarea

A multi-line field. It shares the editing core of `input`: caret, selection, undo, clipboard through the app. Set its text with `ui.set(node, "text", ...)` or write it between the tags: like HTML, the content keeps its spaces and line breaks (a line break right after `<textarea>` is dropped). Lines are separated by `\n`.

```html
<textarea id="notes" placeholder="Write something" tab-inserts on-change="notes.edit" on-submit="notes.save" style="height: 120; padding: 8"/>
```

- Lines wrap to the width. `white-space: nowrap` or `pre` keeps each line on one line and scrolls sideways (use `pre` with `font-family: mono` for code).
- It does not grow with its text: give it a height (`style="height: 120"`). It scrolls (`overflow: scroll` by default).
- Enter makes a new line. **Ctrl+Enter sends `on-submit`.** In an `input`, Enter submits.
- Keys: Up/Down move by visual line and keep the column; Home/End go to the ends of the line, Ctrl+Home/End to the ends of the text; PageUp/PageDown; Ctrl+Left/Right and Ctrl+Backspace/Delete work by word; Shift extends every move; Ctrl+A.
- Mouse: a double click selects a word, a triple click a line.
- Undo: Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y. Typing at one place merges into one step. Setting the text from code drops the history.
- `tab-inserts` makes Tab type a tab character. Escape, then Tab, still leaves the field. Without it Tab moves the focus.
- Pasted `\r\n` becomes `\n`. The accessibility role is `textbox` and it is marked multi-line.
- End on a wrapped line goes to the end of that line, and the caret stays there.
- Long texts stay fast: typing costs the same in a million lines. A text over 64 KB is written to `text` when you read it with `ui.get`, at the end of the edit, or on `ui.sync_field_text()`; call that before reading it through `ui.context()`.
- A drag selection scrolls the field when the pointer leaves it; `ui.set_drag_scroll_speed(60.0, 10.0)` sets how fast (pixels per second, plus per pixel outside).
- Rich text: `ui.set_rich_text(node, true)` turns on Ctrl+B, Ctrl+I, Ctrl+U and HTML paste. From code: `ui.field_toggle_style(node, FieldStyle::Bold)`, `field_set_color`, `field_set_link`, `field_html`, `set_field_html`. For the clipboard, `ui.copy_selection()` gives text and HTML, and `ui.paste(text, html)` takes them.
- Not yet: boxes inside it.

```rust
// from: crates/renderfi/examples/guide_forms.rs#notes-editor
const NOTES_EDITOR: &str = r##"
<box class="app">
  <style>
    textarea { padding: 8 10; border-radius: 6; background-color: var(--rf-field); border-width: 1; border-color: var(--rf-line); cursor: text }
    textarea:focus { border-color: var(--rf-accent) }
    .code { font-family: mono; font-size: 12; white-space: pre }
  </style>
  <text class="title">Notes</text>
  <textarea id="notes" style="height: 110" placeholder="Write something" on-change="notes.edit" on-submit="notes.save"/>
  <text class="muted">A code field: Tab types a tab, lines do not wrap.</text>
  <textarea id="code" class="code" style="height: 70" tab-inserts/>
  <text class="muted" text={notes.status}/>
</box>"##;

/// A textarea is an `input` with many lines. Its `text` is the whole text with `\n` line breaks.
/// Enter makes a new line and Ctrl+Enter sends `on-submit`. Up/Down, Home/End, PageUp/PageDown,
/// Ctrl+arrows (by word), double and triple click, and Ctrl+Z / Ctrl+Y (undo, redo) work.
/// It does not grow with its text: give it a height. `tab-inserts` makes Tab type a tab
/// (Escape, then Tab, still leaves the field). `white-space: pre` keeps each line on one line.
/// Returns the text when the user pressed Ctrl+Enter.
pub fn notes_action(ui: &mut Ui, a: &Action) -> Option<String> {
    let text = input_text(ui, a.node);
    match &*a.name {
        "notes.edit" => {
            ui.set_data("notes.status", format!("{} lines, {} characters", text.lines().count().max(1), text.chars().count()));
            None
        }
        "notes.save" => Some(text),
        _ => None,
    }
}
```

### Editable content: contenteditable

Any node with `contenteditable="true"` becomes a rich text editor in place: the text nodes and spans inside it can be edited with the caret, the selection, the keys, undo and the clipboard, and edits change real nodes (`p`, `strong`, `ul`, `li`) that CSS styles. `contenteditable="plaintext-only"` edits plain text. The content is the `markup` property (bind it with `markup={bind path}`); `on-beforeinput`, `on-input` and `on-selectionchange` send actions; `spellcheck` is kept for the app. The whole story, with commands, the Selection API and beforeinput that can cancel: [rich-text.md](rich-text.md).

```html
<box id="note" contenteditable="true" spellcheck="false" on-input="note.input" style="display: block; padding: 8">
  <text>Edit <b>me</b>.</text>
</box>
```

### svg, image and canvas

```html
<box style="flex-direction: row; gap: 12; align-items: center">
  <svg src="logo" style="width: 24; height: 24; color: #4a8cff"/>
  <image src="photo" fit="cover" style="width: 120; height: 80"/>
  <canvas src="plot" style="width: 200; height: 80; background-color: #111317"/>
</box>
```

- `svg`: `src` is a name given to `ui.add_svg(name, source)`, or inline SVG text (`src='<svg ...>'`). SVG markup written inside the element is its picture too: `<svg viewBox="0 0 24 24" style="width: 24"><path d="M4 12h16"/></svg>`. The attributes the node does not know (`viewBox`, `fill`, `stroke` ...) belong to the picture; `id`, `class`, `style`, `width`, `height` and handlers belong to the node. The elements inside are not nodes (`ui.dump_tree()` shows them under the node on lines that start with `~`). `currentColor` is the node's `color`. See [drawing](drawing.md). `icon` is for stylesheets: it shows another picture in place of `src` (a registered name, `url(file.svg)`, or inline SVG in quotes). Skins replace the icons of widgets with it: see [skinning](skinning.md#icons).
- `image`: `src` is a name given to `ui.set_image(name, w, h, pixels)`. Set the pixels **before** the first update, or you get a warning. `fit` is `contain` (default), `cover`, `fill` or `none`. Animated files (GIF, APNG, WebP) play while the node is on screen; `playing="false"` pauses them (see [Animated images](drawing.md#animated-images)).
- `canvas`: `src` is a name given to `ui.set_drawing(name, &drawing)`. It has no size of its own: size it with CSS.
- `loading` of an `image` is `eager` (the default: its file is asked for at once) or `lazy`: with `loading="lazy"` the file is asked for only when the node comes near the view, as on the web (see [observers](observers.md#lazy-content-build-a-row-when-it-comes-near)).
- When the app has [asset files](assets.md) and `src` of an `svg` or `image` is not a registered name, it is a file: `src="icons/save.svg"`, `src="images/logo.png"`, or a URL. The file loads without blocking the frame. Meanwhile the node matches `:loading` and shows `placeholder` (a registered name) if it has one. `on-load` and `on-error` name the actions sent when the file arrives or fails.

### Files: include and link

With [asset files](assets.md), markup can use other files:

- `<link rel="stylesheet" href="app.css"/>` adds a stylesheet file, in document order with the `<style>` blocks (a later one wins). `on-load` and `on-error` work here too.
- `<include src="panels/outliner.rfml"/>` puts the markup of that file in place of the `include`. A file that includes itself (or a cycle) is reported and skipped. A URL that must be waited for keeps an `include` node that gets the content when it arrives.
- `<link rel="component" href="card.rfml"/>` defines the [components](components.md) of that file, so the markup can use `<card>`. The file reloads when it changes; from a URL, nodes made before it arrives become instances when it does.
- `<link rel="components" href="parts/"/>` names a folder of components. A tag that is not an element is looked up there as `parts/<tag>.rfml`. See [Files and folders](components.md#files-and-folders).

Problems with these files are warnings with the file and line, never load errors.

### splitter

A bar that resizes the node named in `resizes` (by `id`). It clamps to that node's `min-*` and `max-*`.

```html
<box style="flex-direction: row">
  <box id="side" style="width: 160; flex-shrink: 0; min-width: 80; max-width: 320; background-color: #26282d"/>
  <splitter resizes="side" axis="horizontal" style="width: 5; background-color: #3a3d44; cursor: ew-resize"/>
  <box style="flex-grow: 1"/>
</box>
```

`axis="horizontal"` changes the width, `axis="vertical"` the height. Add `invert` when the resized node is right of or below the bar.
For docking with tabs, see [widgets](widgets.md#docking).

## Attributes are properties

Every CSS property is also an attribute, and the other way round. These are the same:

```html
<box style="flex-direction: column; gap: 8" class="card" id="main"/>
```

```html
<box flex-direction="column" gap="8" class="card" id="main"/>
```

- Values are text and are converted like CSS (`"8"`, `"8px"`, `"#fff"`, `"4 8"`). A value that does not fit is an error with the property name. With the HTML preset it is a warning that names the element, the attribute and the value, and only that attribute is left out: a page always loads.
- `style="..."` is CSS declarations. It is the strongest source (like an inline style). It takes everything a declaration block of a sheet takes: `var()`, custom properties (`--gap: 8px`), shorthands, `calc()`, `min()`, `max()`, `clamp()`, `env()`, `!important`, `inherit` (see [Custom properties and var()](css.md#custom-properties-and-var)).
- An unknown name or a bad value inside `style` is reported as `unknown attribute 'style'` or `attribute 'style': expected ...`. Look at the declarations inside it. With the HTML preset only that declaration is left out, with a warning that names it.
- With the HTML preset, the boolean attributes of HTML are true when they are there: `disabled=""` and `disabled="disabled"` are `disabled`, as are `inert`, `hidden`, `checked`, `open`, `selected`, `required`, `readonly`, `multiple`, `autofocus` and the others. `"true"` and `"false"` work as before.
- `class` is a list of names for CSS rules. `id` finds nodes with `ui.find("id")`.
- `dir="rtl"` makes the node and everything below it right to left (`dir="ltr"` turns a part back). On the root it mirrors the whole UI: see [right-to-left languages](themes-and-languages.md#right-to-left-languages).
- `data-*` and `aria-*` attributes are free: every node keeps them as text, though no type declares them. Read them with `ui.get(node, "data-id")`, match them in CSS (`[data-state="open"]`, `[aria-expanded="true"]`) and show them with `content: attr(data-label)`. They change no layout and no paint. A bound boolean is the text `"true"` or `"false"` (`aria-selected={on}`, as React renders it), so `[aria-selected="true"]` matches; a bare `data-open` is `""`, as in HTML. The `aria-*` attributes that the engine knows also set the accessibility properties below, in every markup: `aria-label="Save"` sets `label`, `aria-hidden="true"` leaves the node out for screen readers (the full list is in [porting from the web](porting-from-the-web.md)). So `aria-label` and `label` name a node in the same way.

The list of properties is in [CSS](css.md#properties). `docs/api.json` has the same list as data (also from C: `rfGetSchemaJson`).

## Data binding

The state of the UI is in **signals**: values with a name, like `user.name`. `attr={path}` ties a property to a signal, and braces in text show one. The app writes the value with `Ui::set_data(path, value)`.
Only the readers of that signal change. Nothing is diffed or rebuilt. [State: signals](state.md) is the full page; this is the short form.

```html
<box style="flex-direction: column; gap: 4">
  <text text={user.name} color={user.color}/>
  <box style="height: 6; background-color: #4a8cff" width={user.progress}/>
</box>
```

- A path is dotted names (`user.name`, `scene.objects.3.x`).
- Braces work in **attributes** (`text={user.name}`) and in **text content** (`<text>Hello {user.name}</text>`), as in JSX. A brace that is text is written `&#123;` and `&#125;`. In a page of the HTML preset a brace in the text is text, as in HTML, unless the page turns bindings in text on with `<link rel="preset" href="html" bindings>` ([Porting from the web](porting-from-the-web.md#a-checklist-for-porting-a-page)). In a text with `text-args`, `{name}` is a placeholder of the arguments ([languages](themes-and-languages.md#languages)).
- Between the braces is a path or a small **expression**: `{count * 2}`, `{done ? "task done" : "task"}`, `{count(todos, "done")}`, `class={["row", done && "done"]}`. The language is a strict subset of JavaScript; [the table is in state.md](state.md#expressions).
- Any property can be bound: `text`, `color`, `width`, `class`, `on-click`, `value` of a widget, a custom property (`--level={pct}`).
  The value is converted like the text of an attribute, so `set_data("user.progress", "40%")` is a width.
- `attr={bind path}` is a **two-way** binding: a change by the user writes the signal.
- `on-click={open = !open}` is a **handler** that writes a signal: no action goes to the app.
- If the value is set before the markup loads, the property gets it at once. A later write shows at the next `update`.
- A value that a property cannot take is a warning (`ui.take_warnings()`) that names the signal and the node.

```html
<box style="flex-direction: column; gap: 6">
  <text>Hello {user.name}, you have {inbox.count} new mails.</text>
  <text class={["badge", inbox.count > 0 && "on"]}>{inbox.count > 99 ? "99+" : inbox.count}</text>
  <input text={bind user.name} placeholder="Your name"/>
  <button on-click={inbox.count = 0}><text>Mark all as read</text></button>
  <show when={inbox.count == 0}><text>Nothing new.</text></show>
</box>
```

`<show when={expression}>` builds its children while the expression is true and removes them while it is false. It adds no box of its own (unless it has a class, an id or a style: see below).
Loose text in it becomes a text node, as in a box; loose text in a `<repeat>` is part of each row. With the HTML preset its text and inline elements are built as in the box around it: in a line of text they are part of that line (see [porting from the web](porting-from-the-web.md#text-in-blocks)).

One rule decides what a `<show>` or a `<repeat>` is:

- **With no `class`, `id` or `style`** it is no element, as a condition or a list of React adds no element. It has no box (`display: contents`): its children are laid out by the box above it. Selectors do not see it. A `<repeat>` with `style="display: contents"` is the same.
- **With a `class`, an `id` or a `style`** it is a real element: a box of its own (its CSS gives it its display), and selectors see it as the parent of its children. `<repeat class="list" each={rows}>` with `.list { display: flex; flex-direction: column }` is the list's box, and `.list b` and `.list > i` match its rows.
- A virtual list (`item-size`, `virtual` or `estimate-size`) is always a box: it places its rows itself.

Selectors do not see a `<show>` or `<repeat>` with no box. Its children count as children of the node above them: for `:first-child`, `:last-child`, `:nth-child()`, `:only-child`, the `:nth-of-type()` family, `:empty`, `:has()` and the combinators `>`, `+` and `~`. A `<show>` that is false adds nothing. With `.col > :last-child { margin-bottom: auto }`, the last box of `<div class="col"><div/><show when={on}><div/></show></div>` is the one inside the show while `on` is true, and the first one while it is false. (An element with `display: contents` is still a child, as on the web.)

```rust
// from: crates/renderfi/examples/guide_api.rs#api-bindings
/// Data bindings: markup says where a value shows, code sets the value.
pub fn data_bindings() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r##"<box style="flex-direction: column">
                  <text text={user.name} color={user.color}/>
                  <repeat each={tags} style="flex-direction: row; gap: 4">
                    <text text={item.label}/>
                  </repeat>
                </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();

    // one value: every property bound to the path changes at the next update, and nothing else is touched
    ui.set_data("user.name", "Ada");
    ui.set_data("user.color", "#ffa040");
    assert_eq!(ui.data("user.name"), Some(&Value::from("Ada"))); // the value is stored at once

    // a list: rows have a key and fields. Rows are matched by key, so a row that stays keeps its nodes.
    let rows = |labels: &[&str]| labels.iter().map(|l| Row::new(l.to_lowercase()).with("label", *l)).collect::<Vec<_>>();
    ui.set_list("tags", rows(&["Rust", "GPU", "UI"]));
    assert_eq!(ui.list_keys("tags"), ["rust", "gpu", "ui"]);
    ui.set_list("tags", rows(&["UI", "Rust"])); // GPU is removed, UI moves, Rust stays
    assert_eq!(ui.list_keys("tags"), ["ui", "rust"]);

    // from another thread: the changes wait for the next update
    let sender = ui.signal_sender();
    std::thread::spawn(move || sender.set("user.name", "Grace")).join().unwrap();
    ui.update(300.0, 100.0);
    assert_eq!(ui.data("user.name"), Some(&Value::from("Grace")));

    // bind in code, what `attr={...}` does in markup: a path or an expression
    let first = ui.context().node(root).unwrap().children[0];
    ui.bind(first, "opacity", "user.opacity").unwrap();
    ui.set_data("user.opacity", 0.5);
    ui.flush_signals(); // what `update` does first: the readers of the written signals follow
    assert_eq!(ui.get(first, "opacity"), Ok(Value::Float(0.5)));
    assert!(ui.binding_count() >= 3);
    assert!(ui.take_warnings().is_empty());
}
```

### Lists with `repeat`

`<repeat each={path}>` builds its children once per row of the list. Inside, `{item.field}` means the field of that row.

```html
<box style="flex-direction: column; gap: 4">
  <repeat each={files} style="flex-direction: column; gap: 2">
    <box style="flex-direction: row; gap: 8" on-click={item.open}>
      <text text={item.name}/>
      <text text={item.size} color="#9aa0aa"/>
    </box>
  </repeat>
</box>
```

- The app sets the rows: `ui.set_list("files", rows)` with `Row::new(key).with("name", ...)`.
- A row has a **key**, unique in the list. Keys follow the path rules (no spaces). Use ids, not names.
- Rows are matched by key. New rows are built, removed rows are destroyed, moved rows move, and kept rows keep their nodes and state.
- `item` works only inside `repeat`. The template is built once at load to find errors early.
- The action of a row: bind the handler to a field, `on-click={item.open}`, with the field `"open:" + key`. See [actions](#events-and-actions).
- Expressions read the list: `{len(files)}`, `{count(files, "selected")}`, `{sum(files, "size")}`. A field of a row is a signal (`files.<key>.<field>`), so `checked={bind item.selected}` writes the row. See [lists in state.md](state.md#lists).

A **virtual list** builds only the rows in view. Put `item-size` (rows of one height) or `virtual` (rows of any height, measured as they come) on the `repeat` and put it inside a scroll container. 100 000 rows scroll at full speed. [virtual-lists.md](virtual-lists.md) has all of it: horizontal lists, grids, sticky headers, chats, loading more, going to a row, the keyboard and screen readers.

```html
<box style="height: 200; overflow: scroll">
  <repeat each={lines} item-size="22">
    <text text={item.name}/>
  </repeat>
</box>
```

| attribute of `repeat` | what it does |
|---|---|
| `item-size` | every row is this long (height, or width with `axis="x"`); nothing is measured |
| `virtual` | rows may have any length; they are measured when they are built |
| `estimate-size` | the length of a row that was not measured yet (also makes the list virtual) |
| `axis` | `y` (rows go down) or `x` (rows go right) |
| `lanes`, `lane-size` | a grid: this many rows side by side, or as many as fit at this width |
| `overscan` | lines built beyond each end of the view (4) |
| `keep-rows` | rows kept with their nodes after they left the view (-1: a few screens) |
| `sticky-field` | a field that marks group headers; the header of the group at the top sticks |
| `stick-to-end` | a chat: start at the end and stay there while rows come |
| `threshold`, `on-end-reached`, `on-start-reached` | actions when the view comes within `threshold` rows of the end or the start |
| `on-range` | an action when the rows in view change |

Other threads use `ui.data_sender()` (`Clone + Send`). Its `set` and `set_list` are applied in order at the next `update`.

## Events and actions

**The UI never calls app code.** Input goes into the UI (`ui.input(event)`) and *actions* come out.
An action is a name you wrote in the markup, plus facts about what happened. The app reads the actions and decides what to do.
This is the same in every language, so a C or Python app works exactly like a Rust app.

| attribute | event name | sent when |
|---|---|---|
| `on-click` | `click` | the node, or a child without its own handler, is clicked (press and release on it) |
| `on-press` | `press` | a pointer button goes down on it (`button` says which one) |
| `on-release` | `release`, `cancel` | a pointer button goes up on it. `cancel` comes in place of `release` when the press is taken away: a finger's drag became a scroll, or the system took the pointer (the web's `pointercancel`). No click follows a `cancel` |
| `on-double-click` | `double-click` | a second click on the same node within 0.4 s (after the `click`) |
| `on-key` | `key` | a key goes down while the node (or a child) has the focus. `key` and `mods` say which |
| `on-hover` | `enter`, `leave` | the pointer enters or leaves the node |
| `on-dismiss` | `dismiss` | a press goes down outside the node, or Escape (for popups and dialogs) |
| `on-drag` | `drag-start`, `drag`, `drag-end`, `drag-cancel` | the node is dragged. It starts after 4 px. A drag does not also click. Escape cancels |
| `on-drop` | `drop-enter`, `drop-leave`, `drop` | a drag moves onto or off the node, or is dropped on it: a drag inside the app (see [Drag and drop inside the app](#drag-and-drop-inside-the-app)), or from another app or window. `drop-accept` says what it takes (`files`, `text`, `uri`, `html`, `image` or MIME types; empty: files and text). The `drop` payload is the file paths, one per line, or the text (data of another MIME type comes as text when it is UTF-8); for an image it is the name of the image it is decoded into (`drop:1`, ...), ready for `<image src>`. See [the app loop](app-loop.md) for the window side |
| `on-pan` | `pan-start`, `pan`, `pan-end`, `pan-cancel` | a press moves past `gesture-threshold` along `gesture-axis` (see [Gestures](#gestures)) |
| `on-swipe` | `swipe` | a pan is let go faster than 300 px/s; the payload is `left`, `right`, `up` or `down` |
| `on-tap` | `tap` | a press is let go without moving past 4 px |
| `on-double-tap` | `double-tap` | a second tap on the same node within 0.4 s |
| `on-long-press` | `long-press` | a press is held for 0.5 s without moving; no tap and no click follow. It fires in `ui.update`: take it with `ui.take_actions()`, like hover actions (`ui.next_frame_in()` says when to wake up for it) |
| `on-pinch` | `pinch-start`, `pinch`, `pinch-end` | two fingers pinch over the node; the payload is the scale since the start |
| `on-rotate` | `rotate-start`, `rotate`, `rotate-end` | two fingers turn over the node; the payload is the angle since the start, in degrees |
| `on-resize` | `resize` | after the layout of a frame in which the content box got another size, and once at the start (`ResizeObserver`). `dx`, `dy`: the width and the height. See [observers](observers.md) |
| `on-intersect` | `intersect` | the node came into view, left it, or crossed a value of `intersect-threshold`, and once at the start (`IntersectionObserver`). The payload is true while it is in view; `dx` is the part that shows. `intersect-root`, `intersect-margin` and `intersect-once` set it up. See [observers](observers.md) |
| `on-animationstart`, `on-animationiteration`, `on-animationend`, `on-animationcancel` | the same names | a CSS keyframe animation of the node or of a node inside it started, began an iteration, ended or was cancelled. The payload is the animation name, `dx` the elapsed time; it fires in `ui.update`. See [Animation and transition events](css.md#animation-and-transition-events) |
| `on-transitionrun`, `on-transitionstart`, `on-transitionend`, `on-transitioncancel` | the same names | a CSS transition was made, started, ended or was cancelled. The payload is the property name, `dx` the elapsed time |
| `on-change` | `change` | an `input` was edited (and widgets: their value changed) |
| `on-submit` | `submit` | Enter in an `input` |

```html
<box style="flex-direction: column; gap: 8; padding: 8">
  <box on-click="file.save" on-press="file.press" on-double-click="file.rename" style="padding: 6; background-color: #383b42">Save</box>
  <box on-drag="card.drag" style="height: 40; background-color: #26282d"/>
  <box on-key="grid.key" focusable style="height: 40; background-color: #26282d"/>
  <input on-change="query.edit" on-submit="query.go" style="height: 24"/>
</box>
```

What `ui.input(...)` returns is a `Vec<Action>`:

| field | meaning |
|---|---|
| `name` | The value of the handler property, like `"file.save"`. |
| `event` | `"click"`, `"press"`, `"release"`, `"double-click"`, `"key"`, `"enter"`, `"leave"`, `"dismiss"`, `"drag-start"`, `"drag"`, `"drag-end"`, `"drag-cancel"`, `"change"`, `"submit"`, the gesture events (`"pan"`, `"tap"` ...), the animation and transition events (`"animationend"`, `"transitionend"` ...) and `"motion-end"`. |
| `node` | The node that has the handler. |
| `target` | The deepest node under the pointer. For `drag-end`, the drop target. |
| `x`, `y` | Pointer position in logical pixels. |
| `dx`, `dy` | For drag and pan events: the offset from where the drag started. For animation and transition events, `dx` is the elapsed time in seconds. |
| `vx`, `vy` | For `pan`, `pan-end` and `swipe`: the speed of the pointer in px/s (at `pan-end`: when it went up, for a fling). |
| `button` | `PointerButton::Primary`, `Middle` or `Secondary` (right click). In C and the bindings it is a number, as on the web: 0 primary, 1 middle, 2 secondary, 3 back, 4 forward. |
| `key`, `mods` | For `key` actions (and drags: the modifiers held). |

```rust
// from: crates/renderfi/examples/guide_hello.rs#window
/// What the app owns: the `Ui` and its own state. The UI holds no app logic.
pub struct Hello {
    pub ui: Ui,
    clicks: u32,
    surface: Surface,
    /// The window was exposed or resized: show a frame even if nothing changed.
    force: bool,
}

impl Hello {
    pub fn new() -> Hello {
        let mut ui = Ui::new();
        let root = ui.load_markup(HELLO).expect("markup");
        ui.set_root(root).unwrap();
        Hello { ui, clicks: 0, surface: Surface::new(1, 1), force: true }
    }

    /// One window event. Returns false when the app should quit.
    pub fn event(&mut self, event: pf::Event) -> bool {
        let actions = match event {
            pf::Event::CloseRequested { .. } => return false,
            pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => {
                self.force = true;
                vec![]
            }
            pf::Event::PointerMoved { x, y, .. } => self.ui.input(Input::PointerMove { x, y }),
            pf::Event::PointerLeft { .. } => self.ui.input(Input::PointerLeave),
            pf::Event::PointerButton { x, y, button: pf::MouseButton::Left, pressed, mods, .. } => {
                let button = PointerButton::Primary;
                let mods = Modifiers { shift: mods.shift, ctrl: mods.ctrl, alt: mods.alt, logo: mods.logo };
                self.ui.input(if pressed { Input::PointerDown { x, y, button, mods } } else { Input::PointerUp { x, y, button } })
            }
            _ => vec![],
        };
        // The UI never calls the app. It returns actions, and the app decides.
        for action in actions {
            self.action(&action);
        }
        true
    }

    fn action(&mut self, action: &Action) {
        if &*action.name == "hello" {
            self.clicks += 1;
            self.ui.set_data("msg", format!("Hello! You clicked {} time(s).", self.clicks));
        }
    }

    /// Draw if the picture changed. `needs_render` also updates the layout.
    pub fn draw(&mut self, window: &mut pf::Window) -> Result<(), pf::Error> {
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let changed = self.ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        if !(changed || self.force) {
            return Ok(());
        }
        self.force = false;
        if (self.surface.width(), self.surface.height()) != (pw, ph) {
            self.surface = Surface::new(pw, ph);
        }
        self.ui.render_into(&mut self.surface, scale);
        let (pixels, stride) = self.surface.pixels();
        window.present(pixels, pw, ph, stride)
    }
}

impl Default for Hello {
    fn default() -> Self {
        Hello::new()
    }
}

pub fn run_window() -> Result<(), pf::Error> {
    let mut platform = pf::Platform::new()?;
    let desc = pf::WindowDesc { title: "Hello renderfi".into(), width: 480, height: 170, ..Default::default() };
    let mut window = platform.create_window(&desc)?;
    let mut app = Hello::new();
    // The display's last frame is still on its way: its next frame event wakes us.
    let mut waiting = false;
    loop {
        // Sleep until an event arrives. No timer: while a transition runs,
        // the display's frame events wake the loop, one per display frame.
        for event in platform.wait_events(None) {
            if let pf::Event::Frame { .. } = event {
                waiting = false; // the display takes a new frame
            } else if !app.event(event) {
                return Ok(());
            }
        }
        if waiting {
            continue;
        }
        // Ask to draw. At once when nothing is on its way to the screen;
        // else the answer comes as `Event::Frame`.
        let Some(time) = window.request_frame() else {
            waiting = true;
            continue;
        };
        // Transitions show the state at the time the frame is on the screen.
        app.ui.set_present_time(time.present);
        app.draw(&mut window)?;
        // While something animates, ask for the next frame right away.
        waiting = app.ui.is_animating() && window.request_frame().is_none();
    }
}
```

Rules to know:

- The nearest ancestor with the handler gets it. A click on a text inside a button reaches the button.
- Name actions like `area.verb` (`file.save`, `tool.move`). Names starting with `widget:` and `dock:` belong to [rf-widgets](widgets.md); `Widgets::input` and `Dock::handle` take them.
- To tell rows apart, bind the handler to a field of the row (`on-click={item.open}`), or read the `id` of `a.node`.
- `disabled` nodes and nodes with `pointer-events: none` (and their children) get no input.
- A `disabled` node still shows its own `cursor` when it has one (set on it or by a stylesheet, such as `button:disabled { cursor: not-allowed }`; the default cursor of its type does not count). rf-widgets sets `not-allowed` on its disabled widgets.
- Tab and Shift+Tab move the focus through nodes with `on-click`, `on-key` or `focusable`, and inputs. `focusable="false"` opts out. An input with `focusable="false"` is still edited by a press or by `Ui::focus`: it is one Tab stop together with the nearest focusable node around it (`Ui::tab_stop`), and Tab from it goes on from that node. Widgets with an inner text field use this (a number-field). The focused node matches `:focus`.
- Hover, press and focus are CSS states (`:hover`, `:active`, `:focus`). Use them for looks: they cost no app code.
- Escape during a drag sends `drag-cancel`.
- A node with `on-dismiss` gets a `dismiss` for **every** press outside it, even when it is hidden with `display: none`. Create popups when they open and destroy them when they close.
- `ui.set_pointer_capture(Some(node))` (C: `rfSetPointerCapture`), like `setPointerCapture` on the web: until the button goes up, the moves, the release and the click go to `node` and it keeps `:hover`, wherever the pointer is. Call it for the `press` action. It ends by itself when the button goes up or the system takes the pointer.
- **Hover while a node holds the pointer.** A node holds the pressed pointer when it has the capture, and also by itself during a running `on-drag` drag (sliders, number fields, dock tabs, tree rows), a splitter drag, a pan or long press that won, a native widget that took the press (the node graph, the 3D views), a held scroll bar and a `scroll-drag` drag. While it holds the pointer, as on the web: `:hover` and `:active` stay on that node and the nodes above it (a node inside it that was under the press, like the knob of a slider, keeps them too); no other node gets `:hover` or `on-hover` enter and leave; the cursor stays the one of that node. When the button goes up (or Escape cancels the drag), the node under the pointer gets `:hover` and its `on-hover` enter in the same input call, so the next frame shows it. A text selection and the drag of a `draggable` node (drag and drop, which marks its targets with `:drop-target`) hold nothing: the hover follows the pointer. `Action::target` of a drag is still the node under the pointer, so drop targets work.

### Size and view in signals

renderfi writes three properties of a node after the layout of each frame, before the frame is drawn: `in-view` (some of the node is in view), `content-width` and `content-height` (its content box). Bind them to signals to read them in expressions, with no code: `in-view={bind row.seen}`, `content-width={bind card.width}`. They are the hooks `useInView` and `useMeasure` of React. [Observers](observers.md) has the details and the lazy-loading pattern.

### Gestures

A node asks for gestures with handler properties: `on-pan`, `on-swipe`, `on-tap`, `on-double-tap`, `on-long-press`, `on-pinch` and `on-rotate`. One handler serves the mouse, pens and fingers (see [Touch and pens](#touch-and-pens) for what a finger does differently). `gesture-axis` locks `on-pan` and `on-swipe` to `x` or `y` (`both` takes any drag), and `gesture-threshold` (4 px; 10 px for a finger or a pen when it is not set) is how far a press moves before it is a pan; until then it is still a tap or a click. A pan that started does not click.

**Who wins.** A press collects the recognizers on its node and the nodes above it. When the pointer passes a threshold, the innermost recognizer whose axis takes the move wins and gets the pointer; the others get nothing for this press. A scroll container with `scroll-drag: mouse` (for a finger or a pen: every scroll container) takes only the pans no node inside it claims, and only those its `touch-action` (and the one of the nodes in between) allows. So a row with `on-swipe` and `gesture-axis="x"` in a vertical list swipes sideways, and the list scrolls when the drag goes up or down. A recognizer around a scroll container gets a drag from inside it only when the container cannot scroll that way: a drawer pans down when its list is at its top (see [Drags, scrolls and pans](scrolling.md#drags-scrolls-and-pans)). With `gesture-claim` (`up`, `down`, `left`, `right`, `x`, `y`, `all`) the recognizer takes those drags also when the container could scroll, as a page does with `preventDefault` in its `touchmove` handler. The node that took a drag keeps it until the release. A node that takes every drag itself (a text field, `on-drag`, a `draggable` node with `drag-data`) hides its presses from the recognizers above it. A long press that fired wins over everything. Escape sends `pan-cancel`.

Pinches and turns come as `Input::Pinch`: from two fingers on a touch screen (see below) and from the touchpad on macOS. With a pan they are all a gesture library needs: rf-widgets builds its drawer and carousel on them.

```html
<box style="flex-direction: column; gap: 8; padding: 8">
  <box on-pan="sheet.pan" gesture-axis="y" style="height: 80; background-color: #26282d"/>
  <box on-swipe="row.swipe" on-tap="row.open" on-long-press="row.menu" gesture-axis="x" style="height: 40; background-color: #383b42"/>
  <box on-pinch="photo.zoom" on-rotate="photo.turn" style="height: 80; background-color: #26282d"/>
</box>
```

### Touch and pens

A platform that knows the device of a pointer sends `Input::Pointer(PointerEvent { phase, x, y, button, mods, kind, id })`: `kind` is `PointerKind::Touch` for a finger and `PointerKind::Pen` for a pen, and `id` tells the fingers of a multi-touch apart (the web's `pointerType` and `pointerId`). The C API takes the same as `RfInputEvent.pointerKind` and `pointerId` on the pointer events. rf-app sends them on the web (pointer events), on Windows (`WM_POINTER` messages: every finger, and pens with their hover and barrel button), on Wayland (`wl_touch`: every finger), on X11 (XInput 2.2 touch events: every finger) and on macOS (a tablet's pen). Pens on Linux, and pressure and tilt everywhere, are not passed on yet. See [Windows](../platforms/windows.md) and [Linux](../platforms/linux.md). The plain `PointerDown`, `PointerMove` and `PointerUp` events stay the mouse.

The engine then treats a finger as a phone's browser does. Markup and CSS do not change:

- **A drag scrolls.** A finger that moves more than 10 px (`TOUCH_SLOP`) drags the scroll container under it and flings on when it lifts (it springs back or stops at the edge, as `ScrollConfig::rubber_band` says). Every scroll container takes finger drags, not only `scroll-drag: mouse` ones. The first 10 px are not scrolled, so the content does not jump when the drag starts (Chromium does the same with its 15 px).
- **It does not matter what is under the finger.** The drag can start on a button, a link, a text field, a picture, a `<video>`, a node with `on-click` or `on-press`, a card of a sideways list. The nearest container that can scroll along the drag takes it: a card of a sideways list in a page scrolls the list when the finger goes sideways, and the page when it goes up or down. The mouse is different: it drags only `scroll-drag: mouse` containers.
- **What keeps the drag for itself**, as a page does with `preventDefault` in a touch handler: `touch-action` (below), a node with `on-drag` (a slider, a number field), a `draggable` node with `drag-data`, a pan recognizer for its axis (`on-pan`, `on-swipe`), a node that the app gave the pointer to in its "press" action (`Ui::set_pointer_capture`), and a native widget that used the press (it returned `Handled::Yes`: the code editor, the node graph). A native widget that does not use the press (a video, a picture) keeps nothing.
- **`touch-action`** on the node and the nodes up to the container says which pans the container may take: `auto` and `manipulation` both, `pan-x` or `pan-y` one, `none` none (a drawing canvas). The drag then moves the container only along those axes: a page with `touch-action: pan-y` does not move sideways under a diagonal drag.
- **The axis lock.** A drag that starts mostly along one axis (at least twice as far as along the other when it passes the 10 px) scrolls only along that axis until the finger lifts, and so does its fling. A page that is pulled up does not drift sideways. A drag that starts on a diagonal moves both axes.
- **An axis with `overflow: hidden` or `clip`** in a box that scrolls along the other axis is not moved by a finger, a fling or a rubber band.
- **A touch on a list that still flings stops it**, and is not a click or a tap. The list then follows the finger at once along an axis that it scrolls. A move along another axis is a new drag: a row that swipes sideways (`on-pan`) gets its pan also when the finger came down while the list was still moving.
- **A press that becomes a scroll is cancelled**: the button loses `:active` and gets no click, and `on-release` gets "cancel" in place of "release". A drag that starts on a text field scrolls too. Plain text is not selected.
- **A tap is a click at once** (there is no wait for a double tap). The focus moves on the tap, not on the touch, so a finger that scrolls keeps the focus where it was. A tap on a text field gives it the focus and the caret; `Ui::takes_text` is then true, and the platform shows the on-screen keyboard (the web page focuses its hidden text field inside the tap's own event: browsers show the keyboard only then).
- **A long press** (0.5 s held still) sends `on-long-press`. On a node without one it is a right click: "press" and "release" actions with `PointerButton::Secondary`, which is what opens context menus. No click follows.
- **`:hover` does not stick.** A finger hovers only while it is down; when it lifts, `on-hover` gets "leave" and nothing has `:hover`. `:active` shows while it is down. A pen hovers like a mouse.
- **Two fingers** over a node with `on-pinch` or `on-rotate` pinch and turn it: the press of the first finger is cancelled, and the actions get the scale and the angle. Elsewhere the middle of the two fingers moves the press, so a two-finger pan scrolls a list or drives `on-pan`. A press that had two fingers never clicks. More fingers are tracked and ignored.
- A pen's barrel button is a plain right button press.

`Ui::press_kind` says what made the last press, `Ui::touch_count` how many fingers are down. The tests are in `crates/renderfi/src/touch_tests.rs` and `crates/renderfi/src/touch_scroll_tests.rs` (a drag from each kind of element).

A layout that must look different on a phone asks CSS, as on the web: `@media (pointer: coarse)` and `(hover: none)` hold when the main pointer is a finger, `(any-pointer: coarse)` when a touch screen is there at all. The platform says which devices there are (see [@media](css.md#media)); `ui.set_pointer_devices` sets them by hand.

### Motion values

`ui.set_motion(&MotionInfo { .. })` (C: `rfSetMotion`) moves one value of a node: its x or y offset, its scale, its turn or its opacity (`MotionChannel`). It jumps (`MotionKind::Set`, for a finger that drags), follows a spring (`Spring`, with `stiffness` and `damping`), slows down from a speed (`Decay`, a fling) or flings to the nearest of some points (`Snap`). The values are drawn on top of the node's CSS transform and opacity, and the node is hit where it is drawn. A frame of motion does no style and no layout work. `ui.motion_value(node, channel)` reads the value; with `action` set, a `motion-end` action (payload: the value) comes from the `ui.update` in which it rests (take it with `ui.take_actions()`). `ui.clear_motion(node)` puts all values of a node back at once. When the user asked for less motion, every motion jumps to its end. The curves are functions of the UI clock, like transitions.

A swipe-to-dismiss card is a few lines of app code (the [showcase](showcase.md) demo `input/swipe`):

```rust
// from: apps/showcase/src/gesture_demo.rs#swipe-card
/// A card that follows a sideways drag (`on-pan="card" gesture-axis="x"`)
/// and fades with the distance: at `away` it cannot be seen. Let go: it
/// flies away when it was thrown or pulled far enough, else it springs
/// back. The fade keeps to the distance while it flies.
fn swipe_card(ui: &mut Ui, a: &Action) {
    let away = ui.layout(a.node).map_or(300.0, |l| l.rect.width);
    let seen = |x: f32| (1.0 - x.abs() / away).max(0.0);
    let motion = |channel, kind, to: f32, velocity: f32| MotionInfo { node: a.node, channel, kind, to, velocity, ..Default::default() };
    let (x, fade) = match a.event {
        "pan-start" | "pan" => (motion(MotionChannel::TranslateX, MotionKind::Set, a.dx, 0.0), motion(MotionChannel::Opacity, MotionKind::Set, seen(a.dx), 0.0)),
        "pan-end" | "pan-cancel" => {
            // rest where a fling would: away to the left, home, or away to the right
            let from = ui.motion_value(a.node, MotionChannel::TranslateX).0;
            let to = renderfi::motion::nearest_point(&[-away, 0.0, away], from + a.vx * renderfi::motion::DECAY_TAU);
            // two equal springs: the opacity is a straight function of x on the whole way
            let rate = if to == from { 0.0 } else { (seen(to) - seen(from)) / (to - from) };
            let x = MotionInfo { action: if to == 0.0 { "" } else { "card.gone" }, ..motion(MotionChannel::TranslateX, MotionKind::Spring, to, a.vx) };
            (x, motion(MotionChannel::Opacity, MotionKind::Spring, seen(to), a.vx * rate))
        }
        _ => return,
    };
    let _ = ui.set_motion(&x).and_then(|_| ui.set_motion(&fade));
}
```

### Drag and drop inside the app

A node with `draggable="true"` and `drag-data` is a drag source. `drag-data` is a MIME type, a space and the data: `application/x-card 42`. A press on it that moves past 4 px starts a drag:

- The drop targets are the same as for drags from other apps: a node whose `on-drop` has the MIME type in `drop-accept` gets `drop-enter` and `drop-leave` while the drag is over it (and matches `:drop-target`), and `drop` with the data as its payload. One drop zone takes both.
- The source's `on-drag` (on it or above it) gets `drag-start` (payload: the data), `drag` for each move (`target`: the drop target), and `drag-end` (payload: true when a target took it) or `drag-cancel`. The source matches `:dragging`.
- A picture of the source follows the pointer above everything. `drag-preview` names another node to show (its `id`), or `none` for no picture. The picture is taken once, when the drag starts.
- A scroll container scrolls by itself while the pointer is near its edge. Escape cancels.
- When the pointer leaves the window, rf-app's `AppWindow` gives the drag to the system (`rf_app::drag_out_of_window`): the other windows of the app, and other apps, take it like any drop.
- The HTML preset maps the drag attributes of HTML: `ondragstart`, `ondrag` and `ondragend` are `on-drag`; `ondragenter`, `ondragover`, `ondragleave` and `ondrop` are `on-drop`.

```html
<box style="flex-direction: row; gap: 12; padding: 8">
  <box draggable="true" drag-data="application/x-card 42" on-drag="card.drag" style="width: 80; height: 40; background-color: #383b42"/>
  <box on-drop="column.drop" drop-accept="application/x-card" style="width: 160; height: 120; background-color: #26282d"/>
</box>
```

Lists and grids that the user reorders, with the keys too, are the [sortable](widgets.md#sortable) of rf-widgets, built on these blocks.

### Focus scopes and inert

| attribute | meaning |
|---|---|
| `inert` | The node and everything inside it get no pointer or keyboard input, cannot take the focus and are not in the accessibility tree. It still shows. Like the HTML `inert` attribute. |
| `modal` | The node is a focus scope, like a modal dialog. While it shows, Tab and Shift+Tab go round inside it, and everything outside it is inert. When it opens, it takes the focus: the first node with `autofocus`, else the scope itself or a child of it with `tabindex="-1"` (the panel of a dialog), else the first focusable node. The focus shows `:focus-visible` only when the last input was a key. |

```html
<box style="flex-direction: column; gap: 8; padding: 8">
  <box inert style="flex-direction: row; gap: 6"><button on-click="file.save"><text>Save (inert)</text></button></box>
  <box modal on-key="dialog.key" style="padding: 8; gap: 6; background-color: #26282d">
    <input id="name" text="Cube"/>
    <button on-click="dialog.ok"><text>OK</text></button>
  </box>
</box>
```

- When a `modal` node shows (it is added, or `modal` is set), the focus moves to its first focusable node, unless the app has already put it inside. When it goes away (destroyed, hidden, or `modal` unset), the focus goes back to the node that had it before.
- Only the last showing `modal` node in tree order is active (a scope in a newer top layer counts as later), so scopes stack: a dialog opened from a dialog traps the focus; closing it makes the first one active again. `ui.modal_scope()` returns the active one.
- Outside the active scope, presses hit nothing (and keep the focus), Escape dismisses only `on-dismiss` nodes inside it, and keys go to the scope's `on-key` when nothing inside has the focus.
- `ui.is_inert(node)` and `ui.in_scope(node)` tell if a node takes input. Popups opened from inside a scope must be added inside it ([rf-widgets](widgets.md) does this).
- The HTML attribute `aria-modal="true"` (the HTML preset) makes a focus scope too, but a weaker one, as in a browser: Tab stays inside, the scope takes the focus when it opens, and screen readers see only the scope. The pointer is not held: a press outside it still hits what is there (the scrim beside a drawer's panel). `:modal` does not match it. To make the outside inert, use `modal` (a `<dialog>` opened with `showModal()`), `inert`, or an element of your own that covers the page.

### The top layer

| attribute | meaning |
|---|---|
| `top-layer` | The node is drawn in the top layer, as browsers draw popovers and modal dialogs: above everything else (every `z-index`), placed against the window like `position: fixed` (also under a transform), with none of the clips, scroll offsets, transforms and opacity of the nodes above it, and hit by the pointer first. |

- The node stays where it is in the tree, so it is styled from there: selectors such as `.panel .menu` match it, and it inherits colors, fonts and variables from the nodes above it. That is the difference to moving it to the end of the root.
- Nodes in the top layer are drawn in the order they joined it (set `top-layer`, or were added with it): the newest on top.
- The actions of a node in the top layer go to its own handlers, then to the root's: a click in a list does not reach the button the list lies in.
- `ui.in_top_layer(node)` tells if a node is in the top layer. [rf-widgets](widgets.md) puts its popups, tooltips, dialogs and modal drawers there.

## Accessibility attributes

| attribute | meaning |
|---|---|
| `role` | What the node is: `button`, `text`, `heading`, `textbox`, `checkbox`, `switch`, `slider`, `spinbutton`, `combobox`, `listbox`, `option`, `list`, `listitem`, `tab`, `tablist`, `tabpanel`, `menubar`, `menu`, `menuitem`, `dialog`, `alertdialog`, `status` (a polite live message, like a toast), `alert` (an urgent one), `tooltip`, `image`, `group`, `toolbar`, `statusbar`, `splitter`, `tree`, `treeitem`, `radio`, `radiogroup`, `progressbar`, `separator`, `link`, `navigation`, `region`, `searchbox`, `terminal` (its `value-text` is the screen, its `caret-offset` the cursor), `table`, `grid`, `treegrid`, `row`, `cell`, `gridcell`, `columnheader`, `rowheader`, `math` (a formula, see [math.md](math.md)), `none`. Default `auto`: from the type and handlers. |
| `label`, `label-key` | The accessible name. |
| `value-text` | The accessible value of a slider or spin button. |
| `focusable` | Tab can reach it. |
| `level` | The level of a tree item: 1 for a top-level item. 0: not set. |
| `expanded` | `true` or `false` for an item that can open (tree items, menus). `none`: it cannot open. |
| `selected` | The item is selected (tree items, list options). |
| `active-descendant` | The `id` of the item the user is on in a list that keeps the focus elsewhere: a combo box's input sets it to the highlighted suggestion, which a screen reader then reads as focused. |
| `described-by` | The `id` of a node whose text describes this one (an error message, a hint). Screen readers read it after the name; `dump_accessibility` shows it as `description="..."`. |
| `labelled-by` | The `id` of a node whose text names this one when it has no `label`. Screen readers also learn that the other node is its label (without it, the text just before a node with a value in a row is its label). |
| `controls` | The `id`s (space separated) of the nodes this one changes: the panel of a tab, the list of a combo box. |
| `caret-offset` | The caret of a node that shows text but is not a text field (a terminal's cursor), in characters of its `value-text`. -1: none. |
| `row-count`, `col-count` | A table or grid: all its rows and columns, also those not made (a long list makes only the rows in view). -1: count the ones inside. A `tree` with `col-count` is a tree table. |
| `row-index`, `col-index` | A row or cell of a table: its row and column, from 0. -1: its place among the rows, or in its row. |
| `set-size`, `pos-in-set` | An item of a list or a group: how many items the set has (also those not made) and its place in it, from 1 (`aria-setsize`, `aria-posinset`). A [virtual list](virtual-lists.md) sets them on its rows. -1: not set. |
| `validity` | Set by form validation: `valid`, `invalid`, `user-invalid` (default `none`). CSS reads it as `:valid`, `:invalid` and `:user-invalid`. See [App kit](app-kit.md#form-validation). |

`ui.accessible_name(node)` gives the name of one node, as the tree computes it.

`ui.dump_accessibility()` shows what a screen reader sees: `button "Save" [x y w h] (click)`. It is also the best way for an AI to check a UI without pixels. A real screen reader gets the same tree: see [screen readers](app-loop.md#screen-readers).

## Modes: debug-only and editor-only

An app runs in one of three modes: `release` (for users), `debug` (for the developer) or `editor` (inside a layout editor). `ui.mode()` returns it; `ui.is_debug()` is true in debug and editor mode, `ui.is_editor()` only in the editor. The mode comes from `ui.set_mode(Mode::Editor)`, else from the environment variable `RF_MODE` (`release`, `debug` or `editor`), else from the build: debug with `cargo build`, release with `cargo build --release`.

| attribute | meaning |
|---|---|
| `debug-only` | The element is made only in debug and editor mode. |
| `editor-only` | The element is made only in editor mode. |

```html
<box style="flex-direction: column; gap: 6; padding: 8">
  <text>Shown in every mode</text>
  <box debug-only style="background-color: #442222; padding: 4"><text>frame time, node count</text></box>
  <box editor-only><text>drop a widget here</text></box>
</box>
```

- In another mode the element and everything inside it are **not made at all**: no nodes, no styles, no layout. So debug panels and editor handles cost nothing in a release build.
- Set the mode before loading markup. A later `set_mode` changes the styles, but it does not make or remove elements.
- `debug-only="false"` is the same as leaving the attribute out.
- Styles ask with [`@media (renderfi-mode: debug)`](css.md#media). A native widget asks with `cx.mode()`. From C: `rfGetMode`, `rfSetMode` and `rfWidgetGetMode`.
- In debug and editor mode the inspector is on: see [inspecting a running app](inspecting.md).

## Hot reload

`ui.reload_markup(old_root, src)` builds `src` and, if it loads, puts it in place of `old_root` (same position, same root status). On errors the old UI stays. Markup loaded with `ui.load_markup_file(path)` from a folder does this by itself when the file changes: see [files and hot reload](assets.md#hot-reload) and [the cookbook](cookbook.md#hot-reload).

## Script sections

```html
<box id="page">
  <script type="text/angelscript">
    void save() { /* ... */ }
  </script>
  <button on-click="save"><text>Save</text></button>
</box>
```

A `<script>` holds code in a script language. renderfi does not run it. It keeps the section and gives it to the script host that the app registered for the `type` ([scripting](scripting.md#script-sections-in-markup)).

- `type` is the MIME type of the language (`text/angelscript`). It is required. A type without a registered host is a load error that names the type.
- `src` takes the text from an asset file: `<script type="text/angelscript" src="page.as"/>`. The element then has no text.
- The text is kept as written. Nothing is trimmed, and entities are not decoded: `a < b` and `&` are fine inside. The text ends at `</script>`.
- A script in a document belongs to the document. A script inside `<component>` belongs to the component ([components](components.md#a-script-in-a-component)).
- An action of the document (`on-click="save"`) calls the script function of that name. If there is none, the app gets the action.
- A `<script>` in a file that `<include>` loads is not loaded.
- A document that is not trusted (`load_document`) loads no script, unless its policy allows the type ([security](../security.md)).

## The same tree in code

`Ui::add(parent, type, css)`, `add_text`, `set`, `get`, `set_style`, `append_child`, `insert_child`, `destroy` and `set_root` build the same tree. `ui.build(parent, |b| ...)` describes children with keys and updates only what changed.

```rust
// from: crates/renderfi/examples/guide_api.rs#api-tree
/// Build nodes in code. Markup does exactly this: every element is `ui.add`, every attribute is `ui.set`.
pub fn tree_in_code() {
    let mut ui = Ui::new();
    // add(parent, type, css declarations)
    let root = ui.add(None, "box", "flex-direction: column; padding: 16; gap: 8; background-color: #1d1f23").unwrap();
    let title = ui.add_text(root, "Hello renderfi", "font-size: 24; font-weight: bold").unwrap();
    let row = ui.add(Some(root), "box", "flex-direction: row; gap: 8").unwrap();
    ui.set(row, atoms::ID, "row").unwrap();
    ui.set_root(root).unwrap();

    // set(node, property, value): a &str is converted like CSS text; numbers, bools,
    // Color, Length and [f32; 4] edges are typed values
    ui.set(title, "color", "#ffa040").unwrap();
    ui.set(title, "opacity", 0.9).unwrap();
    ui.set(row, "padding", [4.0, 8.0, 4.0, 8.0]).unwrap(); // top right bottom left
    ui.set(row, "background-color", Color(0xFF2F_3238)).unwrap();
    ui.set(row, "width", Length::percent(100.0)).unwrap();
    ui.set(row, "height", Length::px(32.0)).unwrap();
    assert_eq!(ui.get(row, "height"), Ok(Value::Length(Length::px(32.0))));
    ui.set(row, "height", Value::Null).unwrap(); // Null: back to the default

    // order and removal
    let a = ui.add_text(row, "A", "").unwrap();
    let b = ui.add_text(row, "B", "").unwrap();
    ui.insert_child(row, 0, b).unwrap(); // B, A
    ui.append_child(row, b).unwrap(); // moves B to the end: A, B
    ui.destroy(a).unwrap(); // a node and its subtree; the handle stays invalid
    assert!(ui.set(a, "text", "x").is_err());
    assert_eq!(ui.find("row"), Some(row));
    ui.update(300.0, 200.0);
    assert!(ui.take_warnings().is_empty());
}
```
