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

To see the preset next to a browser, run web-parity (`cargo run --release -p web-parity`): one plain HTML page and its CSS file that renderfi and Chrome both open, with a section for each web behavior a port needed (containing blocks, the line strut, inline-blocks that wrap, inputs that follow the page's rules, SVG filters, the keyboard on a phone). See [apps/web-parity](../../apps/web-parity/README.md).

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
| `div`, `section`, `header`, `footer`, `nav`, `main`, `article`, `aside`, `address`, `hgroup`, `search`, `form`, `blockquote`, `figure`, `body`, `html` | a box with `display: block` (`address` is italic) |
| `p`, `h1` to `h6`, `pre`, `caption`, `figcaption` | a text node (a block of text) |
| `span`, `b`, `strong`, `i`, `em`, `u`, `s`, `small`, `code`, `mark`, `sub`, `sup`, `kbd`, `samp`, `del`, `ins`, `abbr`, `cite`, `dfn`, `var`, `q`, `time`, `data`, `bdi`, `bdo` | rich text inside a text node; they nest like the elements. A `q` gets quotation marks (`content: open-quote` and `close-quote`) |
| `ruby`, `rt`, `rp` | rich text, with no ruby layout: the `rt` follows its base text in the line, and the `rp` parentheses show, as in a browser without ruby: `漢(kan)` |
| `br` | a line break in the text |
| `wbr` | a place where a long word may break (a zero width space) |
| `a` | a text node with `display: inline`: in text it flows like a span and breaks across lines; it is one link on every line (hover, click, focus). A click (or Enter) sends the action `link` (or the one in `on-click`) with the `href` as its payload; the action's node has `target` and `rel` |
| `img` | an `image`, with `src`, `alt`, `width`, `height`. An SVG file (`logo.svg`, a `data:image/svg+xml` URL, or a file whose content starts with `<svg` or `<?xml`) is drawn as vectors. `data:` URLs (percent-encoded or base64) load like files |
| `ul`, `ol`, `menu`, `li` | blocks (`menu` is a list like `ul`; with rf-widgets, whose `menu` is a popup menu, a `<menu>` of a page is made as a `ul`); `li` has `display: list-item`, so it gets a marker child of type `li-marker` (`list-style-type`, `list-style-position`, `list-style-image`: see [Display and lists](css.md#display-and-lists)) |
| `dl`, `dt`, `dd`, `hr` | blocks |
| `button` | a box (`display: inline-block`, as in browsers; it lays out as a flex row that centers its content while its display is its own: `display: flex` or `grid` from the app makes it a plain container, as in browsers) that holds text, icons and other elements; with rf-widgets the `button` widget, built the same way. Enter or Space on a focused one clicks it. In a form it submits (see [Forms](#forms)) |
| `input` | the text field; `type` can be `text`, `password`, `email`, `search`, `tel`, `url`, `number`; `value` is its text. A bound type follows its value: `type={shown ? "text" : "password"}` shows dots while the value is `password`. A text field cannot become a checkbox, a radio, a slider, a file button or a hidden input later: that gives a warning and the field stays as it was. Without rf-widgets it looks like a browser's field (a white box, a 1px gray border, 1px 2px of padding, a 13.333px font); with rf-widgets the skin draws it. Like `textarea` and `select` it starts its text at the start (`text-align: start`), not centered by a centered column |
| `input type="checkbox"`, `"radio"`, `"range"`, `"number"`, `"date"`, `"time"`, `"color"`, `select` with `option` | widgets of rf-widgets (see [Forms](#forms)). A `select` with no `selected` option chooses its first option that is not disabled; `appearance: none` on it removes the arrow and keeps the text |
| `input type="file"`, `"hidden"` | a button that asks the app for a file dialog; a node that is not shown (see [Forms](#forms)) |
| `textarea` | the multi-line field, inline-level like a browser's. `rows` and `cols` (2 and 20 by default) are its size when CSS sets none, as in Chromium: `rows` line heights (with `line-height: normal` the font's) and `cols` times the width of `0` in its font (whole pixels) plus 15 px for a scroll bar (10 px with `scrollbar-width: thin`, none with `overflow: hidden`). They are properties of every `textarea`, also bound (`rows={n}`) |
| `label` | a text node with `display: inline`; it names its control and a click on it works the control (see [Forms](#forms)) |
| `fieldset`, `legend` | a block with a frame (role `group`); a text node that names the fieldset |
| `output` | a text node (role `status`) |
| `progress`, `meter` | the `progress` widget of rf-widgets (a meter is a bar from `min` to `max`) |
| `datalist` | the suggestions of an `<input list="id">`, which is the `combo-box` widget of rf-widgets |
| `details`, `summary` | a block that opens and closes (`open`); a click on the summary toggles it and sends `on-toggle` |
| `dialog` | the `dialog` widget of rf-widgets, or without it a box that shows while `open` is set; `modal` makes it modal (see [Dialogs](#dialogs)) |
| `picture`, `source` | the `img` inside gets the first `srcset` URL of the first `source` whose `type` can be read |
| `svg` with SVG markup inside | the `svg` node; the markup is its picture (`<svg viewBox=".."><path d=".."/></svg>`) |
| `video` | with rf-video installed (`rf_video::install`, before the preset): a player with HTML's attributes, the DOM properties as node properties and the events as actions, without sound: [Video](video.md). Without it: a placeholder that shows the `poster` (a warning says so) |
| `audio` | a placeholder; sound does not play yet (a warning says so) |
| `table`, `thead`, `tbody`, `tfoot`, `tr`, `td`, `th`, `caption` | the table is a grid, the cells are its items: see below |
| `head`, `title`, `meta`, `base` | read and not shown (`base` changes no paths: they are from the asset root) |
| `noscript`, `template`, `colgroup`, `col`, `track`, `area`, `optgroup` | not shown (`display: none`), as in a browser that runs scripts. The options of an `optgroup` are its select's options |
| `slot` | no box (`display: contents`): its children show in its place |
| `link` other than `rel="stylesheet"`, `"component"` and `"preset"` (icons, preloads, a manifest) | left out, with a warning |
| `<!DOCTYPE html>` | skipped |
| `<script>` | JavaScript does not run: the script is left out with a warning that says what to do. See [script sections and JavaScript](#script-sections-and-javascript). |
| `iframe`, `embed` | an empty box (an iframe is 300 x 150 with a 2px inset border, or its `width` and `height`), with a warning. For other documents load them as a sandboxed document ([assets](assets.md#loading-remote-ui-safely)) |
| `object` | its fallback content (the elements inside it) shows, with a warning: the resource is not loaded |
| `map` | rich text that does nothing, with a warning: image maps are not supported; put links over the image |
| `math` | MathML is the `math` widget of the crate rf-math; without it an unknown element (see below) |
| `canvas` drawing from script | the `canvas` node draws a `Drawing` from the app ([canvas](drawing.md#canvas)) |
| web components (`x-foo`, `template`, `slot`) | a custom element is an unknown element (see below); for components use renderfi's `<component>` ([components](components.md)) |

`<br>`, `<img>`, `<input>`, `<hr>`, `<meta>`, `<link>`, `<base>`, `<wbr>`, `<source>`, `<track>`, `<col>`, `<area>` and `<embed>` need no `/>` once the preset line was read; an end tag of one of them (`<img></img>`) is skipped, as in a browser.
Every other element needs its end tag (`<li>one</li>`, not `<li>one`).

### Elements that HTML does not know

An element that neither HTML nor the app defines (a custom element such as `<x-card>`, an old one such as `<center>`, a typo) does not stop the page, as in a browser (`HTMLUnknownElement`): it is an inline element, like a `span`, and the load gives a warning (`unknown element <x-card>; it is an inline element, like a span`). The first one makes a type of its name, so a rule can style it: `x-card { display: block }`. Two things differ from a browser: the white space right before and after it collapses as around a block (write `&nbsp;` for a space that must stay), and its attributes other than `data-*`, `aria-*` and the global ones are left out with a warning.

Without the preset, renderfi's own markup keeps the error for an unknown element: there a typo should stop the load.

### Text in blocks

In HTML text can stand anywhere. In renderfi text is in text nodes. The preset closes the gap when it loads markup:

- Text and inline elements written straight in a block (`<div>Total: <b>12</b></div>`) become one text node (an `anonymous-text`, the anonymous box of CSS), so they flow in lines. A block between them splits the text in two text nodes.
- Inline elements with no loose text between them (`<div><span>A</span> <span>B</span></div>`) share one line too, with the white space between them, as in CSS: `A B`. A span with no words is a box of its own, and so is a link or a label alone in a block (it is as wide as the block).
- Loose text is no element: selectors do not match it, and `:first-child`, `:nth-child()`, `+` and `~` do not count it (`<p>Total: <b>12</b></p>`: the `b` is the first child). Nor do they count the marker of a list item. RFML's `<text>` with no attributes is loose text the same way: `<text>{count}</text>` is the text node `{count}` makes. A `<text>` with a class or an id is an element, like a `span`.
- A value that comes in while the page runs (`Hello {user.name}`, `<text>{x}</text>`, the text of a row) has its spaces collapsed as text written in the page: a run of spaces is one space, and a space at the start or the end of a line shows nothing.
- A bare `<show>` or `<repeat>` (no class, id or style) stands for what it shows: its rows are part of the line around it (`<div>Total: <repeat each={parts}><b>{item.n}</b> </repeat></div>` is one line), and when it shows nothing it is nothing (no line, the margins around it collapse, no grid cell). Loose text in a `<repeat>` is part of each row.
- In a flex or grid container the anonymous text has no box (CSS blockification): each inline element is an item with its own box, and loose text is an item of its own. Texts side by side (loose text, `<text>`, values) are one item when no element is among them: `<div style="display: flex; gap: 20px"><text>+</text><text>{n}</text></div>` has one item, with no gap inside. A button is not such a container for its text while its display is its own: its text and spans flow in one line, as in a browser (`<button><b>#41</b> <span>Ada</span></button>` shows `#41 Ada`). So `width`, `height`, `margin`, `padding`, `flex`, `align-self` and grid placement work on a `span` there: `<div style="display: flex"><span style="flex: 1">a@b.c</span><button>Change</button></div>`. A text node with `display: flex` or `grid` set (a `label` or a link, say) does the same with its children: `<label style="display: grid; grid-template-columns: repeat(6, 1fr)">` with six spans has six grid items. A span among boxes (in a box, or in a `<show>` in one) is a text node of its own. A span that holds only white space there is left out, as CSS leaves out white space between items. When the container changes its `display`, its children follow.
- In a block, a span with `position: absolute` or `fixed`, or with `display: flex`, `grid` or `block`, is blockified too when it is not in a line with words (`<div class="card"><span class="corner">Season 7</span><div>...</div></div>`): it is a box of the block. A positioned one is out of the flow, as wide as its text, and placed against its containing block with `top`, `left`, `right` and `bottom`; a flex span lays out its children as items; a span made a block (`<span class="pic" style="position: relative; display: block"><span class="time" style="position: absolute; top: 0">9:30pm</span></span>`) is a block container: an absolute span in it is placed against it. In a line with words a positioned span takes no room in the line: its place there is its static position, and its insets place it against its containing block.
- An absolute box is placed against its containing block, as on the web: the nearest ancestor with a `position` other than `static` (or a `transform`), not its parent when that is an element without a `position` (a flex row, a `div`). An axis without insets keeps the static position. See [Position and stacking](css.md#position-and-stacking).
- A span with `display: flex` or `grid` in a text (`<p><span style="display: flex; justify-content: space-between">...`) is a box on a line of its own, as wide as the line (or its `width`), also when the text does not wrap (`white-space: nowrap`), and its children are its items. A span with `display: block` there is as wide as the line too. An absolute span with `inset: 0` in a text fills the box it is placed against.
- A span with `display: inline-block`, `inline-flex` or `inline-grid` in a line is one box in that line, like a picture: it is laid out on its own (as wide as its content, or its `width`), sits on the baseline (its last line's baseline) and does not break (`in <span style="display: inline-block; width: .68em">4</span> days`).
- A button, a field, a select or a picture is a box in a line also without words: alone in a block it sits at the start and is as wide as it wants (not as wide as the block), and buttons side by side share the line.
- A span with `display: block` (or `flow-root`, `list-item`) in a line with words starts a new line and ends one, as a `<br>` does: `<h1>Call tonight. <em style="display: block">Who knew?</em></h1>` has two lines. These breaks are forced, so the max-content width is the widest of the lines: in a centered flex column the `h1` is as wide as its widest line. The span has no box of its own (a background on it is drawn behind its text only).
- A `<show>` or a `<repeat>` with no `class`, `id` or `style` adds no element: text and inline elements in them are built as in the box around them, and they flow or are items as there. `list.map(...)` inside a `div` is `<div class="list"><repeat each={list}>...</repeat></div>`. With a class, an id or a style it is a real element, as a `div` around the rows would be: `<repeat class="list" each={list}>` is the list's box and `.list > li` matches its rows. See [show and repeat](markup.md#data-binding).
- Inline elements nest as they are written. `<b>bold <i>both</i></b>` is a `b` that holds a span (`bold `) and an `i`; the `i` inherits from the `b` as on the web, also what a rule gives the `b` (`.note b { color: red }` makes the `i` red too).
- A link (`a`) and a `label` have `display: inline`: in text they are pieces of it and break across lines. A link is one link on all its lines: hover, click, focus and the accessibility tree see one node. An element inside a link (`<a><b>Docs</b></a>`) is the link: a click on it sends the link's action. With another `display` (`a.btn { display: inline-block; padding: 4px 8px }`) the link is a box in the line.
- A `button` is a box in the line (`inline-block`): it does not break.
- A `button` with `display: flex`, `grid` or `block` and no `width` is as wide as its content, as HTML says, not as wide as the block: alone in a block, and on a line of its own before or after text (`<button style="display: flex">Go</button><span>after</span>`).
- Each line of text is as high as a line in the font and `line-height` of its block at least (the strut of CSS), also when all its text is in spans with a smaller font or line height: `<div style="line-height: 24px"><span style="font-size: 11px; line-height: 12px">small</span></div>` is 24 px high.
- A box inside a piece of text (`<a><svg>...</svg> Docs</a>`, `<span><img></span>`) flows where it stands.

Nodes made from code are not rearranged: add a `text` node for text.

### Tables

There is no table layout. The preset maps the table elements onto CSS Grid: the `table` is one grid, and its row groups (`thead`, `tbody`, `tfoot`) and rows (`tr`) have `display: contents-box`, so every cell is an item of the table's grid, and a row keeps the box around its cells for its background and `:hover`.
The preset gives each cell its place (`grid-row` and `grid-column` on the cell) by HTML's rules: row by row, a cell takes the first free column, `colspan` columns wide and `rowspan` rows tall (`rowspan="0"`: to the end of its row group). A `caption` takes the first row, as wide as the table. The places are made again when rows or cells come or go, or a `colspan` or `rowspan` changes.
All columns are equally wide (`grid-auto-columns: minmax(0, 1fr)`). For other widths give the table a template: `table { grid-template-columns: 2fr 1fr 1fr }`.
A row has the box around its cells, so `tr:hover` and a row background work. Rows are in the order of the markup (a `tfoot` written first is shown first).

`display: table` on the `table` element keeps it a grid. On another element (a `div`, a `span`) it is a box as wide as its content that `margin: 0 auto` centers, the way pages use it: see [Display and lists](css.md#display-and-lists).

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

Each `li` has `display: list-item` (any node can have it), so it gets a first child of type `li-marker` that shows the bullet or the number. It is made and kept right after an update in which a list item was styled or the counters changed. Nested `ul` lists get `circle`, then `square`, as in browsers.
Style it with `li::marker` (as on the web) or the selector `li-marker`. `list-style: none` on the list or the item removes it; `list-style-position: inside` puts it in the item's first text. See [Display and lists](css.md#display-and-lists).
Because the marker is a child, `li > :first-child` is the marker.

## Components

A React component becomes a `<component>`: one file for each component, with the JSX as the template. A use makes no node. The nodes of the template take the place of the use. Thus the CSS of the web app styles the inside as it does in the browser, and the web's CSS files stay as they are.

```html
<link rel="preset" href="html">
<body>
  <component name="answer-row" props="answer:record" actions="pick">
    <li class={["ans", answer.right && "ans--right"]}>
      <button class="ans-tap" on-click="@pick"><span class="ans-word">{answer.text}</span><span class="peek">{answer.share}%</span></button>
    </li>
  </component>
  <style>
    .ans-tap > :not(.peek) { position: relative }
    .quiz > .ans:first-child { margin-top: 0 }
  </style>
  <ul class="quiz">
    <repeat each={answers}><answer-row answer={item} on-pick={"quiz.pick:" + item.id}/></repeat>
  </ul>
</body>
```

| React | renderfi |
|---|---|
| `function AnswerRow({ answer, onPick })` | `<component name="answer-row" props="answer:record" actions="pick">` |
| a prop that is a text, a number or a flag | a prop with a kind: `size:int=40`, `tall:bool` |
| a prop that is an object or a row | a `record` prop. The use gives a path: `answer={item}` |
| a prop that is an array | a `list` prop, for `<repeat each={rows}>` |
| `className`, `style` and `...rest` on the root | nothing to write: these attributes of a use go to the root element |
| `children` | `<slot/>` |
| a prop that holds JSX | `<slot name="head"/>`, and the child of the use has `slot="head"` |
| `{head && <div className="top">{head}</div>}` | `<show when={slots.head}><div class="top"><slot name="head"/></div></show>` |
| a callback prop (`onPick`) | an action: `actions="pick"`, `on-click="@pick"` in the template, `on-pick=...` at the use |
| `value` with `onChange` | a `bind` prop: `props="value:bind"`, `value={bind form.name}` |
| a component that renders itself (a tree, replies) | the component uses itself in a `<repeat>` or a `<show>` |
| a web component with a shadow root | a `scoped` component |
| CSS modules, styled-components | a `<component>`. Keep the unique class names in the page's CSS. If short names must stay and they clash, use `scoped` |

The rules are in [components.md](components.md). The work on the state of a component is in [state.md](state.md).

## The look of a browser

The preset's sheet gives the page the look of a browser's blank page: black text on white, 16 px, blue underlined links, grey buttons. A button has Chromium's border, `2px outset`: it takes 2 px on each side, and while the page sets no border and no background of its own it is drawn as Chromium's theme draws it, a thin gray line at the edge. With a background or a border of the page the outset border shows, as in Chromium. In the dark color scheme (`color-scheme: dark`) a button has Chromium's dark colors: a #6b6b6b face and border and white text.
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

The background of `:root` (or of `body`, when the root has none) fills the whole window, as in a browser. The page is white when neither has a color.

A page that is taller than the window scrolls, as in a browser: the root is the viewport, `position: sticky` and `fixed` hold against the window, and `overflow` on `html` or `body` is the viewport's (`body { overflow: hidden }` stops the page). See [The page scrolls](scrolling.md#the-page-scrolls).

A page of the preset is light. Its root gets the class `light`, so the form controls of rf-widgets (checkbox, radio, select, buttons) have their light colors. For a dark page, put the class `dark` on the root, or call `skin::set_scheme(&mut ui, Scheme::Dark)`. The CSS property `color-scheme` is not supported yet.

The font is the app's `sans`, not a serif font as in most browsers: set `font-family` for another one.

### box-sizing

The preset has the `box-sizing` of a browser. The HTML elements are content boxes: `width` and `height` are the size of the content, and the padding and the border come on top. A `div` with `width: 200px; padding: 20px; border: 1px solid` is 242 px wide. As in Chromium, `button`, `select`, `meter`, `progress`, `table`, `input type="search"`, checkboxes, radio buttons and color inputs are border boxes. A text `input`, a `textarea`, `::before` and `::after` are content boxes.

One difference: an element that is a widget of rf-widgets keeps the widget's border box. That is also true for a date, time, number or range input, a file input, an input with a `list` (a combo-box) and the `dialog` widget, which are content boxes in Chromium. Give them the size you want with a rule of your own.

Most web apps start their CSS with a reset. It works as in a browser and wins over the preset:

```css
*, *::before, *::after { box-sizing: border-box }
```

renderfi's own elements (`box`, `text`, `image`, `svg`), the parts of widgets and native widgets stay border boxes, also on a page of the preset. Without the preset every node is a border box ([Sizes](css.md#sizes)).

## Forms

With rf-widgets, HTML's form controls are its widgets:

| HTML | widget |
|---|---|
| `<input type="checkbox" checked>` | `checkbox` (`checked`) |
| `<input type="radio" name="size" value="s">` | `radio`; radios with the same `name` in one `form` (or in the page) are one group: a click checks one and unchecks the others |
| `<input type="range" min="0" max="10" step="1" value="4">` | `slider` (`min`, `max`, `step`, `value`) |
| `<input type="number" min="0" max="10" step="0.5" value="2">` | `number-field` (drag or type a number) |
| `<input type="date" min=".." max=".." value="2026-11-28">` | `date-picker` (ISO dates) |
| `<input type="time" value="09:30">` | `time-picker` |
| `<input type="color" value="#3366cc">` | `color-picker` |
| `<input list="cities">` with `<datalist id="cities"><option value="Berlin"></option></datalist>` | `combo-box`; the datalist's options are its suggestions |
| `<select><option value="a">A</option><option selected>B</option></select>` | `select` with `option` children; the `selected` option gives the select its `value` |
| `<progress value="30" max="100">`, `<progress>` | `progress`; without a value it is `indeterminate` |
| `<meter min="10" max="20" low="12" high="18" optimum="19" value="15">` | `progress`, from `min` to `max`; with `low`, `high` and `optimum` its bar is green, yellow or red by the region of the value, as in Chromium |

Install the widgets before the markup is loaded (`Widgets::install(&mut ui, &WidgetsInfo::default())` in Rust). Without them the page still loads, with a warning that names the widget: checkbox, radio and range are text fields, and select, option, progress and meter are inline elements that show nothing of the control; `number` is a text field, and `date`, `time` and `color` are text fields in the ISO form with a warning that names the widget.
`datetime-local`, `month` and `week` are text fields in the ISO form (`2026-11-28T09:30`, `2026-11`, `2026-W48`) with a warning: use a date-picker and a time-picker side by side.
A date field takes its font, color and letter spacing from the page's rules, as a text field does, with tabular digits. Its padding, border and line height count as on a text field: with `padding: 12px`, a 1 px border and a 24 px line it is 52 px high (Chromium too: the date field has 1 px above and below its text), and its text starts where the padding ends.
The calendar of a date field is not part of the page, as a browser's calendar is not: it keeps the skin's font, and the page's font, letter spacing, italic and text-transform stay in the field. The same is true for the list of a combo-box (a datalist), the autofill list and the colour picker (class `ui-font`). The panel is as wide as its days, also when a page rule such as `.field > * { max-width: 220px }` finds it.
The page's selectors see these widgets as the elements the page wrote. A rule for `input` reaches every `<input>`, whatever widget shows it, and so do `input[type=date]`, `form input`, `input:focus`, `:is(input, select)` and `input::placeholder`; a `<meter>` matches `meter`. The node keeps its attributes (`type`, `name`, `placeholder`, `required`), so attribute selectors work, and `:checked`, `:disabled`, `:required`, `:placeholder-shown`, `:invalid` and `:nth-of-type()` work as on a text field (an `<input type="date">` counts among the inputs). A type selector has the same specificity, (0,0,1), for both names. The widget keeps its own name too: `date-picker` in the page or in a skin matches it. The skins' own `input` rules stay with the text field (a skin names types only: `Ui::set_types_only_stylesheet`). The page's `display` does not change the widget's inside: with `display: block` or `inline-block` the field is still a row, and it keeps its own width (a column flex box still stretches it), as in Chromium. A checkbox or a radio with `appearance: auto` is 13 x 13 and leaves out the page's border and padding, as Chromium's theme does; with `appearance: none` the page's CSS draws it. A range input is 129 x 16 with a 2 px margin, and the page's padding and border come around that; its thumb moves inside the padding (the content box), as in Chromium. A number input takes the page's font like a text input, is as wide as a text input when the page gives it no width (its step arrows are a 15 px column at the end of its content box, up over down, as Chromium's spin button; a click on its text starts typing, only the arrows step), shows its value as written (`5`, not `5.000`; `2.50`, not `2.5`) and sends it so in the form's data, keeps a typed number as typed, steps by 1 unless the page gives a `step`, and its text starts at the padding. In the dark color scheme (`color-scheme: dark` on the root) every control has the widgets' dark colors.

The focus of a date, time or number field and of a combo-box (`<input list>`) is on the element the page wrote, as in a browser. Its inner field takes the keys, but the widget has `:focus`, `:focus-visible` and `:focus-within` (its type sets `focus-host` to true), so `.text-input:focus { outline: none; box-shadow: ... }` works. The inner part (`date-input`, `combo-input`, `number-editor`, a `time-segment`) matches no `:focus` rule, so a page's `:focus-visible { box-shadow: ... }` draws no ring inside the field. With no rule of the page the skin's ring shows. The focused segment of a time field has the class `focused`.
The widgets send their actions (`on-change`) as everywhere else.
A page's CSS sizes them as in a browser: a select with `padding: 12px` is its line, its padding and its border high, as an input with the same rule (the preset sets `--rf-select-height: auto`; in an app the skin gives the select a fixed height, 22 px in the default skin). The date, time and number fields and the combo-box grow the same way (`--rf-field-height: auto`). A select, input or textarea with a percentage width (`width: 100%`) adds only its padding and border to the min-content width of its box, as in Chromium, so two `1fr` grid cells stay equal however long the options are; without a percentage a select is as wide as its longest option.

A React field is controlled: `value={draft}` with an `onChange`. In renderfi write `value={bind draft}` (or `text={bind draft}`): it binds both ways on every input type. On a text field (also `month`, `week` and `datetime-local`) it is the text. On a widget it is the widget's `value`: what the user types or picks writes the signal in the web's form, and a new value of the signal shows in the widget. A date is `YYYY-MM-DD` (typing gives the signal a date as soon as it is a whole date in range, as a browser's date input does), a time `HH:MM`, a color `#rrggbb` text. A number or a range writes a number into a signal that holds a number, and text (`"5"`, as `event.target.value` on the web) into a signal that holds text.

Other form elements:

- `<fieldset>` is a block with a frame; its `<legend>` names it for screen readers. `disabled` on it turns off what is inside.
- `<output>` is a text node with the role `status`.
- `<input type="hidden" name="token" value="..">` is not shown; its name and value are part of the form's data.
- `<input type="file" accept="image/*" multiple on-change="picked">` is a button. A click sends the action `html:file`. With rf-app, `HtmlFiles` opens the desktop's file dialog for it (with `accept` as filters) and, when the user chose, sets the input's `files` (one path per line), shows the names and returns the input's `on-change` action with the paths as payload. Without rf-app, handle `html:file` yourself and set `files`.

### Labels

`<label for="email">Email</label>` names the control with that id; a label around a control (`<label><input type="checkbox"> Remember me</label>`) names the control inside it.
A click on the label (not on the control) focuses a text field or clicks any other control (a checkbox toggles, a radio is checked, a button is pressed). Screen readers hear the label's text as the control's name (`ui.accessible_name(node)`).

### Submit and reset

A `button` in a `form` submits it, unless it has `type="button"` or an `on-click` of its own; `type="reset"` resets it. Enter in a text field of a form submits it too. As HTML's implicit submission says, a form with no submit button is submitted by Enter only when it has one field that blocks implicit submission (an `input` of a text type, `number` or a date or time type); with two such fields Enter does nothing. Enter in a number input submits too, with the number just typed; `ui.implicit_submit(field)` is this step for a widget that takes Enter itself.

- In a form of the preset these become the form's own actions. Submit sends the form's `on-submit` (default `submit`), event `"submit"`, node: the form, payload: the form's data URL-encoded (`email=a%40b.c&plan=pro`). `ui.form_data(form)` gives the same data as `(name, value)` pairs: every named field in tree order, but not disabled fields and not unchecked checkboxes and radios (a checked one sends its `value`, or `on`). Reset gives every field its first value back and sends the form's `on-reset` (default `reset`).
- The fields are checked as in a browser: `required`, `pattern`, `type="email"` and `"url"`, `min`, `max` and `step` (of numbers and dates), `minlength` and `maxlength` (only after the user typed). Every field has `:valid` or `:invalid`, and these follow the value while the user types; `:user-invalid` and `:user-valid` match once the user changed the field and left it (a checkbox, a select, a number: at once) or tried to submit. `type="email"` and `type="url"` follow HTML's rules, as Chromium does (`a@b..com` and `example.com` are wrong). A submit of a form with a wrong field sends nothing: the first wrong field gets the focus, and a bubble under it says what is wrong, in Chromium's words ("Please fill out this field."); it goes when the field changes, when the focus leaves it, or after 5 seconds (`novalidate` on the form submits anyway). The bubble is a `validation-bubble` node at the end of the root, in the top layer: style it with `validation-bubble { ... }`; a language table gives other words with the keys `rf.validity.required`, `rf.validity.email-at` ... (see html_validity.rs). Enter in a field does nothing when the form's first submit button is disabled, as in a browser. Disabled and read-only fields are not checked. The web's `setCustomValidity(message)` is `ui.set_custom_validity(field, &CustomValidity { message })` (C: `rfSetCustomValidity`): the field is wrong whatever its value (`:invalid`, a submit stops at it, and its bubble shows the message) until the app sets an empty message; `ui.custom_validity(field)` reads it.
- For messages (`Forms::error(field)`, a `field-error` node) and validators of your own, use rf-app-kit's forms: call `rf_app_kit::form::register(&mut ui)` before the markup is loaded, so `form` is its form, and pass the actions through `Forms::filter`. The rules are the same. See [App kit](app-kit.md#form-validation).

### Dialogs

`<dialog>` is the dialog widget of rf-widgets when the widgets are registered (`open`, `modal`, `title`, buttons: see [Widgets](widgets.md)). Without them it is a box in the middle of the window that shows while `open` is set.
`showModal()` is the attribute `modal` with `open`: the dialog is a focus scope (Tab stays inside, the rest of the page is inert), the page behind is dimmed, and Escape closes it and sends its `on-close` (default `close`). A press outside does not close it, as in a browser; `closedby="any"` closes it on a press outside too, and `closedby="none"` on neither. `close()` is `ui.set(dialog, "open", false)`.

`aria-modal="true"` changes the keyboard and the accessibility tree only, as in a browser: Tab stays inside, and screen readers see only the scope. The pointer still reaches the rest of the page, so a tap on a drawer's scrim beside its `aria-modal` panel closes the drawer. Only a `<dialog>` with `modal` (`showModal()`) and `inert` make the rest of the page inert.

A modal scope (`modal`, or `role="dialog" aria-modal="true"`) moves the focus into itself when it opens, for keyboard and screen reader users. Browsers do that only for `<dialog>`; an app with a `div` dialog focuses its panel from script. renderfi picks the node like this: the first node with `autofocus`, else the scope or one of its children with `tabindex="-1"` (the panel), else the first focusable node. As in browsers, `:focus-visible` matches this focus only when the last input was a key: after a click or a tap no focus ring shows. Text fields always match.

### details and summary

`<details>` shows only its `<summary>` until it is `open`. A click on the summary (or Enter on it) toggles `open` and sends the details' `on-toggle` (default `toggle`), event `"toggle"`, with the new state as payload. The summary shows a triangle (`summary::before`).

## Page rules and widget parts

A widget is made of parts. The text field of a date field is a `date-input`. The thumb of a range is a `slider-thumb`, and the arrow of a combo-box is a `combo-arrow`. Each part has a `part` attribute with its names (`input`, `thumb`, `arrow`). In a browser the page's CSS does not reach the inside of a form control. In renderfi it does: there is no wall around the parts, so a skin, an app and a port can style every piece with plain CSS. The cost: a page rule for the page's own elements can also change a part, and then the control looks wrong.

What reaches parts:

- The universal selector, alone or after a combinator: `*`, `body *`, `.app *`, the reset `*, *::before, *::after { padding: 0; border: 0 solid }`.
- A bare pseudo-class. `:hover { ... }` reaches the button of a date field and the arrow of a combo-box under the pointer. `:focus-visible { box-shadow: ... }` reaches a part that takes the focus. Before gap 592 it drew a ring inside the date field, round its inner `date-input`. Now the focus of a date, time or number field and of a combo-box is on the control, as in a browser (see [Forms](#forms)).
- An attribute selector that a part has: `[part]`, `[class]`.
- A type selector that names the type of a part: `slider-thumb`, `date-input`.

HTML names do not reach parts. `div`, `span` and `input` match what the page wrote, and a part is a renderfi node type, not an HTML element. The skins and the HTML preset are built-in sheets: they name node types only (`Ui::set_types_only_stylesheet`). Their rules style the parts on purpose.

The fixes, in the port's CSS:

```css
/* keep a rule for every node out of the parts */
*:not([part]) { margin: 0; padding: 0 }
body *:not([part]) { box-sizing: border-box }
:focus-visible:not([part]) { box-shadow: 0 0 0 2px #2563eb }
:hover:not([part]) { background-color: #f3f4f6 }
/* style a piece on purpose by its part name */
date-picker::part(input) { padding: 0 8px }
slider::part(thumb) { background-color: #2563eb }
```

`:not([part])` has the specificity of an attribute selector, (0,1,0). So `*:not([part])` is a little stronger than `*`. The names of a part are its type without the first word (`date-input` is `input`) and its classes. The inspector shows the `part` attribute of each node.

**The part report finds these rules.** Turn it on with `ui.set_part_reach_report(true)` or `RF_PART_REPORT=1`. Then every update that styles nodes checks the parts against the rules that match them. A rule of a page or app sheet that reaches a part of a built-in widget is a note, once per rule, part and widget. A note goes to the log, with the source `css`. The console of the inspector shows it, with a link to the line. The note also goes to `ui.rules_reaching_parts()`, a list of `PartReach`. Each has the selector, the sheet, the file and the line, the part, its type, the widget and the properties that the rule sets. The text of a note:

```text
app.css:12: `body * { padding: 0 }` reaches the part `input` (a date-input) of `date-picker`; add :not([part]) to keep it out, or style it on purpose as date-picker::part(input)
```

A rule that names a part on purpose is not a note: `::part()`, `[part]` in the last compound, or the type of the part. To find a state rule (`:hover`, `:focus-visible`, `:checked`), put the part in that state: hover, focus and open the controls. With the report off it does no work, so normal apps pay nothing.

In the tests of a port, rf-testkit's `assert_no_page_rules_reach_parts` fails with all the notes:

```rust
// from: crates/rf-widgets/tests/part_report.rs#part-report
    // a port's test: the report on, then each screen and its states
    t.ui.set_part_reach_report(true);
    t.frame();
    t.focus(&css("#d date-input"));
    t.frame();
    // fails with a note for each page rule that reaches a part
    assert_no_page_rules_reach_parts(&t.ui);
```

A checklist:

1. Turn on the report.
2. Load each main screen. Hover, focus and open its controls.
3. Fix each note in the port's CSS. Add `:not([part])`, or write the rule for the part on purpose by its part name.
4. Do it again until the report is empty. Then keep `assert_no_page_rules_reach_parts` in the test of the screen.

## Attributes

| HTML | in renderfi |
|---|---|
| `id`, `class`, `style` | the same. `style` takes `var()`, custom properties and the math functions; a declaration that cannot be read is left out with a warning |
| `disabled=""`, `inert="inert"` ... | the boolean attributes of HTML are true when they are there, with any of the values React writes (empty or the name) |
| a bound boolean: `disabled={busy}`, `aria-selected={on}` | what React renders. On `aria-*` and `data-*` the text `"true"` or `"false"`, so `[aria-selected="true"]` matches and `[aria-selected="false"]` matches the other side. On the boolean attributes (`disabled`, `hidden`, `open`, `required`, `readonly`, `checked` ...) the attribute is there when true and gone when false, so `[disabled]` matches only when true. A change of the value styles the node again |
| `data-*` | kept as text on any node: `ui.get(node, "data-id")`, CSS `[data-state="open"]`, `content: attr(data-label)` |
| `aria-*` | kept as written (CSS `[aria-expanded="true"]` works), and mapped: `aria-label` is `label`, `aria-labelledby` `labelled-by`, `aria-describedby` `described-by`, `aria-controls` `controls`, `aria-activedescendant` `active-descendant`, `aria-expanded` `expanded`, `aria-selected` `selected`, `aria-checked` `checked`, `aria-level` `level`; `aria-modal="true"` makes a focus scope that does not hold the pointer (see [Dialogs](#dialogs)). `aria-hidden="true"` leaves the node and what is inside it out of the accessibility tree; `aria-disabled="true"` makes it disabled for screen readers only; `aria-live="polite"` and `"assertive"` give the role `status` and `alert` |
| `role` | the role of the same name; `presentation` is `none`, `img` `image`, `main`, `banner`, `article` and the other landmarks `region`. An unknown role gives a warning |
| `title` | kept; with rf-widgets it is the tooltip |
| `hidden` | `display: none` (a rule of yours can show it again, as on the web) |
| `tabindex` | `0` and up: Tab can reach it (`focusable`); `-1`: Tab skips it, code can still focus it. A positive order is not supported (a warning): Tab follows the tree |
| `autofocus` | the node gets the focus after the first update |
| `disabled`, `readonly`, `required`, `placeholder`, `pattern`, `min`, `max`, `step` | the properties of the same name (`readonly`: the user cannot change the text) |
| `maxlength`, `minlength` | `max-length`, `min-length`, written or bound (`maxlength={n}`). As in a browser, typing and pasting stop at `maxlength` (counted in UTF-16 units); text set by code is not cut. Both are form validation rules too |
| `name`, `value`, `checked`, `selected`, `type`, `for`, `href`, `target` | as on the web (see [Forms](#forms) and the link row above) |
| `multiple` on `select` | not supported (a warning): a select holds one value; use checkboxes |
| `loading`, `decoding`, `crossorigin`, `referrerpolicy`, `rel`, `download`, `translate`, `writingsuggestions`, `virtualkeyboardpolicy`, `dirname` | kept as text (written or bound), no warning, no effect |
| the keyboard hints `type`, `inputmode`, `enterkeyhint`, `autocapitalize`, `autocorrect`, `spellcheck`, `autocomplete` | on any field, also in plain RFML: they pick the keyboard on the screen (iOS: the kind of keyboard, the Return key's label, capitals, corrections, a secure field, autofill). `Ui::text_input_hints` reads them; rf-app gives them to the window (`Window::set_text_input`). `autocomplete` and what it becomes on each system, saved logins and "Save password?" on iOS, Android and the web (keep the user name and the password in one `form`; an app that signs in without a form's submit calls `ui.finish_autofill(true)`), the desktop store and `:autofill`: [autofill.md](autofill.md) |
| any other attribute | left out with a warning that names it (an error without the preset). So is a value that cannot be read (`tabindex="x"`): a page always loads |

## What is different from a browser

- **No JavaScript.** Elements send actions (`on-click="save"`); the app handles them in Rust, C or another language. `onclick` and other handler attributes are errors. A `<script>` is a section for a script host of the app, not JavaScript for a browser: see [script sections and JavaScript](#script-sections-and-javascript).
- **Text is in text nodes** (see above). Inline elements nest and links break across lines, and the background, border, padding and margin of an inline element are drawn on each of its lines ([inline boxes](css.md#inline-boxes)). Give it `display: inline-block` for a box that does not break. A focused link shows `:focus-visible` styles of its text (color, decoration); `outline` is not drawn around its pieces.
- **No floats and no table layout.** Use Flex and Grid.
- **`z-index`** works on every node. A positioned node without one is drawn above the in-flow siblings after it, as on the web, but not above later in-flow nodes further up the tree: write `z-index: 0` for that.
- **`inherit`** takes the parent's computed value for the text properties; for others it uses what the parent declares.
- **Multi-column** breaks between children and between the lines of a text node; a box with children stays whole in one column.
- **Text selects as in a browser with the HTML preset**: the preset sets `user-select: text` on `:root`, so the user can select text with the mouse and copy it (`user-select: none` turns it off; widget chrome such as buttons and menus is `none` by default). Without the preset, selection is opt-in: set `user-select: text` where text may be selected. A `readonly` field can be selected and copied, a `disabled` one cannot; `cursor: auto` is the text cursor over text that can be selected; `::selection` and `caret-color` work. A selection covers whole text nodes between its ends, and the keyboard does not select plain text. `contenteditable` is not supported (a warning says so): use `textarea`. See [CSS](css.md#text-extras).
- **A box has one overflow mode**: the stronger of `overflow-x` and `overflow-y`.
- **`::before` and `::after`** make real child nodes (of the types `pseudo-before` and `pseudo-after`), so code that lists a node's children sees them; selectors do not count them. `content` takes strings and `attr()`; `counter()` is not supported. See [CSS](css.md#before-and-after).
- **Forms** do not go to a server. A submit is an action with the form's data; the app sends it where it wants. Validation is rf-app-kit's. Many input types are widgets of rf-widgets (see [Forms](#forms)).
- **Media**: `<video>` plays when the optional crate rf-video is installed, without sound and without controls ([Video](video.md)); else it is a placeholder (a warning says so). The web's `video.play()`, `video.currentTime = t` and `video.playbackRate = r` are the properties `paused`, `current-time` and `playback-rate`; `onTimeUpdate` and the other events are `on-timeupdate` and so on. `<audio>` does not play: play sound with rf-audio.
- **Old HTML** is left out: `<font>`, `<center>`, `<big>`, `<tt>`, `<strike>`, `<marquee>`, `bgcolor`, `align`, quirks mode. Such an element is an unknown element (an inline element), and its warning names what to write instead. `<iframe>`, `<object>` and `<embed>` show no other document: load it as a sandboxed document.
- **Modern CSS carries over**: nesting (`&`), `@font-face` (TTF, OTF and WOFF; not WOFF2), variable fonts, `@media (prefers-color-scheme: dark)` (the app can choose with `ui.set_preferred_color_scheme`), `@container`, `@layer`, `@scope`, grid areas and `repeat(auto-fill, ...)`, `conic-gradient`, `line-clamp`, `text-align: justify`, `::placeholder`, `::selection`, `:lang()`, `:dir()`. The warnings say what is left out.

The full list of CSS that is and is not supported is in [css.md](css.md).
The parity matrix [../parity.md](../parity.md) lists CSS, browser APIs and common React libraries with their state in renderfi; a test keeps it true.

## Script sections and JavaScript

renderfi has no JavaScript engine and no DOM API. A `<script>` in markup is a **script section**: text for a script host that the app registered for the section's `type` ([scripting](scripting.md#script-sections-in-markup)).

With the HTML preset, a `<script>` without a `type` is JavaScript, as on the web. So are `type="text/javascript"`, `application/javascript` and `module`. No host is registered for these types by default. The page then loads without the script, as a browser with scripts turned off, and a warning names the line and says what to do:

```html bad
<link rel="preset" href="html">
<div>
  <script>function addTask() { /* ... */ }</script>
  <p>Tasks</p>
</div>
```

```text
3:3: <script> holds JavaScript ('text/javascript') and no script host is registered for it; renderfi runs no JavaScript itself. To port a web page: move the logic to app code and send it actions with on-* attributes, or write it for a script host that is registered (<script type="text/angelscript">), or register a JavaScript host for 'text/javascript' (Ui::register_script_host, rfRegisterScriptHost in C). Now hosts are registered for: text/angelscript, text/typescript; the script is left out
```

(The last sentence lists the hosts of the app that loaded the page. This guide is checked with hosts for `text/angelscript` and `text/typescript`.)

What to do with the script of a web page, in this order:

1. **Move the logic to the app.** Most page scripts react to events and change the page. In renderfi an element sends an action (`on-click="add-task"`), and the app changes the tree or its data. Delete the `<script>`.
2. **Port it to a script host the app has.** Write the functions in that host's language, in a section with its type: `<script type="text/angelscript">`. An action calls the function of its name. The script uses the renderfi API (`ui.setProperty`, `ui.querySelector`), not `document` or `window`.
3. **Register a JavaScript host.** An app can embed a JavaScript engine and register it for `text/javascript` (`rfRegisterScriptHost`). The same page then loads and the host gets the text. The host decides which API the script sees. Web APIs (`document`, `fetch`, timers) exist only if the host makes them. The QuickJS example host does this for JavaScript and TypeScript, with `fetch`, `AbortController`, timers and typed declarations of the API: see [typescript.md](typescript.md). The logic keeps its TypeScript; it calls the renderfi API (`ui.getNodeById`, `ui.data.signal`), not `document`.

| on the web | in renderfi |
|---|---|
| `<script>` runs in the page, in the browser's JavaScript engine | a `<script type="...">` section is kept by renderfi and run by a host of the app |
| one language | any language that has a host. The `type` picks the host |
| `onclick="addTask()"` runs code | `on-click="addTask"` sends an action. A script function of that name takes it, else the app |
| `onanimationend`, React's `onAnimationEnd` and `onTransitionEnd` (and `onAnimationStart`, `onAnimationIteration`, `onAnimationCancel`, `onTransitionRun`, `onTransitionStart`, `onTransitionCancel`) | `on-animationend`, `on-transitionend` and the others: they bubble as on the web; an action carries the animation or property name (`payload`) and the elapsed time (`dx`), and a handler in braces reads `event.animationName`. Do not copy CSS durations into timers: see [animation and transition events](css.md#animation-and-transition-events) |
| `document.getElementById`, the DOM | the renderfi API of the host's binding: nodes, properties, selectors |
| a script of an `<iframe>` runs in its sandbox | a sandboxed document runs no script, unless its policy lists the type |
| `src="app.js"` from any URL | `src` is a file of the app's assets |
| `<script defer>`, `<script async>` | the same words. A host that compiles builds the section in the background while the markup shows; `defer` starts after the markup is built, in the order of the document, `async` as soon as it is built. Actions for the section wait until it runs ([compile stages](scripting.md#compile-stages-defer-and-async)) |

## A checklist for porting a page

1. Add `<link rel="preset" href="html">` as the first line (after the doctype). In such a page a brace in the text is text, as in HTML: a code sample or JSON shows as written. When the page binds data in its text (JSX's `{user.name}`), write `<link rel="preset" href="html" bindings>`: then `{...}` in text is a binding, and a brace that is text is written `&#123;`. It holds for the component files loaded after the page too. Bindings in attributes (`class={...}`, no quotes) work in both.
2. Remove `<script>` elements, or port them ([script sections and JavaScript](#script-sections-and-javascript)). Turn every handler into an action: `onclick="..."` becomes `on-click="name"`.
3. Close every element (`</li>`, `</p>`), and quote every attribute value.
4. Load it. The errors name the line and column and say what to write instead.
5. Turn on the part report (`ui.set_part_reach_report(true)`) and fix each page rule that reaches a part of a widget ([page rules and widget parts](#page-rules-and-widget-parts)).
6. Call `ui.take_warnings()` after the first update: it lists every CSS property or value that was skipped, every attribute that was left out, and the elements that are placeholders (`video`) or fallbacks (`input type="date"` without rf-widgets).
7. Replace floats and table tricks with Flex or Grid.
8. The page looks like a browser's (16 px, black on white, content boxes); set a root font size and colors for the app's theme.
9. Forms: register rf-widgets (date, time, color, number, checkbox, radio, range, select, progress) and rf-app-kit's forms (validation) before loading. Handle the form's `on-submit` action: its payload is the form's data. With rf-app, give the actions to `HtmlFiles` for file inputs.
10. Video: add rf-video and call `rf_video::install` before the preset; the `<video>` markup stays ([Video](video.md)). Turn `<audio>` into the app's own code with rf-audio.
11. React output: `className` becomes `class`, `htmlFor` becomes `for`, and `style={{...}}` becomes CSS text. JSX that the build turned into HTML is the input of this page, not the JSX.
