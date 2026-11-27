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
| `textarea`, `label` | the multi-line field; a text node (`for` is kept, it does nothing yet) |
| `table`, `thead`, `tbody`, `tfoot`, `tr`, `td`, `th`, `caption` | blocks, and each `tr` is a grid row: see below |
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

There is no table layout. The preset maps the table elements onto CSS Grid: every `tr` is a grid with one column per cell, all columns equally wide, and `colspan="2"` (up to 8) makes a cell span columns.
For other column widths give the rows a template: `tr { grid-template-columns: 2fr 1fr 1fr }`.

Not supported: `rowspan`, column widths from the content (the automatic table algorithm), `border-collapse`, `border-spacing`, `vertical-align` in cells.
For a table that needs these, write a CSS Grid (`display: grid` on the container, the cells as its children, `grid-row: span 2` for a tall cell). For big or editable tables use the data-grid widget ([data-grid.md](data-grid.md)).

```html
<link rel="preset" href="html">
<table>
  <tr><th>Name</th><th>Size</th><th>Kind</th></tr>
  <tr><td>readme.md</td><td>2 kB</td><td>text</td></tr>
  <tr><td colspan="2">No size known</td><td>folder</td></tr>
</table>
```

### Lists

Each `li` gets a first child of type `li-marker` that shows the bullet or the number. It is made and kept right after an update in which the tree or a style changed.
Style it with the selector `li-marker` (as `::marker` on the web). `list-style: none` on the list or the item removes it.
Because the marker is a child, `li > :first-child` is the marker.

## The look of a browser

The preset sets sizes in `em` and does not set a font size or colors: the page takes the app's theme (13 px text by default).
For the look of a browser's blank page add:

```html
<link rel="preset" href="html">
<body>
  <style>
    :root { font-size: 16px; color: black; background-color: white }
  </style>
  <p>Black on white, 16 px.</p>
</body>
```

## What is different from a browser

- **No JavaScript.** Elements send actions (`on-click="save"`); the app handles them in Rust, C or another language. `onclick` and other handler attributes are errors.
- **`box-sizing` is `border-box`** for every element, as in most modern stylesheets. `box-sizing: content-box` is there when a rule needs it.
- **Text is in text nodes** (see above). Inline elements do not nest, and links do not break across lines.
- **No floats and no table layout.** Use Flex and Grid.
- **`z-index`** works on every node; a positioned node without one is not lifted above later nodes. Write `z-index: 0` for that.
- **`inherit`** takes the parent's computed value for the text properties; for others it uses what the parent declares.
- **Multi-column** breaks only between children: a run of paragraphs flows from column to column, one long text node does not.
- **Text is not selectable by default.** Set `user-select: text` on the root (or on the parts that should select) to let the user select and copy text with the mouse. A selection covers whole text nodes between its ends, and the keyboard does not select. See [CSS](css.md#text-extras).
- **A box has one overflow mode**: the stronger of `overflow-x` and `overflow-y`.
- **`::before` and `::after`** make real child nodes (of the types `pseudo-before` and `pseudo-after`), so code that lists a node's children sees them; selectors do not count them. `content` takes strings and `attr()`; `counter()` is not supported. See [CSS](css.md#before-and-after).
- **Forms** do not submit. `input type="checkbox"`, `radio` and `range`, and `select`, are widgets of rf-widgets (`checkbox`, `radio`, `slider`, `select`).
- **Old HTML** is left out: `<font>`, `<center>`, `bgcolor`, `align`, quirks mode.

The full list of CSS that is and is not supported is in [css.md](css.md).

## A checklist for porting a page

1. Add `<link rel="preset" href="html">` as the first line (after the doctype).
2. Remove `<script>` elements. Turn every handler into an action: `onclick="..."` becomes `on-click="name"`.
3. Close every element (`</li>`, `</p>`), and quote every attribute value.
4. Load it. The errors name the line and column and say what to write instead.
5. Call `ui.take_warnings()` after the first update: it lists every CSS property or value that was skipped.
6. Replace floats and table tricks with Flex or Grid.
7. Set a root font size and colors if you want the look of a browser.
