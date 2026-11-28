# Porting from the web

renderfi markup looks like HTML and its CSS is a large part of the web's CSS.
This page shows how to bring a web page over, and what is different.

**renderfi follows modern HTML and CSS; legacy layout (tables, floats) maps to Grid and Flex.**

## The HTML preset

By default the element names are renderfi's own (`box`, `text`, `input`, `image`) and a box lays its children out as a flex row.
The HTML preset adds the element names of HTML, with the defaults a browser has: a `div` is a block, a `p` has margins, an `h1` is big and bold, list items have markers.

Turn it on in the markup, before the root element:

```html
<link rel="preset" href="html">
<div>
  <h1>Hello</h1>
  <p>This is <b>a page</b>.</p>
</div>
```

Or in code, before the markup is loaded: `ui.use_html_preset()`.

Without the preset nothing changes: the names are not known, and no stylesheet is added.
With it, renderfi's own elements still work, so a page can mix `div` and `box`, or use any widget.

The preset's stylesheet is the lowest one, in a layer of its own. Every rule of yours wins over it, whatever its selector.

## Side by side

A small web page:

```xml
<!DOCTYPE html>
<html>
<head>
  <title>Tasks</title>
  <style>
    body { font: 16px sans-serif; color: #222; background-color: white }
    .card { max-width: 30rem; margin: 2rem auto; padding: 1rem 1.5rem; border-radius: 8px }
    .row { display: flex; gap: 0.5rem; align-items: center }
    .row input { flex: 1 }
    li.done { text-decoration: line-through; opacity: 60% }
    button:hover { background-color: color-mix(in srgb, royalblue 20%, transparent) }
  </style>
</head>
<body>
  <div class="card">
    <h1>Tasks</h1>
    <p>Things to do <em>today</em>. See <a href="https://example.com/help">the help</a>.</p>
    <ul>
      <li class="done">Write the page</li>
      <li>Port it</li>
    </ul>
    <form class="row">
      <input type="text" placeholder="A new task">
      <button onclick="addTask()">Add</button>
    </form>
  </div>
  <script>function addTask() { /* ... */ }</script>
</body>
</html>
```

The same page for renderfi. Three things changed: the preset line is new, the `<script>` is gone, and `onclick="addTask()"` is `on-click="add-task"`, an action the app handles.

```html
<!DOCTYPE html>
<link rel="preset" href="html">
<html>
<head>
  <title>Tasks</title>
  <style>
    body { font: 16px sans-serif; color: #222; background-color: white }
    .card { max-width: 30rem; margin: 2rem auto; padding: 1rem 1.5rem; border-radius: 8px }
    .row { display: flex; gap: 0.5rem; align-items: center }
    .row input { flex: 1 }
    li.done { text-decoration: line-through; opacity: 60% }
    button:hover { background-color: color-mix(in srgb, royalblue 20%, transparent) }
  </style>
</head>
<body>
  <div class="card">
    <h1>Tasks</h1>
    <p>Things to do <em>today</em>. See <a href="https://example.com/help">the help</a>.</p>
    <ul>
      <li class="done">Write the page</li>
      <li>Port it</li>
    </ul>
    <form class="row">
      <input type="text" placeholder="A new task">
      <button on-click="add-task">Add</button>
    </form>
  </div>
</body>
</html>
```

The app loads it with `ui.load_markup(text)` and reads the actions that `ui.input(...)` returns: `add-task` when the button is clicked, `link` when the link is clicked (the target node has the `href`).

## What maps to what

| HTML | in renderfi |
|---|---|
| `div`, `section`, `header`, `footer`, `nav`, `main`, `article`, `aside`, `form`, `blockquote`, `figure`, `body`, `html` | a box with `display: block` |
| `p`, `h1` to `h6`, `pre`, `caption`, `figcaption` | a text node (a block of text) |
| `span`, `b`, `strong`, `i`, `em`, `u`, `s`, `small`, `code`, `mark`, `sub`, `sup`, `kbd`, `samp`, `del`, `ins`, `abbr`, `cite`, `q`, `time` | rich text inside a text node |
| `br` | a line break in the text |
| `a` | a text node that sits in the line; a click sends the action `link` (or the one in `on-click`); read `href` from the target |
| `img` | an `image`, with `src`, `alt`, `width`, `height` |
| `ul`, `ol`, `li` | blocks; each `li` gets a marker child of type `li-marker` (`list-style-type`: `disc`, `circle`, `square`, `decimal`, `none`, or a text in quotes) |
| `dl`, `dt`, `dd`, `hr` | blocks |
| `button` | a text node that looks like a button (or the `button` widget of rf-widgets, when widgets are on) |
| `input` | the text field; `type` can be `text`, `password`, `email`, `search`, `tel`, `url`, `number`; `value` is its text |
| `input type="checkbox"`, `"radio"`, `"range"`, `select` with `option` | the `checkbox`, `radio`, `slider` and `select` widgets of rf-widgets (see [Forms](#forms)) |
| `textarea`, `label` | the multi-line field; a text node (`for` is kept, it does nothing yet) |
| `table`, `thead`, `tbody`, `tfoot`, `tr`, `td`, `th`, `caption` | the table is a grid, the cells are its items: see below |
| `head`, `title`, `meta` | read and not shown |
| `<!DOCTYPE html>` | skipped |
| `<script>` | an error: there is no scripting. Use actions. |

`<br>`, `<img>`, `<input>`, `<hr>` and `<meta>` need no `/>` once the preset line was read.
Every other element needs its end tag (`<li>one</li>`, not `<li>one`).

### Text in blocks

In HTML text can stand anywhere. In renderfi text is in text nodes. The preset closes the gap when it loads markup:

- Text and inline elements written straight in a block (`<div>Total: <b>12</b></div>`) become one text node, so they flow in lines. A block between them splits the text in two text nodes.
- Inline elements with no text between them (`<div><span>A</span> <span>B</span></div>`) stay separate children. So a flex or grid container gets one item per element, as on the web. In a plain block they stack; put them in a `<p>` to flow them in one line.
- Rich text does not nest in the tree. `<b>bold <i>both</i></b>` becomes a `b` and an `i` side by side, and the `i` gets the look of the `b` (bold) as its style. Only the look that comes from the tag and from a `style` attribute is handed on, not what a rule gives the outer element (`.note b` styles the `b`, not the `i` inside it).
- A link (`a`), a `label` and a `button` are boxes in the line: they do not break across two lines.

Nodes made from code are not rearranged: add a `text` node for text.

### Tables

There is no table layout. The preset maps the table elements onto CSS Grid: the `table` is one grid, and its row groups (`thead`, `tbody`, `tfoot`) and rows (`tr`) have `display: contents`, so every cell is an item of the table's grid.
The preset gives each cell its place (`grid-row` and `grid-column` on the cell) by HTML's rules: row by row, a cell takes the first free column, `colspan` columns wide and `rowspan` rows tall (`rowspan="0"`: to the end of its row group). A `caption` takes the first row, as wide as the table. The places are made again when rows or cells come or go, or a `colspan` or `rowspan` changes.
All columns are equally wide (`grid-auto-columns: minmax(0, 1fr)`). For other widths give the table a template: `table { grid-template-columns: 2fr 1fr 1fr }`.
A row has the box around its cells, so `tr:hover` and a row background work. Rows are in the order of the markup (a `tfoot` written first is shown first).

Not supported: column widths from the content (the automatic table algorithm), `border-collapse`, `border-spacing`, `vertical-align` in cells, `colgroup` and `col`.
For big or editable tables use the data-grid widget ([data-grid.md](data-grid.md)).

```html
<link rel="preset" href="html">
<table>
  <tr><th>Name</th><th>Size</th><th>Kind</th></tr>
  <tr><td>readme.md</td><td>2 kB</td><td rowspan="2">text</td></tr>
  <tr><td colspan="2">No size known</td></tr>
</table>
```

### Lists

Each `li` gets a first child of type `li-marker` that shows the bullet or the number. It is made and kept right after an update in which the tree or a style changed.
Style it with `li::marker` (as on the web) or the selector `li-marker`. `list-style: none` on the list or the item removes it.
Because the marker is a child, `li > :first-child` is the marker.

## The look of a browser

The preset's sheet gives the page the look of a browser's blank page: black text on white, 16 px, blue underlined links, grey buttons.
It is the lowest sheet, so a rule of yours changes it. For the app's own theme (13 px text by default) write:

```html
<link rel="preset" href="html">
<body>
  <style>
    :root { font-size: 13px; color: #ddd; background-color: #1e1f22 }
  </style>
  <p>Light on dark, 13 px.</p>
</body>
```

The font is the app's `sans`, not a serif font as in most browsers: set `font-family` for another one.

## Forms

With rf-widgets, HTML's form controls are its widgets:

| HTML | widget |
|---|---|
| `<input type="checkbox" checked>` | `checkbox` (`checked`) |
| `<input type="radio" name="size" value="s">` | `radio`; radios with the same `name` in one `form` (or in the page) are one group: a click checks one and unchecks the others |
| `<input type="range" min="0" max="10" step="1" value="4">` | `slider` (`min`, `max`, `step`, `value`) |
| `<select><option value="a">A</option><option selected>B</option></select>` | `select` with `option` children; the `selected` option gives the select its `value` |

Register the widgets before the markup is loaded (`rf_widgets::register(&mut ui)` in Rust, then `Widgets::new` after it). Without them these elements are errors that say so.
The widgets send their actions (`on-change`) as everywhere else; forms do not submit.

## What is different from a browser

- **No JavaScript.** Elements send actions (`on-click="save"`); the app handles them in Rust, C or another language. `onclick` and other handler attributes are errors.
- **`box-sizing` is `border-box`** for every element, as in most modern stylesheets. `box-sizing: content-box` is there when a rule needs it.
- **Text is in text nodes** (see above). Inline elements do not nest, and links do not break across lines.
- **No floats and no table layout.** Use Flex and Grid.
- **`z-index`** works on every node; a positioned node without one is not lifted above later nodes. Write `z-index: 0` for that.
- **`display: contents`** keeps the box around the children, so its background and hover show (the web draws nothing for it).
- **`inherit`** takes the parent's computed value for the text properties; for others it uses what the parent declares.
- **Multi-column** breaks between children and between the lines of a text node; a box with children stays whole in one column.
- **Text selects as in a browser**, with or without the preset: the user can select text with the mouse and copy it (`user-select: none` turns it off; widget chrome such as buttons and menus is `none` by default). A `readonly` field can be selected and copied, a `disabled` one cannot; `cursor: auto` is the text cursor over text that can be selected; `::selection` and `caret-color` work. A selection covers whole text nodes between its ends, and the keyboard does not select plain text. `contenteditable` is not supported (a warning says so): use `textarea`. See [CSS](css.md#text-extras).
- **A box has one overflow mode**: the stronger of `overflow-x` and `overflow-y`.
- **`::before` and `::after`** make real child nodes (of the types `pseudo-before` and `pseudo-after`), so code that lists a node's children sees them; selectors do not count them. `content` takes strings and `attr()`; `counter()` is not supported. See [CSS](css.md#before-and-after).
- **Forms** do not submit. `input type="checkbox"`, `radio` and `range`, and `select`, are widgets of rf-widgets (see [Forms](#forms)).
- **Old HTML** is left out: `<font>`, `<center>`, `bgcolor`, `align`, quirks mode.
- **Modern CSS carries over**: nesting (`&`), `@font-face` (TTF, OTF and WOFF; not WOFF2), variable fonts, `@media (prefers-color-scheme: dark)` (the app can choose with `ui.set_color_scheme`), `@container`, `@layer`, `@scope`, grid areas and `repeat(auto-fill, ...)`, `conic-gradient`, `line-clamp`, `text-align: justify`, `::placeholder`, `::selection`, `:lang()`, `:dir()`. The warnings say what is left out.

The full list of CSS that is and is not supported is in [css.md](css.md).

## A checklist for porting a page

1. Add `<link rel="preset" href="html">` as the first line (after the doctype).
2. Remove `<script>` elements. Turn every handler into an action: `onclick="..."` becomes `on-click="name"`.
3. Close every element (`</li>`, `</p>`), and quote every attribute value.
4. Load it. The errors name the line and column and say what to write instead.
5. Call `ui.take_warnings()` after the first update: it lists every CSS property or value that was skipped.
6. Replace floats and table tricks with Flex or Grid.
7. The page looks like a browser's (16 px, black on white); set a root font size and colors for the app's theme.
