# CSS

renderfi follows current CSS and supports a documented subset. If you know CSS, write what you know and check this page for what is missing.
Bad input never crashes: a bad rule is skipped and reported, a bad value is reported once as a warning (`ui.take_warnings()`).

The differences from the web that matter most:

- Sizes are border-box unless `box-sizing: content-box` says otherwise ([sizes](#sizes)); the HTML elements of the HTML preset are content boxes, as in a browser.
- The default `display` is `flex` (a row). The [HTML preset](porting-from-the-web.md) gives `div`, `p` and the other HTML names their HTML defaults.
- No tables and no floats: Grid and Flex ([what is not supported](#what-is-not-supported)).
- `z-index` works on every node ([position and stacking](#position-and-stacking)).
- A column break comes between children and between the lines of a `text` node, not inside other boxes ([columns](#columns)).
- A box has one overflow mode for both directions ([shorthands](#shorthands)).
- `inherit` copies the computed value for the text properties and re-applies the parent's declared value for the rest ([keywords](#inherit-initial-unset-revert)).
- `@container` styles use the sizes of the last layout and settle in the same update ([@container](#container)).
- `::before` and `::after` are real child nodes ([generated content](#before-and-after)).

## Where CSS comes from

| source | how | strength |
|---|---|---|
| a type's default | set by the type (for example `button` is a row with `cursor: pointer`) | weakest |
| inherited value | `color`, `font-*`, `line-height`, `text-align`, `direction`, `white-space`, `text-rendering`, `cursor` come from the parent | |
| `<style>` in markup | rules for the whole UI. The sheet belongs to the root it was loaded with | |
| `<link rel="stylesheet" href="app.css"/>` in markup | a file from the [assets](assets.md), in order with the `<style>` blocks | |
| `ui.set_stylesheet(name, css)`, `ui.set_stylesheet_file(name, path)` | a named sheet. Sheets apply in the order they were first added. Setting a name again replaces the sheet and keeps its place. A sheet with a parse error changes nothing; `ui.set_stylesheet_with(&StylesheetInfo { name, css, errors: SheetErrors::KeepGoodRules, .. })` keeps the good rules instead, as a browser does, and gives the errors | |
| `style="..."`, attributes, `ui.set(...)`, `ui.set_style(...)` | set on the node itself, like an inline style | strongest |

Inside the sheets, the normal cascade applies: `!important`, then the [`@layer`](#layer), then specificity (ids, then classes/attributes/states, then types), then source order.
Values set on the node itself (inline style, attributes, code) beat all sheet rules. A `style` attribute and `ui.set_style` take `var()` like a sheet; other attributes and `ui.set` do not (see [Custom properties and var()](#custom-properties-and-var)).

`ui.set_stylesheet` returns `Err(Vec<Diagnostic>)` for a bad sheet and changes nothing. `ui.remove_stylesheet(name)` removes one.

`@import "theme.css";` (or `@import url(theme.css);`) at the top of a sheet loads that [asset file](assets.md) first: its rules come before the sheet's own, so the importing sheet wins. After the file, `layer(name)` puts its rules in that [cascade layer](#layer) (`layer` alone: a layer of their own), `supports(display: grid)` keeps them only when the condition holds (as in [@supports](#supports)), and a media list keeps them only while it holds (as in [@media](#media)): `@import url(print.css) layer(base) supports(display: grid) (min-width: 600px);`. The conditions hold for everything in the file, as in browsers: also its `@keyframes`, `@font-face`, `@property`, `@position-try`, `@counter-style` and `@custom-media` rules, and the files it imports. The media list is asked again when the window or a setting changes. A font that `@font-face` loaded stays when the conditions stop to hold (as when its sheet goes). Files that import each other are reported once and skipped. In files, problems are warnings with the file and line, and the rules that parse are used.

## Selectors

| selector | example | notes |
|---|---|---|
| type | `box`, `text`, `slider`, `mylib\:card` | the exact type name. `text` does not match `input` or `b`. A name with a package (`mylib:card`, see [components](components.md#names-for-packages)) escapes the colon |
| escapes | `.w-1\/2`, `#x\ y`, `.\31 0` | as in CSS: a backslash makes the next char part of the name, or gives a char by its hex code (`\3A ` is `:`; one space after the code ends it) |
| universal | `*` | |
| id | `#save` | the `id` property |
| class | `.card` | one name from the `class` list. Several: `.a.b` |
| attribute exists | `[disabled]` | the property is set on the node (a flag or a non-empty value) |
| attribute equals | `[role=button]`, `[axis="row"]` | matches values set on the node, not type defaults |
| attribute operators | `[href^=http]`, `[src$=".png"]`, `[class*=btn]`, `[rel~=next]`, `[lang\|=en]` | starts with, ends with, has, has the word, is it or starts with it and `-`. The flag `i` matches letters in any case: `[type=text i]` |
| `:hover` | `.btn:hover` | the pointer is over the node or a child |
| `:active` | `.btn:active` | the primary button is down on the node or a child |
| `:focus` | `input:focus` | the node has the keyboard focus (not its children) |
| `:focus-visible` | `button:focus-visible` | the node has the focus and the user should see it: the focus came from the keyboard (Tab), or from code while the last input was a key, or the node takes text. A press on a button gives `:focus` but not `:focus-visible`, and focus that code gives after a press (`ui.focus`, a modal that opens) does not either, as in browsers. Use it for focus rings |
| `:disabled` | `.btn:disabled` | `disabled` is true |
| `:checked` | `checkbox:checked` | `checked` is true |
| `:drop-target` | `.zone:drop-target` | a drag (inside the app, or from another app or window) is over the node and its `on-drop` takes it |
| `:dragging` | `.card:dragging` | the node is dragged: a pan of its `on-pan`, an `on-drag` drag, a drag of a `draggable` node with `drag-data`, or an item a [sortable](widgets.md#sortable) lifted |
| `:valid`, `:invalid` | `input:invalid` | `validity` is `valid`, or `invalid` or `user-invalid` (form validation, see [App kit](app-kit.md#form-validation)) |
| `:user-invalid` | `input:user-invalid` | `validity` is `user-invalid`: wrong after the user changed it, or after a submit |
| `:focus-within` | `.field:focus-within` | the node or a node inside it has the focus |
| `:focus-visible` | `.btn:focus-visible` | the node has the focus and should show a ring: the focus came from the keyboard, or from code after a key press, or the node is a text field |
| `:enabled` | `input:enabled` | not `:disabled` |
| `:read-write` | `input:read-write` | a text field (`input`, `textarea`) the user can change: not `readonly`, not `disabled`; also the node with `contenteditable` (not the nodes inside it) |
| `:read-only` | `input:read-only` | not `:read-write` (every other node, too) |
| `:placeholder-shown` | `input:placeholder-shown` | a field with a `placeholder` and no text |
| `:user-valid` | `input:user-valid` | `validity` is `user-valid`: right after the user changed it, or after a submit. It also matches `:valid` |
| `:required`, `:optional` | `input:required` | a control that has the property `required` (`input`, the widgets with form rules), with `required` set, or not set |
| `:indeterminate` | `checkbox:indeterminate` | `indeterminate` is set: a checkbox in the mixed state, a `progress` with no known value |
| `:in-range`, `:out-of-range` | `input:out-of-range` | a control that has a `min` (`input`, `number-field`, `slider`, `date-picker`) with a `min` or a `max`: its value (`value`, else the text) is inside, or outside. Numbers compare as numbers, dates (`2026-01-31`) as text. An empty value is in range |
| `:default` | `dialog-button:default` | `default` is set: the button of a dialog that Enter picks, a `checkbox` or `toggle` the markup marks as checked at first (`checked default`) |
| `:modal` | `dialog:modal` | `modal` is set (an open modal dialog or drawer) |
| `:popover-open` | `.menu:popover-open` | a node in the top layer that is not modal: the popups, menus and tooltips of the widgets, a dialog that is not modal. A `backdrop` is not |
| `:open` | `details:open > summary` | a node that opens and is open: `open` is set (a `details` or `dialog` of the HTML preset, a drawer, dialog or accordion section of rf-widgets), or `expanded` is true (a tree item). A widget of rf-widgets with a popup (a `select`, `combo-box`, `date-picker`, `color-picker`, `menu`, the more button of a toolbar) is `:open` while its popup shows, as a `<select>` in a browser; it also has the class `.open` and `expanded` |
| `:state(name)` | `my-toggle:state(on)` | a custom state of the node: a word of its `states` attribute. Set it from code with `ui.set_custom_state(node, "on", true)` (on the web: `ElementInternals.states`), or in markup: `<box states="on busy">`. A change restyles like an attribute |
| `:fullscreen` | `:fullscreen .bar` | never yet: the window's fullscreen state does not reach the styles |
| `:first-child`, `:last-child`, `:only-child` | `.row:last-child` | |
| `:nth-child()`, `:nth-last-child()` | `.row:nth-child(odd)`, `:nth-child(3n+1)`, `:nth-child(-n+3)`, `:nth-child(2 of .on)` | a number, `odd`, `even` or `an+b`, counted from 1; `of S` counts only the siblings `S` matches |
| `:first-of-type`, `:last-of-type`, `:only-of-type`, `:nth-of-type()`, `:nth-last-of-type()` | `text:first-of-type` | like the `child` forms, counting only siblings of the node's type |
| `:empty` | `.list:empty` | no child nodes and no text of its own, as on the web: `<span>On now</span>` is not empty, `<span></span>` is. A text field is always empty (its text is its value) |
| `:not()` | `.btn:not(.primary, :disabled)` | none of the selectors match |
| `:is()`, `:where()` | `:is(.card, .panel) > text` | one of the selectors matches; `:where()` adds no specificity |
| `:has()` | `.card:has(.error)`, `.row:has(> input:focus)`, `.title:has(+ .body)` | a node below matches (with `>`: a child; with `+` or `~`: a sibling after it). See [the cost of :has()](#what-selectors-cost) |
| `:root` | `:root { --rf-accent: red }` | the node without a parent |
| `:loading` | `image:loading` | an `image`, `svg` or `include` waits for its file ([assets](assets.md)) |
| `:host`, `:host(.x)` | `:host(.wide) .title` | in a component's `<style scoped>`: the component node ([components](components.md#scoped-style)) |
| `::part(name)` | `card::part(subtitle)` | a node inside a component with `part="name"`, styled from outside ([components](components.md#scoped-style)) |
| descendant | `.panel text` | |
| child | `.toolbar > .btn` | |
| next sibling | `.label + input` | the node right after, under the same parent |
| later sibling | `.title ~ .row` | every node after, under the same parent |
| list | `.a, .b` | |

Compound selectors combine them: `button.primary:hover`, `#save[disabled]`.
Specificity is the web's: ids, then classes, attributes and pseudo-classes, then types. `:is()`, `:not()` and `:has()` count as their most specific argument.

```css
:root { --rf-accent: #4a8cff }
box { padding: 8 }
#save { color: #ffffff }
.card { background-color: #26282d }
[disabled] { opacity: 0.45 }
[role=button] { cursor: pointer }
.btn:hover { background-color: #454953 }
.btn:active { opacity: 0.8 }
input:focus { border-color: #4a8cff }
checkbox:checked { color: #4a8cff }
input:user-invalid { border-color: #e5534b }
.row:first-child, .row:last-child { margin: 0 }
.toolbar > .btn { height: 24 }
.panel text, .panel input { color: #d8dbe0 }
.btn.primary:hover { background-color: #6aa0ff }
.label + input { margin: 0 0 0 8 }
.row:nth-child(even) { background-color: #2a2c31 }
.btn:not(.primary, :disabled):hover { opacity: 0.9 }
:is(.card, .panel) > text:first-of-type { font-weight: bold }
.field:has(input:user-invalid) { border-color: #e5534b }
.field:focus-within { border-color: #4a8cff }
[src$=".svg" i] { opacity: 0.8 }
```

### Nesting

A rule can hold rules, like in browsers (CSS Nesting). `&` is the selector of the rule around it. A nested selector without `&` is below it: `.b` means `& .b`, and `> .b` means `& > .b`.

```css
.card {
  padding: 8px;
  &:hover { background-color: #2a2d33 }
  .title { font-weight: bold }
  > .footer { opacity: 0.6 }
  .dark & { color: white }
  @media (max-width: 600px) { padding: 4px }
  @supports (display: grid) { display: grid }
}
```

- `&` counts as the most specific selector of the rule around it, as `:is()` does: in `.a, #b { .c { } }` both selectors have the specificity of `#b .c`.
- `@media`, `@supports`, `@container` and `@layer` can be inside a rule. Declarations in them belong to the rule's own selectors.
- Declarations after a nested rule keep their place: in `.a { color: red; .b { } color: blue }` the `blue` comes after the `.b` rule.
- `@media` can be inside `@media`; both must hold.
- A declaration whose value has a `{` (a custom property like `--x: { a: b }`) is read as a declaration, not as a rule.
- Nested rules cost nothing extra when the styles are worked out: each is a plain rule after the sheet is read. Where `&` is not at the start of a parent selector with combinators (`.x &` inside `.a .b`), the rule matches through `:is()`.

### What selectors cost

After a change, only the nodes that a rule can see the change from get a new style. The style index notes where the rules use each class, id, attribute and state (as Blink and WebKit do). A change then restyles:

| the class, id, attribute or state is | a change restyles |
|---|---|
| in the last compound of a rule (`.on`, `.btn:hover`) | the node itself |
| left of a space or `>` (`.on .label`, `.list > .row`) | the nodes below it that can match: only those with the rule's last id, class, tag or attribute (`.label`, `.row`), and only as deep as the `>` reach |
| left of `+` or `~` (`.on + .row`) | the siblings after it that can match |
| inside `:is()`, `:where()`, `:not()` | as if it were in the compound around it |
| inside `:has()` | the nodes above it (and before it, with `+` or `~` inside the `:has()`) that fit the compound the `:has()` is written on |
| inside `:nth-child(... of S)` | all siblings |
| in a rule with `::before`, `::after` or `::part()` | the node, its subtree and the siblings after it |

For a state (`:hover`, `:focus`, `:checked`), the rest of the compound must fit the node too. For example, `.btn:hover` restyles nothing for a box that is not a `.btn`.

A new, moved or removed child restyles its own subtree and its parent. Rules that look at positions also restyle other children:

- `:first-child`, `:last-child`: the children that became or stopped being first or last.
- `:nth-child()` and the `-of-type` forms: all children.
- `:empty`: the parent, and a node whose own text came or went.
- `:has()`: the nodes above.

A node whose inherited values (`color`, `font-*`, variables) stay the same stops the restyle. Its children keep their styles.

What this means for big UIs (`cargo run --release -p renderfi --example selector_bench`: 51,026 nodes, 2,003 rules):

- A class that no rule uses costs nothing. A class in the last compound of a rule restyles one node.
- A class that rules use left of a space restyles the nodes below that have the last class, id or tag of those rules. On the root of 50,000 nodes, `.hot .label` restyles the 10,000 labels. A rule like `.hot text` (a tag at the end) restyles every `text` below. End such rules with a class.
- `>` costs less than a space: `.list > .row` reaches only the children.
- Positions (`:first-child`, `:nth-child()`), `+` and `~` make child list changes and sibling changes cost more.
- `:has()` costs a walk up the tree for every change below. Each restyle of the node also searches below it. Write `:has()` on a narrow compound (`.card:has(.error)`, not `:has(.error)`).
- An ancestor filter (a bloom filter of the tags, ids and classes above the node) rejects descendant rules fast. For a label with no `.panel` above it, `.panel .label` is rejected at once, without a walk up the tree.
- Nodes of one type that match the same rules share their matched values and their computed style. The rows of a list keep one copy.

### ::before and ::after

`x::before` and `x::after` (also written `:before`, `:after`) put a piece of text before or after what is in a node. The `content` property says what:

| `content` | shows |
|---|---|
| `"text"`, `'text'` | the text; several strings and `attr()` in a row are joined; `\201C` is the character with that hex number |
| `attr(name)` | the value of the node's property `name` (`attr(name, "fallback")` when it is not set) |
| `counter(name)`, `counter(name, upper-roman)` | the value of a counter (see [counters](#counters)) |
| `counters(name, ".")`, `counters(name, ".", lower-alpha)` | the values of the counter and the counters of that name around it, joined: `2.1.3` |
| `open-quote`, `close-quote` | a quotation mark of `quotes` (see below) |
| `no-open-quote`, `no-close-quote` | no mark, but the depth of the quotes goes up or down |
| `url(icon.png)` | the picture at its own size, as an image in the text (see [assets](assets.md)) |
| `linear-gradient(...)` and the other gradients | a gradient of 300 x 150 px (the default size of a picture without one, as on the web) |
| `... / "text"` | after a `/`: what screen readers say in place of the content. `/ ""`: they say nothing (a drawn mark) |
| `""` | nothing, but the node is made: size it and give it a background for a drawn mark |
| `none`, `normal`, no `content` | no node |

```css
.quote::before { content: "\201C"; color: #8a8f98 }
.quote::after { content: "\201D" }
.field.required::after { content: " *"; color: #e5484d }
.badge::after { content: attr(label) }
.item::before { content: ""; width: 6px; height: 6px; border-radius: 3px; background-color: #4a8cff }
.row:hover::after { content: "open" }
.new::after { content: url(icons/star.svg) / "New" }
.fav::before { content: "\2605" / "Favorite" }
```

`open-quote` and `close-quote` show the marks of the `quotes` property (inherited): pairs of strings, the outer pair first. Each `open-quote` (and `no-open-quote`) goes one level deeper, each `close-quote` (and `no-close-quote`) one level back, in the order of the tree, as on the web: a quote inside a quote takes the second pair, deeper ones the last pair. `quotes: auto` (the default) takes the marks of the language (`lang` on the node or above it: `de` gives „ “, `fr` « », `ja` 「 」), English “ ” and ‘ ’ without one. `quotes: none` shows no marks.

```css
.quote::before { content: open-quote }
.quote::after { content: close-quote }
.article { quotes: "\201C" "\201D" "\2018" "\2019" }
.plain { quotes: none }
```

How it works, and what differs from the web:

- The generated node is a **real node**: a text node of the type `pseudo-before` or `pseudo-after`, kept as the first or the last child of the node the rule fits (on a page of the HTML preset it may stand in the line of words of that node, see below). The rule's declarations style it, and it inherits from that node like any child. Code that reads the node's children sees it (`Ui::is_generated(node)` tells); leave it alone: do not move, change or destroy it.
- **Only a selector that names it matches it**, as on the web: `.x::before` does, `.x > *`, `.x > :not(.y)`, `.x *`, `*` and a rule for the type name (`pseudo-before { ... }`) do not. For the other children it is no sibling: `:empty`, `:first-child`, `:last-child`, `:nth-child()`, `+`, `~` and `:has()` see only the other children.
- In a **box** it is one more child: a flex item in a flex box (as on the web), a block of its own in a `display: block` box (on the web it would sit in the first line). On a page of the HTML preset it sits in the line, as on the web: when a block starts with words or inline elements, an inline `::before` is a box at the start of that first line (`.item::before { content: "✓"; margin-right: 8px }` on `<div class="item">One project</div>` gives one line), and an inline `::after` ends the last line. The node is then a child of the anonymous text that holds the words (see [the HTML preset](porting-from-the-web.md)). A `::before` with `display: block`, a positioned one and one of a flex or grid box stay children of the box.
- In a **text node** it is a box in the text: `::before` stands before the node's text, `::after` after it. It is one piece: it does not break across lines.
- Text fields get none. A span (`span`, `b`, `i`, `code`) gets one too: its node is a box in the span's text, before or after its words. In a span with `display: flex` or `inline-flex` the node and the words are items: `gap` goes between them and `align-items` places the node in the line (a dot before a label: `.live::before { content: ""; width: 6px; height: 6px }`).
- With a picture in `content`, the generated node holds pieces: a `span` per run of text and an `image` per `url()` (a `box` with the gradient as its background per gradient), in order. No rule reaches these pieces (they are parts of the pseudo-element, as on the web): they inherit from the generated node. `image-set()` and `element()` in `content` make no node.

What it costs: nothing when no sheet has a `::before` or `::after` rule. With one, each update looks at the nodes it styled and asks the `::before` and `::after` rules what each should have. When a generated node is made, changed or removed, the update runs once more (at most four times in a row).

### ::first-line and ::first-letter

`x::first-line` styles the first line of the text of `x`, as it is broken for the width of the box. `x::first-letter` styles its first letter. The old form with one colon (`:first-line`) works too.

```css
.article p::first-line { font-variant-caps: small-caps; letter-spacing: 0.05em }
.intro::first-line { color: #ffffff; font-size: 18px; background-color: #303a50 }
.story::first-letter { font-size: 2.5em; color: #e5484d; font-weight: bold }
.card:hover .title::first-line { text-decoration: underline }
```

What they style:

- In a **text node**, its own first line. In a box with `display: block`, the first line of the first text in its flow: through the blocks inside it (an empty block is passed over), as on the web. A flex box or a grid has no first line, as on the web. A text field has none.
- The **first letter** is the first letter, digit or mark after the spaces at the start, with the punctuation before it and right after it: in `“Hello,”` it is `“H`. It is in the first line, so the `::first-line` rule styles it too, and its own rule wins. A box in the text before it (a picture, a `::before` node) means there is no first letter.
- The properties are the ones the web allows: the font (`font-size`, `font-weight`, `font-family`, `font-variant-*` and the others), `color`, `background-color`, `text-decoration`, `text-shadow`, `text-transform`, `letter-spacing`, `word-spacing`, `line-height`, `vertical-align` and custom properties. Other properties are left out with a warning. Of `background` only the color is drawn.
- `em`, `inherit` and `var()` read the node the rule fits. The first letter's style is made in the first line's style.
- **Spans** keep what they set themselves: a span with its own `color` keeps it on the first line, a span that takes its color from the text takes the color of the first line.

The first line breaks where its own style puts the break: a bigger font on the first line makes it hold fewer words. A new text, a new width or another rule (a class, `:hover` on the node or above it) lays the text out again with the right first line.

Where this differs from the web:

- Transitions and animations do not run on them: a new value shows at once.
- The `margin`, `padding` and `border` of `::first-letter` are not drawn (as for a span). `float` and `initial-letter` (drop caps) are missing: use a box for a drop cap.
- `::first-letter` does not reach into `::before` text, and a `text-transform` of the first line is used only where it keeps the length of the text (most Latin text).

What it costs: nothing when no sheet has such a rule. With one, each update asks the rules of the nodes it styled, and a text with a first line is laid out twice: once to find where the first line ends in its style, once with that line. Both layouts are kept in the text cache.

### Counters

CSS counters number things in the order of the tree, as on the web (CSS Lists 3). The properties are `counter-reset`, `counter-increment` and `counter-set`:

| property | what it does |
|---|---|
| `counter-reset: item`, `counter-reset: item 5 note` | starts counters at the node (at 0, or at the number). `reversed(item)` counts down: it starts at the number of items |
| `counter-increment: item`, `counter-increment: item 2` | adds to the counter (1, or the number). A counter that no node started is started here at 0 |
| `counter-set: item 10` | gives the counter a value (after the reset and the increment of the node) |

`counter(item)` and `counters(item, ".")` in the `content` of `::before` and `::after` show the values. A counter started at a node is seen by the node, its children, the nodes after it under the same parent and their children; a counter started inside another of the same name nests, and `counters()` shows all of them. The built-in counter styles are `decimal` (the default), `decimal-leading-zero`, `lower-alpha` (`lower-latin`), `upper-alpha` (`upper-latin`), `lower-roman`, `upper-roman`, `lower-greek`, `disc`, `circle`, `square`, `disclosure-open`, `disclosure-closed` and `none`; an `@counter-style` rule or `symbols()` makes more (see below).

```css
.toc { counter-reset: section }
.toc .entry { counter-increment: section }
.toc .entry::before { content: counter(section) ". " }
.toc .sub { counter-reset: section }
.toc .sub .entry::before { content: counters(section, ".") " " }
h2::before { counter-increment: chapter; content: "Chapter " counter(chapter, upper-roman) ": " }
```

A node with `display: none` does nothing to counters. The `ol` and `ul` lists of the [HTML preset](porting-from-the-web.md) count their items with the `list-item` counter: `start`, `reversed` and the `value` of a `li` work as in HTML, the markers take `list-style-type` (`decimal`, `lower-roman`, `upper-alpha` and the others above, or a string), and `li::before { content: counter(list-item) }` reads the same number.

What it costs: nothing without a sheet that names a counter and without the HTML preset. With them, the nodes that change counters or show them are kept in a list. After an update in which the tree changed or one of these nodes was styled, one walk goes over that list in tree order (its cost grows with the number of those nodes, not with the size of the tree) and the nodes whose numbers changed get their text again. No other node is styled again.

#### @counter-style

`@counter-style name { ... }` makes a counter style of your own, for `list-style-type`, `counter()` and `counters()`. The descriptors are those of CSS Counter Styles 3:

| descriptor | what it does |
|---|---|
| `system` | how the number is written: `cyclic` (the symbols one after the other, again and again), `numeric` (digits: the symbols are 0, 1, 2 ...), `alphabetic` (a, b, ..., z, aa, ab), `symbolic` (`*`, `**`, `***`), `additive` (roman numbers: the weights of `additive-symbols`), `fixed` (`fixed 3`: the symbols for 3, 4, 5 ..., then the fallback), `extends name` (the system and symbols of another style, other descriptors of its own) |
| `symbols` | the symbols: strings or names |
| `additive-symbols` | for `additive`: weights and symbols, the biggest weight first: `1000 M, 900 CM, 500 D` |
| `negative` | the text before (and after) a negative number; `-` when not set |
| `prefix`, `suffix` | the text before and after a marker (not in `counter()`); the suffix is `. ` when not set |
| `range` | the numbers the style is for: `1 10, 20 infinite`, or `auto`. Others use the fallback |
| `pad` | the least number of symbols, and the symbol that fills: `3 "0"` writes `007` |
| `fallback` | the style for the numbers this one cannot write; `decimal` when not set |
| `speak-as` | read and not used: screen readers get the text |

```css
@counter-style thumbs { system: cyclic; symbols: "\1F44D"; suffix: " " }
@counter-style paren { system: extends decimal; prefix: "("; suffix: ") " }
@counter-style dots { system: fixed; symbols: "\2680" "\2681" "\2682" "\2683" "\2684" "\2685"; suffix: " " }
.steps { list-style-type: paren }
.likes li::before { content: counter(list-item, thumbs) }
.tags { list-style-type: symbols(cyclic "*" "+") }
```

`symbols(cyclic "*" "+")` is a style without a name (its system is `cyclic`, `numeric`, `alphabetic`, `symbolic` (the default) or `fixed`; its suffix is a space). A rule for a name that is there already takes its place, also a built-in name (not `decimal`, `disc`, `square`, `circle` and the `disclosure-` ones, as on the web). A number that needs more than 64 symbols (`symbolic` and `additive` repeat them) uses the fallback. `@counter-style` must be at the top level of the sheet.

`::marker { content: ... }` takes the place of the marker of a list item: strings, `attr()` of the item, `counter()` and `counters()` (a picture alone is the marker's picture). `content: none` hides the marker; `normal` shows `list-style-type`.

```css
.faq li::marker { content: "Q" counter(list-item) ": " }
.plain li::marker { content: none }
```

Not supported: counters on the `::before` and `::after` of a text field or a span (they have none).

### More pseudo-elements and pseudo-classes

| selector | what it is |
|---|---|
| `li::marker` | the marker of a list item: the `li-marker` child the [HTML preset](porting-from-the-web.md) gives each `li`. Any property works |
| `input::placeholder` | the placeholder text of a field. It takes what `::first-line` takes, as on the web: the font, `color`, `letter-spacing`, `word-spacing`, `text-transform`, `text-decoration`, `text-shadow`, `line-height` (a `textarea` only: an input keeps its line), `background-color` (behind the line, as wide as the field), and as in Chromium `opacity` and `text-align`. What the rule does not set comes from the field. Without a color the text color is drawn faded (or `placeholder-color`). The rules of the nearest node at or above the field count, so `input::placeholder` reaches the field inside a widget. Other properties are left out with a warning. `::-webkit-input-placeholder` is the same |
| `details::details-content` | the content of a `details` of the [HTML preset](porting-from-the-web.md): its children but the first `summary`. There is no box around them: each child gets the rule, so a background or a padding is per child, not around all of them |
| `input::file-selector-button` | the button of a file input of the HTML preset: the `file-input` node itself (it is a button). `:hover`, `:active`, `:focus`, `:focus-visible` and `:focus-within` may follow it, and `::details-content` (Selectors 4) |
| `::selection` | selected text: `color` (property `selection-color`) draws it in that color, `background-color` (property `selection-background-color`) is drawn behind it; both inherited |
| `:dir(rtl)`, `:dir(ltr)` | the `dir` attribute of the node or the nearest node above it with one (ltr without one). `direction` set in CSS does not count, as on the web |
| `:lang(en, fr-CA)` | the `lang` attribute of the node or the nearest node above it is one of these, or starts with one and `-` |
| `:link`, `:any-link` | a node with an `href` (the `a` of the HTML preset) |
| `:visited` | never: an app has no history of visits |
| `:target` | the node the app named: `ui.set_target(Some(node))` (for a link with `href="#id"`: `ui.set_target(ui.find("id"))`) |
| `:exiting` | a node removed with `ui.remove(node)` that stays until its exit motion ends (only renderfi has it, see [Exit motion](#exit-motion-of-removed-nodes)) |
| `dialog::backdrop` | the `backdrop` node around a node in the top layer: it covers the window under the node. The rule matches the backdrop whose first child matches the rest of the selector. rf-widgets puts each modal dialog and modal drawer in one and dims it with `dialog::backdrop { background-color: var(--rf-backdrop) }`; with no rule a backdrop is transparent. It is a real node, so transitions, `@starting-style` and animations work on it. The popups of the widgets have none |

`::selection` rules become rules for the node itself, so they cost what a plain rule costs. A rule that mixes them with other selectors in one list is an error. `::placeholder` rules are asked for per styled node, as `::first-line` rules are; a page without them pays nothing.

**Not supported** (the rule is skipped and reported): `::spelling-error`, `::grammar-error`, `::highlight()` and other pseudo-elements, `@scope` without a selector.

`:open`, `:state()`, `::details-content` and `::file-selector-button` are in the [selectors](#selectors) table and the table above.

```css bad
.a::grammar-error { color: #ff0000 }
@import url(theme.css);
@page { margin: 1cm }
```

```text
1:3: the pseudo-element '::grammar-error' is not supported; supported: ::before, ::after, ::first-line, ::first-letter, ::marker, ::placeholder, ::selection, ::backdrop, ::details-content, ::file-selector-button, ::part(name), ::-webkit-scrollbar and its parts, ::view-transition-old(name) and the other view transition parts; the rule was skipped
3:1: unsupported at-rule '@page' was skipped; supported: @media, @keyframes, @import, @layer, @supports, @container, @property, @font-face, @scope, @starting-style, @position-try, @counter-style, @custom-media; there is no printing: leave it out
```

## Properties

Every property has a type, a default and flags. All can be set from CSS, from attributes and from code.
Values that are not valid for the property are a warning: `CSS: width: 2em: expected a length value, got string`.

### Layout

| property | values | default |
|---|---|---|
| `display` | `flex`, `block`, `grid`, `none`, `inline`, `inline-block`, `inline-flex`, `inline-grid`, `flow-root`, `list-item`, `contents`, `table` and `inline-table` (a box as wide as its content, no table layout), and the two-word forms like `block flow-root` (see [Display and lists](#display-and-lists)) | `flex` |
| `list-style-type`, `list-style-position`, `list-style-image`, `list-style` | the marker of a list item (see [Display and lists](#display-and-lists)); inherited | `disc`, `outside`, `none` |
| `position` | `relative`, `absolute`, `fixed`, `sticky`, `static` (see [Position and stacking](#position-and-stacking)) | `relative` |
| `left`, `top`, `right`, `bottom` | length, also with `anchor()` and `anchor-size()` (see [Anchor positioning](#anchor-positioning)) | `auto` |
| `container-type` | `normal`, `inline-size`, `size`: a container for [`@container`](#container) rules; `scroll-state`: a scroll container for `scroll-state()` queries | `normal` |
| `container-name` | names for `@container name (...)`, space separated | empty |
| `contain` | `none`, or some of `size`, `inline-size`, `layout`, `paint`, `style`, or `strict`, `content` (see [Containment](#containment)) | `none` |
| `content-visibility` | `visible`, `auto`, `hidden`: what is inside a node out of view is not laid out or drawn (see [Containment](#containment)) | `visible` |
| `contain-intrinsic-size` | `none`, one length or a width and a height, with `auto` before them to keep the last size | `none` |
| `width`, `height`, `min-width`, `min-height`, `max-width`, `max-height` | length, or `min-content`, `max-content`, `fit-content` (see [Sizes](#sizes)) | `auto` |
| `box-sizing` | `border-box`, `content-box` | `border-box` |
| `aspect-ratio` | `auto`, a number, `16 / 9` | `auto` |
| `margin`, `padding` | edges: 1 to 4 numbers (top right bottom left) | `0` |
| `margin-inline-start`, `margin-inline-end`, `padding-inline-start`, `padding-inline-end`, `inset-inline-start`, `inset-inline-end` | length. One side of `margin`, `padding` or the insets (`left`, `right`): the side where text starts (left, or right with `direction: rtl`) or ends. `auto` means not set. See [Right to left](#right-to-left) | `auto` |
| `flex-direction` | `row`, `column`, `row-reverse`, `column-reverse` | `row` |
| `flex-wrap` | `nowrap`, `wrap`, `wrap-reverse` | `nowrap` |
| `justify-content` | `normal`, `flex-start` (`start`, `left`), `flex-end` (`end`, `right`), `center`, `space-between`, `space-around`, `space-evenly`, `stretch`. In a flex box `normal` and `stretch` are `flex-start`; in a grid they stretch the `auto` columns to fill it, and `start` does not, as in CSS | `normal` |
| `align-items` | `stretch`, `flex-start`, `flex-end`, `center`, `baseline` | `stretch` |
| `align-self` | `auto`, `stretch`, `flex-start`, `flex-end`, `center`, `baseline`, `anchor-center` (see [Anchor positioning](#anchor-positioning)); the web's `start`, `end`, `self-start`, `self-end`, `last baseline`, `safe end`, `unsafe end` too. An absolutely positioned box with `top` and `bottom` and an `auto` height is as high as its content and aligned between them (not with `auto` or `stretch`); a box larger than that room stays in its containing block when it can (`safe`: at the start, `unsafe`: where it is aligned) | `auto` |
| `order` | whole number | `0` |
| `align-content` | `stretch`, `flex-start`, `flex-end`, `center`, `space-between`, `space-around` | `stretch` |
| `flex-grow`, `flex-shrink` | number | `0`, `1` |
| `flex-basis` | length | `auto` |
| `gap` | one number (rows and columns) | `0` |
| `grid-template-columns`, `grid-template-rows` | track list text | none |
| `grid-template-areas` | quoted rows of area names (see [Grid](#grid)) | none |
| `grid-auto-columns`, `grid-auto-rows` | one track | `auto` |
| `grid-auto-flow` | `row`, `column`, `row dense`, `column dense`, `dense` (renderfi also reads `row-dense` and `column-dense`) | `row` |
| `grid-column`, `grid-row` | placement text | `auto` |
| `grid-row-start`, `grid-row-end`, `grid-column-start`, `grid-column-end` | one line: `2`, `-1`, `span 2`, `auto` | not set |
| `justify-items` | `stretch`, `flex-start`, `flex-end`, `center` | `stretch` |
| `justify-self` | `auto`, `stretch`, `flex-start`, `flex-end`, `center`, `anchor-center`; the web's `start`, `end`, `self-start`, `self-end`, `left`, `right`, `baseline`, `last baseline`, `safe end`, `unsafe end` too. On an absolutely positioned box with `left` and `right`, as `align-self` with `top` and `bottom`. On a block in a block with an `auto` width, the block is as wide as its content and placed across its parent (auto margins win; a block wider than its parent starts at the start unless `unsafe`) | `auto` |
| `overflow`, `overflow-x`, `overflow-y` | `visible`, `hidden`, `scroll`, `auto`, `clip` | `visible` |
| `overflow-clip-margin` | a length, after `padding-box`, `border-box` or `content-box`: how far `clip` still draws outside the box (see [Position and stacking](#position-and-stacking)) | `0px` |
| `box-decoration-break` | `slice`, `clone`: the box of a span broken across lines (see [Inline boxes](#inline-boxes)) | `slice` |
| `field-sizing` | `fixed`, `content`: an `input` or `textarea` as large as its text (see [Sizes](#sizes)) | `fixed` |
| `interpolate-size` | `numeric-only`, `allow-keywords`: read; sizes animate to and from `auto` in any case | `numeric-only` |
| `vertical-align` | `baseline`, `middle`, `top`, `bottom`, `sub`, `super`, `text-top`, `text-bottom`, a length or a percentage of the line height (for a box or a span inside a `text`; see [Text extras](#text-extras)) | `baseline` |

### Paint

| property | values | default |
|---|---|---|
| `background-color` | color | transparent |
| `background-gradient-to` | renderfi's short form of a vertical gradient; write `background-image: linear-gradient(top, bottom)` instead. With a color, the background is a vertical gradient from `background-color` (top) to this color (bottom). `transparent` (or any color with no alpha) fades the top color out. `none` turns the gradient off | none |
| `background-image` | layers separated by commas: `linear-gradient(...)`, `radial-gradient(...)`, their `repeating-` forms, `url(name)`, or `none` (see [Backgrounds](#backgrounds)) | none |
| `background-size` | per layer: `auto`, `cover`, `contain`, or a width and a height | `auto` |
| `background-position` | per layer: one or two of `left`, `center`, `right`, `top`, `bottom`, a length or a percentage | the top left corner |
| `background-repeat` | per layer: `repeat`, `no-repeat`, `repeat-x`, `repeat-y`, `space`, `round`, or two words (across, down) | `repeat` |
| `background-clip`, `background-origin` | per layer: `border-box`, `padding-box`, `content-box` (and `text` for the clip) | `border-box`, `padding-box` |
| `background` | shorthand: a color, or layers with an image, a place `/` a size and a repeat | |
| `border-width` | number (all four sides). In a stylesheet, two to four numbers set the sides | `0` |
| `border-color` | color. In a stylesheet, two to four colors set the sides | `currentColor`: the text color. `border: 2px solid` without a color sets it too |
| `border-style` | `solid`, `dashed`, `dotted`, `double`, `groove`, `ridge`, `inset`, `outset`, `none`, `hidden`. In a stylesheet, two to four values set the sides | `solid` |
| `border-top-width`, `border-right-width`, `border-bottom-width`, `border-left-width` | a length in px, or `auto` (the value of `border-width`) | `auto` |
| `border-top-style`, `border-right-style`, `border-bottom-style`, `border-left-style` | `solid`, `dashed`, `dotted`, `none`, or `auto` (the value of `border-style`) | `auto` |
| `border-top-color`, `border-right-color`, `border-bottom-color`, `border-left-color` | color (`currentColor` too), or empty (the value of `border-color`) | empty |
| `border`, `border-top`, `border-right`, `border-bottom`, `border-left` | shorthand: a width, a style and a color in any order (see [Borders and outlines](#borders-and-outlines)) | |
| `border-radius` | one number. In a stylesheet also two to four numbers, and `a / b` for corners that are part of an ellipse. It rounds the picture of an `image` too, with no `overflow` (an avatar: `border-radius: 50%`), by the curves of its content box | `0` |
| `border-top-left-radius`, `border-top-right-radius`, `border-bottom-right-radius`, `border-bottom-left-radius` | one length (a circle) or two (across, down), or empty (the value of `border-radius`) | empty |
| `outline-width` | number | `0` |
| `outline-style` | `none`, `solid`, `dashed`, `dotted` | `none` |
| `outline-color` | color. Fully transparent means the text color | the text color |
| `outline-offset` | number: the gap between the box and the outline. Negative: inside | `0` |
| `outline` | shorthand: a width, a style and a color in any order | |
| `box-shadow` | shadows separated by commas: `[inset] x y [blur [spread]] [color]`, or `none` (see [Box shadow](#box-shadow)) | none |
| `opacity` | number 0 to 1. A node with more than one child fades as one picture (see [Effects](#effects)) | `1` |
| `visibility` | `visible`, `hidden`, `collapse` (inherited) | `visible` |
| `z-index` | a whole number, or `auto` (see [Position and stacking](#position-and-stacking)) | `auto` |
| `filter` | functions such as `blur(4px)`, `saturate(1.8)`, `drop-shadow(...)`, or `none` (see [Effects](#effects)) | none |
| `backdrop-filter` | the same functions, for what is behind the node | none |
| `material`, `glass-refraction`, `glass-edge`, `glass-profile`, `glass-thickness`, `glass-depth`, `glass-shadow`, `glass-dispersion`, `glass-highlight`, `glass-light-angle`, `glass-light-elevation`, `glass-tint`, `glass-adapt`, `glass-shade`, `glass-glow`, `glass-presence`, `glass-spill`, `glass-merge` | the glass material. Only in renderfi (see [Liquid glass](#liquid-glass)) | `none` |
| `mix-blend-mode` | `normal`, `multiply`, `screen`, `overlay`, `darken`, `lighten`, `color-dodge`, `color-burn`, `hard-light`, `soft-light`, `difference`, `exclusion`, `hue`, `saturation`, `color`, `luminosity`, `plus-lighter` | `normal` |
| `background-attachment` | `scroll`, `fixed`, `local`, one per layer (see [Backgrounds](#backgrounds)) | `scroll` |
| `background-blend-mode` | a blend mode per layer | `normal` |
| `isolation` | `auto`, `isolate`: a stacking context and a group for the blend modes inside (see [Effects](#effects)) | `auto` |
| `object-fit` | `fill`, `contain`, `cover`, `none`, `scale-down`: how an image's picture fills its box. Not set: the `fit` attribute (see [drawing](drawing.md#image)) | `fill` |
| `object-position` | like `background-position`: where the picture sits in the box | the center |
| `image-rendering` | `auto`, `smooth`, `high-quality`, `crisp-edges`, `pixelated` (inherited). The last two take the nearest pixel | `auto` |
| `mask-image` | mask layers separated by commas: `linear-gradient(...)`, `radial-gradient(...)`, `conic-gradient(...)`, `url(name)`, or `none` | none |
| `mask-size`, `mask-position`, `mask-repeat` | like `background-size`, `background-position`, `background-repeat` (`repeat`, `no-repeat`, `repeat-x`, `repeat-y`, `space`, `round`), one per layer | `auto`, top left, `repeat` |
| `mask-clip`, `mask-origin` | `border-box`, `padding-box`, `content-box` (`fill-box` is the content box, `stroke-box` and `view-box` the border box); `mask-clip` also takes `no-clip`. One per layer | `border-box` |
| `mask-composite` | `add`, `subtract`, `intersect`, `exclude`, one per layer (see [Effects](#effects)) | `add` |
| `mask-mode` | `match-source`, `alpha`, `luminance`, one per layer | `match-source` |
| `mask-border-source`, `mask-border-slice`, `mask-border-width`, `mask-border-outset`, `mask-border-repeat`, `mask-border-mode` | like the `border-image-` properties (see [Effects](#effects)) | `none` |
| `clip-path` | `inset(...)`, `rect(...)`, `xywh(...)`, `circle(...)`, `ellipse(...)`, `polygon(...)`, `path(...)`, `shape(...)`, each with an optional box; a box alone; `url(#id)`; or `none` (see [Effects](#effects)) | none |
| `will-change` | `transform`, `opacity`, `filter` (a comma list), or `auto` | `auto` |
| `transform` | up to six functions such as `translate`, `rotate`, `scale`, `skew`, `matrix`, `rotateY`, `translateZ`, `perspective`, or `none` (see [Transform](#transform) and [3D transforms](#3d-transforms)) | none |
| `translate`, `rotate`, `scale` | one transform each: `10px 20%`, `45deg` or `y 30deg`, `1.2` or `1 2`, or `none`. Applied before `transform` (see [Transform](#transform)) | none |
| `transform-origin` | one or two of `left`, `center`, `right`, `top`, `bottom`, a length or a percentage, then an optional z length | the center |
| `transform-box` | `view-box`, `border-box`, `stroke-box` (the border box), `content-box`, `fill-box` (the content box): the box of `transform-origin` and of the percentages of `transform` (see [Transform](#transform)) | `view-box` |
| `fill`, `stroke` | `none`, a color, `currentColor`, `url(#id)` of a gradient or pattern of the picture with an optional fallback color; inherited (see [SVG paint](#svg-paint)) | the picture's own |
| `stroke-width`, `stroke-dashoffset` | a length in the picture's units (px or a number), or a percentage; inherited | the picture's own |
| `stroke-linecap`, `stroke-linejoin`, `stroke-miterlimit` | `butt`, `round`, `square`; `miter`, `round`, `bevel`; a number of 1 or more; inherited | the picture's own |
| `stroke-dasharray` | `none`, or lengths separated by spaces or commas; inherited | the picture's own |
| `stroke-opacity`, `fill-opacity` | 0 to 1 or a percentage; inherited | the picture's own |
| `fill-rule`, `paint-order` | `nonzero`, `evenodd`; `normal` or `stroke` first; inherited | the picture's own |
| `perspective` | a length, or `none` (see [3D transforms](#3d-transforms)) | none |
| `perspective-origin` | one or two of `left`, `center`, `right`, `top`, `bottom`, a length or a percentage | the center |
| `transform-style` | `flat`, `preserve-3d` | `flat` |
| `backface-visibility` | `visible`, `hidden` | `visible` |

### Text

| property | values | default | inherited |
|---|---|---|---|
| `color` | color | `#e6e6e6` | yes |
| `font-size` | number (pixels) | `13` | yes |
| `font-weight` | `normal` (400), `bold` (700), or a whole number from `1` to `1000` (see [Fonts, emoji and other scripts](#fonts-emoji-and-other-scripts) and [variable fonts](#variable-fonts)) | `normal` | yes |
| `text-shadow` | shadows separated by commas (any number): `x y [blur] [color]`, or `none` | none | yes |
| `font-style` | `normal`, `italic`, `oblique` | `normal` | yes |
| `font-family` | a list of families: `sans`, `mono`, or names like `"Noto Serif", serif` (see [Fonts, emoji and other scripts](#fonts-emoji-and-other-scripts)) | `sans` | yes |
| `line-height` | a multiple of `font-size`, like `1.25`, a length (`20px`), or `normal`: the height the font asks for (its ascent, descent and line gap, each rounded to whole pixels, as in browsers). As in Chrome, the ascent and descent are whole pixels and the space above the text is half of what the line adds, rounded down to a whole pixel (the rest goes below), so the baseline is a whole number of pixels under the top of the line | `1.25` (the HTML preset: `normal`) | yes |
| `text-align` | `start`, `center`, `end`, `left`, `right`, `justify`. `start` is left, or right for right-to-left text | `start` | yes |
| `direction` | `ltr`, `rtl` (see [Right to left](#right-to-left)) | `ltr` | yes |
| `unicode-bidi` | `normal`, `embed`, `isolate`, `bidi-override`, `plaintext` (for the text of a text node) | `normal` | no |
| `white-space` | `normal` (wrap to the width), `nowrap` (one line), `pre` (break only at line breaks in the text; in a `textarea` it also keeps each line on one line), `pre-wrap`, `pre-line`, `break-spaces`, or the two longhands' words (`preserve nowrap`). The shorthand of `white-space-collapse` and `text-wrap-mode` (see [Text extras](#text-extras)) | `normal` | yes |
| `white-space-collapse` | `collapse`, `preserve`, `preserve-breaks`, `preserve-spaces`, `break-spaces` (text nodes keep their spaces and line breaks with every value; `break-spaces` makes spaces at the end of a line wrap) | `collapse` | yes |
| `text-wrap-mode` | `wrap`, `nowrap` | `wrap` | yes |
| `text-wrap-style` | `auto`, `balance`, `pretty`, `stable` | `auto` | yes |
| `text-align-last` | `auto`, `start`, `end`, `left`, `right`, `center`, `justify`, `match-parent`: the last line of a paragraph | `auto` | yes |
| `line-break` | `auto`, `loose`, `normal`, `strict`, `anywhere` | `auto` | yes |
| `hyphenate-character` | `auto` (a hyphen), or a quoted text of one to four characters, like `"="` or `"\2010"` | `auto` | yes |
| `text-box-trim` | `none`, `trim-start`, `trim-end`, `trim-both` (on a text node) | `none` | no |
| `text-box-edge` | `auto`, or one or two of `text`, `cap`, `ex` (above) and `text`, `alphabetic` (below) | `auto` | no |
| `text-box` | the shorthand of `text-box-trim` and `text-box-edge`: `normal`, `trim-both cap alphabetic` | `normal` | no |
| `text-decoration-line` | `none`, or one or more of `underline`, `overline`, `line-through` | `none` | yes |
| `text-decoration-style` | `solid`, `double`, `dotted`, `dashed`, `wavy` | `solid` | yes |
| `text-decoration-color` | color | `currentcolor` | yes |
| `text-decoration-thickness` | `auto`, `from-font`, a length, a percentage of the font size | `auto` | yes |
| `text-underline-offset` | `auto`, `from-font`, a length, a percentage of the font size | `auto` | yes |
| `text-underline-position` | `auto`, `from-font`, `under` (`left` and `right` are read as `auto`) | `auto` | yes |
| `text-decoration-skip-ink` | `auto`, `none`, `all`: gaps in an underline or overline where letters cross it (see [Text extras](#text-extras)) | `auto` | yes |
| `text-overflow` | `clip`, `ellipsis` | `clip` | no |
| `text-transform` | `none`, `uppercase`, `lowercase`, `capitalize` | `none` | yes |
| `word-break` | `normal`, `break-all`, `keep-all`, `break-word` | `normal` | yes |
| `overflow-wrap` (old name: `word-wrap`) | `normal`, `break-word`, `anywhere` | `normal` (a textarea: `break-word`) | yes |
| `text-indent` | a length, or a percentage of the text's width | `0` | yes |
| `font-variant-numeric` | `normal`, or words: `lining-nums`, `oldstyle-nums`, `proportional-nums`, `tabular-nums`, `diagonal-fractions`, `stacked-fractions`, `ordinal`, `slashed-zero` | `normal` | yes |
| `font-variant-east-asian` | `normal`, or words: `jis78`, `jis83`, `jis90`, `jis04`, `simplified`, `traditional`, `full-width`, `proportional-width`, `ruby` | `normal` | yes |
| `font-variant-alternates` | `normal`, `historical-forms` | `normal` | yes |
| `font-variant-position` | `normal`, `sub`, `super` | `normal` | yes |
| `font-synthesis` | `none`, or the kinds that may be made: `weight`, `style`, `small-caps` (`position` is read). The shorthand of `font-synthesis-weight`, `font-synthesis-style` and `font-synthesis-small-caps` (each `auto` or `none`) | `weight style small-caps` | yes |
| `font-optical-sizing` | `auto`, `none` | `auto` | yes |
| `font-variant-caps` | `normal`, `small-caps`, `all-small-caps`, `petite-caps`, `all-petite-caps`, `unicase`, `titling-caps` | `normal` | yes |
| `font-variant` | the shorthand of the six `font-variant-*` properties | `normal` | yes |
| `font-kerning` | `auto`, `normal`, `none` | `auto` | yes |
| `font-stretch` (also `font-width`) | `normal`, a keyword from `ultra-condensed` to `ultra-expanded`, a percentage | `normal` | yes |
| `tab-size` | a number of spaces, or a length | `8` | yes |
| `font-variant-ligatures` | `normal`, `none`, or words: `common-ligatures`, `discretionary-ligatures`, `historical-ligatures`, `contextual` and their `no-` forms | `normal` | yes |
| `font-variation-settings` | `normal`, or axes: `"wght" 650, "wdth" 80` | `normal` | yes |
| `font-feature-settings` | `normal`, or features: `"liga" 0, "tnum", "salt" 2` | `normal` | yes |
| `word-spacing` | a length | `0` | yes |
| `line-clamp` (also `-webkit-line-clamp`) | `none`, or a whole number of lines | `none` | no |
| `hyphens` | `manual`, `none`, `auto` (English words, with the Cargo feature `hyphenation`) | `manual` | yes |
| `text-wrap` | `wrap`, `nowrap`, `balance`, `pretty`, `stable`, or a mode and a style (`nowrap balance`): the shorthand of `text-wrap-mode` and `text-wrap-style` | `wrap` | yes |
| `placeholder-color` | color of the placeholder text; a `::placeholder` rule that sets `color` wins | transparent: the text color, faded | yes |
| `selection-color`, `selection-background-color` | color (the same as `::selection { color; background-color }`, which is the form to write) | transparent | yes |
| `caret-color` | `auto`, a color, `transparent` (hides the caret): the caret of a text field and of the code editor | `auto`: the text color | yes |
| `lang` | a language code, like `en` or `fr-CA` (for `:lang()`) | empty | the attribute is read from above |
| `font-smoothing`, `-webkit-font-smoothing` | `auto`, `antialiased`, `subpixel-antialiased`, `none` (the web's names for `font-smooth`, see [Crisp text](#crisp-text)) | `auto` | yes |
| `font-smooth` | `auto`, `subpixel`, `grayscale`, `none` (renderfi's own names for the same) | `auto` | yes |
| `text-rendering` | `auto`, `optimizeLegibility`, `geometricPrecision`, `optimizeSpeed` (spelled exactly like this) | `auto` | yes |

### Identity, input and motion

| property | values | default |
|---|---|---|
| `id`, `class` | text | empty |
| `dir` | `auto` (no effect), `ltr`, `rtl`: sets `direction` for the node and all below it, like the HTML attribute | `auto` |
| `cursor` | every CSS cursor keyword (inherited): `default`, `pointer`, `text`, `move`, `grab`, `grabbing`, `not-allowed`, `crosshair`, `ew-resize`, `ns-resize`, `nwse-resize`, `nesw-resize`, `col-resize`, `row-resize`, `help`, `wait`, `zoom-in` ... A keyword the platform has no cursor for shows the nearest one (`col-resize` the horizontal arrows, `wait` the default arrow); `rf_app::cursor_for` has the table. `auto`: the text cursor over text that can be selected and over text fields, else the arrow | `auto` |
| `pointer-events` | `auto`, `none` (the node and its children ignore the pointer; a child with `pointer-events: auto` takes it again, as on the web). `disabled` and `inert` switch the pointer off for everything below, whatever `pointer-events` says | `auto` |
| `user-select` | `auto`, `text`, `none`, `all`, `contain` (inherited): who can select the text of text nodes with the mouse (see "Selecting text" in [Text extras](#text-extras)). `auto` at the top is `none`: selection is opt-in (`user-select: text` turns it on; the HTML preset sets `text` on `:root`, as browsers do); widget chrome is `none`. Text fields always select | `auto` |
| `draggable` | true or false: a press on the node (or below it) starts a drag and no text selection, like the HTML attribute | false |
| `disabled`, `checked` | true or false | false |
| `focusable` | true or false | false |
| `transition` | see below | none |
| `transition-property`, `transition-duration`, `transition-timing-function`, `transition-delay`, `transition-behavior` | comma lists (see [Transitions](#transitions)) | not set |
| `animation` | see below | none |
| `animation-name`, `animation-duration`, `animation-timing-function`, `animation-delay`, `animation-iteration-count`, `animation-direction`, `animation-fill-mode`, `animation-play-state` | comma lists (see [Keyframes and animation](#keyframes-and-animation)) | not set |
| `view-transition-name` | a name, or `none` (see [View transitions](#view-transitions)) | none |

### Scrolling

| property | values | default |
|---|---|---|
| `scroll-behavior` | `auto`, `smooth` (programmatic scrolls glide) | `auto` |
| `overscroll-behavior` | `auto`, `contain`, `none` (chaining to the parent and the rubber band); two values: x, then y | `auto` |
| `overscroll-behavior-x`, `overscroll-behavior-y` | the same for one axis (also `-inline` and `-block`) | `auto` |
| `overflow-anchor` | `auto`, `none`. `auto`: when rows of a [virtual list](virtual-lists.md) above the view change their size or come and go, the scroll offset moves with them, so the view stays on what it showed (scroll anchoring) | `auto` |
| `scroll-snap-type` | `none`, or `x`, `y`, `both`, then `mandatory` or `proximity` | `none` |
| `scroll-snap-align` | `none`, `start`, `center`, `end` (one or two values) | `none` |
| `scroll-padding` | edges: 1 to 4 numbers | `0` |
| `scroll-padding-top`, `scroll-padding-right`, `scroll-padding-bottom`, `scroll-padding-left` | one side of `scroll-padding` | `0` |
| `scroll-padding-inline-start`, `scroll-padding-inline-end` | the side where text starts or ends (left or right by `direction`). The shorthands `scroll-padding-inline` and `scroll-padding-block`, and `scroll-padding-block-start` and `-block-end` (top and bottom), work too | `auto` (not set) |
| `scroll-margin` | edges on an item: scrolling to it keeps that much room around it, and its snap area grows by it | `0` |
| `scroll-margin-top`, `scroll-margin-right`, `scroll-margin-bottom`, `scroll-margin-left` | one side of `scroll-margin` | `0` |
| `scroll-margin-inline-start`, `scroll-margin-inline-end` | the side where text starts or ends; also `scroll-margin-inline`, `scroll-margin-block`, `scroll-margin-block-start`, `scroll-margin-block-end` | `auto` (not set) |
| `scroll-snap-stop` | `normal`, `always` (a fling stops at this item) | `normal` |
| `scrollbar-width` | `auto`, `thin`, `none` (no bar, but it still scrolls) | `auto` |
| `scrollbar-color` | `auto`, or two colors: the thumb, then the track. Inherited | `auto` |
| `scroll-drag` | `none`, `mouse` (a mouse drag scrolls the container, and it flings on) | `none` |
| `scrollbar-gutter` | `auto`, `stable`, `stable both-edges` (room for the scroll bar as padding, so the bar never covers content) | `auto` |
| `touch-action` | `auto`, `none`, `pan-x`, `pan-y`, `pan-x pan-y`, `manipulation` (the pans a scroll container may take from a drag that starts on the node: a mouse drag of a `scroll-drag` container, a finger on a touch screen) | `auto` |

They are explained in [Scrolling](scrolling.md).

The handler properties (`on-click` ...) and the accessibility properties (`role`, `label` ...) are in [markup](markup.md#events-and-actions).

## Value forms

| form | where | examples |
|---|---|---|
| number | lengths, floats | `8`, `8px`, `0.5`, `1.5em`, `50%` (for `opacity`, `font-size`, `line-height`) |
| length | sizes and insets | `auto`, `120`, `120px`, `50%`, `-4px`, `2em`, `1.5rem`, `10vw`, `100dvh`, `2lh`, `calc(100% - 2rem)`, `min(100%, 40rem)`, `clamp(1rem, 2.5vw, 2rem)`, `round(33%, 8px)`, `env(safe-area-inset-top)` |
| edges | `margin`, `padding` | `8`, `4 8`, `4 8 2`, `4 8 2 1` |
| color | colors | `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb(255, 128, 0)`, `rgba(0, 0, 0, 0.4)`, `rgb(0 128 255 / 50%)`, `hsl(210 50% 40%)`, `hsla()`, `hwb(120 20% 40%)`, `lab(50 20 20)`, `lch(54 107 41)`, `oklch(0.63 0.26 29)`, `oklab(0.63 0.22 0.13)`, `color(display-p3 1 0.5 0)`, `color-mix(in oklab, red 30%, blue)`, `light-dark(black, white)`, `rgb(from red r g b / 50%)`, `transparent`, `currentColor`, and every CSS color name (`navy`, `rebeccapurple` ...) |
| keyword | enums | `column`, `space-between` |
| `var()` | any value | `var(--rf-accent)`, `var(--rf-accent, #4a8cff)` |

A bare number is pixels (logical pixels, the same on every screen). Percent is of the containing block.
The other units are the web's:

| unit | means |
|---|---|
| `em` | the node's font size (for `font-size` itself: the parent's) |
| `rem` | the root node's font size |
| `vw`, `vh` | 1% of the window's width, height |
| `vmin`, `vmax` | 1% of the window's smaller, larger side |
| `svh`, `lvh`, `dvh`, `svw`, `lvw`, `dvw`, `svmin` ... `dvmax` | the same as `vh`, `vw`, `vmin` and `vmax`: a window has no browser bars that come and go, so the small, large and dynamic viewports are one |
| `vi`, `vb` (and `svi` ... `dvb`) | the same as `vw` and `vh`: the inline axis is always horizontal |
| `ch`, `ex` | the advance of "0" and the x-height of the node's font (half an em when the font has none) |
| `cap` | the height of the capitals (0.7 em when the font does not say); `ic`: the advance of "水" (one em when the font has none) |
| `lh` | the node's line height (for `line-height` itself: the parent's) |
| `rlh` | the root node's line height |
| `cqw`, `cqh`, `cqi`, `cqb`, `cqmin`, `cqmax` | 1% of the nearest container (see [@container](#container)) |

These units become pixels when the style is computed, so layout pays nothing for them.
A stylesheet that uses `vw`, `vh`, `vmin` or `vmax` (in any form) makes a window resize restyle every node (as a media query that changes does); without them a resize restyles only the root.
On the web build the canvas has the size of the visible page, so the viewport units measure what a browser calls the dynamic viewport.

`env(name)` and `env(name, fallback)` give a value that the platform reports: a length, or an angle for the tilt. `safe-area-inset-top`, `-right`, `-bottom` and `-left` are the parts of the window that a notch, round corners or a home bar cover; they are 0 on a desktop window. `titlebar-area-x`, `-y`, `-width` and `-height` are the title bar area of a window whose content goes under its title bar; while there is none, `env()` gives the fallback (0 without one). `keyboard-inset-top`, `-right`, `-bottom`, `-left`, `-width` and `-height` are the box the keyboard on the screen covers (the web's VirtualKeyboard API: the edges and the size of its box); they are 0 while no such keyboard shows (iOS, Android and the web build report it; see [the keyboard on the screen](#the-keyboard-on-the-screen)). `device-tilt-x` and `device-tilt-y` are angles: the tilt of a phone or a tablet ([the device's tilt](#the-devices-tilt)). A name that renderfi does not know gives the fallback; without a fallback the value is an error. `env()` goes in every length, also inside `calc()`, `min()`, `max()` and `clamp()`.
The host sets the values with `ui.set_css_env(CssEnv { safe_area, titlebar_area, keyboard, device_tilt, .. })` (C: `rfSetCssEnv` with an `RfCssEnvInfo`). rf-app's window sets the safe area and the keyboard's box from the platform (`Window::safe_area`, `Window::keyboard_rect`): the web build reads the browser's own `env(safe-area-inset-*)`, and a desktop window has none. A change styles again only the nodes whose styles read `env()`.

```css
.toolbar {
  padding-top: env(safe-area-inset-top);
  padding-left: max(env(safe-area-inset-left), 12px);
  height: calc(44px + env(safe-area-inset-top));
}
.titlebar { height: env(titlebar-area-height, 32px) }
```

### The device's tilt

`env(device-tilt-x)` and `env(device-tilt-y)` are the tilt of the device in degrees, from -90 to 90 (`deg` angles: they go in `rotate`, `transform`, `glass-light-angle`, `hue-rotate()` and every other angle; `calc(env(device-tilt-x) / 1deg * 1px)` makes a length of it).

- **The axes** are those of the screen as the UI is shown: x goes to the right, y goes up, and z comes out of the screen toward the user. They turn with the screen when the device turns to landscape.
- **`device-tilt-x`** is the turn around the x axis. It grows when the top edge of the screen comes toward the user (and the bottom edge goes away).
- **`device-tilt-y`** is the turn around the y axis. It grows when the right edge goes away from the user (and the left edge comes toward the user).
- **The neutral pose** (0, 0) is the pose the device had when the sensor started: when the first style began to read the tilt, or when the app came back to the screen. Only where the screen faces counts: a turn in the screen's own plane is no tilt. Past 90 degrees the value stays at 90 (or -90).
- **No sensor**: on a desktop, in a browser without `DeviceOrientationEvent`, and before the first reading, `env()` gives its fallback (`env(device-tilt-x, 10deg)`), or `0deg` without one.
- **Reduced motion**: when the user asks for reduced motion, both values are 0 (not the fallback), and the sensor does not run.

The values are smoothed (a low-pass filter with a time constant of 0.08 s), change at most 30 times a second, and a change of less than 0.1 degree is no change. A new value styles again only the nodes whose styles read it; a device that lies still costs nothing.

The sensor runs only while a computed style reads `env(device-tilt-*)` and the window is shown: it costs battery. rf-app starts and stops it (`Ui::device_tilt_wanted`, `Platform::want_device_tilt`). The sensors are iOS Core Motion (the device's attitude), Android the game rotation vector, and the web `deviceorientation` events; iOS Safari sends these only after the user allowed them, and the page asks at the first tap after a style reads the tilt (see [the web](../platforms/web.md), "The device's tilt"). A host with its own window gives the readings with `ui.set_device_tilt(Some([x, y]))` (or `CssEnv::device_tilt`; C: `hasDeviceTilt`, `deviceTiltX`, `deviceTiltY` of `RfCssEnvInfo`) and runs the sensor while `ui.device_tilt_wanted()` (C: `rfGetDeviceTiltWanted`) is true. A test does the same, or injects readings into the headless platform (`Platform::inject_device_tilt`).

`env()` is put in where the style is computed, as `var()` is, so the tilt goes in any property. A node whose style reads it gets a style of its own (not one shared with alike nodes). It does not work inside `@keyframes`.

```css
/* a card that leans with the device */
.card { transform: perspective(600px) rotateX(env(device-tilt-x)) rotateY(env(device-tilt-y)) }
/* a light that moves with it */
.panel { glass-light-angle: calc(-45deg + env(device-tilt-y) * 2) }
```

### The keyboard on the screen

On a phone or a tablet the keyboard on the screen covers the lower part of the window, as in a browser: the layout keeps its size, and renderfi scrolls the focused field above the keyboard.

- When the keyboard shows or changes its height, and when the focus moves to another node while it is up, the scroll containers around the focused node scroll it so that its bottom is `KEYBOARD_MARGIN` (12 px) above the keyboard's top, or its `scroll-margin-bottom` when that is larger. The innermost container scrolls first. A node that shows already does not move. The top of a node that is taller than the room stays in view.
- The scroll is decided against the layout at the end of the keyboard's slide, where `env(keyboard-inset-*)` has its final value. A field in a box that stands on the keyboard (`position: fixed; bottom: env(keyboard-inset-height)`, the pattern of the web's VirtualKeyboard API) is lifted by that box and is not scrolled as well. The same holds when the keyboard hides.
- A scroll container moves the field, never a fixed box. A fixed box (a sheet, a drawer, a bar at the bottom) follows the keyboard only when its `bottom` reads `env(keyboard-inset-height)`: bind it so. A fixed drawer with a scroll container of its own scrolls the field inside that container. A field in a fixed box with neither stays where it is, under the keyboard (a browser pans its visual viewport there; renderfi does not).
- A field low in a short page cannot scroll up. Then the scroll container that the keyboard covers gets room past its end, as in iOS Safari. When the keyboard hides, that container scrolls back to its real end, and the room goes with it. Other scroll positions stay where they are when the keyboard hides.
- The scroll moves with the keyboard's own slide: the same time and curve, from the same frame. `env(keyboard-inset-*)` follows the slide frame by frame. The host tells the slide in `CssEnv::keyboard_slide` (`KeyboardSlide { seconds, curve }`, a cubic Bézier; C: `keyboardSlideSeconds`, `keyboardSlideCurve` of `RfCssEnvInfo`). With 0 seconds the keyboard jumps, and the scroll is a plain smooth scroll. rf-app passes what the platform tells (`Window::keyboard_slide`): iOS gives the time and the curve of its keyboard notification; Android gives the time of its insets animation; the web gives no time, so it slides 0.25 s with ease-out. With reduced motion nothing slides.
- `ui.keyboard_top()` is the keyboard's top where it comes to rest (`None` without a keyboard).

The web build reports the keyboard too: Chrome's VirtualKeyboard API (the page sets `overlaysContent`, so the page keeps its size), or the visual viewport of Safari.

`currentColor` is the node's text color (for `color` itself: the parent's).

`line-height: 1.4` is a multiple of the font size; `line-height: 20px` is 20 pixels.

Sizes are **border-box** by default: `width`, `min-*`, `max-*` and `flex-basis` include padding and border, as if every sheet began with `* { box-sizing: border-box }`.
This is not the web's default (`content-box`), but it is what nearly every web page sets. The HTML elements of the HTML preset have the browser's default instead ([box-sizing](porting-from-the-web.md#box-sizing)). See [Sizes](#sizes) for `box-sizing: content-box`.
The root fills the window unless it is sized.

```css
.values {
  width: 240;
  height: 50%;
  min-width: 120px;
  max-width: calc(100% - 24px);
  margin: 4 8;
  padding: 4 8 12 8;
  background-color: rgba(0, 0, 0, 0.4);
  border-width: 1;
  border-color: #4a8cff80;
  border-radius: 6;
  color: rgb(255 128 0 / 50%);
  opacity: 0.8;
  font-size: 14;
  font-weight: bold;
  line-height: 1.4;
  gap: 8;
}
```

### Colors

renderfi reads the color functions of CSS Color 4 and 5. Every color becomes a straight-alpha sRGB color (0xAARRGGBB) when the style is computed: the screen gets sRGB.

| function | channels | 100% is |
|---|---|---|
| `rgb(r g b [/ a])`, `rgba()` | 0 to 255 | 255 |
| `hsl(h s l)`, `hwb(h w b)` | a hue, then 0 to 100 | 100 |
| `lab(l a b)` | lightness 0 to 100, a and b about -125 to 125 (CIE Lab, D50 white) | 100 for l, 125 for a and b |
| `lch(l c h)` | lightness, chroma 0 to about 150, a hue | 100 for l, 150 for c |
| `oklab(l a b)` | lightness 0 to 1, a and b about -0.4 to 0.4 | 1 for l, 0.4 for a and b |
| `oklch(l c h)` | lightness 0 to 1, chroma 0 to about 0.4, a hue | 1 for l, 0.4 for c |
| `color(<space> r g b)` | `srgb`, `srgb-linear`, `display-p3`, `a98-rgb`, `prophoto-rgb`, `rec2020`: 0 to 1; `xyz`, `xyz-d50`, `xyz-d65`: x y z | 1 |

A hue is a number of degrees or an angle (`120deg`, `0.5turn`, `2rad`, `100grad`). A channel can be `none`: it counts as 0, and in `color-mix()` it takes the other color's value. The alpha after `/` is a number from 0 to 1 or a percentage. `lab()` and `lch()` use the D50 white; they reach sRGB through the Bradford step to D65, as CSS Color 4 says.

A color outside sRGB (`color(display-p3 1 0 0)`, `oklch(0.7 0.4 150)`, a large `lab()` a or b) is gamut mapped as CSS Color 4 says: in OkLCh the chroma goes down, with the lightness and the hue kept, until the color fits or the cut color is near enough (deltaE OK below 0.02). Browsers on an sRGB screen often cut each channel instead, so a very saturated color can differ a little from a browser.

**Relative colors.** `rgb(from <color> r g b)`, `hsl(from <color> h s l)`, `hwb(from <color> h w b)`, `lab(from <color> l a b)`, `lch(from <color> l c h)`, `oklab(from <color> l a b)`, `oklch(from <color> l c h)` and `color(from <color> <space> r g b)` (`x y z` for the XYZ spaces) take the channels of a color in that space. Each channel keyword is a number, so you can do math on it with `calc()`, `min()`, `max()`, `clamp()` and the other math functions ([calc()](#calc)); `alpha` is the alpha. Without `/ alpha` the alpha of the origin stays.

```css
:root { --brand: #3366cc }
.lighter { background-color: oklch(from var(--brand) calc(l + 0.1) c h) }
.faded   { color: rgb(from currentColor r g b / 50%) }
.turned  { border-color: hsl(from #336699 calc(h + 180) s l) }
```

The origin can be any color: a name, `var()`, another function or `currentColor`. A color that reads `currentColor` is kept as text and read again when the node's style is computed (with the node's `color`), the same way `light-dark()` is.

`color-mix([in <space>,] color [p%], color [p%])` mixes in `srgb`, `srgb-linear`, `display-p3`, `a98-rgb`, `prophoto-rgb`, `rec2020`, `lab`, `lch`, `oklab`, `oklch`, `xyz`, `xyz-d50`, `xyz-d65`, `hsl` or `hwb`, as CSS Color 5 says: with premultiplied alpha, and the shorter way round the hue unless `longer hue`, `increasing hue` or `decreasing hue` follows the space (`in oklch longer hue`). Without `in <space>` it mixes in `oklab`. A gray has no hue: it takes the other color's. Shares that add up to more than 100% are scaled down; less than 100% makes the result more transparent.

### light-dark() and color-scheme

`light-dark(<light color>, <dark color>)` is one of two colors, by the node's used color scheme. It works in every color property and in `var()` values.

```css
:root { color-scheme: light dark }
.card {
  color: light-dark(#1d2330, #e8ebf2);
  background-color: light-dark(white, #1b1f27);
  border-color: light-dark(rgb(0 0 0 / 15%), rgb(255 255 255 / 15%));
}
.always-dark { color-scheme: dark }
```

The used color scheme comes from `color-scheme` (inherited):

| `color-scheme` | the side of `light-dark()` |
|---|---|
| `light`, `only light` | light |
| `dark`, `only dark` | dark |
| `light dark`, `normal` (the default) | the app's color scheme: [`Ui::preferred_color_scheme`](../../crates/renderfi/src/lib.rs), the one `@media (prefers-color-scheme)` sees (`Ui::set_system_color_scheme`, `Ui::set_preferred_color_scheme`, `rfSetPreferredColorScheme`) |

On the web, `normal` is the light side until a page says it supports dark. In renderfi `normal` follows the app's scheme, as the built-in widgets do. Write `color-scheme: light` on the root to keep a page light.

`light-dark()` is read when the style is computed, as `currentColor` is. When the app's scheme changes, the nodes are styled again only if a style read `light-dark()`; a page without it pays nothing. `color-scheme` does not pick the side of a [skin](skinning.md): a skin's sides are the classes `light` and `dark` (`skin::set_scheme`).

### accent-color and appearance

`accent-color` (inherited; `auto` or a color) colors the filled parts of the built-in `checkbox`, `toggle`, `radio` (and the thumb of a segmented `radio-group`), `slider` and `progress`: the box of a checked checkbox, the track of a toggle that is on, the dot of a checked radio, the fill of a slider and of a progress bar. `auto` keeps the skin's accent.

A skin reads it with renderfi's `-rf-accent(<color>)`: the node's `accent-color`, or the color given when it is `auto`; when what is given is not a color (a theme variable with another value), the default accent `#4a8cff`. The built-in skins write `background-color: -rf-accent(var(--rf-accent))` for the filled parts.

`appearance: none` (and `-webkit-appearance: none`) on a `checkbox`, `toggle`, `radio`, `slider`, `progress` or `select` hides its built-in parts (the box, the track, the fill, the thumb, the arrow of a select) but its text: the label, and the chosen option of a select. As in browsers, the text stays laid out and drawn with the node's CSS, so an app can draw its own arrow next to it. Then the node's own CSS draws it: its background, border and radius, and rules with `:checked`. `auto` (the default) and the other values keep the built-in look. A slider without its parts shows no thumb: to change only how a part looks, style it with `::part()` (see [skinning](skinning.md)) and keep `appearance: auto`.

```css
checkbox.pill { appearance: none; width: 36; height: 20; border-radius: 10; border-width: 1; border-color: #8a93a3; background-color: white }
checkbox.pill:checked { background-color: hotpink; border-color: hotpink }
.brand { accent-color: #e0457b }
```
### calc()

`calc()` takes lengths in any unit and plain numbers with `+ - * /` and parentheses. `*` and `/` need a plain number on one side.
The result is kept as percent plus pixels, so it costs nothing extra in layout, and `px`, `%` and `calc()` animate into each other.

`min()`, `max()` and `clamp(min, value, max)` take two or more lengths (three for `clamp`) and nest with `calc()`.
Without a percentage inside they are a plain number of pixels when the style is computed.
With one (`min(100%, 600px)`) layout works the value out where it uses it; such a length does not animate smoothly (it jumps at the end).

The other math functions of CSS work the same way, inside `calc()` and alone:

| function | gives |
|---|---|
| `round(a, b)`, `round(up \| down \| to-zero \| nearest, a, b)` | `a` rounded to a multiple of `b` (a half goes up). For a plain number `b` can be left out (it is 1) |
| `mod(a, b)`, `rem(a, b)` | the remainder of `a / b`: `mod` with the sign of `b`, `rem` with the sign of `a` |
| `abs(a)`, `sign(a)` | the size of `a`; -1, 0 or 1 (a number) |
| `sin()`, `cos()`, `tan()` | of an angle (`30deg`, `0.5turn`, `1rad`, `100grad`) or a number in radians; a number |
| `asin()`, `acos()`, `atan()`, `atan2(y, x)` | an angle |
| `pow(a, b)`, `sqrt(a)`, `exp(a)`, `log(a)`, `log(a, base)` | numbers |
| `hypot(a, b, ...)` | the length of a vector: `hypot(3px, 4px)` is `5px` |

The constants are `pi`, `e`, `infinity`, `-infinity` and `NaN`. Numbers may have an exponent (`1e3`).
The types are checked as in CSS: a sum adds values of one type, a product has a plain number on one side, a length divided by a length is a number (`calc(100vw / 1px)`), and `sin()` takes an angle or a number.
A value that is infinite becomes the largest length (`calc(infinity * 1px)`, a common way to write "fully round"), and `NaN` becomes 0.
The math works wherever a length, a number or an angle goes: sizes, `opacity`, `line-height`, `transform` (`rotate(calc(1turn / 8))`), `rotate` and `scale`.
A function with a percentage inside waits for layout, like `min()`: `round(33%, 8px)` rounds a third of the containing block.
Color channels take the same functions on numbers (`rgb(round(up, 254.2) 0 0)`, `oklch(from var(--c) l c calc(h + 30))`). In a hue an angle is in degrees: `sin()` reads its argument as degrees and `asin()` gives degrees. In other channels a plain number is in radians, as in CSS.

```css
.calc {
  width: calc(100% - 24px);
  height: calc((50% + 10px) * 2);
  margin: 0 8;
  flex-basis: calc(100% / 3);
  max-width: min(100%, 40rem);
  font-size: clamp(1rem, 2.5vw, 2rem);
  min-height: calc(100vh - 3em);
}
.more-math {
  width: round(33%, 8px);
  height: calc(sin(30deg) * 40px);
  margin-left: mod(100px, 30px);
  border-radius: calc(infinity * 1px);
  transform: rotate(atan2(1, 2));
}
```

`progress(value, start, end)` is where `value` is on the way from `start` to `end`: a number from 0 to 1 (clamped). The three are of one type: `progress(50px, 0px, 200px)` is `0.25`.

### attr(), sibling-index() and if()

These functions read the node or its variables, so a value with one of them is worked out for each node.

| function | gives |
|---|---|
| `attr(name type, fallback)` | the node's attribute `name` (`data-w`, a property set on the node) with a type: a unit (`px`, `%`, `em`, `deg`, `s` ...) makes a number of that unit, `number` a number, `type(<length>)` and the other `type()` forms the text as it is (the property checks it), `raw-string` or no type a CSS string. A missing attribute, or a value that does not fit the type, gives the fallback; without one the declaration is dropped |
| `sibling-index()` | the place of the node among its parent's children, from 1 (`::before` and `::after` do not count) |
| `sibling-count()` | the number of children of the node's parent |
| `if(cond: value; cond: value; else: value)` | the value of the first branch whose condition holds. A condition is `style(--name: value)` (the variable has that value), `style(--name)` (it has a value), `media(width > 600px)` (a media query, as after `@media`), `supports(display: grid)` (as in `@supports`), `else`, or `not`, `and` and `or` of them. When no branch holds, the declaration is dropped |
| `contrast-color(color)` | white or black, the one with more contrast to the color (white when they are even) |

```css
.bar { width: attr(data-value %, 0%); background-color: attr(data-color type(<color>), gray) }
.stagger > .item { animation-delay: calc(sibling-index() * 50ms) }
.ring > .dot { rotate: calc(sibling-index() / sibling-count() * 1turn) }
.btn { --size: big; padding-top: if(style(--size: big): 12px; else: 4px) }
.tag { --c: #2d6cdf; background-color: var(--c); color: contrast-color(var(--c)) }
.fill { --n: 4; opacity: progress(var(--n), 0, 10) }
```

These functions work in every property, shorthands too (`border: attr(data-w px) solid red`, `margin: if(media(width < 600px): 4px; else: 12px) 0`), in sheets and in `style` attributes. A shorthand with one of them waits, as with `var()`: it is split into its longhands when the value is known. The `media()` conditions of a sheet are asked again when the window size changes, like `@media`; a `media()` that only a `style` attribute has is asked when the node is styled, and a `supports()` there does not hold. A node whose values use them has a style of its own (alike nodes do not share it), and it is styled again when one of its attributes or its parent's children change. `attr()` in `content` works as before (see [::before and ::after](#before-and-after)).

### Custom properties and var()

`--name: value` defines a variable. It is inherited by the node's descendants. Define theme variables on `:root`.
`var(--name)` or `var(--name, fallback)` is replaced before the value is read. A variable that is missing and has no fallback drops the declaration. Cycles are invalid.
Variables are the way to make themes: see [themes and languages](themes-and-languages.md).

```css
:root { --rf-bg: #1d1f23; --rf-fg: #d8dbe0; --rf-accent: #4a8cff; --gap: 8 }
.app { background-color: var(--rf-bg); color: var(--rf-fg); gap: var(--gap) }
.link { color: var(--link, var(--rf-accent)) }
```

`var()` works in stylesheets, `<style>`, the `style` attribute and `ui.set_style`, in every property and shorthand, with nested fallbacks and inside `calc()`, `min()`, `max()`, `clamp()` and color functions. In a `style` attribute the declaration is as strong as an inline style on the web, and the attribute can set the custom properties it reads:

```html
<box style="--pad: 8px; padding: var(--pad) calc(var(--pad) * 2); background-color: rgb(var(--panel-rgb, 29 31 35))"/>
```

A value with `var()` is worked out when the node is styled, as in a sheet: a missing variable without a fallback drops that declaration. Other attributes (`gap="var(--x)"`) and `ui.set` do not take `var()`: there a value like `var(--x)` is an error. On an `<svg>` of the HTML preset, `color="rgb(var(--ink))"` and the other presentation attributes of the box (`opacity`, `visibility`, `overflow`, `display`) with `var()` are hints that the page's CSS wins over, as on the web.

A value that `var()` gives and that the property cannot hold (`--accent: 0 156 171` read as `color: var(--accent)`) is invalid at computed-value time, as in CSS: the property is unset (inherited or its initial value), and there is no warning, as browsers give none. The log has a line at the debug level (source `css`); the inspector's console shows it.

renderfi's own variables (the skins, the widgets, the scroll bars, `--rf-press-x`) all start with `--rf-`, so the variables of a page never change a built-in widget by chance: see [the names of the theme variables](skinning.md#the-names-of-the-theme-variables).

#### The press point: --rf-press-x and --rf-press-y

When the primary button goes down, renderfi gives the pressed node two variables: `--rf-press-x` and `--rf-press-y`. They are the press point in px (like `12.5px`), from the top left corner of the node's border box. Scrolling and transforms are undone, so the values are in the node's own box. Children and `::before` / `::after` inherit them, so they can use them in `calc()` for `left`, `top` or `transform-origin`.

Not every node gets them. A node gets them only when an `:active` rule styles it or its subtree (like `.btn:active::after`). These nodes are styled again for the press anyway, so the variables cost almost nothing: only the pressed node and its subtree are styled again, once per press, and nothing happens per frame. If the pressed node and a node above it both have `:active` rules, each one gets the point in its own box.

The values stay after the release, so a fade-out still starts at the press point. The next press changes them. Before the first press they are not set: give `var()` a fallback.

`left` and `top` of a child are measured from the inside of the border. On a node with a border, subtract the border width.

A ripple that starts where the button was pressed (the showcase's "Buttons" demo, `apps/showcase/assets/demos/interaction/buttons.css`):

```css
@keyframes ripple-grow { from { transform: scale(0) } to { transform: scale(8) } }
.ripple { overflow: hidden; border-radius: 8 }
.ripple::after {
  content: ""; position: absolute; width: 40; height: 40; border-radius: 20;
  left: calc(var(--rf-press-x, 50%) - 20px); top: calc(var(--rf-press-y, 50%) - 20px);
  background-color: #ffffff; opacity: 0; transform: scale(8);
  transition: opacity 600ms ease-out;
}
.ripple:active::after { opacity: 0.35; transition: none; animation: ripple-grow 400ms ease-out }
```

The circle grows from the press point while the button is held. On release, the animation ends, the circle keeps its full size (`scale(8)`) and the transition fades it out. `overflow: hidden` with the radius clips it to the rounded button.

### @media

Conditions on the window size, with `min-width`, `max-width`, `min-height` and `max-height` in pixels (`em` and `rem` count 16px), joined with `and`. `screen`, `all` and `only` are allowed in front; `print` and the other old media types never hold.
Bounds include their value (`min-width: 600px` matches 600).

```css
.side { width: 280 }
@media (max-width: 900px) {
  .side { width: 200 }
}
@media screen and (min-width: 1200px) and (max-height: 800px) {
  .side { width: 360 }
}
```

`(renderfi-mode: release)`, `(renderfi-mode: debug)` and `(renderfi-mode: editor)` ask how the app runs (see [modes](markup.md#modes-debug-only-and-editor-only)). `debug` also holds in the editor. Rules for another mode are dropped when the stylesheet is indexed, so they cost nothing afterwards.

```css
.fps { display: none }
@media (renderfi-mode: debug) {
  .fps { display: flex }
}
@media (renderfi-mode: editor) and (min-width: 900px) {
  .handle { width: 8 }
}
```

`(window-material: blur)` asks which material the OS draws behind a transparent window. The values are `none`, `blur`, `mica`, `acrylic`, `vibrancy` and `any`. `any` holds for every material, `none` when the window shows no material. The root asks for a material with the property `window-material`. The answer is what the window system gave, which can be another material or none. See [transparent windows](app-loop.md#transparent-windows-and-materials).

```css
:root { window-material: blur; background-color: #1b2230 }
@media (window-material: any) {
  :root { background-color: #1b223055 }
}
@media (window-material: mica) {
  .side { background-color: #ffffff10 }
}
```

`(prefers-reduced-motion: reduce)` holds when the user asked the system for less motion, and `(prefers-reduced-motion: no-preference)` holds when they did not. The value comes from `ui.set_reduced_motion` (rf-app's `AppWindow` sets it from the system). When it changes, the rules turn on or off and the UI is styled again. Like on the web, renderfi does not stop CSS animations and transitions by itself: the stylesheet says what to do in such a block. Stop large motion (slides, bounces, parallax), or turn it into a fade. Let small signs of work, like a spinner, go on, perhaps slower. Scroll glides and the built-in widgets (a tree that slides open) follow the setting without CSS.

```css
@keyframes spin { to { transform: rotate(360deg) } }
@keyframes slide-in { from { transform: translateX(-40px) } }
@keyframes fade-in { from { opacity: 0 } }
.spinner { animation: spin 0.9s linear infinite }
.toast { animation: slide-in 300ms ease-out }
@media (prefers-reduced-motion: reduce) {
  .spinner { animation-duration: 1.8s }
  .toast { animation-name: fade-in }
}
```

The range form works too: `(width >= 600px)`, `(height < 400px)`, `(400px <= width < 800px)`, with `<`, `<=`, `>`, `>=` and `=`.

Conditions combine like on the web: a comma list holds when one query holds, `not` turns a query or a condition around, `and` and `or` join conditions in parentheses (not both at one level: add parentheses), and parentheses nest.

```css
@media (max-width: 600px), (orientation: portrait) { .side { display: none } }
@media not all and (min-width: 900px) { .grid { gap: 4 } }
@media ((min-width: 600px) and (max-width: 900px)) or (prefers-contrast: more) { .card { border-width: 2 } }
```

The other features:

| feature | values | from |
|---|---|---|
| `prefers-color-scheme` | `light`, `dark` | the system (rf-app's `AppWindow` sets it, also when the user changes it); `ui.set_preferred_color_scheme(Some(ColorScheme::Dark))` (C: `rfSetPreferredColorScheme`) makes the app choose; light when nothing says (headless, tests) |
| `prefers-contrast` | `no-preference`, `more`, `less`, `custom` | `ui.set_contrast`; rf-app sets `more` when the system's high contrast is on |
| `pointer`, `hover` | `fine`, `coarse`, `none`; `hover`, `none` | the main pointing device: a mouse (the default) is `fine` and hovers, a finger is `coarse` and does not |
| `any-pointer`, `any-hover` | `fine`, `coarse`, `none`; `hover`, `none` | all pointing devices: a laptop with a touch screen is `(pointer: fine)` and also `(any-pointer: coarse)`. `(any-pointer: fine) and (any-pointer: coarse)` holds when both are there |
| `orientation` | `portrait`, `landscape` | the window: landscape when it is wider than high |
| `aspect-ratio` (and `min-`, `max-`, the range form) | `16/9`, `1.5` | the window |
| `prefers-reduced-transparency` | `no-preference`, `reduce` | `ui.set_reduced_transparency`; rf-app sets what the system says: Reduce Transparency on macOS and iOS, transparency effects turned off on Windows, the browser's setting on the web. Linux and Android have no such setting: `no-preference` |
| `window-focus` | `active`, `inactive` | renderfi's, not of the web: whether the window has the focus (`ui.set_page_state`; rf-app's `AppWindow` sets it). Apple's glass recedes in a window without the focus |
| `forced-colors`, `inverted-colors`, `prefers-reduced-data`, `scripting`, `update`, `color-gamut`, `display-mode` | as in CSS | fixed answers of a native app: `none`, `none`, `no-preference`, `none` (no scripts), `fast`, `srgb`, `standalone` |
| `dynamic-range`, `video-dynamic-range` | `standard`, `high` | `standard` always holds. `high` holds only after `ui.set_high_dynamic_range(true)`: the renderers draw in sRGB, and no platform layer sets it yet |

```css
:root { --rf-bg: white; --rf-fg: #222 }
@media (prefers-color-scheme: dark) {
  :root { --rf-bg: #1d1f23; --rf-fg: #e6e6e6 }
}
@media (hover: none) and (pointer: coarse) {
  .button { min-height: 44px }
}
```

The pointing devices come from the platform: `ui.set_pointer_devices(PointerDevices { pointer, hover, any_fine, any_coarse, any_hover })` (`PointerDevices::MOUSE` is the default, `PointerDevices::TOUCH` a phone), and rf-app sets what `rf_platform::Appearance::pointer` says. On the web that is the browser's own `(pointer)`, `(hover)`, `(any-pointer)` and `(any-hover)`, followed when they change: a phone gets `(pointer: coarse)` and `(hover: none)`, so a layout switches by itself. Windows asks the system for a mouse and a touch screen (`SM_MOUSEPRESENT`, `SM_DIGITIZER`: a tablet without a mouse is coarse), Wayland takes the seat's devices (a pointer, touch); macOS, X11 and headless say a mouse.

Features about the user and the device are decided when the stylesheet is indexed: rules that do not hold cost nothing, and a change of a setting makes a new index (only when a sheet asks about it).

`@media` can stand inside `@layer`, `@supports`, `@container` and `@media` blocks, and inside a rule (see [nesting](#nesting)).

`(min-resolution: 2dppx)`, `(max-resolution: ...)`, `(resolution: ...)` and the range form `(resolution >= 2x)` ask the window's scale: device pixels per CSS pixel, set with `ui.set_pixel_scale` (rf-app and the renderers set it). The units are `dppx`, `x`, `dpi` (96 per dppx) and `dpcm`. The old `(-webkit-min-device-pixel-ratio: 2)`, `-webkit-max-` and `(-webkit-device-pixel-ratio: 2)` take a plain number. Like the other device features they are decided when the stylesheet is indexed; a new scale makes a new index only when a sheet asks about the resolution. Pictures do not need it: SVG and `image-set()` follow the scale by themselves.

```css
.logo { background-image: url(logo.png) }
@media (min-resolution: 2dppx) {
  .hairline { border-width: 0.5px }
}
```

`@custom-media --narrow (max-width: 30em);` names a media query; `@media (--narrow)` uses it, also in other sheets and before the rule that names it, and with `not`, `and` and `or` around it. The value can be a media list, `true` or `false`. A name that no sheet defines never holds. The names are looked up when the sheets are indexed, so they cost nothing afterwards.

```css
@custom-media --narrow (max-width: 600px);
@custom-media --dark-wide (prefers-color-scheme: dark) and (min-width: 900px);
@media (--narrow) { .side { display: none } }
@media (--dark-wide) { .card { border-width: 1px } }
```

Not supported: the old `device-width` features: the block is skipped with a warning.

#### In code: matchMedia and media signals

Code asks the same queries, with the same parser and the same features, like the web's `window.matchMedia`:

- `ui.match_media(query)` parses a query once and gives a `MediaQueryList`. Its `matches(&ui)` tests it against the viewport of the last update and the settings of now. A query that does not parse is an error that says where, and names the features there are.
- `ui.set_media_signal(name, query)` keeps the signal `media.<name>` true while the query holds. Markup reads it (`<show when={media.phone}>`, `class={media.phone ? "compact" : ""}`), code reads it (`ui.data("media.phone")`), and a watch on it (`ui.watch`, `ui.watch_queued`) is the `change` event: it is told once per change. The signal is read-only for the app; `ui.remove_media_signal(name)` takes it away.
- The media signals are tested only when the viewport size or a setting (the color scheme, the contrast, the pointer, the scale, the mode) changed. An update where nothing changed costs one comparison, and a UI without media signals one check.
- Before the first update the viewport is 0 by 0: give the window its size first.

```rust
// from: crates/renderfi/examples/guide_state.rs#state-media
/// A phone layout and a desktop layout from one markup, like
/// `window.matchMedia` and React's `useMediaQuery`. A media signal is
/// true while its query holds; the markup reads it, and a watch on it
/// hears each change. Nothing is tested while the size and the settings
/// stay the same.
pub fn media_signals() {
    let mut ui = Ui::new();
    ui.set_media_signal("phone", "(width < 600px)").unwrap();
    ui.set_media_signal("touch", "(pointer: coarse)").unwrap();
    let root = ui
        .load_markup(
            r#"<box class="app">
              <show when={media.phone}><box id="tabs" class="bottom-tabs"/></show>
              <show when={!media.phone}><box id="side" class="side-bar"/></show>
              <box class={media.touch ? "toolbar big" : "toolbar"}/>
            </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(1200.0, 800.0);
    assert!(ui.find("side").is_some() && ui.find("tabs").is_none());

    // the change event: a watch on the signal, told once per change
    let watch = ui.watch_queued(Watch::path("media.phone")).unwrap();
    ui.update(400.0, 800.0); // the window gets narrow
    assert!(ui.find("tabs").is_some());
    assert_eq!(ui.data("media.phone"), Some(&Value::Bool(true)));
    assert!(ui.next_signal_change().is_some_and(|c| c.value == Value::Bool(true)));

    // a query tested once, in code: the web's matchMedia(q).matches
    let wide = ui.match_media("(min-width: 1000px) and (hover: hover)").unwrap();
    assert!(!wide.matches(&ui));
    // a query that does not parse says where and what there is
    let error = ui.match_media("(widht < 600px)").unwrap_err();
    assert!(error.message.contains("widht"));
    ui.unwatch(watch);
}
```

A script of the QuickJS host has `window.matchMedia`, with `matches`, `media`, `onchange` and `addEventListener("change", ...)`, so code like React's `useMediaQuery` ports as it is. It is a media signal under it: a listener runs once per change. A query that does not parse throws a `SyntaxError`.

```typescript
// from: examples/quickjs/scripts/media.ts#ts-media
// window.matchMedia works as in a browser: code like React's useMediaQuery
// ports as it is. The listener runs once per change, after a resize.
const phone = window.matchMedia("(width < 600px)");
let layout = phone.matches ? "phone" : "desktop";
let changes = 0;

export function load(): void {
    // a media signal: the markup reads media.narrow, no code runs on a resize
    ui.styles.setMediaSignal({ name: "narrow", query: "(width < 600px)" });
    if (!ui.getNodeById("media-panel")) {
        const panel = ui.loadMarkup(`
            <box id="media-panel" style="flex-direction: column; gap: 8; padding: 24">
              <text id="media-layout">{media.narrow ? "Tabs at the bottom" : "A side bar"}</text>
            </box>`);
        ui.getNodeById("host-main")!.appendChild(panel);
    }
    phone.addEventListener("change", (e) => {
        layout = e.matches ? "phone" : "desktop";
        changes++;
    });
}
```

| | test once | keep a signal |
|---|---|---|
| Rust | `ui.match_media(q)?.matches(&ui)` | `ui.set_media_signal("phone", q)` |
| C | `rfMatchMedia(ctx, q, n, &matches)` | `rfSetMediaSignal(ctx, &info)` (an empty query takes it away) |
| C++, Swift, JavaScript | `ui.styles.matchMedia(q)` | `ui.styles.setMediaSignal({name, query})` |
| Python | `ui.styles.match_media(q)` | `ui.styles.set_media_signal(...)` |
| AngelScript | `MediaQueryList phone(ui, q); phone.matches()` | `ui.styles.setMediaSignal(info)`; a watch on `phone.path()` hears the changes |

### inherit, initial, unset, revert

Every property takes these keywords, in any case, also in a `var()` fallback (`width: var(--w, inherit)`).

| keyword | the value is |
|---|---|
| `inherit` | the parent's value |
| `initial` | the default of the base type `node` (the property's initial value) |
| `unset` | `inherit` for an inherited property, else `initial` |
| `revert` | as if no rule had set it: the node type's own default, or what is inherited |
| `revert-layer` | the value of the [cascade layer](#layer) before the rule's layer; `revert` when there is none |

For `color`, `font-size`, `font-weight`, `font-style`, `font-family`, `line-height`, `letter-spacing`, `text-align` and `visibility`, `inherit` copies the parent's computed value, also where the node's type has a default of its own (a link type with its own color).
For every other property, `inherit` reads what the parent declares (set on it, from a rule, or its type's default) and uses it at the node. A length in `em`, `ch` or `ex` is first made px with the parent's font size, so the child gets the parent's computed length, as on the web. A percentage stays a percentage, as in CSS (its computed value is the percentage): a parent `width: 50%` gives the child half of the parent's width. The child is styled again whenever its parent is. What is left: a length in container units (`cqw`) is measured at the child's container, and a value that the parent's own animation or transition moves is read without the motion.

A shorthand passes the keyword to each longhand (`margin: revert-layer`).

On custom properties: `--x: initial` is the guaranteed-invalid value (`var(--x, fallback)` uses the fallback), or the `initial-value` of an `@property` rule; `--x: inherit` is the parent's value; `unset` and `revert` are the parent's value too (the initial value for an `@property` with `inherits: false`).

On a node (`set_style`, the `style` attribute), `initial`, `unset` and `revert` take the node's own value away; `inherit` and `revert-layer` go through the cascade like a rule.

`all: initial | inherit | unset | revert | revert-layer` sets every CSS property of the base `node` type but `direction`, `unicode-bidi` and the custom properties. The declarations after it in the cascade win over it.

```css
.field { font: inherit; color: inherit }
.plain { margin: revert; width: initial }
.fresh { all: unset; display: flex }
```

`!important` follows CSS Cascade 5: normal rules < the `style` attribute < `!important` rules < `!important` in the `style` attribute. An `!important` rule wins over a value set from code (`ui.set`, `set_style`) too. `!important` in a `@keyframes` block is not allowed: that declaration is dropped. Running transitions win over keyframe animations, as on the web (see [transitions](#transitions)).

### @layer

`@layer reset, base, theme;` names cascade layers in their order; `@layer base { ... }` puts rules in one. A later layer wins over an earlier one, whatever the specificity. Rules in no layer win over every layer. With `!important` the order is the other way round, as in CSS.
`@layer a { @layer b { ... } }` and `@layer a.b { ... }` are the layer `b` inside `a`: it comes before `a`'s own rules. `@layer { ... }` without a name is a layer of its own.
Layers are the same across all stylesheets of the UI. They cost nothing when rules are matched: the layer is part of the number rules are sorted by.
`revert-layer` takes the value the property has in the layers before the rule's layer (rules in no layer go back to the last layer; the `style` attribute goes back to the rules). For `!important` rules "before" is in their own order: from `a` to `b` for `@layer a, b`.

```css
@layer reset, theme;
@layer theme { .btn { background-color: #2b6cb0 } }
@layer reset { box.btn#main { background-color: transparent } }
.btn.danger { background-color: #c53030 }
```

### @supports

`@supports (property: value) { ... }` keeps its rules only when the engine takes the declaration: some node type has the property and the value is valid for it (a shorthand: all its longhands). `not`, `and`, `or` and parentheses work; `selector(a:has(> b))` asks if a selector can be read.
The answer is found once, when the sheets are indexed. Rules that fail are dropped there and cost nothing afterwards.

```css
@supports (display: grid) and (not (float: left)) {
  .gallery { display: grid; grid-template-columns: repeat(3, 1fr) }
}
```

### @scope

`@scope (.card) { ... }` keeps its rules inside the subtree of each `.card`, as if they were nested in `.card`; `:scope` is the `.card` itself. `@scope (.card) to (.content) { ... }` stops at a lower limit: a node that `.content` matches inside the card, and what is below it, is out of the scope. A node is in the scope when, going up from it, a root comes before a limit, so a card inside the content of a card has a scope of its own.

```css
@scope (.card) { :scope { padding: 12px } .title { font-weight: bold } }
@scope (.card) to (.content) { a { color: #4a8cff } }
```

The limit is checked from the node up to the root: its cost is a walk up the tree for the nodes the rule could style. A change that makes a node a root or a limit restyles what is below it.

### @container

`container-type: inline-size` (or `size`) makes a node a container. `@container (min-width: 400px) { ... }` rules then hold for the nodes inside it while its content box fits; `@container card (...)` asks the nearest container named `card` (`container-name: card`, or the shorthand `container: card / inline-size`).
The conditions are those of `@media` for the size: `min-width`, `max-width`, `min-height`, `max-height`, the range form, `inline-size`, `block-size`, `orientation` and `aspect-ratio`, joined with `and`, `or` and `not`. An `inline-size` container answers only for its width.

A container's asked sizes never come from its content: where the content would give the width (the height too for `size`), the box is sized as if it were empty. Give a container a width, or let its parent stretch it. This is what makes the queries safe: the size of a container does not depend on the styles inside it.

How it works, and what it costs:
- Styles are computed with the container sizes of the last layout. After a layout the engine looks at the containers. When a new size changes what some `@container` rule says, the nodes inside that container are styled again and the layout runs again, in the same `update`. A container inside a container can need one more round; after 8 rounds the update stops and keeps what it has.
- A size change that crosses no threshold costs one comparison per container. A sheet without `@container` rules pays nothing, and neither does a UI without containers.
- A new container knows its size only after its first layout, so the first `update` of a UI with containers lays out twice.

```css
.card { container: card / inline-size }
.card .body { flex-direction: column }
@container card (min-width: 400px) {
  .card .body { flex-direction: row }
}
```

Style queries ask about a custom property of the container: `@container style(--theme: dark) { ... }` holds when the property has that value, and `style(--theme)` when it has any value. Any node is a style container, as in CSS: without a name the query reads the parent, with a name (`@container card style(--x: 1)`) the nearest container of that name (it needs a `container-type`). Values are compared as written, without the spaces around them. Style queries join with size queries and with each other by `and`, `or` and `not`. Only custom properties can be asked (`style(color: red)` is an error, as in the browsers).
A `@container` block inside another one holds when both hold, each for its own container.

```css
.panel { --tone: warm }
@container style(--tone: warm) {
  .title { color: #b4502a }
}
@container card (min-width: 400px) {
  @container style(--wide) { .body { gap: 24px } }
}
```

The units `cqw`, `cqh`, `cqi`, `cqb`, `cqmin` and `cqmax` are 1% of the nearest container's content box (of the window when there is none).

**Scroll-state queries** ask what a scroll container did. `container-type: scroll-state` makes the scroll container a container for them; it adds no size containment, so the box keeps its size. `@container scroll-state(...)` then holds for the nodes inside it:

| query | holds when |
|---|---|
| `scroll-state(scrolled: bottom)` | the last scroll moved toward the bottom: the user scrolled down. `top`, `left`, `right` the same; `y` (or `block`) and `x` (or `inline`) either way; `block-start`, `block-end`, `inline-start`, `inline-end` are `top`, `bottom`, `left`, `right` |
| `scroll-state(scrolled: none)` | it has not scrolled yet |
| `scroll-state(scrolled)` | it has scrolled |
| `scroll-state(scrollable: bottom)` | it can scroll further toward the bottom (there is more below); the same directions, and `none` |

A tab bar that gets small while the user scrolls the page down, and comes back when they scroll up (as in iOS 26):

```css
.page { container-type: scroll-state; overflow: auto }
.bar { transition: scale 300ms ease-out }
@container scroll-state(scrolled: bottom) { .bar { scale: 0.85 } }
@container not scroll-state(scrollable: bottom) { .more-below { opacity: 0 } }
```

They join with the other queries by `and`, `or` and `not`, and a name picks a named scroll-state container. A scroll that keeps its direction styles nothing again: only a scroll that turns, or one that reaches an end, styles the nodes inside the container again. `container-type: scroll-state` cannot be joined with a size in one value (`size scroll-state`): put the size container on another box. `scroll-state(stuck: top)` and `scroll-state(snapped: x)` are not there yet.

### Containment

`contain` says what of a node does not depend on the rest of the page. The values are those of CSS, with spaces between them:

| value | what it does |
|---|---|
| `size` | The size of the box never comes from its content. Where it would, the box is sized as if it were empty, or as `contain-intrinsic-size` says. |
| `inline-size` | The same for the width only. |
| `layout` | Nothing inside changes the layout outside, but through the size of the box. The margins of the children stay inside. The box has no baseline: a row lines it up by the bottom of its box. What sticks out of it is not scrolled to. A `position: fixed` node inside is placed against the box. |
| `paint` | Nothing inside is drawn or hit outside the padding box. A `z-index` inside counts inside only. A `position: fixed` node inside is placed against the box. |
| `style` | Read. It has no effect (there are no counters). |
| `strict` | `size layout paint` |
| `content` | `layout paint` |

`contain-intrinsic-size: 300px 200px` gives the size the content counts as while the size of the box does not come from it. One length is for both directions.

`content-visibility: auto` skips what is inside a node while the node is out of view. The nodes inside are not laid out, not drawn and not hit, and they are no Tab stops. Nodes inside that were never shown are not styled either (as in a browser): a page of cards that lands under the view costs the cards themselves, not the nodes in them. Nodes that showed before keep their styles while they are skipped. It works in a scroll container and in a page that scrolls with the window. The node then has the size `contain-intrinsic-size` gives. It shows again when it comes within 200 pixels of the view, or when a node inside it gets the focus. What is inside is laid out in that same update. `auto` before the size (`contain-intrinsic-size: auto 24px`) keeps the size the content had when it last showed. A list then keeps its length when its rows go out of view. `content-visibility: hidden` skips always. Both also give the node `contain: layout paint`.

```css
.row { content-visibility: auto; contain-intrinsic-size: auto 24px }
.panel { contain: strict; width: 300px; height: 200px }
```

When to use it:

- You rarely need `contain` for speed. The layout stops by itself at the first box that keeps its size when something inside it changes: a label with a new text of the same height, a row of a list. See [What the layout costs](troubleshooting.md#what-the-layout-costs). `contain: strict` on a box with a set size saves the check of that size.
- Use `content-visibility: auto` for a long list or a long page whose rows are real nodes, such as the cards of a feed. Rows out of view then cost one box each, and a row that comes out of view costs its own style and box. With `contain-intrinsic-size: auto 600px` a card that showed keeps its height. A page of 20 cards of 190 nodes that lands under the view takes about 3.5 ms instead of 13 ms (`examples/feed_bench.rs`). A list from data is cheaper still as a [virtual list](virtual-lists.md) (`repeat` with `item-size` or `virtual`), which makes nodes only for the rows in view.

What differs from a browser: a node inside skipped content is found by `ui.find` but has no box, so `ui.layout(node)` gives none. A node inside that was never shown has no style yet: `ui.computed` gives nothing for it (a browser works the style out when asked). A text selection inside does not keep the content shown. `contain-intrinsic-width`, `contain-intrinsic-height` and the event `contentvisibilityautostatechange` are not there. On a `text`, `image` or `svg` node and on a native widget `content-visibility` has no effect.

### @property

`@property --name { syntax: "<length>"; inherits: false; initial-value: 0px }` registers a custom property. It then has its initial value everywhere it is not set, and with `inherits: false` a value set on a node does not reach the node's children.
`syntax` can be `"<length>"`, `"<color>"`, `"<number>"`, `"<integer>"`, `"<percentage>"`, `"<length-percentage>"`, `"<angle>"`, `"<time>"` or `"*"`. A `+` after a type is a list separated by spaces (`"<length>+"`), a `#` a list separated by commas (`"<color>#"`), and `|` joins types (`"<color> | <length>"`). Keywords (`"auto | <length>"`) and the other CSS types are not supported: such a rule is an error.
`initial-value` is needed unless the syntax is `"*"`. It must fit the syntax and cannot use `var()`; else the rule is an error.

A value that does not fit the syntax (`--gap: red` for a `<length>`) is dropped when styles are computed, after `var()` is replaced. The property then has the value it would have without that declaration: the parent's with `inherits: true`, else the initial value (CSS calls this invalid at computed-value time).

A property with a type moves in a transition (`transition: --angle 1s`, or `all`) and in `@keyframes` that set it. The properties that use it with `var()` follow it in each frame, at the node and, with `inherits: true`, below it. Lengths, numbers, percentages, angles, times and colors move smoothly, and so do lists of the same length; other values switch at the half.
`em`, `rem` and the viewport units in a moving value become pixels at the node (`em` is the font size the node inherits).

```css
@property --card-gap { syntax: "<length>"; inherits: false; initial-value: 8px }
.card { gap: var(--card-gap) }
.card.roomy { --card-gap: 24px }

@property --angle { syntax: "<angle>"; inherits: false; initial-value: 0deg }
.dial { transform: rotate(var(--angle)); transition: --angle 300ms ease-out }
.dial.open { --angle: 90deg }
@keyframes hue { to { --tint: #4a8cff } }
@property --tint { syntax: "<color>"; inherits: true; initial-value: #808080 }
.glow { animation: hue 2s infinite alternate; background-color: var(--tint) }
```

### Display and lists

`display` takes the web's values. `inline`, `inline-block`, `inline-flex` and `inline-grid` lay out like `block`, `flex` and `grid`: inline flow exists inside a `text` node only (see [Text extras](#text-extras)). In a text, a span with `inline-block`, `inline-flex` or `inline-grid` is one box in the line (laid out on its own), and a span with `position: absolute` or `fixed` takes no room in the line and is placed against the text's box (the block's, for the loose text of the HTML preset). The two-word forms are read too: `block flow` is `block`, `inline flex` is `inline-flex`, `block flow-root` is `flow-root`, `list-item block` is `list-item`.

**`display: contents`** gives the node no box, as on the web. Its children are laid out as children of its parent (flex items, grid items, blocks), and the node draws nothing of its own: no background, border, shadow, outline, and its `opacity`, `transform`, filters and `overflow` do nothing. Its padding, border, margin and size do nothing either. The node is never hit itself: the pointer hits its children, and their events go up through it, so an `on-click` on it works for clicks on its children. It is `:hover` while a child is. Inherited properties (the color, the font) reach the children through it. A node with `display: contents` and nothing in it takes no space; a `text` with it still shows its text. `ui.layout(node)` gives the box around its children (the web gives no box).

**`display: contents-box`** is renderfi's: like `contents`, but the node keeps the box around its children. Its background is drawn there, and it takes hover and clicks there. The [HTML preset](porting-from-the-web.md#tables) gives it to `tr`, `thead`, `tbody` and `tfoot`, so a table row with a background or a `:hover` works as in a browser.

**`display: flow-root`** is a block that is a formatting context of its own: the margins of its children stay inside it (they do not collapse through its top or bottom edge). Use it where the web uses it, for example to hold the margin of a first child.

**`display: table`** on one element is no table layout. It is the box of a table with one cell: a block-level box that is a formatting context of its own (as `flow-root`), with an `auto` width that is the width of its content, but no more than the room (shrink-to-fit). So `margin: 0 auto` centers it, and its top and bottom margins work. On a span it is a block too. Pages use it to center a pill or a label as wide as its text: `.badge { display: table; margin: 0 auto 16px; padding: 4px 8px }`. **`display: inline-table`** is that box in a line, as `inline-block`. A `table` element of the [HTML preset](porting-from-the-web.md#tables) stays a grid with either value. `table-row`, `table-cell` and the other table values are not read: the element keeps the display it had.

**`display: list-item`** is a block with a marker, on any node (the `li` of the HTML preset has it). The marker is a node of the type `li-marker` that renderfi makes and keeps: `::marker` rules style it (`color`, `font-*`, `content` is not read). Its text comes from these inherited properties:

| property | values | default |
|---|---|---|
| `list-style-type` | `disc`, `circle`, `square`, `decimal`, `decimal-leading-zero`, `lower-alpha`, `upper-alpha`, `lower-latin`, `upper-latin`, `lower-roman`, `upper-roman`, `lower-greek`, `disclosure-open`, `disclosure-closed`, `none`, or a string | `disc` |
| `list-style-position` | `outside`: the marker ends at the start of the item's padding box, out of the flow. `inside`: the marker is the first word of the item's first text (or a line of its own when the item starts with a box) | `outside` |
| `list-style-image` | `url(...)`: a picture is the marker; `none` | `none` |
| `list-style` | the shorthand: the three in any order | |

A `text` node with `display: list-item` shows its marker as its first word, also `outside`: a text holds no boxes outside its lines.

The number is the `list-item` counter (see [Counters](#counters)): every list item adds one to it, and `counter-reset: list-item 4` or `counter-set` changes it. A marker made from a counter style ends with a space, as in browsers (`1. `, `• `); a string is shown as it is.

```css
.steps { display: block; padding-left: 2em; list-style-type: decimal }
.steps > .step { display: list-item }
.steps > .step::marker { color: #3d6fd9; font-weight: bold }
.todo { list-style: square inside }
.row-group { display: contents }
.card-body { display: flow-root }
.toolbar { display: inline flex }
```

### Grid

`display: grid` with `fr`, `px`, `%`, `auto`, `min-content`, `max-content`, `minmax()`, `fit-content()` and `repeat()`. Items are placed with `grid-column` and `grid-row` (`1 / 3`, `span 2`, `2`, `-1`, line names) or auto-placed (dense too).

- `repeat(auto-fill, minmax(120px, 1fr))` makes as many columns as fit (each at its fixed size, with the gaps). `auto-fit` does the same and then drops the repeated columns no item is in, so the items share the whole width. One such repeat per track list.
- `fit-content(300px)` is a track that is as wide as its content, but no wider than the limit (a percentage of the grid's width works too).
- A track size can be math or a unit of the style: `calc(var(--w) * 2)`, `min(30%, 200px)`, `clamp(...)`, `10em`, also inside `minmax()` and `fit-content()`, and a `repeat()` count from `calc()`. A percentage is of the grid's content box. A value that cannot be read is `auto` and a warning names it; the other tracks stay.
- Line names go in brackets: `[side] 200px [main] 1fr [end]`. An item names a line: `grid-column: main / end`, `grid-column: col 2` (the second line called `col`).
- `grid-template-areas` names areas, one quoted row each; a dot is a cell of no area. An item takes an area with `grid-area: name`. An area's edges are the lines `name-start` and `name-end`. The `grid-template` shorthand takes the areas with the row sizes after each row and the columns after a `/`.
- `grid-template-columns: subgrid` (or `grid-template-rows: subgrid`, or both) on a grid item that is a grid itself: it uses the tracks of its parent that it spans. Its items size those tracks together with the parent's items, so the parts of cards side by side line up. Its margin, border and padding count at its edges. It has the parent's gap unless it sets its own `column-gap` / `row-gap`, and it sees the parent's line names and areas. Names of its own lines go after the keyword: `subgrid [a] [b]`. It makes no implicit tracks in that axis: an item past its last line goes on the last tracks. A subgrid whose parent is no grid is a plain grid (the axis is `none`).
- Not supported: `span name` (counts as `span 1`) and `masonry` (a warning). Names inside a `repeat()` are left out.

`display: contents` on a child lends its children to its parent: in a grid they are grid items, so the rows of a table can be one grid with cells that span rows (the [HTML preset](porting-from-the-web.md#tables) does this for `tr`, with `contents-box`). It works in flex and block layout too. See [Display and lists](#display-and-lists).

```css
.grid { display: grid; grid-template-columns: 120px 1fr minmax(80px, 200px); grid-auto-rows: auto; gap: 8 }
.wide { grid-column: 1 / 4 }
.tall { grid-row: span 2 }
.repeat { display: grid; grid-template-columns: repeat(3, 1fr) }
.cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(160px, 1fr)); gap: 12 }
.page { display: grid; grid-template: "head head" 48px "side main" 1fr / 200px 1fr }
.page > header { grid-area: head }
.page > nav { grid-area: side }
.page > main { grid-area: main }
.split { display: grid; grid-template-columns: [full-start] 1fr [content-start] fit-content(640px) [content-end] 1fr [full-end] }
.split > .bleed { grid-column: full-start / full-end }
```

Cards whose title, text and buttons line up across a row, with subgrid rows:

```css
.cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(180px, 1fr)); gap: 12px }
.card { display: grid; grid-row: span 3; grid-template-rows: subgrid; row-gap: 4px; padding: 8px }
.form { display: grid; grid-template-columns: [labels] max-content [fields] 1fr; gap: 8px }
.form > .row { display: grid; grid-column: 1 / -1; grid-template-columns: subgrid }
.form > .row > .hint { grid-column: fields }
```

### Sizes

`field-sizing: content` makes an `input` or a `textarea` as large as its text (or its placeholder, when it is empty), within its `min-` and `max-` sizes: an input is one line as wide as its text, a textarea gets as many lines as its text needs. It grows while the user types. The default, `fixed`, keeps an input 10em wide.

`calc-size(basis, size)` is read: the basis (`auto`, `min-content`, `max-content`, `fit-content` or a length), with `size` in the expression standing for it: `calc-size(80px, size + 20px)` is 100px. With a keyword basis the expression counts as `size` (`calc-size(auto, size + 20px)` is `auto`). `interpolate-size: allow-keywords` is read too; renderfi animates to and from `auto` and the content sizes without it (see [Transitions](#transitions)).

```css
.search { field-sizing: content; min-width: 8em; max-width: 30em }
.note { field-sizing: content; min-height: 3lh }
.panel { interpolate-size: allow-keywords; height: calc-size(auto, size); transition: height 0.2s }
```

`box-sizing: content-box` makes `width`, `height`, their `min-` and `max-` forms and `flex-basis` the size of the content box: padding and border come on top. The default is `border-box` (see [Value forms](#value-forms)); on a page of the HTML preset the HTML elements are `content-box`, as in a browser ([box-sizing](porting-from-the-web.md#box-sizing)).

`aspect-ratio: 16 / 9` (or one number, width divided by height) gives the other size of a box that has one size set and the other `auto`. It works in flex, block and grid layout and for absolute boxes, and stays inside `min-` and `max-` sizes. The ratio is that of the border box, also with `content-box`. An `image` or `svg` keeps the ratio of its picture unless the property is set.

`width` and `height`, and their `min-` and `max-` forms, take three sizes that come from the content:

| value | the box is |
|---|---|
| `min-content` | as narrow as its content can get (the longest word) |
| `max-content` | as wide as its content on one line |
| `fit-content` | as wide as its content, but not wider than the room it has, and not narrower than `min-content` |

For a `height` the three mean the same: the height of the content. A box with such a size is not stretched by `align-items: stretch` and does not fill a block parent.
A box with an `auto` width that is not stretched gets the `fit-content` width too: a flex item in a column with `align-items: center` (or `flex-start`, `flex-end`, or `auto` side margins), a grid item with `justify-self` other than `stretch`, and a box with `position: absolute`. When its text wraps, the box is as wide as the room (within its `max-width`), not as its longest line, as in browsers.

The content size of text keeps its fractions, in steps of 1/64 px rounded up (the layout unit of Chromium): a button as wide as its word is 59.47 px, not 60, so a row of tabs ends where it ends in a browser. The height of a text is still rounded up to a whole pixel.
In `min-width` and `max-width` they bound the size the box gets otherwise: `max-width: min-content` keeps a wide box as narrow as its longest word, `min-width: max-content` keeps a narrow one on one line. The content is measured without the box's own `width`, `min-width` and `max-width`: `min-width: max-content` with `max-width: 220px` makes a box as wide as its content, also when that is wider than 220 px (the min wins, as in CSS). The bounds of the other axis still hold when it is measured.
As a `flex-basis` they are the content size (`fit-content` counts as `max-content`).
In `min-width`, `max-width`, `min-height` and `max-height` they are read but do nothing (they count as `auto`). `fit-content(length)` is not supported.
A box sized by its content is laid out again when its content changes, like any box with an `auto` size.

```css
.thumb { width: 160px; aspect-ratio: 16 / 9 }
.tag { width: fit-content; padding: 2px 8px }
.legacy { box-sizing: content-box; width: 200px; padding: 12px }
```

### Flex extras

`order` changes where a flex or grid item is laid out: items go by rising `order`, then in tree order. Only the layout follows it. Painting, hit tests, the Tab order and screen readers stay in tree order (on the web, painting follows `order` too).
With no `order` in a container nothing is sorted.

`align-items: baseline` and `align-self: baseline` put the items of a flex row with their first lines of text on one line. The baseline of a box is that of its first item (in a flex or block box); a box without text, a grid and an image use their bottom edge. In a flex column and in a grid, `baseline` means `flex-start`.
A text change inside a baseline item lays the row out again, also when the item has a fixed size.

`flex-wrap: wrap-reverse` wraps like `wrap` and stacks the lines from the other side: in a row the first line is at the bottom, and `flex-start` in a line is its bottom.

```css
.toolbar { display: flex; align-items: baseline; gap: 8px }
.toolbar .title { font-size: 20px; order: -1 }
.shelf { display: flex; flex-wrap: wrap-reverse }
```

### Columns

A block box (`display: block`) with `column-count` or `column-width` lays its children out in columns, as on the web (`columns: 3`, `columns: 12em`, `columns: 12em 3`).

| property | values | default |
|---|---|---|
| `column-count` | a whole number, `auto` | `auto` |
| `column-width` | a length (the smallest width of a column), `auto` | `auto` |
| `columns` | shorthand: a width and a count, in any order | |
| `column-gap` | a length; `normal` is `1em` between columns | `normal` |
| `column-fill` | `balance`, `auto` | `balance` |
| `column-span` | `none`, `all` (on a child) | `none` |
| `break-inside` | `auto`, `avoid` (also `avoid-column`, `avoid-page`; on a child) | `auto` |
| `break-before`, `break-after` | `auto`, `column` (also `always`, `all`), `avoid` (also `avoid-column`, `avoid-page`); `page`, `left`, `right`, `recto`, `verso` do nothing (on a child) | `auto` |
| `column-rule-width` | a length, `thin`, `medium`, `thick` | `medium` (3 px) |
| `column-rule-style` | `none`, `solid` and the other border styles | `none` |
| `column-rule-color` | a color | `currentColor` |
| `column-rule` | shorthand: width, style and color | |

With a `column-width`, the box has as many columns of at least that width as fit, and at most `column-count` of them. The columns share the width of the box evenly.
The columns are balanced: they get the same height, as small as the content allows (the least height at which everything fits in the columns). The same content always gets the same columns, and a small change of the width gives a small change of the columns. With a set `height` (or `max-height`) no column is taller than the box, and the columns that do not fit go on to the right and overflow (`overflow: auto` scrolls to them). `column-fill: auto` with a set height fills each column to the bottom before the next one starts.
A child with `column-span: all` takes the whole width; the columns end above it and start again below it.
`column-rule` draws a line in the middle of each gap between two columns that have content. It takes no space. `solid`, `dashed`, `dotted` and `double` are drawn as such; `groove`, `ridge`, `inset` and `outset` are solid lines.

`break-before: column` on a child starts a new column before it, `break-after: column` after it. `break-before: avoid` (or `break-after: avoid` on the child before) keeps a child in the column of the child before it: when it moves to the next column, the child before goes with it (when that child is whole and not at the top of its column).

**Text flows from column to column.** A column break comes between two children of the box, or between two lines of a `text` node that is a child of the box: one long paragraph fills the first column and goes on at the top of the next. A break keeps at least two lines on each side (the web's default `orphans: 2` and `widows: 2`), so a paragraph of three lines stays whole; a paragraph at the top of a column that is still too tall breaks anyway.
`break-inside: avoid` on a child keeps it whole: it moves to the next column when it does not fit.

**Boxes flow too.** A child that is a block box with children (a card: `display: block`, no set height, `overflow: visible`) breaks between its own children: the children that do not fit go on at the top of the next column. One level breaks: the children of the card stay whole (a paragraph inside a card does not break between its lines). The card's box is its first piece, so its background and border are drawn around the first piece only (on the web each piece gets them). Give the cards `break-inside: avoid` to keep each one whole in one column, the common way to show cards in columns:

```css
.cards { display: block; columns: 3; column-gap: 16px }
.cards > .card { display: block; break-inside: avoid; margin: 0 0 16px }
```

Other boxes (a flex or grid box, an image, a widget, a box with a set height) always stay whole. A text node with a set `height` stays whole too.

A broken text node has one box, its first piece: `ui.layout(node).rect` is the part in the first column. Its other pieces are in its text layout (`text.pieces`: the lines from that line on, moved to their column). Painting, hit tests, carets, selection and text decorations follow the pieces. Its background and border are drawn around the first piece only; a piece after the first has no top padding, the last one keeps the bottom padding.


Inside a column the margins between two children collapse. The margin above the first child of a column and below the last one is left out, so the column tops line up.
A change in one child balances the columns of the whole box again; the cost is a few passes over its children (a search for the height, about 15 tries for a box of some thousand pixels).

```css
.article { display: block; columns: 16em 3; column-gap: 2em; column-rule: 1px solid #3a3d44 }
.article > .headline { column-span: all; font-size: 1.6em }
.article > text { margin: 0 0 0.8em }
```

### Position and stacking

`position: absolute` takes a node out of the flow and places it with `left`, `top`, `right` and `bottom` against its parent's padding box (any parent, positioned or not).
On a web page (the HTML preset) it is placed as on the web: against its containing block, the padding box of the nearest ancestor with a `position` other than `static`, or with one of the properties that hold fixed nodes (below), else the root. An HTML element without a `position` (a `div`, a `span` that is a flex row) is not one; a box of renderfi markup (`box`) always is. On an axis with no distance it keeps its static position, where its parent's flow puts it. With both distances on an axis and an `auto` size it fills the containing block less them. When a node becomes a containing block, or stops being one, the absolute nodes below it move in the same update, whatever changed its style (a class, a `:has()` rule, a state such as `:hover`, a variable, `@media`).
`relative` and `static` are the same here: the node is in the flow, and the four distances do nothing.

`position: fixed` places the node against the window: it does not scroll, and no node above it clips it. This holds inside a widget that places its children too.
On an axis where it has no distance (`left` and `right`, or `top` and `bottom`, are both `auto`), it sits at its static position, as in CSS: where its parent would put it as an absolute node with no distances. So a popup in the top layer with no `left` and `top` opens where its place in the tree is, for example under its button with a `margin-top`.
It still fades with the opacity of the nodes above it and goes away with their `display: none`. It is drawn above the page (in the root's stacking context).
As in CSS, a node above a fixed node is its containing block when it has a `transform`, `translate`, `rotate`, `scale`, `perspective`, `transform-style: preserve-3d`, a `filter`, a `backdrop-filter`, `contain: layout`, `paint`, `strict` or `content`, a `container-type` of `size` or `inline-size`, or a `will-change` that names one of these: the node is then placed like an absolute node against its parent's padding box, and moves, scrolls and is clipped with what is around it. When the property comes or goes, the node changes in the same update.
With a fixed node in the tree, a new window size lays out the whole tree again.

`position: sticky` keeps the node in the flow. While its scroll container (the nearest node above with an `overflow` other than `visible`) scrolls, the node stays at its `top` distance from the top of the view (or `bottom`, `left`, `right`), but never leaves its parent's content box. `top` wins over `bottom`, `left` over `right`.
The move is made when the picture is drawn: scrolling lays out nothing. A sticky node is drawn above the content that scrolls under it.

`z-index` puts a node in another paint order than the tree's. Inside a stacking context the order is:

1. nodes with a negative `z-index`, lowest first;
2. everything without a `z-index`, in tree order (a later node is on top);
3. positioned nodes without a `z-index` (`position: absolute`, or `relative` set by a rule), nodes with `z-index: 0` and sticky nodes, in tree order; then positive numbers, lowest first. Equal numbers keep the tree order.

This is the paint order of CSS (CSS 2.1, appendix E): an absolute overlay inside a card is drawn above the card's content that comes after it in the tree, without a `z-index`. A positioned node without a `z-index` makes no stacking context: a node with a `z-index` inside it belongs to the stacking context above it. renderfi lifts such a node out of tree order only when an in-flow sibling follows it (else tree order is already the right order), so a list of absolute rows costs nothing.

A node in the flow that is a stacking context by an `opacity` below 1, a `transform`, a `filter`, `backdrop-filter`, `material: liquid-glass`, a mask, `clip-path`, `mix-blend-mode` or `isolation` belongs to step 3 too: it is drawn, and hit, over an absolute sibling before it, as in a browser (a glass panel over an absolute picture behind it). One difference: renderfi lifts such a node only when a lifted positioned sibling comes before it, not to draw it over the in-flow boxes after it. Those only overlap it with a negative margin, and so a row with a faded icon in a long list is not lifted and can still be skipped (`content-visibility`).

A node is a stacking context when it has a `z-index`, is `fixed` or `sticky`, has an `opacity` below 1 or a `transform`; the root is one. A node with a `z-index` belongs to the nearest stacking context above it, so a menu deep in a header shows above the content after the header. The nodes between still clip it and scroll it.
Hit tests use the same order, backwards.

Where this is not the web's rule:

- `z-index` works on every node, not only on positioned nodes and flex or grid items.
- A positioned node without a `z-index` is drawn after the in-flow nodes that follow it among its siblings; in-flow nodes that come later further up the tree (the next sibling of its parent, say) still draw over it. Give it `z-index: 0` when that matters.
- A `filter` or `contain: paint` above a fixed node does not hold it; only a `transform` does.
- Without any `z-index`, `fixed` or `sticky` node, painting and hit tests are a plain walk of the tree, as before; the sorting is paid only for the nodes that ask for it.

`ui.scroll_into_view(node, ...)` takes a sticky node (or a node in one) where it sticks now, and does not scroll the containers above a fixed node: nothing there moves it.

`visibility: hidden` (and `collapse`) keeps the node's box but draws nothing of it and gives it no pointer input, no place in the Tab order and no accessible node. It is inherited; a child with `visibility: visible` shows again.

`overflow: auto` is `scroll`: the scroll bar lies over the content and shows only when there is more than fits, so the two look the same. `overflow: clip` and `hidden` both cut the content, and the wheel does not scroll them.

A box with `overflow` cuts only the boxes whose containing block is that box or a box inside it, as on the web. On a web page an absolute box whose containing block is above the box with `overflow` (a badge in a `div` with `overflow: hidden`, placed against a card with `position: relative` around it) is not cut by it, does not scroll with it and adds nothing to its scroll size. It is drawn and hit outside the box. A `position: fixed` box is cut by no box above it, unless a `transform` above it makes a box its containing block: then the boxes from that box up cut it. In renderfi markup every box is the containing block of the absolute boxes in it, so it cuts them all. On a web page an element that holds only text (a `<p>`, a `<pre>`, a span with `display: block`) cuts its own lines too, where they run out of it, as a `div` cuts its text. The text nodes of widgets and of renderfi markup do not cut their own text: the widget's parts do.

Each axis has its own value, as on the web. `overflow-x: hidden; overflow-y: auto` scrolls up and down only. `visible` next to `hidden`, `scroll` or `auto` is `auto`, and `clip` next to them is `hidden`. `overflow-x: clip; overflow-y: visible` cuts only along x: the content shows above and below the box. `overflow-clip-margin: 8px` (or `border-box 4px`, `content-box 2px`) lets `overflow: clip` draw that far outside the box. `scrollbar-gutter: stable` keeps room for the bar with `hidden`, `scroll` and `auto`, not with `clip`.
For the layout a box has one mode, the stronger of the two axes, so a box with `clip` in both axes counts as `hidden` there (its margins do not collapse with its children's, its automatic minimum size is 0).
A scroll container scrolls to all of its content, also to what sticks out of a child below it (a box stretched to the height of a row, with taller content in it, say), as on the web. What a box with `overflow: hidden` (or `clip`, or `scroll`) cuts off does not count for the containers above it.

```css
.toast { position: fixed; right: 16px; bottom: 16px; z-index: 100 }
.list-header { position: sticky; top: 0 }
.menu { position: absolute; top: 100%; left: 0; z-index: 10 }
.placeholder { visibility: hidden }
.panel { overflow: auto; max-height: 50vh }
```

### Anchor positioning

CSS anchor positioning puts an absolutely or fixed positioned node next to another node, its anchor, as on the web. Use it for a menu under its button, a tooltip above a word, or a popover next to its invoker:

```css
.trigger { anchor-name: --menu }
.menu {
  position: absolute;
  position-anchor: --menu;
  top: anchor(bottom);
  left: anchor(left);
  min-width: anchor-size(width);
  margin-top: 4px;
  position-try-fallbacks: flip-block, --side;
  position-visibility: anchors-visible;
}
@position-try --side { top: anchor(top); left: anchor(right); margin: 0 0 0 4px }
.tip { position: fixed; position-anchor: --menu; position-area: top; margin-bottom: 6px }
.badge { position: absolute; position-anchor: --menu; justify-self: anchor-center; bottom: calc(anchor(top) + 2px) }
```

The properties:

| property | what it does | default |
|---|---|---|
| `anchor-name` | Names that make the node an anchor: `--a`, or a comma list. | `none` |
| `anchor-scope` | Keeps anchor names inside this subtree: `all`, or a list of names. | `none` |
| `position-anchor` | The default anchor: a name. `auto` is the implicit anchor (see below). `none` is no default anchor. | `auto` |
| `position-area` | A cell of a 3 by 3 grid around the default anchor (see below). | `none` |
| `position-try-fallbacks` | Other places to try, comma separated (see below). | `none` |
| `position-try-order` | `normal`, `most-width`, `most-height`, `most-inline-size`, `most-block-size`. | `normal` |
| `position-try` | The shorthand of `position-try-order` and `position-try-fallbacks`. | |
| `position-visibility` | `always`, `anchors-visible`, `no-overflow`, or both of the last two. | `always` |

Which anchor a name gives: the last node in tree order with that name that the positioned node can use. That node must be inside the containing block of the positioned node. For a fixed node, any node counts. It must not be inside the positioned node. When it is positioned in the same containing block, or when an anchor places it too, it must come first in tree order. `anchor-scope` hides a name from positioned nodes outside the scope.

The implicit anchor is the node whose `id` the `anchor` attribute gives, as the invoker of a popover is on the web: `<box top-layer="true" anchor="button-id">`.

`anchor()` gives the place of a side of the anchor:

- It works in `top`, `right`, `bottom`, `left`, `inset`, `inset-inline-start` and `inset-inline-end`. It also works inside `calc()`, `min()`, `max()` and `clamp()`.
- The value is a distance from the side of the containing block that the inset measures from.
- The physical sides are `top`, `right`, `bottom` and `left`.
- The logical sides are `start`, `end`, `self-start` and `self-end`.
- The other sides are `center`, `inside`, `outside` and a percentage.
- A name can come first: `anchor(--b bottom)`. A fallback can come after a comma: `anchor(top, 8px)`.
- Without the anchor, or with a side of the other axis, the fallback is used. Without a fallback, the inset is `auto`.

`anchor-size()` gives a size of the anchor. Write `width`, `height`, `block`, `inline`, `self-block` or `self-inline`. Write nothing for the axis of the property. It works in the sizes, in their `min-` and `max-` forms, in the insets and in the margins.

`position-area` puts the node in one cell of a grid. The lines of the grid are the edges of the containing block and the edges of the default anchor:

- Write one or two keywords: `top`, `center`, `bottom`, `left`, `right`, `span-top`, `span-left` and the other `span-` forms, `span-all`.
- The logical keywords work too: `start`, `end`, `self-start`, `self-end`, `block-start`, `inline-end`, `x-start`, `y-end` and the like.
- One keyword of one axis spans all of the other axis.
- The cell is the containing block. An `auto` inset is 0.
- With `normal` alignment the box touches the anchor. When the cell spans all three tracks of an axis, the box is centered on the anchor.

`justify-self: anchor-center` and `align-self: anchor-center` center the box on its default anchor.

`position-try-fallbacks` gives other places for a box that does not fit in its containing block (less the insets):

- `flip-block`, `flip-inline` and `flip-start` swap the sides. You can write more than one of them in one entry.
- The name of an `@position-try` rule uses the values of that rule.
- A `position-area` value tries that cell.
- The first place where the box fits wins. When no place fits, the first place is used.
- `position-try-order: most-width` (and the other values) tries the place with the most room first.
- The node keeps the last place that fit, as on the web (the "last successful position option"). On the next layout it tries that place first and stays there while it fits. Only when it stops fitting are the places tried again in order. When no place fits, it stays at the last place that fit. So a node whose anchor moves (in a transition, say) does not jump back to an earlier place on the way.
- The node forgets that place when it is not laid out (`display: none`, a closed popover, out of the tree), and when its `position-try-fallbacks`, `position-try-order`, `position-area`, `position-anchor` or an `@position-try` rule it names changes. To search from the first place again, hide the node and show it.

`@position-try --name { ... }` holds the values of one place. It takes the insets, the margins, the sizes, `align-self`, `justify-self`, `position-anchor` and `position-area`. Other properties are an error, and so is `!important`.

`position-visibility: anchors-visible` hides the node while its anchor is scrolled or clipped out of view. When no place fits, `no-overflow` hides the node. A hidden node is not drawn and gets no pointer input.

A node in the top layer (`top-layer: true`, like the popups of rf-widgets) is placed against the window, like a fixed node. You can anchor it in the same way. The anchored node follows its anchor:

- When the anchor moves in a layout, the node gets its new place in the same update.
- When a scroll container scrolls the anchor, the node is drawn moved as far. Nothing is laid out, as a browser does.
- When a scroll offset moves the anchor of a node with fallbacks or `no-overflow`, the node is placed again. So it can flip when its place stops fitting.

What is not as on the web:

- An `@position-try` rule does not read `var()`.
- An anchored node does not count for the scroll size of its containing block, as a fixed node does not.
- A span or a box inside a text node cannot be an anchor. The text node itself can.
- A box inside a text node, or a child of a native widget that places its children, is not placed by an anchor. The text or the widget places it.
- The widgets of rf-widgets place their popups in code (see [Widgets](widgets.md)).

### Box shadow

A shadow is `x y [blur [spread]] [color]`. The default color is `currentColor`, the text color, as in CSS. Write several shadows with commas between them: the first one is on top. `none` removes all of them.

`inset` puts a shadow inside the box. It is drawn over the background and under the border. Use it for a pressed button or a light line at the top edge.

```css
.card { box-shadow: 0 4px 12px rgba(0, 0, 0, 0.4) }
.glow { box-shadow: 0 0 0 4px rgba(74, 140, 255, 0.3) }
.raised { box-shadow: 0 1px 2px #00000060, 0 8px 24px #00000040 }
.pressed { box-shadow: inset 0 2px 4px #00000080 }
.bevel { box-shadow: inset 0 1px 0 #ffffff30, 0 2px 6px #00000050 }
.flat { box-shadow: none }
```

A shadow follows the corners of the box, also when each corner has its own radius. Under a box that you can see through (a glass panel), the part of the shadow under the box is not drawn, as in a browser.

Shadows animate: shadow by shadow, and a list that is shorter counts as filled up with shadows that show nothing. An outer shadow and an `inset` shadow at the same place in the list do not blend. They switch.

### Backgrounds

`background-image` puts one or more pictures over `background-color`. Layers are separated by commas. The first layer is on top.

- `linear-gradient([angle | to side,] color [place], color [place], ...)`. The angle is in `deg`, `turn` or `rad`: `0deg` points up, `90deg` to the right. `to right`, `to bottom left` and so on also work. Without a direction the gradient runs from top to bottom.
- `radial-gradient([circle | ellipse] [size] [at x y,] color [place], ...)`. It runs from the center to the edge that the size names. The size is `farthest-corner` (the default), `closest-side`, `farthest-side`, `closest-corner`, one length for a circle (`600px circle`, `circle 40px`), or two lengths or percentages for an ellipse (`ellipse 30% 10%`: the percentages are of the width and of the height). The shape and the size come in any order. The place after `at` is one or two words, as in `background-position`: `at top`, `at 30% 70%`, `at right bottom`.
- `repeating-linear-gradient(...)` and `repeating-radial-gradient(...)`. The stops start again after the last one. Use it for stripes and rings.
- `conic-gradient([from angle] [at x y,] color [place], ...)`: round the centre, clockwise from the top (or from `from`). Places are angles (`90deg`) or percentages of the turn. `repeating-conic-gradient(...)` starts the stops again. It is drawn as a picture (at twice the box's size, at most 1024 pixels a side), made once while the box keeps its size.
- `url(name)`. The same names as the `src` of an `image`: a name the app registered (`ui.set_image`, `ui.add_svg`), or an asset file. An SVG file works too. See [Pictures in url()](#pictures-in-url).
- `image-set(url(a.png) 1x, url(a@2x.png) 2x)` (also `-webkit-image-set`, and a name in quotes for `url()`): the picture for the screen's scale. The one with the smallest resolution that is at least the scale is taken, else the largest. A resolution is `2x`, `2dppx` or `192dpi`; `type()` is read and left out. A `2x` picture is drawn at half its pixel size.
- `cross-fade(url(a.png) 30%, url(b.png))`: the pictures (or gradients) mixed, each by its part. A part without a percentage gets what is left of 100%. The old form `-webkit-cross-fade(a, b, 0.3)` is `b` at 30%.

A gradient mixes its colors in sRGB. Write `in` and a color space after the direction to mix them there, as `color-mix()` does: `linear-gradient(to right in oklch, red, blue)`, `radial-gradient(circle in oklab, ...)`, `conic-gradient(from 0deg in hsl longer hue, ...)`. The spaces are those of `color-mix()`; a space with a hue (`hsl`, `hwb`, `lch`, `oklch`) also takes `shorter`, `longer`, `increasing` or `decreasing hue`. The renderers mix in sRGB, so the gradient gets more stops in between (20 at most).

A place is `px` or `%` of the gradient line. Stops without a place are spread evenly. A gradient can have up to 20 stops.

```css
.sky { background-image: linear-gradient(to bottom, #1e3a8a, #60a5fa 60%, #fde68a) }
.spot { background-image: radial-gradient(circle at 30% 30%, #ffffff40, #ffffff00 60%) }
.stripes { background-image: repeating-linear-gradient(45deg, #00000000, #00000000 8px, #ffffff18 8px, #ffffff18 16px) }
.wheel { background-image: conic-gradient(red, yellow, lime, aqua, blue, magenta, red); border-radius: 50% }
.pie { background-image: conic-gradient(#4a8cff 0 40%, #3fb950 0 75%, #e5534b 0) }
.hero { background-image: linear-gradient(#00000000, #000000c0), url(hero.png); background-size: auto, cover; background-position: center }
.logo { background: image-set(url(logo.png) 1x, url(logo@2x.png) 2x) center / contain no-repeat }
.vivid { background-image: linear-gradient(90deg in oklch, #ff0066, #0066ff) }
.blend { background-image: cross-fade(url(day.png) 70%, url(night.png)) }
```

A gradient without a `background-size` fills the border box. A picture has its own size and starts at the top left corner of the padding box. Change that with these properties. Each is a comma list with one value per layer. A list that is shorter than the list of images starts again from its first value.

- `background-size`: `auto`, `cover` (fills the box, some of the picture may be cut), `contain` (the whole picture fits), or a width and a height in `px`, `%` of the box or `auto`.
- `background-position`: one or two of `left`, `center`, `right`, `top`, `bottom`, a length or a percentage. `50%` puts the middle of the picture on the middle of the box.
- `background-repeat`: `repeat` (the default), `no-repeat`, `repeat-x`, `repeat-y`. `space` shows whole tiles only: the first and the last one touch the edges, and the room that is left is shared between the tiles (with room for one tile only, the position places it). `round` shows whole tiles only too: the tiles are made longer or shorter until they fill the box. Two words set across and down: `space no-repeat`.
- `background-origin`: the box the place and the size measure from: `padding-box` (the default), `border-box`, `content-box`.
- `background-clip`: the box the layer is painted in: `border-box` (the default), `padding-box`, `content-box`, or `text`: only where the node's text is (give the text `color: transparent` to see the background through it). `background-color` takes the clip of the bottom layer.

The `background` shorthand sets all of them and the color. Each layer has an image, a place, `/` and a size, a repeat, and one or two boxes (origin, then clip; one box is both), in any order. The color goes in the last layer.

```css
.panel { background: #20242c }
.tile { background: url(dots.png) 0 0 / 16px 16px repeat, #101318 }
.banner { background: url(logo.png) right 12px / auto 24px no-repeat, linear-gradient(#2b3340, #1c222c) }
.glass { border: 8px solid #ffffff30; background: #20242c padding-box }
.title { background: linear-gradient(90deg, #ff6a00, #ee0979) text; color: transparent }
```

The background follows the corners of the box. Things to know:

- `background-gradient-to` still works, but the standard form is better. It is the same as a `linear-gradient` from `background-color` to that color.
- A gradient with a `background-size` is drawn as tiles. More than 1024 tiles in one box are not drawn: make the tiles larger, or use a repeating gradient.
- A background changes in a transition or in keyframes. Two gradients of the same kind with the same number of stops blend stop by stop. All other backgrounds cross-fade.
- A gradient that fills the box fills the clip box (CSS sizes it to the origin box).
- Not supported: the sizes `closest-side` and `farthest-side` of a radial gradient.

`background-attachment` says how a layer moves, one value per layer:

- `scroll` (the default): with the box.
- `fixed`: the layer stays still in the window while the page scrolls. Its place and its size measure from the window; it shows only inside the box.
- `local`: in a scroll container, the layer scrolls with the content. Its place and its size measure from the scrolled content, so it can be as tall as the content.

`background-blend-mode` mixes each layer with the layers below it and with `background-color`, with the modes of `mix-blend-mode`, one value per layer. Only the box's own background takes part, not what is behind the box.

```css
.hero { background: url(sky.png) center / cover fixed }
.chat { overflow: auto; background: linear-gradient(#fff, #eef) local }
.duotone { background-image: url(photo.png), linear-gradient(#f06, #08f); background-blend-mode: luminosity, normal }
```

A box with a `fixed` or `local` layer is drawn again in each frame in which something scrolls; other boxes are not.

### Pictures in url()

A `url()` in `background-image`, `mask-image`, `border-image-source` and `mask-border-source` names a picture: a name the app gave to `ui.set_image` or `ui.add_svg`, else a file of the [assets](assets.md) (a path or, with a URL source, a URL), else a `data:` URL. A file loads by itself the first time a style uses it, as in browsers: no `image` node has to ask for it. Pictures decode on a worker and show at a later `update`; a local SVG file is read at once, so it is in the first frame. `ui.assets_pending()` counts these files too.

- **SVG.** A file is SVG when its name ends in `.svg`, when a `data:` URL has the type `image/svg+xml`, or when its content starts with `<svg` or `<?xml`. It is drawn as vectors at the size that CSS gives it, with the pixels of the screen, so its edges are sharp at every scale. A new size of the box draws it at the new size.
- **Its size** (`background-size: auto`, as CSS Images 3 says): the `width` and `height` of its root element. A side that is not given comes from the other side and the ratio of the `viewBox`. With no size at all, the `viewBox` ratio is fitted into the box (as `contain`), and with no `viewBox` either, it fills the box. `contain`, `cover` and lengths use the ratio. In a tile of another shape the picture is fitted and centred, as `preserveAspectRatio` does by default.
- **Colors.** `currentColor` in the file is black, as in browsers: a picture in a `url()` does not see the page's CSS. To color an icon, use it as a mask on a box with a background: `.icon { background: currentColor; mask: url(icons/star.svg) center / contain no-repeat }`.
- **Masks** take the alpha of the picture (`mask-mode: alpha`, and `match-source` for a picture), or its luminance with `mask-mode: luminance`.
- **Problems** are warnings, once per name: a file that is not there (`url(icons/x.svg): icons/x.svg: not found in the assets`) or that does not parse. Then the layer draws nothing; a mask layer hides the box, as in browsers.
- Without any asset source a name that is not registered draws nothing and gives no warning: the app may register it later. In a sandboxed document a `url()` of its CSS loads no file yet.

```css
.signmark { width: 40px; height: 40px; background: currentColor; mask: url(icons/signs/pisces.svg) center / contain no-repeat }
.pattern { background: url(dots.svg) 0 0 / 16px 16px repeat }
.frame { border: 12px solid transparent; border-image: url(frame.svg) 30 round }
```

### Borders and outlines

`border-width`, `border-color` and `border-style` set all four sides. Each side also has its own three properties, such as `border-top-width`, `border-top-style` and `border-top-color`. A side that sets nothing has the value for all sides.

`border-style` is `solid` (the default), `dashed`, `dotted`, `double` (two lines, a third of the width each), `groove`, `ridge`, `inset`, `outset` (shaded with a darker form of the color), `none` or `hidden`. A side with `none` or `hidden` is not drawn and takes no room.

As in browsers, the width of a border, an outline and a column rule is whole device pixels. A width over 0 is at least one device pixel, and a larger width is rounded down. On a screen with a pixel scale of 1, `0.5px` and `1.5px` are both 1px. On a screen with a scale of 2 they stay what they are. The layout and the paint use the same width.

The shorthands take a width, a style and a color in any order: `border` for all sides, and `border-top`, `border-right`, `border-bottom` and `border-left` for one side. As in CSS, a part that is left out gets its start value: the width 3 and the style `none`. So write the style. Without a color, the color is `currentColor`, the text color. A border with no `border-color` at all has the text color too (the CSS start value), so `border: 2px solid; border-top-color: transparent` is a spinner in the text color.

```css
.field { border: 1px solid #3a3d44 }
.field:focus { border-color: #4a8cff }
.tab { border-bottom: 2px solid #4a8cff }
.drop { border: 2px dashed #ffffff60; border-radius: 8 }
.rule { border-top-width: 1px; border-color: #ffffff20 }
.frame { border-width: 1px 4px; border-color: #30343c #4a8cff }
```

Each corner can have its own radius. `border-radius` takes one to four values, from the top left corner clockwise. After a `/` come the radii down the sides: then a corner is a quarter of an ellipse. The corner properties take one length, or two (across, down). A percentage is of the box's width across and of its height down: `border-radius: 50%` is a circle for a square box and an ellipse for others.

```css
.tab { border-radius: 8px 8px 0 0 }
.leaf { border-radius: 24px 0 }
.pill { border-radius: 999 }
.egg { border-radius: 60px / 40px }
.note { border-top-left-radius: 16px; border-bottom-right-radius: 16px 8px }
.avatar { border-radius: 50% }
```

Radii that do not fit in the box are made smaller together, as in a browser. The background, the border, the shadows and the clip of `overflow: hidden` all follow the corners.

`outline` draws a ring around the border box. It takes no room in the layout and moves nothing. Use it for a focus ring. `outline-offset` is the gap between the box and the ring. Without a color the ring has the text color.

```css
button:focus-visible { outline: 2px solid #4a8cff; outline-offset: 2 }
.error { outline: 1px dashed #ff5a5f }
```

Things to know:

- A shorthand also works in a `style` attribute and in `Ui::set_style`. From code, `ui.set(node, "border", ...)` does not: set the single properties.
- Dashes and dots are fitted to each straight side. They do not bend around a round corner: the corner is drawn solid in the colors of its two sides.
- When each corner of a box with `overflow: hidden` has a different radius, its children are drawn into a picture of their own (a layer), and text in it is gray. One radius for all corners has no such cost.
- `backdrop-filter` follows the corners too, each with its own radius.
- `outline-style` takes the same styles; `double`, `groove`, `ridge`, `inset`, `outset` and `auto` draw it solid.
- Not supported: `outline` with a different width per side.

**`border-image`** draws a picture over the border area instead of the border. The picture is cut into nine parts: four corners, four edges and the middle. The corners are drawn in the corners of the border, the edges along its sides.

- `border-image-source`: `url(name)` (also an SVG file, see [Pictures in url()](#pictures-in-url)) or a gradient (it is as large as the border area). While a picture is not loaded, the border is drawn as usual.
- `border-image-slice`: where the picture is cut, from each edge: one to four numbers (pixels of the picture) or percentages of its size, like `margin`. `fill` draws the middle part too, over the background. Default: `100%`.
- `border-image-width`: how wide each edge part is: numbers (times the border width, the default `1`), lengths, percentages of the area, or `auto` (the size of the cut). Parts that do not fit are made smaller together.
- `border-image-outset`: how far the drawing reaches out of the border box: numbers (times the border width) or lengths.
- `border-image-repeat`: how the edges and the middle fill their part: `stretch` (the default), `repeat` (pieces of their own size from the middle out), `round` (whole pieces, made longer or shorter) or `space` (whole pieces with the room shared between them). One word, or across then down.

The `border-image` shorthand (also `-webkit-border-image`) takes the source, the slice, `/` the width, `/` the outset and the repeat. The border keeps its width in the layout: give the node a `border` with a style other than `none`, else its width is 0 and nothing shows.

```css
.frame { border: 12px solid transparent; border-image: url(frame.png) 30 round }
.fancy { border: 8px solid; border-image: linear-gradient(45deg, #ff6a00, #ee0979) 1 }
.stamp { border: 10px solid; border-image: url(stamp.png) 33% fill / 10px / 4px space }
```

`border-image-slice`, `-width` and `-outset` animate side by side while both values have the same kinds (numbers with numbers, lengths with lengths). The border image does not follow `border-radius`, as in CSS.

### Inline boxes

A `span` (or a `text` with `display: inline` inside a `text`) can have a background, a border, a radius, padding and margins, as on the web. Its margin, border and padding on the left and right make room in the line at its two ends; on the top and bottom they are drawn around its letters (the font's ascent and descent) and do not move the lines. The box is drawn behind the text, on every line the span is on.

`box-decoration-break` says what happens where the span breaks across lines: `slice` (the default) cuts the box at the line ends, so only the first piece has the start side and only the last the end side, and a cut piece has square corners. `clone` gives every piece both sides. With `clone` the room at a cut is not made: the side is drawn over the line's end.

```css
.tag { background-color: #fde68a; padding: 1px 6px; border-radius: 4px; margin: 0 2px }
code { background-color: #f1f5f9; border: 1px solid #cbd5e1; padding: 0 3px }
.quote { background-color: #e0f2fe; padding: 2px 4px; box-decoration-break: clone }
```

### Text extras

```css
a, .link { text-decoration: underline }
.link:hover { text-decoration: underline dotted #4a8cff 2px }
.old-price { text-decoration: line-through; color: #888 }
.title { white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
.label { text-transform: uppercase; letter-spacing: 0.08em }
.url { word-break: break-all }
.code { overflow-wrap: normal }
p { text-indent: 1.5em }
.amount { font-variant-numeric: tabular-nums }
sup, .sup { vertical-align: super; font-size: 0.75em }
.article p { text-align: justify; hyphens: manual }
.teaser { line-clamp: 3 }
h1 { text-wrap: balance }
p { text-wrap: pretty; hyphens: auto; hyphenate-character: "\2010" }
.quote { text-align: justify; text-align-last: center }
.ja { line-break: strict }
button { text-box: trim-both cap alphabetic }
.spaced { word-spacing: 4px }
.plain { font-variant-ligatures: none }
.figures { font-feature-settings: "tnum", "liga" 0 }
.old { font-variant-numeric: oldstyle-nums slashed-zero }
.fraction { font-variant-numeric: diagonal-fractions }
.ordinal-sup { font-variant-position: super }
.fancy { font-feature-settings: "ss03", "salt" 2 }
.strict-faces { font-synthesis: none }
.link { text-underline-offset: 3px; text-decoration-thickness: 8% }
.formula { text-decoration: underline; text-underline-position: under }
.strike-through-ink { text-decoration: underline; text-decoration-skip-ink: none }
pre { tab-size: 4 }
.caps { font-variant-caps: small-caps }
.tight { font-kerning: none }
.narrow { font-stretch: condensed }
```

**`text-align: justify`** makes every line that wrapped as wide as the text node: the room left goes to the spaces of the line. The last line of a paragraph starts at the start side. Right-to-left lines are not stretched.

**`line-clamp: 3`** (also written `-webkit-line-clamp`) shows three lines at most; the last one ends with "…", and the box is as high as the lines it shows. It counts the lines of the box's own text: words in spans, bold pieces, links, bound values and `<text>` elements are lines of one text, and the last line ends with "…" (a box in the text or a right-to-left part on the last line: the lines are cut with no "…"). The clamp does not reach into block children (a `p` in the `div`): put it on the block that holds the lines. `display: -webkit-box` and `-webkit-box-orient` are not needed (and `display: -webkit-box` is an error: leave it out).

**`hyphens`**: a soft hyphen in the text (U+00AD, `&shy;`) is a place to break a word; a line that breaks there shows a hyphen. `hyphens: none` does not break there. `auto` also breaks English words where the hyphenation patterns of TeX (hyph-en-us, the Cargo feature `hyphenation`, on by default; about 32 KB) allow it, leaving two letters before the break and three after it. A word is a run of ASCII letters of five or more; words in capitals, words with digits or other letters (`café`) and text with right-to-left parts are not hyphenated. A browser hyphenates only text whose language it knows; here text with a `lang` that is not English is not hyphenated, and text without a `lang` is taken as English. Without the feature `auto` works like `manual`. The min-content width counts the parts of a word, each with its hyphen, as browsers do.

**`hyphenate-character`** is what such a line ends with: `auto` is a hyphen, or a quoted text of one to four characters (`"="`, `"\2010"`).

**`text-wrap`** is the shorthand of **`text-wrap-mode`** (`wrap`, `nowrap`) and **`text-wrap-style`**. `balance` gives the lines of a short text (2 to 10 lines) about the same length: the text takes the narrowest width that needs no more lines. For headings. `pretty`: when the last line of a paragraph is short (less than two fifths of the width, often one word), the last four lines or fewer take other breaks, each break a word from where the usual wrap puts it, so that the last line is not short and the lines before stay full. It changes nothing when no such breaks exist (as in Chromium, a long word can leave the last line short). The lines are as many as without it. `auto` and `stable` wrap as usual; `nowrap` is one line. **`white-space`** is the shorthand of **`white-space-collapse`** and `text-wrap-mode`: a later longhand changes one part of an earlier shorthand, and a later shorthand sets both longhands, as on the web.

**`text-align-last`** aligns the last line of each paragraph (and a line before a line break): `start`, `end`, `left`, `right`, `center` or `justify` (the last line fills the width too). `auto` is `text-align`, but `start` for `justify`. One line of text is a last line.

**`line-break`** sets the rules for line breaks in Chinese and Japanese text. `strict`: no line starts with a small kana (ぁ, っ, ャ ...), the prolonged sound mark ー or an iteration mark. `auto` and `normal` let a line start with a small kana, not with an iteration mark (々, ゝ, ヽ, 〻) or 〜. `loose` lets it start with those too. `anywhere`: a line may break between any two characters, also inside a word and before punctuation (unlike `word-break: break-all`).

**`text-box`** (`text-box-trim` and `text-box-edge`) cuts the space above the first line and below the last line of a text node, so the letters sit tight in the box: `trim-both cap alphabetic` makes the box as high as a capital letter (`cap`: the font's capital height, `ex`: its x-height, `text`: its ascent; below: `alphabetic` is the baseline, `text` the descent). The lines keep their distance. It is not inherited: set it on the text node (on a box it does nothing; on the web it trims the first and last line inside the box).

**`word-spacing`** adds pixels after every space.

**`font-feature-settings`** turns OpenType features on or off: a tag alone or `on` is on, `0` or `off` is off, a higher number picks an alternate (`"salt" 2`, `"aalt" 3`). Every substitution feature of the font's GSUB works: `onum`, `lnum`, `frac`, `ordn`, `zero`, `sups`, `subs`, `ss01` to `ss20`, `swsh`, `salt`, `dlig`, `calt`, the Japanese forms and the others, with single, alternate, ligature, contextual and chained contextual lookups (a lookup that makes one character into several glyphs, and reverse chaining lookups, are not applied). `tnum`, `kern` and the capital forms (`smcp`, `c2sc`, `pcap`, `c2pc`, `unic`, `titl`) work like the `font-variant-*` values they stand for (so a font without small capitals gets them made). Of the positioning features (GPOS) only `kern` and the mark placement are read: `cpsp`, `palt` and the other GPOS features change nothing. Contextual alternates (`calt`) are used only when asked for, not by default as in browsers. The features are read from the text node and apply to all its text, and a run of text is shaped up to a space: a contextual lookup does not see the word before or after.

The **`font-variant-*`** properties name the common features: `font-variant-ligatures` (`none` and `no-common-ligatures` turn `liga` and `clig` off; `discretionary-ligatures` is `dlig`, `historical-ligatures` `hlig`, `contextual` `calt`), `font-variant-numeric` (`lining-nums` `lnum`, `oldstyle-nums` `onum`, `proportional-nums` `pnum`, `tabular-nums` `tnum`, `diagonal-fractions` `frac`, `stacked-fractions` `afrc`, `ordinal` `ordn`, `slashed-zero` `zero`), `font-variant-east-asian` (`jis78` to `jis04` are `jp78` to `jp04`, `simplified` `smpl`, `traditional` `trad`, `full-width` `fwid`, `proportional-width` `pwid`, `ruby`), `font-variant-alternates: historical-forms` (`hist`; the forms that need `@font-feature-values` are not read: write `font-feature-settings`) and `font-variant-position` (`sub` `subs`, `super` `sups`; a font without them shows the usual glyphs, as in Chrome). `font-feature-settings` comes after them, so it can turn one of their features off again.

**`font-synthesis`** says which faces may be made when the family lacks them: `weight` (a bold drawn heavier), `style` (an italic slanted), `small-caps` (small capitals from the capitals). `none` makes none: a missing bold or italic shows the nearest real face, and missing small capitals the letters as they are. The longhands are `font-synthesis-weight`, `font-synthesis-style` and `font-synthesis-small-caps` (`auto` or `none`).

**`font-optical-sizing`**: `auto` gives a variable font with an optical size axis (`opsz`) the font size as its optical size, in whole pixels; `none` leaves the axis at its default (`font-variation-settings` can still set it).

**`font-variant-caps`** shows the letters in capital forms. The font's own OpenType forms are used when it has them: `small-caps` (`smcp`), `all-small-caps` (`c2sc` and `smcp`), `petite-caps` (`pcap`), `all-petite-caps` (`c2pc` and `pcap`), `unicase` (`unic`), `titling-caps` (`titl`). The built-in `sans` and `mono` have small capitals. When a font lacks them, small capitals are made as browsers make them: the capital letter at 0.7 of the font size. Petite capitals fall back to small capitals, `unicase` makes the capital letters small, and `titling-caps` shows the usual capitals. Digits and other characters do not change. **`font-variant`** is the shorthand: it sets the six `font-variant-*` properties from its words (`font-variant: small-caps tabular-nums super`); `font-variant-emoji` words are read and change nothing. `font: small-caps condensed 16px sans` sets `font-variant-caps` and `font-stretch` too.

**`font-kerning: none`** turns pair kerning off (the font's GPOS `kern` feature or its `kern` table); `auto` and `normal` keep it on.

**`tab-size`** sets how far apart the tab stops are: a number of spaces (the width of the space, with `letter-spacing` and `word-spacing`) or a length. The default is 8, as on the web. A tab character goes on to the next stop, counted from the start of its line (a stop nearer than half a space is passed); `0` makes tabs take no room. In a line with right-to-left parts a tab is one tab size wide. Text nodes keep their tabs with every `white-space` value (see below).

**`text-underline-offset`** moves the underline: a length or a percentage of the font size below the baseline (negative values move it up). **`text-underline-position: under`** puts it below the descenders, where it does not cross letters like g and p; an offset then counts from there. `auto` and `from-font` are where the font puts the line. A percentage of **`text-decoration-thickness`** or **`text-underline-offset`** is of the font size of each piece of text, so a child with another font size gets its own. Both can be animated and transitioned (in px; `auto` moves like 0). The lines are rectangles in the display list, so every renderer draws them the same.

**`text-decoration-skip-ink`**: with `auto` (the default, as on the web) and `all`, an underline or an overline leaves a gap where a letter crosses it (the descenders of g, j, p, q and y, an accent above a capital), with room of one line thickness on each side of the ink. `none` draws the line through the letters. A `line-through` and a `wavy` line never have gaps (a wave is as high as three lines: cut at every letter it would be bits). The gaps come from the outlines of the glyphs: when the text is laid out, the line is cut into pieces, and each piece is a rectangle (or a piece of the wave) in the display list, so every renderer draws the same. What a glyph covers at the height of a line is kept, so a new layout of the same text reads no outline again. `auto` makes gaps at every glyph, like `all`. Emoji and other picture glyphs make no gaps. With `text-underline-position: under` the line is below the descenders and has no gaps.

**`text-decoration`** is the shorthand of the four `text-decoration-*` properties (lines, style, color, thickness, in any order).
The lines are drawn per text line, at the place and with the thickness the font asks for (else a tenth and a fifteenth of the font size).
Every style is drawn as such, and its pattern grows with the thickness: `double` is two lines with a gap of one line, `dotted` round dots one dot apart, `dashed` dashes three times as long as the line is thick, `wavy` a wave three times as high as the thickness.
The dots, dashes and waves of one text line join across spans (the pattern starts at the left of the text) and are cut at the ends of the decorated text.
Where this differs from the web: the decoration is an inherited property here. A text node and its spans take it from the box around them, as on the web, but a child can switch it off with `text-decoration: none`, and each piece of text draws its own line in its own font size.
Text fields (`input`, `textarea`) draw no decoration. The lines are made with the text: a change of the decoration (also of its own color or thickness) lays that text node out again, which is cheap. A change of the text color alone does not.

**`text-overflow: ellipsis`** ends a line that is too wide with "…". As on the web it needs one-line text (`white-space: nowrap`) and a box that clips (`overflow: hidden` or another value that is not `visible`).
It works for left-to-right text without boxes inside; other text is clipped. For several lines, use `line-clamp`.

**`text-transform`** changes the letters shown; the `text` property keeps what was written. `capitalize` makes the first letter of every word upper case. Text fields show what was typed.

**`white-space`**: text nodes always keep the spaces and line breaks of their `text` (markup collapses white space when it reads loose text, as HTML does; a `text="..."` attribute is kept as written).
So `pre-wrap` and `pre-line` wrap like `normal`, and `pre` is one line per line break like `nowrap`. With `break-spaces`, spaces at the end of a line take room and wrap instead of hanging out of the line. With `pre` (and `white-space-collapse: preserve` or `preserve-spaces` with `nowrap`), they take room and do not wrap, as on the web: a list marker `1. ` keeps the room of its space. Of the values of `white-space-collapse`, `collapse` and `preserve-breaks` change nothing in a text node.

**`overflow-wrap`** says what happens to a word wider than the line. The default is `normal`, as on the web: a line breaks only between words, and a word wider than the box stays whole and sticks out of it. `break-word` cuts the word at the end of the line; `anywhere` does too, and its cuts also count for the min-content width (a long URL then lets its box shrink). A textarea has `break-word`. Give text that can hold long words without spaces (URLs, chat messages) `overflow-wrap: anywhere`. `text-wrap: balance` and `pretty` only use the breaks between words. **`word-break: break-all`** lets a line break between any two characters; `keep-all` stops breaks between Chinese, Japanese and Korean characters.

**`text-indent`** moves the start of the first line. It works for left-to-right text.

**`vertical-align`** on a span takes `sub`, `super`, a length and a percentage of the line height: the span is lowered or raised and its line grows to make room (`sub` by a fifth of the font size, `super` by a third). The font size stays: set a smaller one as browsers' built-in sheets do.
On a box in text, `text-top` and `text-bottom` put the box at the top or bottom of the letters, worked out from the font size (0.9 em above and 0.25 em below the baseline).

**Selecting text.** As in a browser, the user can select the text of text nodes with the mouse, and copy it with Ctrl+C (Cmd+C on macOS) or the right-click menu. The app reads it with `Ui::selected_text` (the same call that gives the selection of a text field). Native widgets take part by the same rules: a `math` formula is selected as a whole where `user-select` allows it, and a native widget with text of its own is selected like a text node ([native-widgets.md](native-widgets.md#selection-and-copy)).
A press starts the selection and a drag extends it; a double click selects a word, a third click the whole text node; Shift with a press extends the selection there is.

```css
.toolbar-label { user-select: none } /* this text cannot be selected */
.code { user-select: all }           /* one click selects the whole block */
.card { user-select: contain }       /* a selection started here stays here */
```

How renderfi selects text, and where it differs from browsers:

- The default `auto` takes the value from above, and at the top it means `text`: plain text can be selected, as in browsers. Widget chrome is `none` by default, as in browsers: buttons, menus, tabs, tree rows and the other parts that [Widgets](widgets.md#selecting-text) lists. A stylesheet can set `text` on them again.
- A selection runs in tree order from the press to the pointer, over whole text nodes in between. A text node is one unit: its spans take the node's value (`user-select` on a span is not used).
- `none` leaves the text node out of the selection and the copy; a press on it starts no selection. A child can set `text` again.
- `all`: a press selects the whole box at once (all text nodes in it), and a selection that reaches into the box takes all of it.
- `contain`: a selection that starts inside the box stays inside it.
- A drag selects only while the pointer is over text: over a gap or a box without text the selection stays as it was.
- A press that starts a drag does not select: on a node with `on-drag`, `on-pan`, `on-swipe` or `draggable` (or below one), and in a `scroll-drag: mouse` container. `draggable` is the HTML attribute; with `drag-data` it is a drag source of [drag and drop inside the app](markup.md#drag-and-drop-inside-the-app).
- Text fields (`input`, `textarea`) keep their own selection and always select, whatever `user-select` says. A press in a field drops the selection of plain text. There is one selection at a time.
- A `readonly` field works like a browser's readonly input: the user can select and copy its text and use Select All, but not change it, and it shows no caret. A `disabled` field takes no input at all: no focus, no selection, no copy.
- The copy joins the text nodes with line breaks. Keys (Shift with arrows, Ctrl+A) do not select plain text; the Select All of the right-click menu (rf-widgets) selects all the text of the UI, or of the `contain` box around the click.
- `cursor: auto` (the default) shows the text cursor (I-beam) over text that can be selected and over text fields, and the arrow over everything else. `cursor: pointer` on a link or a button, or any other value, wins.
- `::selection { color }` draws selected text in that color, and `::selection { background-color }` fills behind it (both inherited). Without them the text keeps its color and the background is the text color at 30%.
- `caret-color` colors the caret of a text field and of the code editor; `auto` (the default) is the text color, and `transparent` hides the caret.
- `contenteditable` is not supported: markup with it gets a warning. Use an `input`, a `textarea` (with `rich` for styled text) or the code editor.

**`font-variant-numeric: tabular-nums`** gives the digits 0 to 9 one width, so numbers line up in columns. When the font has tabular digits (the OpenType feature `tnum`), its own digit shapes are used. When it has none, nothing changes, as in browsers: the digits keep their own widths. The built-in fonts already have digits of one width.

### Crisp text

Text is fitted to the pixel rows (light hinting): the baseline, the height of small and capital letters and thin horizontal strokes land on whole pixels. Only heights move, so widths and the layout stay exactly the same. The x-height is rounded up a little more often, and the other heights grow with it, as FreeType does on Linux, so small text is as tall as in Chrome there. The coverage of the edges is corrected for the text color as Chrome on Linux does it (Skia's text gamma): light text on a dark background is a little stronger, dark text stays as it is. The strokes are not made wider. Two inherited properties change this:

| `font-smooth` | text edges |
|---|---|
| `auto` | LCD (subpixel) smoothing when it works well, else gray |
| `subpixel` | LCD smoothing at any scale |
| `grayscale` | gray smoothing, no color fringes |
| `none` | pixels are on or off |

| `text-rendering` | glyph shapes |
|---|---|
| `auto`, `optimizeLegibility` | hinted: crisp |
| `geometricPrecision` | the exact outlines, no hinting (the baseline is still on a whole pixel row). For text that is zoomed, so its heights do not jump from row to row |
| `optimizeSpeed` | hinted, and never LCD smoothing |

LCD smoothing uses the red, green and blue stripes of the screen's pixels as extra resolution. It needs to know their order: the window layer reports it and the app passes it on with `ui.set_subpixel_order` (C: `rfSetSubpixelOrder`; apps that draw with `rf_app::Renderer` get this for free; `RF_SUBPIXEL=rgb` forces an order). Without an order all text is gray. `auto` uses LCD smoothing at a scale below 2. LCD text always falls back to gray where it would be wrong: text that is not opaque (an `opacity` or a color with alpha), a window that is not opaque, text inside a `transform` that turns, scales or animates, and GPUs without dual-source blending. Text inside such a transform is also drawn without hinting. A transform that only moves keeps LCD text. Each window has its own order: it can be on another screen.

`ui.set_text_contrast(0.0..=1.0)` (C: `rfSetTextContrast`) sets how much of that correction is used. The default is `1`, the same as Chrome on Linux; `0` draws the plain outlines.

```css
:root { font-smooth: subpixel }
.photo-caption { font-smooth: grayscale }
.anim { text-rendering: geometricPrecision }
.pixel-font { font-smooth: none }
```

The web writes `font-smooth` as `-webkit-font-smoothing` (or `font-smoothing`): `antialiased` is `grayscale`, `subpixel-antialiased` is `subpixel`, and `auto` and `none` are the same. Both spellings work.

Set them on `:root` for the whole app. A theme can override them like any other rule.

**Where glyphs go on the pixel grid.** renderfi places upright text as Chrome and Skia do. The baseline of each line goes to a whole device pixel row, after the screen's scale (1.25, 1.5, 2, 3) and any transform that only moves or scales the text. So the tops and bottoms of the glyphs are crisp at every scale, also with `geometricPrecision`. Along a line each glyph sits at one of four positions within a pixel (quarter device pixels): the spacing of the letters stays true, and a glyph has at most four pictures per size in the cache. A text moved by a fraction of a pixel (`translate(0, 0.3px)`, a translate animation) shows the same glyph pixels, a whole row higher or lower. Only two kinds of text are not snapped: text inside a transform that turns or animates (its pixels are drawn through the transform), and text whose box moves or grows in a layout animation (its box is off the pixel grid too, so the text moves smoothly with it on quarter pixels). Both are snapped again when they come to rest.

### Fonts, emoji and other scripts

Two fonts are built in: `sans` (Noto Sans, regular and bold) and `mono` (Noto Sans Mono). With only these a UI looks the same on every machine. A bold or italic face that is missing is made from the regular one (bolder strokes, a slant), so `font-weight: bold` and `font-style: italic` always do something. Every other weight is drawn too: see [how weights are drawn](#how-weights-are-drawn).

`ui.enable_system_fonts()` adds the fonts installed on the machine. It is off by default and cheap to turn on: the list of fonts is read (from a cache file) the first time it is needed, and a font file is opened the first time one of its glyphs is used. Text that the built-in fonts cover costs nothing extra. With system fonts on:

- **Missing characters** come from the best installed font, one character at a time: other scripts (Chinese, Japanese, Korean, Arabic, Hebrew, Thai, ...), symbols and emoji. The choice looks at the style (sans, serif or mono, weight, italic) and prefers a font made for that script.
- **Emoji** are drawn in colour by the system's emoji font (Noto Color Emoji, Twemoji and others; layered `COLR`, bitmap `CBDT` and `sbix`, and `SVG` fonts all work). They ignore `color` but follow `opacity`. `U+FE0F` after a symbol asks for the emoji form, `U+FE0E` for the text form.
- **`font-family`** can name any installed family, and the CSS generic families `serif`, `cursive`, `fantasy`, `emoji`, `math`, `system-ui`. The first family of the list that exists is used. `sans-serif` and `monospace` are the built-in fonts.
- **Bold and italic** use real faces of the family when the system has them.

```css
.article { font-family: "Noto Serif", "DejaVu Serif", serif; font-size: 16 }
.code { font-family: "JetBrains Mono", monospace }
.quote { font-style: italic }
.label { font-family: sans; font-weight: bold }
```

A font the app ships: `ui.fonts_mut().add(Font::from_bytes(bytes)?)`, then name its family in `font-family`. It works without system fonts. An emoji font added this way and put in the fallback chain (`fonts_mut().set_fallbacks`) gives the same emoji on every machine.

**In a browser** a page cannot read the installed fonts. There the browser draws what the app's fonts do not have: a grapheme cluster that no font has (an emoji sequence, a flag, a keycap, a Chinese character), and an emoji that no colour font has, becomes one glyph that the browser measures and draws with its own fonts (system-ui, then the emoji fonts). Letters of one word that join (an Arabic word) go to the browser as one glyph, so they join; the caret still stops between them. Emoji keep their colours, other text takes `color`. See "Fonts, emoji and other scripts" in [the web](../platforms/web.md). The hook is the cluster fallback of the font collection, `FontCollection::set_cluster_fallback`, which takes a [text provider](plugins.md#text-shaping-and-glyph-outlines); a native app can set one too.

#### @font-face

A stylesheet can name font files itself, like on the web. Here no file is there, and the warnings say what happened:

```css bad
@font-face {
  font-family: Brand;
  src: local("Brand"), url(fonts/brand.woff2) format("woff2"), url(fonts/brand.ttf) format("truetype");
  font-weight: 100 900;
  font-style: normal;
  unicode-range: U+0000-00FF, U+0131;
  font-display: swap;
}
.title { font-family: Brand, sans }
```

```text
@font-face 'Brand': fonts/brand.woff2: WOFF2 is not supported; give a .ttf, .otf or .woff file (list it in src too)
@font-face 'Brand': fonts/brand.ttf: no asset source; call Ui::set_assets
@font-face 'Brand': no src could be loaded; text uses the next family of its font-family list
```

- `src` places are tried in order. `url()` is a file of the assets or a URL, read through the asset sources (`ui.set_assets`, `ui.set_url_source`); a relative path is from the sheet's file. A network font never blocks: the text uses the next family of its `font-family` list until the font is there (as `font-display: swap` does in browsers; every `font-display` value works like that). `local()` is an installed font, when system fonts are on.
- TrueType (`.ttf`), OpenType (`.otf`) and WOFF (`.woff`) files work. **WOFF2 does not**: a warning says so and the next place is tried, so list a `.ttf` or `.woff` after it.
- `font-weight` (one weight, or a range like `100 900` for a variable font), `font-style` and `unicode-range` say which text the face is for. Faces of one family with different `unicode-range`s share the text by character.
- `font-variation-settings` in the rule sets axes of a variable font for every use of the face. `font-stretch` (or `font-width`: one width, or a range like `75% 125%` for a variable font) says which widths the face is for (see [Font widths](#font-widths)). `size-adjust: 92.3%` scales the face: its glyphs, advances and metrics (ascent, descent, x-height, cap height, `ch`) are those of the font at 92.3% of the size. `line-height: normal` comes from the scaled metrics; a line height in px or as a number does not. `ascent-override`, `descent-override` and `line-gap-override` (`normal` or a percentage of the font size) take the place of the metrics of the font, and `size-adjust` scales them as well. Each face has its own, so a fallback face can have other values. `font-named-instance` is read and changes nothing; an unknown descriptor gives a warning.
- A rule is loaded once: a sheet loaded again does not load its fonts again. A sandboxed document's `@font-face` rules are not loaded.

#### Variable fonts

A variable font (one file with axes, like `Inter[wght].ttf`) is one face for every weight of its `wght` axis:

- `font-weight` takes any number from 1 to 1000 (`font-weight: 450`) and sets the `wght` axis.
- `font-style: italic` sets the `ital` axis, else `slnt` (to -14 degrees).
- The font size sets the `opsz` axis, in whole pixels (`font-optical-sizing: auto`, the default; `none` leaves the axis at its default).
- `font-variation-settings: "wght" 650, "wdth" 80, "GRAD" 50` sets any axis; it comes after the three above. Axes the font lacks are left out; values are clamped to each axis.

TrueType outlines (`glyf`) vary, with the advances (`HVAR`, or the phantom points of `gvar`). Variable CFF fonts (CFF2) draw their default instance. Kerning and line heights stay those of the default instance.

```css
.light { font-family: Inter; font-weight: 300 }
.wide { font-family: "Roboto Flex"; font-variation-settings: "wdth" 120, "GRAD" -50 }
```

#### Font widths

`font-stretch` (the new name is `font-width`; both work) asks for a narrower or wider face: a keyword (`ultra-condensed` 50%, `extra-condensed` 62.5%, `condensed` 75%, `semi-condensed` 87.5%, `normal` 100%, `semi-expanded` 112.5%, `expanded` 125%, `extra-expanded` 150%, `ultra-expanded` 200%) or a percentage. It is inherited, and percentages animate.

- A variable font with a `wdth` axis takes the width on that axis (`font-variation-settings` comes after it).
- Else the face of the family with the nearest width is used, by the CSS rule: for 100% or less the narrower faces come first, then the wider ones; for more than 100% the other way round. Then the slant and the weight decide, as usual; a weight the face lacks is drawn. The faces are the fonts the app added for the family (with `@font-face` `font-stretch`, else the width the font says) and, with system fonts on, the installed faces of the family.
- A family with one width (the built-in `sans` and `mono`) keeps it: no width is made by drawing, as in browsers.

```css
.table-head { font-family: "Noto Sans", sans; font-stretch: condensed }
.hero { font-family: "Roboto Flex"; font-stretch: 125% }
```

#### How weights are drawn

Every `font-weight` from 1 to 1000 looks different, with any font:

- **A variable font with a `wght` axis** draws the weight with the axis. This is the real design of the font, and it always wins.
- **Other fonts** (static fonts, like the built-in Noto Sans) have a few real faces: the built-in `sans` has 400 and 700, and a family that is installed on the system adds its faces (Light, Medium, Black ...).
- **A weight between two real faces is a blend of both.** Every point of the glyph's outline moves on a straight line from its place in the lighter face to its place in the heavier one, as in a variable font. 550 between regular 400 and bold 700 is half way between the two shapes. At the weight of a face the glyph is that face. So an animated weight changes evenly and has no jump where the nearest face changes, with added fonts, installed fonts or both. A glyph that the two faces do not draw with the same contours and points cannot blend point by point: it is made from the nearer face, with as much ink and the width it has between the two faces, so it fits the blended glyphs next to it.
- **A weight past the lightest or the heaviest face** is made from that face: its strokes are drawn wider or thinner by the difference. 300 heavier makes strokes about 1/20 em wider, and 300 lighter makes them 1/20 em thinner. Horizontal bars change by about two thirds of that, as in real faces. Thinning slows down before a bar loses half of its height, so glyphs never break apart. The text size scales all of it.
- **Advances** grow with the strokes, as in real bold faces. When the family has a real face on the way (regular drawn heavier goes towards bold, bold drawn lighter towards regular), each glyph's advance is mixed from both faces by how far the weight is between them. So the width of a line changes a little with each step, with no jump where the face changes. Without such a face, a weight drawn 300 heavier is about 1/32 em wider per glyph. Monospace fonts keep their advances (their columns stay).
- **Steps**: weights that are drawn this way are rounded to steps of 25 (`450` and `460` look the same). Each step is a glyph in the glyph caches, so a weight animation from 100 to 900 makes at most 33 versions of each glyph, however long it runs.

```css
.thin { font-weight: 200 }    /* regular face, drawn thinner */
.semi { font-weight: 600 }    /* a blend: two thirds of the way from regular to bold */
.black { font-weight: 900 }   /* bold face, drawn heavier */
```

Text is handled in **grapheme clusters** (Unicode UAX #29): a letter with its accents, a flag (two code points), a family emoji (seven code points joined by `U+200D`), a thumb with a skin tone. A cluster is one glyph or one group, a line never breaks inside it, and in an `input` or `textarea` the caret, the selection, Backspace and Delete treat it as one character. The same functions are public as `renderfi::rf_text::grapheme` for your own text code.

```rust
// from: crates/renderfi/examples/guide_api.rs#api-fonts
/// System fonts: emoji in colour, other scripts, families by name.
pub fn fonts_and_emoji() {
    let mut ui = Ui::new();
    // Off by default: with only the built-in fonts a UI looks the same on every machine.
    // Turning it on costs nothing until a character or a family needs an installed font.
    ui.enable_system_fonts();
    let root = ui
        .load_markup(
            r##"<box style="flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0">
                  <text style="font-size: 20">Saved 🎉 <b>3 files</b>, <i>1 skipped</i> ⚠️</text>
                  <text>A family 👨‍👩‍👧‍👦, a flag 🇯🇵 and a thumb 👍🏽 are one character each. 日本語 works too.</text>
                  <text style='font-family: "Noto Serif", serif'>A serif family, when one is installed.</text>
                  <input id="name" text="Zoë 👩‍💻" style="width: 160; padding: 4 6; background-color: #15171b"/>
                </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(480.0, 170.0);

    // The caret steps over whole characters (grapheme clusters), however many bytes they are.
    let field = ui.find("name").unwrap();
    ui.focus(Some(field));
    ui.input(Input::Key { key: renderfi::Key::End, pressed: true, mods: Default::default() });
    ui.input(Input::Key { key: renderfi::Key::Backspace, pressed: true, mods: Default::default() }); // the whole "woman at a computer"
    ui.input(Input::Key { key: renderfi::Key::Backspace, pressed: true, mods: Default::default() }); // the space
    ui.input(Input::Key { key: renderfi::Key::Backspace, pressed: true, mods: Default::default() }); // "ë"
    assert_eq!(ui.get(field, "text").unwrap(), Value::from("Zo"));

    // The same rules are there for your own text code.
    use renderfi::rf_text::grapheme;
    let flags = "🇩🇪🇯🇵";
    assert_eq!(grapheme::graphemes(flags).count(), 2);
    assert_eq!(grapheme::next_boundary(flags, 0), 8);

    let picture = ui.render(480, 170, 1.0); // or `ui.render_to_image(path, &renderfi::ImageOptions::new(480, 170))`
    assert_eq!(picture.width(), 480);
    // What was found. The list is read on first use and kept in a cache file.
    if let Some(index) = ui.fonts().system_index() {
        println!("{} installed font faces", index.faces().len());
    }
    assert!(ui.take_warnings().is_empty());
}
```

Not supported yet: right-to-left layout and Arabic joining (the letters show, unjoined, left to right), the positioning of marks that a font does with `GPOS` (a decomposed "e" + accent can sit beside its letter). On Windows and macOS only the font folders are scanned.

#### Measuring text in code

A web app measures text with `canvas.measureText` or a hidden span: a title that fits its box, a label drawn on a canvas, a column as wide as its longest cell. In renderfi `ui.measure_text` does it without a layout pass. It takes a `MeasureTextInfo`:

- `text`: the text, as it is (spaces are not collapsed).
- `style`: a CSS `font` shorthand (`"600 32px sans-serif"`) or declarations (`"font-size: 20px; letter-spacing: 1px; text-transform: uppercase"`). `var()` is not read here.
- `max_width`: wrap the lines at this width (`None`: one line per line break).
- `white_space`: `WhiteSpace::Nowrap` and the others; `Inherit` takes what the style says.
- `parent`: the node the text inherits its font, size and line height from (`None`: the root).

It gives a `TextMeasure`: `width` (the widest line), `height` (all lines), `line_count` and `baseline` (of the first line, from the top). The numbers are the size a span with that style gets alone in a box below `parent`: the same fonts, fallbacks, family lists, `letter-spacing` and wrapping as layout, and the same units (widths in 1/64 px, as browsers do; heights in 1/64 px on a page of the HTML preset, else whole pixels). The style of one style text is kept, and the layout comes from the text cache that layout uses, so the same text again costs a lookup.

```rust
// from: crates/renderfi/examples/guide_port.rs#measure-text
/// A title that fits its box, as a React app does with a hidden span or
/// `canvas.measureText`: measure the text at one size, then pick the size
/// that fits. No layout pass runs; the numbers are the ones layout gives a
/// span with that style, and the same text again costs a lookup.
pub fn fitted_title(ui: &Ui, title: &str, room: f32) -> f32 {
    let at_32 = ui.measure_text(&MeasureTextInfo { text: title, style: "600 32px sans-serif", ..Default::default() }).unwrap();
    let size = (32.0 * room / at_32.width).clamp(12.0, 32.0).floor();
    // the size chosen fits: one line, no wider than the room
    let style = format!("font: 600 {size}px sans-serif");
    let m = ui.measure_text(&MeasureTextInfo { text: title, style: &style, max_width: Some(room), white_space: WhiteSpace::Nowrap, ..Default::default() }).unwrap();
    assert!(m.width <= room && m.line_count == 1);
    size
}
```

In C it is `rfMeasureText(ctx, &info, &metrics)` with an `RfMeasureTextInfo` and an `RfTextMetrics`; the bindings have `ui.styles.measureText(...)` (Python: `ui.styles.measure_text(...)`).

### Right to left

Arabic and Hebrew are written from right to left. Text with such letters is put in the right order by itself (the Unicode bidirectional algorithm, UAX #9): an Arabic word inside an English sentence, or a number inside Hebrew, needs no CSS. Arabic letters join, and marks sit on their letters. Text without such letters is not touched and costs nothing.

`direction: rtl` (inherited) makes a node right to left. Use it for a UI in a right-to-left language, most simply as `dir="rtl"` on the root:

- **Text**: a paragraph starts at the right. `text-align: start` is the right side and `end` the left; `left` and `right` are always those sides. A bracket shows its mirror image, so `(` still opens.
- **Layout**: a flex `row` runs from right to left (`row-reverse` from left to right), and so do grid columns. In a `column`, `align-items: flex-start` is the right edge. A `block` child that is narrower than its parent sits at the right. An `absolute` box without `left` and `right` starts at the right edge.
- **Not mirrored**: `left` and `right`, the four numbers of `margin` and `padding`, the border sides and corners, and `transform`. Use the logical properties for a side that should follow the direction (see the table below).

The logical properties name a side by the text, not by the screen. Inline is the direction of the text in a line; block is the direction in which lines stack. renderfi puts each value on its physical side when the node's `direction` and `writing-mode` are known, so they follow both:

| logical | physical in `horizontal-tb` with `ltr` |
|---|---|
| `margin-inline-start`, `margin-inline-end`, `margin-inline` | `margin-left`, `margin-right` |
| `margin-block-start`, `margin-block-end`, `margin-block` | `margin-top`, `margin-bottom` |
| `padding-inline-start`, `padding-inline-end`, `padding-block-start`, `padding-block-end`, `padding-inline`, `padding-block` | the same sides of `padding` |
| `inset-inline-start`, `inset-inline-end`, `inset-block-start`, `inset-block-end`, `inset-inline`, `inset-block` | `left`, `right`, `top`, `bottom` |
| `inline-size`, `block-size`, `min-inline-size`, `min-block-size`, `max-inline-size`, `max-block-size` | `width`, `height` and their `min-` and `max-` forms |
| `border-inline-start`, `border-inline-end`, `border-block-start`, `border-block-end`, `border-inline`, `border-block`, `border-inline-width`, `border-inline-style`, `border-inline-color`, `border-block-width`, `border-block-style`, `border-block-color` | the border of one side, or of two |
| `border-inline-start-width`, `border-inline-start-style`, `border-inline-start-color`, `border-inline-end-width`, `border-inline-end-style`, `border-inline-end-color`, `border-block-start-width`, `border-block-start-style`, `border-block-start-color`, `border-block-end-width`, `border-block-end-style`, `border-block-end-color` | `border-left-width` and the other longhands of one side |
| `border-start-start-radius`, `border-start-end-radius`, `border-end-start-radius`, `border-end-end-radius` | `border-top-left-radius`, `border-top-right-radius`, `border-bottom-left-radius`, `border-bottom-right-radius` |

A logical value and the physical value of its side follow the cascade, as in CSS: the more specific one wins, and of two equal ones the later one (`.band { padding-block: 24px } .first { padding-top: 0 }` gives `.band.first` no top padding). Which side a logical value sets is known once `direction` and `writing-mode` are. Of the values set on a node from code (`Ui::set`), which have no order, the logical one wins. `margin-inline: auto` centers a block.

```css
.row { flex-direction: row; gap: 8 }                  /* right to left under direction: rtl */
.icon { margin-inline-end: 6 }                        /* the gap is on the side of the text */
.item { padding: 4 0; padding-inline-start: 12 }      /* indent at the start side */
.price { direction: ltr; text-align: end }            /* a part that stays left to right */
.arabic { direction: rtl }
```

`unicode-bidi` is for the text of one text node:

| value | meaning |
|---|---|
| `normal`, `embed`, `isolate` | the node's `direction` is the direction of its paragraphs |
| `plaintext` | every paragraph takes its direction from its first letter (a chat message, a file name, a text field for any language) |
| `bidi-override` | every character runs in the node's `direction`, also Latin letters in `rtl` |

```html
<box style="flex-direction: column; gap: 4; padding: 8">
  <text>English with עברית inside.</text>
  <text style="direction: rtl">טקסט בעברית עם English בפנים.</text>
  <text style="unicode-bidi: plaintext">שלום: the first letter decides.</text>
  <text style="direction: rtl; text-align: left">ימין לשמאל, מיושר לשמאל</text>
</box>
```

The built-in fonts have no Arabic or Hebrew letters: add a font or turn on system fonts ([Themes and languages](themes-and-languages.md#right-to-left-languages) shows how, with a whole mirrored form).

### Writing modes

`writing-mode` (inherited) turns the lines of text and the layout:

| value | lines run | lines stack | text |
|---|---|---|---|
| `horizontal-tb` (the default) | left to right (`rtl`: right to left) | from the top | upright |
| `vertical-rl` | top to bottom (`rtl`: bottom to top) | from the right | turned clockwise |
| `vertical-lr` | top to bottom | from the left | turned clockwise |
| `sideways-rl` | top to bottom | from the right | turned clockwise |
| `sideways-lr` | bottom to top | from the left | turned counter-clockwise |

In a vertical mode the whole box turns: the `width` is its block size and the `height` its inline size. A flex `row` and grid columns run down the box, blocks stack across it, and the logical properties above follow (`inline-size` is the height, `margin-block-start` is the right margin in `vertical-rl`). The physical properties stay on their sides.

```css
.side-title { writing-mode: vertical-rl; block-size: 2em; padding-block-start: 4px }
.side-title .icon { margin-inline-end: 6px }          /* below the icon */
.axis-label { writing-mode: sideways-lr; font-size: 12px }  /* reads from the bottom up */
.tategaki { writing-mode: vertical-rl; inline-size: 20em; border-block-start: 2px solid #c03030 }
```

```html
<box style="display: block; width: 300px">
  <text style="display: block; writing-mode: vertical-rl; height: 120px">Lines run down and stack from the right.</text>
</box>
```

A vertical box in a horizontal parent (or a horizontal one in a vertical parent) starts a layout of its own. Its lines wrap at the height of its parent when that height is known, else at the height of the window, as CSS says. Hit tests and text selection work on the turned text.

`text-orientation` (`mixed`, `upright`, `sideways`) is read, but renderfi draws every glyph turned with its line: Chinese, Japanese and Korean letters are not set upright yet. A text field (`input`, `textarea`) in a vertical mode is drawn turned, but its caret and its editing are not; vertical text is not broken across columns; a box inside vertical text (an inline box) is placed at its turned spot but is not turned itself; a scroll container in `vertical-rl` scrolls toward the right only, so what goes past its left edge cannot be scrolled to; and a `position: fixed` box inside a vertical box is not placed right (give it a horizontal parent).

### Transform

`transform` moves, turns and scales a node and everything in it. It changes what is painted and where the pointer hits. It never changes the layout: the neighbors stay where they are.

- `translate(x[, y])`, `translateX(x)`, `translateY(y)`: px, or `%` of the node's own size.
- `rotate(angle)`: `deg`, `rad`, `turn` or `grad`. Positive turns clockwise.
- `rotateZ(angle)` is the same as `rotate(angle)`.
- `scale(s[, sy])`, `scaleX(s)`, `scaleY(s)`: plain numbers.
- `skew(ax[, ay])`, `skewX(a)`, `skewY(a)`: angles. The box leans.
- `matrix(a, b, c, d, e, f)`: six numbers. A point goes to `x' = a x + c y + e`, `y' = b x + d y + f`.
- The 3D functions are in [3D transforms](#3d-transforms).
- A list has up to six functions and reads as in CSS: `translate(10px, 0) rotate(45deg)` turns the node, then moves it.
- `transform-origin` is the point the node turns and scales around. Default: its center.
- `transform-box` says which box `transform-origin` and the percentages are of. `content-box` and `fill-box` are the content box (inside the padding); `border-box`, `stroke-box` and `view-box` (the default) are the border box, as on the web for an element with a CSS box.

A function that does not exist gives a warning that lists the ones that do, and the node has no transform.

`transform-origin` animates like `transform` (in `transition` and in `@keyframes`).

**`translate`, `rotate` and `scale`** are one transform each, as in CSS Transforms 2. They are applied in this order, then `transform`, all around `transform-origin`. So `translate` moves along the page's axes even when the node is turned.

- `translate`: one, two or three lengths: `10px`, `10px 20%`, `1px 2px 3px`. x and y are px or `%` of the node's size; z is px.
- `rotate`: an angle (`45deg`); an axis and an angle (`x 30deg`, `y 30deg`, `z 1turn`); or three numbers for the axis and an angle (`1 1 0 60deg`).
- `scale`: one, two or three numbers or percentages: `1.2`, `1 2`, `50%`. One value scales x and y.
- `none` (the default) does nothing. A node with none of the four has no transform at all.

Each one animates by itself, so a hover can scale a node while a keyframe animation turns it. A turn from one axis to another goes the short way, through the matrices.

Code that must know where a transformed node is on screen asks the UI: `ui.screen_rect(node)` is its box in the window, `ui.node_to_screen(node)` the transform from layout coordinates to the window, `ui.screen_to_node(node)` the way back for a pointer position. `ui.layout(node).rect` stays the layout box (not scrolled, not transformed).

A transform your code changes in every frame (a node that follows the pointer) is seen as animating from the second change on: its text is drawn from the same sprites until it rests, then sharp again.

```css
.arrow { transition: transform 200ms ease-in-out }
.closed > .arrow { transform: rotate(-90deg) }
.btn:active { transform: scale(0.95) }
.diamond { width: 10; height: 10; transform: rotate(45deg) }
.badge { transform: translate(50%, -50%) scale(1.2); transform-origin: top right }
.card { transition: scale 150ms ease-out }
.card:hover { scale: 1.05 }
.loader { animation: turn 1s linear infinite }
@keyframes turn { to { rotate: 1turn } }
@keyframes spin { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
@keyframes pop-in { from { transform: scale(0.8); opacity: 0 } }
@keyframes slide-in { from { transform: translateX(-100%) } }
.spinner { animation: spin 1s linear infinite }
.popup { animation: pop-in 150ms ease-out; transform-origin: top left }
.item { animation: slide-in 200ms ease-out }
```

Transforms animate with `transition` and `@keyframes`, as in a browser.

- Two lists with the same functions in the same order blend function by function. So does any list with `none`.
- Functions of one family count as the same: `translate` with `translate3d`, `rotate` with `rotateZ`, `scale` with `scale3d`.
- Lists with different functions become matrices. The matrices are taken apart into a move, a scale, a skew and a turn. These parts blend, and the turn takes the short way. A blend from `rotate(10deg)` to `scale(2)` is smooth.
- A matrix that squashes the node flat, like `scale(0)`, has no parts. The value then switches half way.
- One limit: lists with different functions switch at the end when one of them moves by a percentage. Use px there, or keep the same functions in both states.

### 3D transforms

A node can turn and move in space. The picture is still flat: the node and everything in it is drawn as one plane, seen from in front of the window.

```css
.scene { perspective: 600px }
.card { transform: rotateY(40deg) }
.tilted { transform: perspective(600px) rotateX(20deg) }
.lifted { transform: translateZ(40px) }
```

The functions:

- `rotateX(angle)`, `rotateY(angle)`: a turn around the horizontal or the vertical axis.
- `rotate3d(x, y, z, angle)`: a turn around any axis.
- `translateZ(z)`, `translate3d(x, y, z)`: a move. Positive z is towards the eye. z is in px.
- `scaleZ(s)`, `scale3d(x, y, z)`.
- `perspective(d)`: the eye is `d` px in front of the node. Write it first in the list.
- `matrix3d(...)`: 16 numbers, column by column.

Without a perspective a turn only makes the node narrower. With one, the far side is smaller than the near side. There are two ways to set it:

- `perspective: 600px` on the parent. All children share one eye, in front of the parent's `perspective-origin` (default: its center). Use this for several cards in one scene.
- `perspective(600px)` in the node's own `transform`. The eye is in front of the node's own `transform-origin`.

A smaller distance is a stronger perspective. `transform-origin` can have a third value, the z of the point the node turns around: `transform-origin: 50% 50% -50px`.

**`backface-visibility: hidden`** hides a node while it shows its back. It is not drawn and takes no clicks. A card with two faces uses it on both faces:

```css
.scene { perspective: 800px }
.card { transform-style: preserve-3d; transition: transform 400ms ease-in-out }
.card.turned { transform: rotateY(180deg) }
.face { position: absolute; left: 0; top: 0; width: 200; height: 120; backface-visibility: hidden }
.face.back { transform: rotateY(180deg) }
```

**`transform-style`** says what happens to the children of a node in space.

- `flat` (default): the children are drawn into the node's plane. A child that is turned in 3D looks turned, but it is a picture on the parent's plane.
- `preserve-3d`: the children stay in the node's 3D space. A face moved by `translateZ(50px)` inside a cube that turns is in front of the cube's plane and turns with it. The children are painted from back to front. Two children that go through each other are each in front where they are nearer to the eye, as in a browser: they are drawn in parts, cut along the line where they meet.

These make a `preserve-3d` node flat, as in a browser: `overflow` other than `visible`, `opacity` below 1, `filter`, `mix-blend-mode`, `mask-image` and `clip-path`. `will-change` does not: it is a hint and changes nothing that is drawn.

```css
.scene { perspective: 600px }
.cube { width: 100; height: 100; transform-style: preserve-3d; transform: rotateX(-20deg) rotateY(30deg) }
.side { position: absolute; left: 0; top: 0; width: 100; height: 100 }
.side.front { transform: translateZ(50px) }
.side.back { transform: rotateY(180deg) translateZ(50px) }
.side.right { transform: rotateY(90deg) translateZ(50px) }
.side.left { transform: rotateY(-90deg) translateZ(50px) }
.side.top { transform: rotateX(90deg) translateZ(50px) }
.side.bottom { transform: rotateX(-90deg) translateZ(50px) }
```

Animation works as for 2D transforms. `rotateY(0deg)` to `rotateY(180deg)` blends by the angle. Turns around different axes blend through matrices, along the shortest arc. `perspective`, `perspective-origin` and `transform-origin` animate too. `perspective` does not blend from or to `none`.

```css
@keyframes turn { from { transform: rotateY(0deg) } to { transform: rotateY(360deg) } }
.coin { animation: turn 2s linear infinite; backface-visibility: visible }
.door { transform-origin: left; transition: transform 300ms ease-out }
.door.open { transform: perspective(800px) rotateY(-70deg) }
```

Hit testing follows the picture. A click goes to the node that is drawn at that point, a hidden back face lets it through, and of the children of a `preserve-3d` node the one that is nearest to the eye at that point wins. For a node in a perspective, `ui.node_to_screen(node)` is only close, because a 2D transform cannot hold a perspective. It is exact at the middle of the node's box. Exact values come from `ui.node_to_screen_3d(node)`, a 3 x 3 matrix, and from `ui.screen_point_to_node(node, x, y)` for a pointer position. `ui.screen_rect(node)` is the box around the four corners.

Limits:

- Text inside a 3D transform is drawn gray, not with LCD smoothing, and it is not hinted.
- `preserve-3d` children that do not cross are sorted by the depth of the middle of each box. Children that cross are cut along the lines where their planes meet (a BSP tree). The edge of such a cut is hard: it has no soft step, so no line of the background shows between the two parts.
- A child is cut by at most 4 lines, and a `preserve-3d` node with more than 128 children is never cut. A child that would need more stays whole, on the side where its middle is. Text in a child that is drawn in parts is gray.
- Only the direct children of a `preserve-3d` node are sorted and cut, each with its whole subtree. The node's own background is always behind its children.
- A node placed by a native widget (`place_clipped`) is flat.
- `perspective` and `transform-style` do not work as the default of a custom node type. Set them in CSS or on the node.

### Motion path

A node can move along a path (CSS Motion Path). The path is in the box of the node's parent. The node keeps its layout box: like a transform, the path changes painting and hit testing only.

- `offset-path` is the path. It is one of these, with an optional box of the parent (`border-box`, the default, `padding-box` or `content-box`):
  - `path("M 20 100 C 60 20, 140 20, 180 100")`: SVG path data in px, from the top left corner of the box.
  - `circle()`, `ellipse()`, `inset()`, `polygon()`, `rect()` and `xywh()`: the outline of the shape. A circle or an ellipse starts at its right and goes clockwise. A box starts at the left end of its top edge and goes clockwise.
  - `ray(angle [size] [contain] [at position])`: a straight line. `0deg` points up, `90deg` to the right. The size is `closest-side` (the default), `closest-corner`, `farthest-side`, `farthest-corner` or `sides`, measured from the start. `contain` keeps the node on the ray.
  - A box alone (`offset-path: content-box`): the edge of that box, with the parent's `border-radius`.
  - `none` (the default): no path.
- `offset-distance` is how far along the path the node is: a length, or a percentage of the length of the path. A closed path (a shape, a path that ends with `Z`) goes around. An open path stops at its ends. A ray goes on.
- `offset-rotate` turns the node: `auto` (the default) along the path, `reverse` against it, an angle, or `auto` or `reverse` with an angle that is added (`auto 90deg`).
- `offset-anchor` is the point of the node that goes on the path: `auto` (the default) is the `transform-origin`, or a position (`left top`, `20% 50%`).
- `offset-position` is where `ray()` starts, and the center of `circle()` and `ellipse()` without `at`. `normal` (the default) is the middle of the box, `auto` the node's own top left corner, or a position in the box.
- The shorthand `offset` is `[position] [path [distance] [rotate]] [/ anchor]`: `offset: path("M 0 0 L 100 0") 50% auto / center`.

The path comes after `translate`, `rotate` and `scale` and before `transform`, as in CSS Transforms 2. So `transform: translateX(10px)` moves the node along the turned path.

```css
@keyframes along { from { offset-distance: 0% } to { offset-distance: 100% } }
.plane { offset-path: path("M 20 100 C 60 20, 140 20, 180 100"); animation: along 3s ease-in-out infinite alternate }
.moon { offset-path: circle(80px at 50% 50%); offset-rotate: 0deg; animation: along 8s linear infinite }
.hand { offset-path: ray(0deg closest-side); offset-anchor: 50% 100%; offset-distance: 0%; transition: offset-path 300ms }
```

All of them animate. `offset-distance` blends as a length. `offset-rotate` blends its angle if both sides have the same `auto` or `reverse`. `offset-anchor` and `offset-position` blend as positions. If both paths are of one kind, `offset-path` blends: two `path()` values with the same commands go point by point, two circles blend their radius and center. Other pairs switch half way.

The engine works out the matrix of the path after each layout, from the sizes of the node and of its parent box. A parent that grows moves the node on its new path in the same update. A node without `offset-path` costs nothing, and a slim build leaves motion paths out with the Cargo feature `motion-path` (on by default). The other `offset-*` values are kept only next to an `offset-path`: keyframes that bring a path to a node without one start from their first values.

### SVG paint

The SVG paint properties style the picture of an `svg` node from the page, as CSS styles an inline `<svg>` on the web: `fill`, `stroke`, `stroke-width`, `stroke-linecap`, `stroke-linejoin`, `stroke-miterlimit`, `stroke-dasharray`, `stroke-dashoffset`, `stroke-opacity`, `fill-opacity`, `fill-rule` and `paint-order`. Icon sets like lucide, heroicons and feather draw with `stroke="currentColor"` and are styled this way.

```css
.icon { width: 24; height: 24; stroke: currentColor; stroke-width: 1.5; transition: stroke 150ms }
.icon:hover { stroke: #4f8cff }
.btn { color: #e0e0e0; fill: none }
.btn.danger { color: #ff5050 }
.check { stroke-dasharray: 30; stroke-dashoffset: 30; animation: draw 400ms ease-out forwards }
@keyframes draw { to { stroke-dashoffset: 0 } }
.spinner { transform-origin: center; animation: turn 1s linear infinite }
@keyframes turn { to { rotate: 1turn } }
```

- The values are inherited, as on the web. Set on a parent (a button), they reach every `svg` node inside it.
- On the `svg` node itself they win over the attributes of the picture's root element (`<svg stroke="currentColor" stroke-width="2">`): CSS wins over presentation attributes.
- Inherited from a parent, they lose to the attributes of the root element: they are where the root starts from.
- A shape inside the picture with a value of its own (`<path fill="red">`) keeps it.
- `currentColor` is the `color` of the svg node, so `color` on a button colors the icons inside it.
- `fill`, `stroke`, `stroke-width`, `stroke-opacity`, `fill-opacity` and `stroke-dashoffset` animate in `transition` and `@keyframes`. A color animates as a color; `none` and `url()` move as transparent.
- `:hover`, `:active` and the other states work on the `svg` node and its parents.
- The attributes `fill`, `stroke` and the others on an inline `<svg>` in markup are the picture's, not CSS of the node. The attributes `color`, `opacity`, `visibility`, `overflow` and `display` of an inline `<svg>` (written, with `var()`, or bound to data) are presentation attributes of the node, as on the web: every CSS rule wins over them, even `* { color: red }`, and so does the `style` attribute; they win over what the svg inherits. So `<svg color="#777">` in a `.night svg { color: white }` is white.
- The `width` and `height` attributes of an inline `<svg>` are hints, as on the web: `width` and `height` from CSS (a rule or the `style` attribute) win over them. With one side the other comes from the `viewBox`; with no size and no `viewBox` the picture is 300 x 150. The SVG names with capitals (`viewBox`, `preserveAspectRatio`, `linearGradient` ...) keep them, although markup reads names in lowercase.
- The picture is made again for each set of values and kept (a few per picture), so a hover costs nothing after the first time. An animation of a value makes the picture again in each frame. For a picture of a few paths (an icon) that is a few microseconds.

The page's rules reach the shapes inside the picture too, as for an inline `<svg>` on the web:

```css
.icon circle { fill: currentColor }
.icon .accent { stroke: var(--rf-accent); stroke-width: 3 }
svg path[data-off] { opacity: 0.3 }
.card:hover .icon .ring { stroke: #4f8cff }
.sleepy .mood .eye-open { display: none }
.look-left .mood .pupil { transform: translate(-8px, 0); transition: transform 200ms }
.ring { --p: 30 }
.ring .fill { stroke-dashoffset: calc(100 - var(--p)); transition: stroke-dashoffset 300ms }
.beta { transform-box: fill-box; transform-origin: 50% 50%; animation: stamp 400ms both }
@keyframes stamp { from { transform: scale(2); opacity: 0 } }
```

- A rule is for the shapes when it sets one of the properties below (or a custom property) and its last compound names an SVG element (`path`, `circle`, `ellipse`, `line`, `polyline`, `polygon`, `rect`, `g`, `use`, `tspan`, `stop` ...) or no type at all (`.m .hid`, `[data-on] .eye`). A rule whose last compound names a type of HTML (`div`, `p`, `svg` itself) is not. `text` and `image` are node types of their own: a rule for them reaches the text of a picture after another compound (`svg text`, `.logo text`), not alone (`text { .. }` is for the text nodes).
- The selectors see the elements of the picture with their type, `id`, `class` and attributes, and above them the svg node (the root `<svg>` element is the node) and the nodes above it: combinators, `:nth-child()`, `:not()` and `:is()` work. A `class` bound to data (`class={part.cls}`) counts.
- The properties: the SVG paint properties above, `opacity`, `color`, `visibility`, `display`, `stop-color`, `stop-opacity`, `transform`, `transform-box`, `transform-origin`, `filter`, `clip-path`, `mask`, `mix-blend-mode`, the markers, `vector-effect` (`non-scaling-stroke`), `shape-rendering`, the font of a `text` (`font`, `font-family`, `font-size`, `font-weight`, `font-style`, `letter-spacing`, `text-anchor`), and `transition` and `animation` with their longhands.
- `display: none` hides a shape and what is in it; `inline`, `block` and the other values do nothing, as on the web. `visibility: hidden` hides it but keeps its box.
- `transform` is the CSS one, with units (`translate(10px, 0)`, `rotate(45deg)`, `scale(2)`), and it replaces the shape's `transform` attribute. Its origin is `0 0` unless `transform-origin` says otherwise (px, %, `center` and the other keywords), as for SVG elements on the web, not the middle as for a box. `transform-box: view-box` (the default) measures the origin in the `viewBox`; `fill-box` in the shape's own box; `border-box`, `content-box` and `stroke-box` count as `fill-box`, as on the web for an element without a CSS box. A `translate()` with a percentage and 3D functions are not supported on shapes.
- Custom properties: `var()` reads the variables of the svg node and the nodes above it, and those set on the shape or on a group around it (by a rule or the shape's `style` attribute). `calc()`, `min()`, `max()` and `clamp()` are worked out, and a color of CSS (`rgb(0 128 0 / 50%)`, `color-mix()`) is read as a color. `currentColor` is the svg node's color.
- The order is the one of the web: the shape's attributes (`fill="red"`), then the `<style>` rules of the picture, then the page's rules, then the shape's `style` attribute, then the page's `!important` rules.
- States: `:hover` and the other states work on the svg node and the nodes above it (`.icon:hover path`). A shape has no states of its own: `.icon path:hover` never matches (the one limit of these rules). Put the hover on the svg node, or make the shape a node of its own (an svg node per part, placed with CSS).
- The rules are matched when the svg node is styled (a new class on it or a node above it, a hover, a new variable, a new sheet), not in each frame, and each result is a picture that is kept, as above. One limit: a change of a sibling before the svg node (`.on + svg.face .eye`, `.on ~ .face .eye` with `.face` on the svg) makes the picture again only for a rule with a property only SVG has (`fill`, `stroke` ...) or a selector that names `svg` or an SVG element. The rules are kept by the id, class and type of their last compound, so a shape is tested only against the rules that can match it.
- `transition` and `animation` on a shape move `opacity`, `fill-opacity`, `stroke-opacity`, `stop-opacity`, `stroke-width`, `stroke-dashoffset`, `stroke-miterlimit`, `stroke-dasharray` (lists of one length), the colors (`fill`, `stroke`, `color`, `stop-color`) and `transform` (function by function, as on a box). A new value starts a transition from the value shown now; `@keyframes` give the values of an animation, and a value that does not blend (`visibility`) changes half way. While a shape moves, the svg node is styled again in each frame and its picture is made again (only that picture); when nothing moves, nothing runs. For a picture of a few dozen paths that costs a few microseconds per frame.
- The shapes of an inline `<svg>` can take values that change, as in React: a bound attribute (`<circle stroke-dashoffset={ring.off}/>`, `style={part.style}`) and `var()` in a shape's `style` attribute (`style="stroke-dasharray: var(--dash)"`), which reads the custom properties of the svg node and the nodes above it (`<svg --dash={ring.len}>`). A new value of the data or of a variable makes the picture again, and a transition of the shape moves it. A bound attribute counts as an attribute of the shape: the page's rules win over it. A bound `id`, `href` or geometry (`<mask id={"m-" + item.key}>`, `<use href={"#" + icon}/>`, `x={bar.x}`, `<path d={qr}/>`), and a bound `viewBox` or `preserveAspectRatio` of the svg itself, is an attribute of the picture too, so `mask="url(#m-a)"`, `clip-path`, `fill="url(#grad)"` and `filter` find it, also when the reference is bound as well (`mask={"url(#m-" + item.key + ")"}`). A text with bindings in a `<text>` or `<tspan>` (`<text>{n}</text>`, `<text>{n + 1} left</text>`) is drawn with its value, follows the data, and the dump measures it. Each svg finds the ids of its own picture: a repeat of svgs with one id each works. (Chromium finds the first element with the id in the whole page, so svgs that repeat one id with different content differ there.)

A `<style>` element inside the SVG and the `transform-origin` and `transform-box` of its shapes work; the values of the picture's own `<style>` rules do not animate.

### Effects

These properties change how the finished picture of a node is shown. They never change the layout.

**Group opacity.** A node with `opacity` below 1 and more than one child fades as one picture, as in a browser. Where its children overlap, the one below does not show through. A leaf, and a node with one child, fade the cheap way: each colour is multiplied.

**`filter`** changes the node's picture. Write functions separated by spaces. They are applied in order.

| function | argument | does |
|---|---|---|
| `blur(4px)` | a length | blurs. The length is the standard deviation |
| `brightness(1.2)` | a number or `%` | 0 is black, 1 changes nothing |
| `contrast(0.9)` | a number or `%` | 0 is gray, 1 changes nothing |
| `grayscale(1)` | 0 to 1, or `%` | 1 is all gray |
| `sepia(0.5)` | 0 to 1, or `%` | 1 is all sepia |
| `saturate(1.8)` | a number or `%` | 0 is gray, 1 changes nothing |
| `hue-rotate(90deg)` | an angle | turns the colours around the colour wheel |
| `invert(1)` | 0 to 1, or `%` | 1 swaps light and dark |
| `opacity(0.5)` | 0 to 1, or `%` | like `opacity` |
| `drop-shadow(2px 4px 6px #00000080)` | `x y [blur] [color]` | a shadow of the picture's shape, also of text and icons |

```css
.ghost { filter: grayscale(1) opacity(0.6) }
.soft { filter: blur(3px) }
.icon { filter: drop-shadow(0 2px 4px #00000080) }
.warm:hover { filter: brightness(1.1) saturate(1.3) }
.flat { filter: none }
```

**`backdrop-filter`** takes the same functions. It filters what is already drawn behind the node, inside the node's rounded box. This is the glass effect. Give the node a background that is partly transparent, or nothing of the backdrop shows. The box follows `border-radius`, also with a different radius for each corner.

The filtered picture is kept. It is made again only when the filter, the node's box or something behind the node changes. What you draw on the glass (text, a caret that blinks) and what changes in other places of the window costs no new blur. Three cases are filtered in every frame: a node inside a layer (for example a parent with `filter` or group opacity), a node inside a 3D transform, and a node over a render target. The CPU renderer draws only the changed parts of a frame, also with a backdrop in it: when a change touches the box of a backdrop, all of the box is drawn again.

```css
.glass { backdrop-filter: blur(12px) saturate(1.8); background-color: #ffffff30; border-radius: 12; border-width: 1; border-color: #ffffff40 }
.dim-behind { backdrop-filter: brightness(0.6) }
```

**SVG filters: `url(#id)`.** `filter` and `backdrop-filter` also take `url(#id)`: the `<filter>` element with that id runs on the node's picture (or on what is behind the node). It may stand in a list with the functions above, in any order: `filter: url(#goo) saturate(1.2)`. `url(file.svg#id)` names a filter in an SVG file of the app or the assets. The filter can be in an inline `<svg>` of the page, also one with `display: none`, as web pages write it:

```html
<box>
  <svg style="display: none"><defs>
    <filter id="goo">
      <feGaussianBlur in="SourceGraphic" stdDeviation="9" result="blur"/>
      <feColorMatrix in="blur" type="matrix" values="1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 20 -9" result="goo"/>
      <feComposite in="SourceGraphic" in2="goo" operator="atop"/>
    </filter>
  </defs></svg>
  <box style="filter: url(#goo)">
    <box style="width: 60; height: 60; border-radius: 30; background-color: #f472b6"/>
    <box style="width: 60; height: 60; border-radius: 30; background-color: #a78bfa; margin-left: -10"/>
  </box>
</box>
```

```css
.duotone { filter: url(#duotone) }
.lens { backdrop-filter: url(#liquid); border-radius: 60px }
.icon { filter: url(icons.svg#outline) drop-shadow(0 2px 4px #00000060) }
```

- Every primitive of SVG 1.1 works, and `feDropShadow`: blur, offset, flood, color matrix, component transfer, composite, blend, merge, image, turbulence, displacement map, morphology, convolve matrix, diffuse and specular lighting, tile. They run on the GPU and on the CPU, with the same result.
- The filter region (`x`, `y`, `width`, `height`, `filterUnits`), the subregions of primitives, `primitiveUnits`, `in`, `in2`, `result` and `color-interpolation-filters` work as in SVG. The default colour space is `linearRGB`, as the spec says. (Chromium runs a filter of an `<svg>` with `display: none` in sRGB; give the filter `color-interpolation-filters="sRGB"` to get the same picture in both.)
- In a `backdrop-filter`, `SourceGraphic` and `BackgroundImage` are what is behind the box, and the result is cut to the box with its corners. This is how "liquid glass" pages work (renderfi also has a glass computed from the box's shape with no filter: [Liquid glass](#liquid-glass)): an `feTurbulence` or an `feImage` is the map of an `feDisplacementMap`, and `feSpecularLighting` adds a shine.
- `feImage` shows a picture by name (a file, a picture of the app, a `data:` URL such as an SVG with a gradient), or an element of the filter's own SVG with `href="#id"`, in the box's user space, as a `<use>` of it.
- What does not change is kept: a filter is read once, a graph is made again only when the box changes its size, and the pictures of the steps that do not read the source (noise, an image) are kept from frame to frame. A glass over content that moves costs one pass per frame for its displacement map.
- A `url()` that names no filter is left out of the list, so the node is drawn without it. When the filter comes later (an SVG file that loads), the node is drawn again with it.

Limits: `FillPaint` and `StrokePaint` are transparent; `BackgroundImage` outside a `backdrop-filter` is transparent; the `edgeMode` of `feGaussianBlur` is not read (Chromium does not read it either); an `feImage` of an element draws no text and does not follow a change of the element; the noise of `feTurbulence` is close to Chromium's but not the same in every pixel; on a node with `material: liquid-glass` a `url()` in `backdrop-filter` is not used (the glass makes its own refraction).

SVG filters are the Cargo feature `svg-filters`, on by default; a slim build without it leaves `url()` filters out ([Slim builds](slim-builds.md)).

#### Liquid glass

**`material: liquid-glass`** makes the node's rounded box a sheet of thick glass over what is drawn behind it. This is the look of Apple's Liquid Glass. `material` and the `glass-` properties are properties of renderfi: the web has no standard for them, and a browser ignores them (see "From a web demo" below). The glass is the Cargo feature `liquid-glass`, on by default; in a slim build without it `material: liquid-glass` gives a warning and the node is drawn without the glass ([Slim builds](slim-builds.md)).

The glass is computed on the GPU from the shape itself, in the same draw as the node. There is no displacement picture and no SVG filter. For each pixel the renderer knows the distance to the edge of the box and the direction of the edge. From these two numbers it knows the surface of the glass there: the glass is a slab with a flat top and a curved rim (the bezel). `glass-edge` is the width of the rim, `glass-thickness` the height of the glass, and `glass-profile` the shape of the rim in a cut through the glass. From the surface it makes:

- **Refraction.** The rim is a lens. A ray from the eye goes into the glass, bends by Snell's law (glass has an index of 1.5) and reads the backdrop further inside. So a pixel of the rim shows what is further inside the box: what is under the outer edge is pressed into a thin band, and the rest of the rim shows a little of the backdrop magnified. The flat middle is clear. On a capsule or a circle the rim is a wide band (see "The rim" below): it bends what is behind it toward the edge and the ends, like water, and the middle is clear. `glass-refraction` scales the bend: 1 is real glass, 0 is flat.
- **Dispersion.** Blue bends a little more than red, as in real glass: a thin color fringe at the rim (`glass-dispersion`).
- **Blur and saturation.** `backdrop-filter` is the filter of the glass: `blur()` and `saturate()` as for any backdrop. Without it the glass is clear, like a lens.
- **A tint that adapts.** `glass-tint` moves the backdrop toward a color. `glass-adapt` makes the tint stronger where the backdrop is far from it. So a light glass stays light over a dark picture, and dark text on it stays readable. With `glass-tint: auto` the tint is light for a node with dark text and dark for a node with light text.
- **Light.** A light shines on the curved rim. `glass-light-angle` says where it comes from and `glass-light-elevation` how high it is. Where the rim reflects the light to the eye there is a soft highlight: a low light puts it near the edge, a high light further inside, and it fades toward the end of the rim, so the middle of the glass has no light. The silhouette glows too (the Fresnel effect: glass reflects more at a flat angle): a thin bright line on the edge, most where the edge faces the light and less on the far side, with a soft bloom a few pixels into the glass and half as far out of it. The light takes some color from what is around the glass (the blurred backdrop, read along the surface). `glass-highlight` is the strength of all of it.
- **A shade.** The rim is darker on the side away from the light, and darker where it is steep, which makes the glass look thick (`glass-shade`).
- **A glow.** A touch lights the glass from inside, from under the finger (`glass-glow`, see "A touch glows" below).
- **Presence.** How much of the glass there is (`glass-presence`, see "Glass that comes and goes" below).
- **Spill.** The light of colorful content next to a large glass spills onto its rim and its shadow (`glass-spill`, see "Color spill" below).

| property | value | default |
|---|---|---|
| `material` | `none`, `liquid-glass` | `none` |
| `glass-refraction` | number 0 to 1: how much the rim bends, as a part of what real glass bends | `1` |
| `glass-edge` | `auto` or a length: the width of the curved rim. Never wider than the smallest corner radius (see "The rim"). `auto`: a band of 12px, on a large capsule or circle 0.35 of the radius if that is wider | `auto` |
| `glass-profile` | `squircle` (rises fast at the edge and is flat early, like Apple's glass), `circle` (a quarter circle), `concave` (a bowl: high on the edge), `lip` (a squircle that turns into a bowl: a raised lip) | `squircle` |
| `glass-thickness` | `auto` or a length: how high the lens is. Thicker glass bends more. `auto` is twice the rim | `auto` |
| `glass-depth` | `auto` or a number: the factor of the glass's `blur()` and of the offsets and blur of its `box-shadow`. `auto` grows with the size of the box (see "Size makes depth"), from 0.8 to 1.4. `1` keeps them as written | `auto` |
| `glass-dispersion` | number 0 to 1 | `0.15` |
| `glass-highlight` | number, 0 or more: the strength of the light | `0.6` |
| `glass-light-angle` | angle, as for a gradient line: `0deg` is light from the top, `90deg` from the right | `-45deg` |
| `glass-light-elevation` | angle from `0deg` (low, along the surface) to `90deg` (straight above) | `45deg` |
| `glass-tint` | `auto`, `none`, or a color. The alpha is the strength. A small glass with `auto` turns light or dark with its backdrop (see "What is behind the glass") | `auto` |
| `glass-shadow` | `auto` (the `box-shadow`'s alpha follows the backdrop) or `none` | `auto` |
| `glass-adapt` | number, 0 or more: how much stronger the tint is over a backdrop far from it | `0.5` |
| `glass-shade` | number 0 to 1 | `0.25` |
| `glass-glow` | number, 0 or more: the strength of the glow of a touch. `1` adds 0.3 of white under the finger | `0` |
| `glass-presence` | number 0 to 1: how much of the glass there is. `0` draws no glass | `1` |
| `glass-spill` | `auto` or a number 0 to 1: how much the color next to the glass spills onto its rim and its shadow. `auto` is 0.25 for a glass whose shorter side is 120px or more, else 0 | `auto` |
| `glass-merge` | on a container: `none` or a length (see "Glass that flows together") | `none` |

```css
.pill { material: liquid-glass; border-radius: 22px; backdrop-filter: blur(12px) saturate(1.8); background-color: #ffffff14 }
.lens { material: liquid-glass; border-radius: 50%; glass-edge: 30px; glass-thickness: 30px; glass-profile: circle; glass-tint: none }
```

Give the node a background that is transparent or nearly: the background is drawn over the glass. The shape is the box with `border-radius`. Each corner has its own radius; a corner with two radii (an ellipse) counts with the smaller one. A `clip-path` does not shape the glass.

**The rim.** With `glass-edge: auto` the rim comes from the shape:

- on a capsule or a circle (a bar, a search field, a round button) it is the same band, or 0.35 of the radius on a large one: what is behind bends in one smooth arc toward the edge and the ends, as in iOS 26, and the middle is clear and straight. The bend fades out with no kink where the rim ends. With `glass-profile: circle` the glass is a rod: what is behind it is pulled and bent all over, the middle line is clear;
- on a box whose corners are small next to its side (a dialog, a menu, a sidebar) it is a thin band of 12px (at most a quarter of the shorter side): only the edge bends;
- a box between the two moves from the band to the radius as its corners grow.

The rim, set or `auto`, is never wider than the smallest corner radius. Inside a rounded box the direction away from the edge jumps on the lines from the corners inward (where two sides are as near); a rim that reached them would show them as sharp diagonals, a diamond on a large dialog. Closer to the edge than the radius the direction turns smoothly, so a rim no wider than the corners has no crease. A box with square corners has no curved rim (it still blurs, tints and casts its shadow). A rim much thinner than the glass is thick would fold (it would show a mirrored band of the backdrop): the renderer bends such a rim less, so no size and no value folds.

**Size makes depth.** As in Apple's glass, a larger glass is a more substantial material, but not a wider lens: the blur of the backdrop and the box's own shadow grow with it (`glass-depth: auto`). `blur()` and the shadow's offsets and blur are multiplied by the square root of a quarter of the box's shorter side (from 4px to 24px) over 12px, from 0.8 to 1.4. A sidebar scatters the light more softly and floats higher over the page than a button. The skin's numbers are the ones for a bar some 48px high. Each part can set its own `glass-thickness`, `glass-edge` and `glass-depth`: a value that is set wins.

**What is behind the glass.** As in Apple's glass, the glass adapts to the content behind it. The renderer measures the blurred backdrop of each glass that needs it: its mean luminance and how much the luminance varies (the contrast: text and pictures vary, a plain page does not). On the GPU this is one small pass for all glass of a frame, and only when a backdrop was blurred anew; a few bytes come back to the CPU a frame or two later, with no wait. The CPU renderer measures the same numbers from its pixels. In the frame in which a glass comes, before any numbers, renderfi guesses them from the plain fills, gradients and pictures drawn behind it, so the first frame already shows the glass light or dark as it settles, with its shadow; the measured numbers follow. An idle UI does no work: a backdrop that does not change is not measured again.

- **The shadow.** With `glass-shadow: auto` (the default) the alpha of the node's `box-shadow` follows the backdrop: 1.6 times over text and pictures, 0.6 times over a plain page, and half of that over a plain light page. It moves in steps of 0.05 and eases in 150ms.
- **Light or dark.** A small glass (shorter side under 64px) with `glass-tint: auto` turns dark over a dark backdrop and light over a light one: dark when the luminance falls under 0.45, light again over 0.55. Between the two it stays as it is, so a glass over the edge of a light and a dark part does not flicker. The tint eases in 150ms. Large glass (menus, sidebars) does not flip: its tint adapts (`glass-adapt`).
- **`:glass-dark`** matches a glass while it is dark (renderfi sets its property `glass-dark`). Use it to turn the text and the symbols on the glass light. It is not CSS of the web.

```css
.fab { material: liquid-glass; border-radius: 50%; color: #1d1d1f; transition: color 150ms }
.fab:glass-dark { color: #f5f5f7 }
```

The numbers come one or two frames after the frame that measured them, so a glass that scrolls over a dark picture turns dark right after. rf-app gives them to the UI (`follow_glass`); a loop of its own calls `Ui::set_glass_stats` with `Renderer::take_glass_stats` before its update. A glass inside a layer or a 3D transform, and a glass group (`glass-merge`), is not measured.

**Color spill.** As in Apple's glass, light from colorful content next to a large glass (a sidebar, a sheet) spills a little onto its surface and into its shadow. A small glass (a button) does not spill. With `glass-spill: auto` (the default) a glass whose shorter side is 120px or more spills 0.25, a smaller one nothing.

- **The rim.** Each pixel near the edge reads the blurred backdrop outside the glass: two thicknesses further out along the direction away from the shape. It moves toward that color by `glass-spill`, most on the edge and less to two thicknesses inside, and more for a vivid color than for a pale one. A white, black or gray page spills nothing, so the glass looks as before on a plain page. A red block next to a sidebar tints the sidebar's rim on that side red.
- **The shadow.** The renderer measures the color around the glass with its other numbers (see "What is behind the glass"; the colorful parts count the most). The node's `box-shadow` moves toward a darker form of that color, by up to twice `glass-spill` times how colorful the color around is. The color comes a frame or two late, like the other numbers.

The spill is in the one draw of the glass: the glass filters a slightly larger part of the backdrop (two thicknesses around the box) and reads it there. No pass is added, and a kept backdrop stays kept. `glass-spill: 0` turns it off; a number turns it on for a glass of any size.

```css
.sidebar { material: liquid-glass; border-radius: 18px; backdrop-filter: blur(30px); glass-spill: 0.3; box-shadow: 0 8px 30px #00000040 }
```

**Motion.** All `glass-` properties but `glass-profile` take transitions and animations (`glass-thickness`, `glass-edge` and `glass-depth` only between two values that are not `auto`). The light is two angles, so a highlight that follows the pointer or the tilt of a device is one or two properties to set. Set it through a custom property on the root, and every glass that reads the variable follows:

```css
.pill { glass-light-angle: var(--light, -45deg); transition: glass-highlight 150ms ease-out, scale 150ms ease-out }
.pill:active { scale: 0.96; glass-highlight: 1.2 }
@keyframes turn { to { glass-light-angle: 315deg } }
```

The app sets `--light` from the pointer's place or from the sensor (`ui.set_css_var(root, "--light", Some("120deg"))`). A glass whose light turns or rises does not blur its backdrop again: only the one draw of the glass changes.

**A touch glows.** On Apple's glass a touch lights the material from inside: the light starts under the finger, spreads over the element and onto the glass near it, then fades. Apple keeps it subtle: the Liquid Glass skin uses 0.3. `glass-glow` is the strength of that light; renderfi gives it a place and a size:

- It starts where the primary button went down on the node (renderfi keeps the last press point; nothing is styled again when the pointer moves). With no recent press in the node it starts in its middle.
- Its radius grows in 300ms, from a small spot to 1.5 times the distance to the node's farthest corner: past the node's edge.
- It lights the other shapes of its `glass-merge` group (the group is one glass), weaker with the distance. Sibling glass closer than 16px gets half of it at no gap, less as the gap grows.
- The light is white, strongest under the finger, and 0 at the radius.
- With reduced motion (`Ui::set_reduced_motion`) it does not grow and does not spread: it covers the node at once and ends at its far corner.

A transition of `glass-glow` makes the fade. A new press in a glass that still glows starts its glow again there.

```css
.button { material: liquid-glass; transition: glass-glow 300ms ease-out }
.button:active { glass-glow: 0.3 }
@media (prefers-reduced-motion: reduce) { .button { transition: glass-glow 100ms ease-out } }
```

The glow is a light in the one draw of the glass: its backdrop is not blurred again. Only while the glow grows or its strength changes are the glass and its neighbours drawn again; when the strength is back at 0, nothing more is drawn.

**Glass that comes and goes.** Apple's glass does not fade in and out: it materializes, by bending the light more and more. `glass-presence` is how much of the glass there is, from 0 to 1. It scales all of the glass together: the bend of the rim (and its color fringe), the blur, the tint, the shade, the lights, the glow and the alpha of the node's `box-shadow`. At 0 no glass is drawn: the page shows as it is. Transition it with `@starting-style` for the way in and a class for the way out, and let the content fade:

```css
.menu { material: liquid-glass; backdrop-filter: blur(20px); transition: glass-presence 240ms ease-out, background-color 240ms ease-out }
.menu > * { transition: opacity 240ms ease-out }
@starting-style { .menu { glass-presence: 0; background-color: transparent } .menu > * { opacity: 0 } }
.menu.closing { glass-presence: 0; background-color: transparent }
.menu.closing > * { opacity: 0 }
```

The node's own background is not part of the glass: fade it as above. The blur is not made smaller in each frame (that would blur the backdrop again in every frame): the glass mixes the plain backdrop and the blurred one, which it has anyway, by `glass-presence`. So the kept backdrop holds while the glass comes and goes. A blur mixed by half is not the half blur, but in motion the two look alike.

**Regular and Clear.** Apple's glass has two variants. Regular adapts to what is behind it and works at any size over any content: small parts turn light or dark with their backdrop (`glass-tint: auto` and `:glass-dark`), shadows follow the backdrop (`glass-shadow: auto`). Clear does not adapt: it is always more transparent, so it needs a dimming layer (a dark `background-color` over the glass) and bold, bright content on it, and it is for glass over photos and video. Apple says the two should never be mixed in one UI. In CSS a variant is a set of values; the Liquid Glass skin has both and picks one for the whole UI with `--rf-glass-variant` (see [Skinning](skinning.md)):

```css
.bar { material: liquid-glass; backdrop-filter: blur(12px); glass-tint: auto; color: #1d1d1f }
.bar:glass-dark { color: #f5f5f7 }
.clear .bar { backdrop-filter: blur(4px); glass-tint: #1c1c1e26; glass-adapt: 0; glass-shadow: none; background-color: #0000007a; color: #ffffff }
```

**Less transparency, and a window without the focus.** With the system's Reduce Transparency, Apple's glass is frostier; in a window that does not have the focus it recedes. Both are media features: `@media (prefers-reduced-transparency: reduce)` (blur and tint more, `glass-refraction: 0` and `glass-dispersion: 0`) and renderfi's `@media (window-focus: inactive)` (a weaker `glass-highlight`, a thicker tint or fill). See [@media](#media).

**Clear or tinted.** The same way, one number can make all glass clearer or more frosted, like the three levels of glass of iOS 26 (More Clear, Default, More Tinted). The Liquid Glass skin does this with `--rf-glass-clarity` (1, 0.7 and 0; see [Skinning](skinning.md)): an `@property` of syntax `"<number>"`, and each fill, tint, `blur()`, `saturate()`, `glass-highlight` and `glass-refraction` is its value times a factor made from it with `calc()`. A fill reads `rgb(from #2a2a2c80 r g b / calc(alpha * var(--k)))`. Math works inside the filter functions too: `blur(calc(24px * var(--k)))`.

**Glass that flows together.** `glass-merge` on a container makes its children with the material one glass. The renderer joins the shapes of the children with a smooth union. Two children that are closer than the length flow into each other like drops, and they part again when they move apart. Animate the children with `translate`, `scale` or the layout: the group takes each child's box where it is drawn in that frame. Merging is for motion (a button that splits off a bar, two drops that pass): glass at rest is not a melted lump. Buttons that belong together sit on one capsule of glass, as in iOS 26.

```css
.bar { glass-merge: 16px }
.bar > button { material: liquid-glass; border-radius: 50%; backdrop-filter: blur(8px) }
.bar > button.open { translate: 30px 0; transition: translate 300ms ease-out }
```

The glass of a group is drawn by the container, before its children. Its numbers (`glass-edge`, `glass-tint` and the others) and its `backdrop-filter` come from the first child with the material. A group has at most 16 shapes. `glass-merge: 0` makes one glass with no flow.

**What it costs.** A glass is one instance in the frame, and so is a group with all its shapes: it adds no render pass of its own. A glass that spills reads its backdrop two thicknesses further out. The blur of the backdrop costs what a `backdrop-filter` costs, and it is kept in the same way: a glass over a backdrop that does not change is filtered once. Glasses that do not overlap share one cut of the frame's pass (two bars of glass at the two ends of a page: one cut). A glass outside the view is not drawn. A pixel on the rim or in its bloom is the mean of 4 samples across it (up to 16 where the lens presses much of the backdrop into it), so a curved rim is as smooth at 1x as the coverage of its edge; the flat middle takes one. The bloom of the rim is at least 2.5 device pixels wide and the light of the rim is read a device pixel inside the edge, so on a screen of scale 1 the bright rim is a soft band, not a line of one pixel that shows stairs on a curve; at 2x and 3x the look stays. `RenderStats::glass` (the counter "glass" of the profiler) counts the sheets of a frame. On a small device (the `low` [device profile](../device-profiles.md)) the glass has no dispersion and its blur works on a smaller picture; the shape, the refraction, the tint and the highlight are the same.

The CPU renderer draws the same glass as the GPU. One limit: inside a 3D transform with perspective the CPU renderer draws only the filter of the glass (the plain backdrop), not the rim.

**From a web demo.** Liquid glass demos on the web are built from parts. Each has a property here:

| the web demo has | write |
|---|---|
| `backdrop-filter: url(#filter)` with an SVG `feDisplacementMap` and a displacement picture of the shape | `material: liquid-glass`. The displacement comes from `border-radius` and Snell's law; `glass-edge` is the width of the bevel in the picture, `glass-profile` its surface function (most demos use the squircle), `glass-thickness` and `glass-refraction` set the `scale` of the map |
| `backdrop-filter: blur(12px) saturate(180%)` | the same: it is the filter of the glass |
| three `feDisplacementMap` with a different `scale` per color channel (chromatic aberration) | `glass-dispersion` |
| `box-shadow: inset 0 1px 0 #ffffff80` and other inset lines for the edge light, or `feSpecularLighting` | `glass-highlight`, `glass-light-angle`, `glass-light-elevation`, `glass-shade`. The inset shadows still work and add to it |
| `background: rgba(255, 255, 255, 0.15)` for the tint | keep it, or `glass-tint` with `glass-adapt` for a tint that follows the backdrop |
| script that moves a gradient or a filter with the pointer | set `glass-light-angle` (a custom property on the root) |
| an SVG "goo" filter (`feGaussianBlur`, then `feColorMatrix` on the alpha) that melts buttons together | `glass-merge` on the container |

Keep the web's own declarations next to the new ones when one stylesheet serves both: a browser skips `material` and the `glass-` properties, and renderfi reads both.

**`mix-blend-mode`** mixes the node's picture with what is behind it. The values are `normal`, `multiply`, `screen`, `overlay`, `darken`, `lighten`, `color-dodge`, `color-burn`, `hard-light`, `soft-light`, `difference` and `exclusion`, which mix each color channel; `hue`, `saturation`, `color` and `luminosity`, which take that part of the node's color and the rest of the color behind it; and `plus-lighter`, which adds the two pictures (a cross-fade without a dark middle).

```css
.tint { mix-blend-mode: multiply; background-color: #ffcc00 }
.glow-line { mix-blend-mode: screen }
```

**`isolation: isolate`** makes the node a stacking context, as `z-index: 0` on a positioned node does, and a group for blend modes: a child with `mix-blend-mode` mixes only with what the node draws, not with what is behind the node. The node is drawn as one picture (a layer).

```css
.logo { isolation: isolate }
.logo > .shine { mix-blend-mode: screen }
```

**`mask-image`** hides parts of a node. By default a gradient fills the node's border box and a picture has its own size, repeated. Where the picture is transparent the node is hidden, where it is opaque the node shows. Only the alpha of the colours counts. `mask-size`, `mask-position` and `mask-repeat` place it like the `background-` properties do; `mask-size` and `mask-position` animate.

- `linear-gradient([angle | to side,] color [place], color [place], ...)`. Without a direction the line runs from top to bottom. `to right`, `to bottom left` and angles such as `45deg` work as in CSS.
- `radial-gradient([circle | ellipse] [size] [at x y,] color [place], ...)`. The gradient runs from the centre to the edge that the size names (default: the farthest corner), as for [backgrounds](#backgrounds).
- `conic-gradient(...)`, and the `repeating-` forms of all three.
- `url(name)`. An image of the app, by the name an `image` node uses as `src`, or a file of the assets: a PNG, an SVG ... (see [Pictures in url()](#pictures-in-url)).

```css
.sweep { mask-image: linear-gradient(90deg, #00000066 30%, black 50%, #00000066 70%); mask-size: 200% 100%; animation: sweep 2s linear infinite }
@keyframes sweep { from { mask-position: 100% 0 } to { mask-position: -100% 0 } }
.fade-out { mask-image: linear-gradient(to bottom, #000000 70%, transparent) }
.fade-sides { mask-image: linear-gradient(to right, transparent, #000000 15%, #000000 85%, transparent) }
.spot { mask-image: radial-gradient(circle at 50% 50%, #000000 40%, transparent 70%) }
```

**Mask layers.** `mask-image` takes several images separated by commas, as `background-image` does. The first one is on top. Each other `mask-` property is a comma list with one value per layer; a shorter list starts again from its first value.

- `mask-composite` says how a layer is put together with the layers below it: `add` (the default: over them), `subtract` (the layer where the ones below are not), `intersect` (only where both are) and `exclude` (where one of the two is, but not both). The bottom layer has nothing below it.
- `mask-mode: luminance` takes the brightness of the colours, times their alpha: white shows the node, black hides it. `alpha` and `match-source` (the default) take the alpha.
- `mask-origin` is the box `mask-position` and `mask-size` measure from, and `mask-clip` the box the layer is cut to. Both are the border box by default. The clip box has the curves of `border-radius`, made smaller by the borders and the padding, as for `background-clip`: with `border-radius: 18px` and `padding: 4px`, the content box has corners of 14px. Outside the clip box the layer hides the node. `mask-clip: no-clip` does not cut the layer: it also masks what the node draws outside its border box.

The `mask` shorthand sets all of them for each layer: an image, a place, `/` a size, a repeat, one or two boxes (origin, then clip; `no-clip` is a clip), a composite word and a mode word, in any order.

```css
.ring { mask: radial-gradient(circle, #000 0 40%, transparent 41%) subtract, linear-gradient(#000, #000) }
.corners { mask: linear-gradient(#000, #000) left / 50% 100% no-repeat intersect, linear-gradient(#000, #000) top / 100% 50% no-repeat }
.photo-fade { mask: linear-gradient(to right, black, white) luminance content-box }
```

**`mask-border`** masks the node with a border image: the same nine parts as `border-image`, from `mask-border-source`, `-slice` (default `0`), `-width` (default `auto`), `-outset` and `-repeat`, and `mask-border-mode` (`alpha`, the default, or `luminance`). Outside the parts the node is hidden. With mask layers, the node shows only where both let it. The `mask-border` shorthand takes the parts like `border-image`, and the mode word.

```css
.ticket { mask-border: url(ticket-edge.png) 20 fill / 20px round }
```

A mask is drawn once while the node keeps its size and its mask properties: a node that only moves or fades uses the same mask again.

**`clip-path`** cuts a node to a shape. Nothing outside the shape is drawn, and the pointer does not hit the node there. Lengths are `px` or `%` of the reference box, the border box by default. Every point, offset, radius and position can be math: `polygon(0 0, calc(100% - 14px) 0, 100% 100%, 0 100%)`, `circle(min(40%, 60px) at calc(100% - 20px) 50%)`. The math is read again when the box changes its size. Shapes with math blend in a transition only when the math is `calc()` of px and `%`; `min()`, `max()` and `clamp()` change at once.

- `inset(top right bottom left round radii)`. One to four lengths, like `margin`. `round` is optional and takes what `border-radius` takes: `round 8px`, `round 10px 0`, `round 50% / 20%`.
- `rect(top right bottom left)`: the edges, measured from the top and the left (`auto` is the edge of the box). `xywh(x y width height)`. Both take `round` too, and both are an `inset()`.
- `circle(radius at x y)`. The radius is a length, `closest-side` (the default) or `farthest-side`. Without a place it is in the middle.
- `ellipse(rx ry at x y)`, with the same radii.
- `polygon(x y, x y, ...)`. Three points or more. `polygon(evenodd, ...)` uses the even-odd rule.
- `path('M 0 0 L 100 0 ...')`: SVG path data in `px` of the box. `path(evenodd, '...')` uses the even-odd rule.
- `shape(from x y, command, ...)`: a path with lengths and percentages. The commands are `move`, `line`, `hline`, `vline`, `curve` (`with` one or two control points), `smooth` (`with` one or none), `arc` (`of` one or two radii, then `cw` or `ccw`, `large` or `small`, `rotate` and an angle) and `close`. Each but `close` is followed by `to` and a point in the box, or `by` and a distance from where the path is.
- A box after the shape: the box its lengths are measured in: `border-box`, `padding-box`, `content-box` or `margin-box` (`fill-box` is the content box, `stroke-box` and `view-box` the border box). A box alone cuts the node to that box with its rounded corners.
- `url(#id)`: the `clipPath` with that id in an SVG of the app: an inline `<svg>` or one added with `ui.add_svg`. `url(name#id)` names the SVG. Its user space is the border box; `clipPathUnits="objectBoundingBox"` measures in parts of it. A `url()` that names no `clipPath` cuts nothing, as in CSS.

```css
.avatar { clip-path: circle(50%) }
.reveal { clip-path: inset(0 100% 0 0); transition: clip-path 300ms ease-out }
.reveal.open { clip-path: inset(0 0 0 0) }
.egg { clip-path: ellipse(50% 40% at 50% 50%) }
.arrow-right { clip-path: polygon(0 0, 100% 50%, 0 100%) }
.ticket { clip-path: path(evenodd, 'M 0 0 H 200 V 80 H 0 Z M 90 30 H 110 V 50 H 90 Z') }
.tab { clip-path: shape(from 0 100%, line to 10% 0, hline to 90%, line to 100% 100%, close) }
.inner { clip-path: padding-box }
.badge { clip-path: circle(farthest-side at 0 0) content-box }
.svg-cut { clip-path: url(#wave) }
```

`inset()` with one round radius, `circle()` and a box with the same radius at every corner cost nothing extra. Other corners, an ellipse, a polygon, a path, a mask, a filter and a blend mode draw the node into a picture of its own first (a layer).

**`will-change`** keeps a node's picture as a layer without an effect. Write `will-change: transform`, `opacity` or `filter`. While nothing inside the node changes, a fade or a move of the node does not draw its content again. Use it for a large panel that slides or fades. It is a hint: what is drawn is the same with it and without it (in a page with a 3D space it makes no layer, since a layer would flatten the space). Do not put it on everything: each layer uses a texture.

```css
.drawer { will-change: transform; transition: transform 250ms ease-out }
.drawer.closed { transform: translateX(-100%) }
```

A node with an effect or a group opacity keeps its picture in the same way. An animation of `opacity`, `transform` or `filter` on such a node draws its content once.

Things to know:

- Text inside a layer is drawn gray, not with LCD smoothing.
- `filter`, `backdrop-filter` and `clip-path` animate. Filter lists blend function by function. A function that is missing in one list counts as one that changes nothing, so `filter: none` blends to `blur(8px)`. Lists with different functions at the same place switch at the end. Shapes of the same kind in the same box blend: polygons need the same number of points, `path()` and `shape()` the same commands. `rect()`, `xywh()` and `inset()` blend with each other.
- A node type with a property of its own that is called `filter` (the search text of `tree-view`, `property-grid` and `combo-box`) keeps that meaning. Put the CSS filter on a `box` around it.

### Transitions

`transition: property duration [easing] [delay]`, several separated by commas. The property can be `all`. Times are `ms` or `s`. Easings are `linear`, `ease` (default), `ease-in`, `ease-out`, `ease-in-out`, `cubic-bezier(a, b, c, d)`, `linear(points)` (straight lines between points: `linear(0, 1.1 60%, 1)` overshoots; a point without a place is spread evenly between its neighbours, a point with two places holds its value between them), `steps(n)` (also `steps(n, start)`), `step-start` and `step-end`.

The shorthand is split into `transition-property`, `transition-duration`, `transition-timing-function`, `transition-delay` and `transition-behavior`, so a rule can change one of them (`.slow { transition-duration: 1s }`) and the stronger rule wins per longhand. Each longhand is a comma list. There are as many transitions as `transition-property` has items; a shorter list repeats from its start (CSS does the same). `transition-behavior: allow-discrete` lets `display` and `overlay` take part (see [Exit with allow-discrete](#exit-with-allow-discrete)); other values that cannot move switch at the end anyway.

Animatable properties: `background-color`, `background-gradient-to`, `border-color`, `border-width`, `border-radius`, `color`, `opacity`, `font-size`, `flex-grow`, `flex-shrink`, `width`, `height`, `min-width`, `min-height`, `max-width`, `max-height`, `flex-basis`, `left`, `top`, `right`, `bottom`, `gap`, `padding`, `margin`, `transform`, `translate`, `rotate`, `scale`, `offset-path`, `offset-distance`, `offset-rotate`, `offset-anchor`, `offset-position`, `transform-origin`, `perspective`, `perspective-origin`, `filter`, `backdrop-filter`, the `glass-` properties (`glass-refraction`, `glass-edge`, `glass-dispersion`, `glass-highlight`, `glass-light-angle`, `glass-tint`, `glass-adapt`, `glass-shade`, `glass-merge`), `clip-path`, `mask-image`, `mask-position`, `mask-size`, `mix-blend-mode`, `object-position`, `background-image`, `box-shadow`, `text-shadow`, `font-weight`, `font-variation-settings` (axis by axis, when both sides name the same axes), the four corner radii (`border-top-left-radius` and so on), the width and the color of each border side (`border-top-width`, `border-top-color` and so on), `outline-width`, `outline-color` and `outline-offset`.

A shorthand moves the longhands of it that move: `transition: background 120ms` moves `background-color` and the background layers, and `border`, `padding`, `margin`, `inset`, `outline` and `font` work the same way.

The transitions of the new style count, as in CSS. A class that adds `transition: transform 200ms` and a new `transform` in the same update slides the node from where it was shown. A class that takes the transition away makes the node jump. To put a node at a new value at once and slide only the next change, call `ui.finish_transitions(node)` with that change, before the next update (see below).

`visibility` switches as in CSS, with no `allow-discrete`: while one end is `visible` the node is visible. So `transition: opacity 200ms, visibility 200ms` with `visibility: hidden` fades the node out and hides it at the end, and a node that turns visible shows at once.

How the new values blend:

- **Shadows** (`box-shadow`, `text-shadow`) blend shadow by shadow. A list that is shorter counts as filled up with shadows that show nothing, so `none` grows into a shadow.
- **Backgrounds** (`background-image`): two gradients of the same kind with the same number of stops blend stop by stop, with the angle and the center. All other pairs cross-fade.
- **`mask-image`** blends like a background when both are gradients with the same stops, layer by layer while both lists have the same number of layers. `mask-position` and `mask-size` blend layer by layer.
- **`font-weight`** goes through the numbers between. The text follows smoothly: a variable font moves along its `wght` axis, and other fonts blend their faces or are drawn heavier or lighter, in steps of 25 (see [how weights are drawn](#how-weights-are-drawn)).
- **`transform`** blends function by function as long as both lists have the same kind of function at the same place. From the first pair that differs, the rest of both lists is blended as one matrix. So `translate(10px) rotate(20deg)` to `translate(50px) scale(2)` moves in a straight line.
- Some pairs have nothing in between: two blend modes, a picture and a gradient, an outer shadow and an `inset` one. A transition of `all` switches them at once. A transition that names the property, and keyframes, switch them half way.

A box can change its whole look in one transition. This button becomes a pill with a shadow:

```css
.morph { width: 48; height: 48; border-radius: 8; background-image: linear-gradient(#3b82f6, #2563eb); box-shadow: 0 1px 2px #00000060;
         transition: width 300ms ease-in-out, border-radius 300ms ease-in-out, background-image 300ms linear, box-shadow 300ms ease-out }
.morph.open { width: 220; border-radius: 24; background-image: linear-gradient(#a855f7, #7c3aed); box-shadow: 0 12px 32px #7c3aed80, inset 0 1px 0 #ffffff40 }
```
`px`, `%` and `calc()` lengths animate into each other, in both directions: `border-radius: 0` to `50%` is a square that becomes round and back. A shorthand in `transition` moves its longhands: `border-radius` moves each corner (also four values or `a / b`), `padding`, `margin`, `border-width` and `border-color` each side. `background-position` and `background-size` move with `background-image`. `width` and `height` also animate to and from `auto`. A size that goes to `auto` is measured with one extra layout when the transition starts, with the node's own end values: a body that slides open while its `padding` grows ends at its full height, without a jump. It is measured again in each frame in which something inside it gets a new layout (a section inside it that opens or shuts, new content), so the slide follows its content, as `auto` does in CSS. With `box-sizing: content-box` the slide goes without the padding and the border, as `height` does.

A change during a transition starts the new one from the value shown now: nothing jumps. A change that goes back to where the running transition came from (a section that opens is shut again) is shorter, as in CSS (the reversing shortening factor): it takes the part of the time that the running one had done. A slide turned back after a quarter of its way takes about a quarter of the time to go back, so quick clicks on a header stay smooth.

```css
.btn { background-color: #383b42; transition: background-color 150ms ease-out }
.btn:hover { background-color: #454953 }
.panel { transition: width 200ms ease-in-out, opacity 0.2s linear 50ms }
.fade { transition: all 1s }
.section { height: auto; transition: height 220ms ease-in-out }
.section.closed { height: 0 }
```

A transition starts at the first `update` that sees the change. The core runs it. While it runs, `ui.is_animating()` is true and the app loop should draw again soon.

Some values are a place, not a move: code that reads a layout and then puts an indicator over the chosen tab sets `left` and `width` for the first time, and the indicator must not slide there from the corner. `ui.finish_transitions(node)` ends the transitions of the node (like `finish()` of Web Animations), and the changes made before the node is styled again start none: the node shows its new values at once. The next change after that glides as usual. The thumb of `segmented` and the indicator of `tabs` use it for their first place and after they were hidden. In code: `ui.finish_transitions(indicator)`, then `ui.set(indicator, "left", 120.0)` puts the indicator there at once; a later `ui.set(indicator, "left", 240.0)` slides with the node's transition. From C: `rfFinishTransitions(context, node)`.

#### Starting style

A node that appears has no style before, so its transitions have nothing to start from. `@starting-style` gives that style (CSS Transitions 2). A node appears when it is added, or when it or a node above it was `display: none` and is shown now. Its transitions then start from the values the `@starting-style` rules give it:

```css
.toast { opacity: 1; transform: translateY(0px); transition: opacity 200ms ease-out, transform 200ms ease-out }
@starting-style { .toast { opacity: 0; transform: translateY(12px) } }
.card { transition: opacity 150ms; @starting-style { opacity: 0 } }
```

- The rules of an `@starting-style` block are used only for the first style of a node that appears. A node that was shown before does not use them, also when it gets a new class.
- A sheet without `@starting-style` costs nothing. With one, the starting style is made only for a node with a `transition` that appears.
- A node that a transition keeps shown (`allow-discrete`, below) does not appear when it is shown again: its transitions turn back from where they are.

#### Exit with allow-discrete

`display` and `overlay` cannot move. With `transition-behavior: allow-discrete` a transition of them keeps the node shown until the transition ends, so the other transitions of the node can play as it goes:

```css
.panel { opacity: 1; transition: opacity 200ms, display 200ms allow-discrete }
.panel.closed { display: none; opacity: 0 }
@starting-style { .panel { opacity: 0 } }
.popup { opacity: 0; transition: opacity 150ms, overlay 150ms allow-discrete }
.popup.open { opacity: 1; top-layer: true }
```

- `display`: a node that gets `display: none` keeps the display it had (and its place in the layout) for the delay and the duration of the transition, then goes. A node that is shown again during that time turns back from where it is.
- `overlay`: a node that leaves the top layer (`top-layer` becomes false) stays in it for the time of the transition. `overlay` names the `top-layer` property.
- `all` with `allow-discrete` holds both. Without `allow-discrete` the node goes at once.

#### Exit motion of removed nodes

The web cannot keep a removed element on screen; React apps use Framer Motion's `AnimatePresence` or React Transition Group for it. In renderfi, remove the node with `ui.remove(node)` (C: `rfRemoveNode`) and style its exit with the pseudo-class `:exiting`:

```css
.item { opacity: 1; transition: opacity 200ms ease-in, transform 200ms ease-in }
.item:exiting { opacity: 0; transform: scale(0.9) }
.toast:exiting { animation: slide-out 250ms forwards }
@keyframes slide-out { to { transform: translateX(100%) } }
```

- When a rule with `:exiting` matches the node, it gets that state and stays where it is until the transitions and animations that start on it and inside it have ended. Then it is destroyed. Without such a rule it is destroyed at once, as with `ui.destroy`.
- While it leaves, it takes no input and cannot have the focus (like `inert`). `ui.leaving(node)` tells if a node or a node above it is leaving.
- It keeps its place in the layout. To give the place to the others at once (Framer's `mode="popLayout"`), take it out of the flow: `.item:exiting { position: absolute }`. With `transition: layout` on the others they glide into its place, and the node that leaves stays drawn where it was.
- A node that leaves and cannot be seen goes at once. An exit animation must end: one that repeats forever keeps the node.
- `<show when>` removes its children this way, and `<repeat>` lists remove their rows this way; a row that leaves keeps its place among the rows that stay.

#### Layout glides

`layout` is not a real property. Put it in the transition list to make a node glide when the layout moves it:

```css
.card { transition: opacity 200ms ease, layout 300ms ease }
```

When a change elsewhere gives the node a new place in its parent (a sibling goes away, the list is sorted again, the window gets narrower), the node is first drawn at its old place. Then it glides to the new place over the duration, with the easing and the delay. This is often called FLIP.

- The layout is done once, at the new place. Each frame only moves the drawing of the node and of everything in it, like a `translate` transform. A glide costs no layout.
- The place is measured in the parent. When the parent moves, its children go with it. A child glides by itself only when its place in the parent changes.
- A parent that grows or shrinks at its top or left side, and keeps its bottom or right edge where it was (a stack of toasts held at the bottom of the window by `bottom: 0`), measures the places from that edge. So a new toast at the end of the stack makes the toasts above it glide up, and a new toast at the start moves none of them on screen: none glides.
- A box that had no size before, or has none after (0 wide, 0 high or `display: none`), does not glide. There is nothing to see at its old place.
- When the node moves again during a glide, the new glide starts from where the node is drawn now. It does not wait for the delay again.
- A node that leaves the flow (it becomes `position: absolute` or `fixed`) stays drawn where it was, while the others glide into its space. It never glides back to an old place. It stays there until it comes back into the flow. If it comes back less than its glide time after it left (a quick change back), it glides from where it stays to its new place; else it appears at its new place.
- When the user asks for less motion (`ui.set_reduced_motion(true)`), nodes jump to their new place. A node that leaves the flow still stays where it was: that is no motion.
- Hit tests and `ui.layout()` use the new place, also during the glide. `ui.node_to_screen()` and `ui.screen_rect()` give the place where the node is drawn, as they do for a transform.
- `all` does not include `layout`: write it by name. Nodes without it cost nothing.

To filter a list in one step, as good web galleries do: give the items that leave `position: absolute` (and `pointer-events: none`) with a fade and a shrink. They give up their space at once but stay drawn where they were while they fade, the items that stay glide to their new places at the same time, and the items that come back fade and grow in at their places. A second change before the first one ends starts from what is drawn. The showcase's "Filtered grid" demo (`apps/showcase/assets/demos/layout/filter.css`) does this:

```css
.card { transition: layout 380ms ease, opacity 260ms ease-out 60ms, transform 260ms ease-out 60ms }
.grid.red-only .card:not(.red) {
  position: absolute; opacity: 0; transform: scale(0.6); pointer-events: none;
  transition: layout 380ms ease, opacity 200ms ease-in, transform 200ms ease-in;
}
```

### Keyframes and animation

`@keyframes name { from { ... } 50% { ... } to { ... } }` and `animation: name duration [easing] [delay] [count|infinite] [direction] [fill-mode] [play-state]`.
Only animatable properties change. The core runs the animation. No script runs per frame.

The shorthand is split into `animation-name`, `animation-duration`, `animation-timing-function`, `animation-delay`, `animation-iteration-count`, `animation-direction` (`normal`, `reverse`, `alternate`, `alternate-reverse`), `animation-fill-mode` (`none`, `forwards`, `backwards`, `both`) and `animation-play-state` (`running`, `paused`). They are comma lists like the transition longhands: `animation-name` says how many animations there are.
A paused animation keeps its place and goes on from there when it runs again. As in CSS, an animation is known by its name: when the list changes, an animation whose name stays goes on with its clock (a new duration, delay, direction or play state does not start it again), and a new name starts now. To play the same frames again (a slide out after a slide in), give them a second name.
A transition that runs is shown over an animation of the same property (the CSS cascade puts transitions above animations). A property that an animation sets starts no transition when its value changes. A node that is not shown (`display: none` at or above it) starts no transition.
`em` and `rem` in keyframes are measured with the node's font size and the root's (for `font-size` itself: the parent's), as the node has them without the keyframes.
`var()` in a keyframe reads the node's custom properties, as on the web: `@keyframes in { from { margin-left: var(--from, 0) } }`. A value that names a missing variable without a fallback is left out of that keyframe.

```css
@keyframes pulse { from { opacity: 1 } 50% { opacity: 0.4 } to { opacity: 1 } }
@keyframes slide { from { left: 0% } to { left: 70% } }
.pulse { animation: pulse 1s ease-in-out infinite }
.slide { position: absolute; width: 30%; animation: slide 1.2s ease-in-out infinite alternate }
.once { animation: pulse 300ms 2 forwards }
.later { animation: slide 1s ease-out 500ms both; animation-direction: reverse }
.pulse.stopped { animation-play-state: paused }
```

#### Scroll-driven animations

`animation-timeline` lets the scroll position drive an animation instead of the clock (CSS Scroll-driven Animations). The keyframes are the same. No code runs per frame.

- `scroll()` follows the scroll position of a scroll container: `scroll(nearest)` (the default) is the nearest one above the node, `scroll(root)` the root node, `scroll(self)` the node itself. The axis is `block` (the default, down), `inline` (across), `x` or `y`: `scroll(root x)`. 0% is the top, 100% is the end of the scroll range.
- `view()` follows where the node is in the scroll port of the nearest scroll container above it. At 0% its start edge comes in at the end of the port. At 100% its end edge goes out at the start. This is the range `cover`. `view(x)` takes the other axis. `view(20px 10%)` makes the port smaller at its start and its end. The default inset is `auto`: the `scroll-padding`.
- A name (`--list`) uses a timeline that a node declares. `scroll-timeline: --list [axis]` follows the node's own scroll position. `view-timeline: --card [axis] [inset]` follows where the node is in its scroll container. The longhands are `scroll-timeline-name`, `scroll-timeline-axis`, `view-timeline-name`, `view-timeline-axis` and `view-timeline-inset`. The node itself and the nodes inside it see the name. `timeline-scope` on a node above (`timeline-scope: --card`, or `all`) shows a name to its whole subtree, so a sibling can use it.
- `animation-range: start [end]` picks the part of the timeline the animation runs in. An edge is one of these:
  - `normal`: the start or the end of the whole timeline.
  - A length or a percentage of the whole timeline.
  - A part of a view timeline, with an optional length or percentage: `cover`, `contain`, `entry`, `exit`, `entry-crossing` or `exit-crossing`.

  In `contain` the node is all in the port, or fills it. In `entry` it comes in, in `exit` it goes out. In `entry-crossing` and `exit-crossing` its start edge or its end edge crosses the port. `animation-range: entry` is `entry 0%` to `entry 100%`. `animation-range: entry 20% exit 80%` starts in one part and ends in another. The longhands are `animation-range-start` and `animation-range-end`.

The animation has no duration of its own. The range is its length, and the iterations share it. `animation-delay` does not count. Before and after the range the animation has no effect. `animation-fill-mode` can keep the first or the last keyframe there. The end of the range still shows the last keyframe. A timeline can be not active: no scroll container, nothing to scroll on that axis, an unknown name, or `none`. Then the animation has no effect.

`animation-timeline`, `animation-range` and `animation-composition` are not part of the `animation` shorthand, as on the web. `animation` sets them back to their first values (`auto`, `normal`, `replace`). So write them after the shorthand:

```css
@keyframes grow { from { transform: scaleX(0) } to { transform: scaleX(1) } }
@keyframes appear { from { opacity: 0; translate: 0 40px } to { opacity: 1; translate: 0 0 } }
.progress { transform-origin: left; animation: grow linear; animation-timeline: scroll(root) }
.card { animation: appear ease-out both; animation-timeline: view(); animation-range: entry 0% entry 100% }
.gallery { overflow: auto; scroll-timeline: --gallery x }
.gallery-dots { animation: grow linear; animation-timeline: --gallery }
```

The progress is worked out after each update in which a scroll position moved or something was laid out. Only a node whose progress changed is styled again. While nothing scrolls, nothing is done. A node before or after its range keeps one value. So a card far out of view costs nothing while the list scrolls. `ui.is_animating()` stays false for such an animation: it needs no frames of its own. The timelines use the places of the layout boxes. A `transform` on the subject or above it does not move its view timeline, as on the web. The tools' list of animations (`ui.animations()`) leaves scroll-driven animations out.

#### Composition

`animation-composition: replace | add | accumulate` has one value per animation. It says how the keyframes join the value under the animation. That value is the node's own value, or what the animations before this one in the list made of it.

- `replace` (the default): the keyframes' value.
- `add`: the two together. Numbers, lengths and colors are summed. A `transform` list is the list under it, then the keyframes' list. So `translateX(10px)` under `rotate(45deg)` gives `translateX(10px) rotate(45deg)`. `scale` multiplies. A `filter` list and the shadows are joined the same way.
- `accumulate`: if both lists have the same functions, function by function. Moves and turns are summed, scales from 1: `scale(1.5)` with `scale(2)` gives `scale(2.5)`, where `add` gives `scale(3)`. Lists with other functions are added.

A keyframe that is left out (no `from`, say) is the value under the animation. Values that cannot be summed (a shape, a picture, a keyword) are replaced. A transform list holds six functions: a sum with more is replaced.

```css
@keyframes nudge { from, to { transform: translateX(8px) } }
@keyframes spin { to { rotate: 360deg } }
.icon { transform: scale(1.2); animation: nudge 300ms, spin 2s linear infinite; animation-composition: add }
```

### Animation and transition events

The web's events of CSS animations and transitions are handler properties, as `on-click` is. The UI sends them: no timer and no duration in code.

| attribute | event | sent when |
|---|---|---|
| `on-animationstart` | `animationstart` | a keyframe animation leaves its delay (at once with no delay) |
| `on-animationiteration` | `animationiteration` | a keyframe animation begins its next iteration (not after the last one) |
| `on-animationend` | `animationend` | a keyframe animation ends, also with `forwards` |
| `on-animationcancel` | `animationcancel` | a keyframe animation stops before its end: its name left `animation` (a class went away), or the node or a node above it got `display: none` |
| `on-transitionrun` | `transitionrun` | a transition is made, before its delay |
| `on-transitionstart` | `transitionstart` | a transition leaves its delay |
| `on-transitionend` | `transitionend` | a transition ends |
| `on-transitioncancel` | `transitioncancel` | a transition stops before its end: a new value starts another one, the node or a node above it got `display: none`, or the property left `transition` |

- The event bubbles, as on the web: the nearest node at or above the one that animates with a handler of that kind gets it, as with `on-click`. React's `onAnimationEnd` on a parent also hears its children; check the name (or the target) when that matters.
- A handler in braces runs in the same update and reads the event as `event`: `event.type`, `event.animationName` (for a transition `event.propertyName`), `event.elapsedTime` (seconds, the delay not counted, as on the web) and `event.pseudoElement` (`"::before"`, `"::after"` or `""`). What it writes shows in the same frame.
- A named handler is an action, taken with `ui.take_actions()` after `ui.update`: `event` is the event name, `payload` the animation name or the property name, `dx` the elapsed time, `node` the node with the handler and `target` the node that animated (a `::before` or `::after` node is a node of its own). C and the bindings get `RF_ACTION_ANIMATION_END` and the others. The app gets the action after the update of the frame. A change that the app makes then (a removed node, a new class) shows in the next frame. React on the web also unmounts after the event. In a test, run one more frame after `advance()` before you check. A handler in braces runs in the same update, and its change shows in that frame.
- As on the web, `display: none` cancels the keyframe animations of the node and of the nodes inside it, and they start from the beginning when it shows again. A node that is removed sends nothing.
- A jump of the clock over several iterations sends one `animationiteration`, as on the web. Animations on a scroll or view timeline send no events.
- Events are made only while some node has a handler of that kind, for the animations and transitions that start from then on. With no handler nothing is watched and nothing is made. With handlers, the events come from the clocks of the animations, not from their styles: a node that is out of view and not styled still sends its end on time (`ui.next_frame_in()` says when).

The sheet of a React port, which mounts, plays `sheetIn`, is `--entered` on its end, gets `--leaving` on close and unmounts on the end of `sheetOut`:

```rust
// from: crates/renderfi/examples/guide_motion_events.rs#motion-sheet
/// A sheet that slides in and out, as React ports write it with
/// `onAnimationEnd`: the CSS says how long, the code has no timer.
const SHEET: &str = r##"
<box class="app">
  <style>
    @keyframes sheetIn { from { transform: translateY(100%) } to { transform: translateY(0) } }
    @keyframes sheetOut { from { transform: translateY(0) } to { transform: translateY(100%) } }
    .sheet { height: 160; padding: 12; background-color: var(--rf-panel); animation: sheetIn 0.3s ease-out }
    .sheet--entered { box-shadow: 0 -4px 16px #00000080 }
    .sheet--leaving { animation: sheetOut 0.2s ease-in forwards }
  </style>
  <button id="open" on-click={sheet.phase = "enter"}><text>Open</text></button>
  <show when={sheet.phase != null}>
    <box id="sheet"
         class={["sheet", sheet.phase == "entered" && "sheet--entered", sheet.phase == "leaving" && "sheet--leaving"]}
         on-animationend={sheet.phase = event.animationName == "sheetIn" ? "entered" : null}>
      <button id="close" on-click={sheet.phase = "leaving"}><text>Close</text></button>
    </box>
  </show>
</box>"##;
```

A named handler on a list hears the end of each toast in it:

```rust
// from: crates/renderfi/examples/guide_motion_events.rs#motion-toast-markup
const TOAST: &str = r##"
<box class="app">
  <style>
    @keyframes toastOut { to { opacity: 0 } }
    .toast { padding: 8; background-color: var(--rf-panel); animation: toastOut 0.4s ease-in 2s forwards }
  </style>
  <box id="list" on-animationend="toast.gone">
    <box class="toast"><text>Saved</text></box>
  </box>
</box>"##;
```

```rust
// from: crates/renderfi/examples/guide_motion_events.rs#motion-toast-action
/// A named handler: the action carries the event. `payload` is the
/// animation name (the property name for a transition), `dx` the elapsed
/// time in seconds, `target` the node that animated. The handler is on the
/// list: the event of each toast bubbles up to it.
pub fn on_action(ui: &mut Ui, a: &Action) {
    if a.event == "animationend" && &*a.name == "toast.gone" && a.payload.as_str() == Some("toastOut") {
        let _ = ui.remove(a.target);
    }
}
```

### View transitions

A view transition morphs the whole window from one state to the next, like `document.startViewTransition()` of the web. The app makes its change inside `ui.start_view_transition` (C: `rfStartViewTransition`, then the change):

```rust
// from: apps/showcase/src/motion_demo.rs#view-transition
/// A click on a card: it opens into the large view, or closes again. The
/// change is made inside the view transition, so the card morphs from its
/// old box to its new one (its `view-transition-name`) and the rest of the
/// window cross-fades.
fn open_card(ui: &mut Ui, card: NodeId) {
    let cards: Vec<NodeId> = ui.context().node(card).and_then(|n| n.parent).and_then(|p| ui.context().node(p)).map(|p| p.children.clone()).unwrap_or_default();
    ui.start_view_transition(|ui| {
        let open = !ui.has_class(card, "open");
        for n in cards {
            let _ = ui.set_class(n, "open", open && n == card);
        }
    });
}
```

1. Before the change, the start takes pictures: one of every node that shows and has a `view-transition-name`, and one of the window without them (the group `root`).
2. The change is made. The next `ui.update` lays out the new state at once.
3. The parts of the transition are put in the top layer, as nodes that CSS styles:

```text
view-transition
  view-transition-group(name)          moves and sizes from the old box to the new one
    view-transition-image-pair(name)
      view-transition-old(name)        the old picture: fades out
      view-transition-new(name)        the node as it is now: fades in
```

4. When no part moves any more, the parts go. The named nodes are drawn by their parts while the transition runs, not in place.

A name that is on a node before and after the change morphs that node: a card that opens into a page. A name only before fades out where it was; a name only after fades in. The window cross-fades as `root`.

```css
.card { view-transition-name: card-1 }
::view-transition-group(*) { animation-duration: 400ms; animation-timing-function: cubic-bezier(0.2, 0, 0, 1) }
::view-transition-old(root), ::view-transition-new(root) { animation: none }
@keyframes slide-in { from { transform: translateX(40px) } }
::view-transition-new(card-1) { animation-name: slide-in }
.dark::view-transition-old(root) { animation-duration: 600ms }
```

- `::view-transition-group(name)`, `::view-transition-image-pair(name)`, `::view-transition-old(name)` and `::view-transition-new(name)` select the parts; `*` selects all. `::view-transition` is the part around them. `:root` or `html` in front changes nothing; other conditions in front (`.dark::view-transition-old(root)`) must hold for the root. `:only-child` and `:not(:only-child)` may follow the name, as on the web: `::view-transition-old(root):only-child` is an old picture with no new one (the name is gone).
- The default: every part takes 0.25 s with `ease`. The pictures and the pair take the group's time, easing and delay (`inherit`), so `::view-transition-group(*) { animation-duration: 1s }` slows all of it. A group moves with keyframes made for it (`-ua-view-transition-group-anim-...`); another `animation-name` replaces them.
- The pictures keep their shape: they are as wide as the group, and as high as their width says. The old and the new picture of a name fade into each other so that their opacities add up, as `plus-lighter` does on the web: the box stays fully covered.
- The groups are drawn in the paint order of the old state, the lowest first (`z-index` counts); names that only the new state has come after them, on top. As on the web, lift a group that must be on top with `z-index`: `:has(.card.open)::view-transition-group(card) { z-index: 1 }`. The group `root` is always at the bottom. Nodes without a name are part of the picture of `root` and never scale.
- `ui.skip_view_transition()` (C: `rfSkipViewTransition`) ends it at once. A transition that starts while one runs ends the running one first. `ui.view_transition_active()` tells if one runs.
- When the user asked for less motion, the change shows at once, with no transition.
- The rest of the window (`root`) is drawn live under its old picture: `::view-transition-new(root)` styles nothing that shows. Only one document takes part: there is no `@view-transition` for pages.

Costs. The pictures are display lists. On a GPU each old picture is a layer with a cache key: it is drawn into a texture once and kept while it morphs; the CPU draws the list in each frame. The parts are made once per transition, with a sheet of their rules first in the cascade (the app's rules win). Putting that sheet in styles the window again once. A named node is recorded again in each frame of the transition. Without a transition nothing of this runs.

## Shorthands

A shorthand is split into its longhands when the sheet is parsed, as on the web, so shorthands and longhands mix in the cascade the usual way: the stronger rule wins per longhand.

The `style` attribute and `ui.set_style` work the same way: `style="border-color: transparent"` wins over the four side colors of a sheet's `border: 2px solid`, and `style="margin: 0"` over a sheet's `margin-top`, physical and logical sides alike. Only an `!important` longhand of a sheet wins over it. In one declaration list the later of a shorthand and its longhand wins (`border-top-color: red; border-color: blue` is blue on all sides).

| shorthand | longhands |
|---|---|
| `margin` (1 to 4 values) | `margin-top`, `margin-right`, `margin-bottom`, `margin-left` |
| `padding` (1 to 4 values) | `padding-top`, `padding-right`, `padding-bottom`, `padding-left` |
| `margin-inline`, `padding-inline` | `*-inline-start`, `*-inline-end` (they follow `direction`) |
| `margin-block`, `padding-block`, `margin-block-start` ... | the top and bottom sides |
| `inset`, `inset-block`, `inset-inline` | `top`, `right`, `bottom`, `left` (`inset-inline` is left then right: it does not follow `direction`) |
| `flex` | `flex-grow`, `flex-shrink`, `flex-basis` (`flex: 1` is `1 1 0%`, `auto` is `1 1 auto`, `none` is `0 0 auto`) |
| `flex-flow` | `flex-direction`, `flex-wrap` |
| `gap` (1 or 2 values) | `row-gap`, `column-gap` |
| `grid-area: row / column / row-end / column-end` | `grid-row-start`, `grid-column-start`, `grid-row-end`, `grid-column-end` (through `grid-row` and `grid-column`) |
| `grid-row`, `grid-column` (`start / end`) | `grid-row-start` and `grid-row-end`; `grid-column-start` and `grid-column-end` |
| `grid-template: rows / columns` | `grid-template-rows`, `grid-template-columns` |
| `place-items`, `place-content`, `place-self` | `align-*` then `justify-*` |
| `overflow` (1 or 2 values) | `overflow-x`, `overflow-y` |
| `font: [style] [weight] size[/line-height] family` | `font-style`, `font-weight`, `font-size`, `line-height`, `font-family` |
| `list-style` | `list-style-type` |
| `text-decoration` | `text-decoration-line`, `text-decoration-style`, `text-decoration-color`, `text-decoration-thickness` |
| `columns` | `column-width`, `column-count` |
| `column-rule` | `column-rule-width`, `column-rule-style`, `column-rule-color` |
| `border` (a width, a style, a color) | `border-width`, `border-style`, `border-color` |
| `border-top`, `border-right`, `border-bottom`, `border-left` | the width, style and color of that side |
| `border-width`, `border-style`, `border-color` (1 to 4 values) | the property of each side, such as `border-top-width` |
| `border-radius` (1 to 4 values, `a / b`) | `border-top-left-radius`, `border-top-right-radius`, `border-bottom-right-radius`, `border-bottom-left-radius` |
| `outline` | `outline-width`, `outline-style`, `outline-color` |
| `background` | `background-color`, `background-image`, `background-size`, `background-position`, `background-repeat` |
| `mask` (layers separated by commas: a picture, a place, `/` a size, a repeat, one or two boxes, a composite and a mode word) | `mask-image`, `mask-position`, `mask-size`, `mask-repeat`, `mask-origin`, `mask-clip`, `mask-composite`, `mask-mode` |
| `transition` | `transition-property`, `transition-duration`, `transition-timing-function`, `transition-delay`, `transition-behavior` |
| `animation` | `animation-name`, `animation-duration`, `animation-timing-function`, `animation-delay`, `animation-iteration-count`, `animation-direction`, `animation-fill-mode`, `animation-play-state` |

The alignment properties also take the web's `start`, `end` and `normal`. `font-weight` also takes `bolder` and `lighter` (they are `bold` and `normal`), and a number between two hundreds is the nearest hundred.
A shorthand with `var()` is split when the variable is known.

### -webkit- names

Web CSS still writes some properties with the `-webkit-` prefix. renderfi reads these names as the standard property, so a stylesheet from a web app loads as it is:

| the web writes | renderfi reads |
|---|---|
| `-webkit-line-clamp` | `line-clamp` |
| `display: -webkit-box`, `display: -webkit-inline-box` | `display: block`, `display: inline-block` |
| `-webkit-box-orient` | nothing: it is left out |
| `-webkit-background-clip` | `background-clip` (`text` too) |
| `-webkit-text-fill-color` | `color`. On the web it fills only the glyphs; here it also changes `currentColor`. Write it after `color` |
| `-webkit-backdrop-filter` | `backdrop-filter` |
| `-webkit-backface-visibility` | `backface-visibility` |
| `-webkit-mask`, `-webkit-mask-image`, `-webkit-mask-size`, `-webkit-mask-position`, `-webkit-mask-repeat`, `-webkit-mask-clip`, `-webkit-mask-origin`, `-webkit-mask-composite` | `mask` and its longhands. `-webkit-mask-composite` also takes the old words `source-over`, `source-out`, `source-in` and `xor` |
| `-webkit-user-select` | `user-select` |
| `-webkit-appearance` | `appearance` |
| `-webkit-font-smoothing`, `-moz-osx-font-smoothing` | `font-smooth` (`antialiased` is `grayscale`) |

These `-webkit-` names that Chromium still takes are read as the standard property too: `-webkit-box-decoration-break`, `-webkit-box-shadow`, `-webkit-box-sizing`, `-webkit-transform` and `-webkit-transform-origin`, `-webkit-transform-style`, `-webkit-perspective` (and `-origin`), `-webkit-transition` and `-webkit-animation` (with their longhands), `-webkit-border-radius` (and the corners), `-webkit-filter`, `-webkit-clip-path`, `-webkit-hyphens`, `-webkit-column-count`, `-webkit-column-gap`, `-webkit-column-width`, `-webkit-column-rule`, and the old flexbox names (`-webkit-flex`, `-webkit-flex-direction`, `-webkit-align-items`, `-webkit-order`, ...).

Other `-webkit-` properties are unknown properties: leave them out. `-webkit-tap-highlight-color`, `-webkit-touch-callout`, `-webkit-text-size-adjust`, `text-size-adjust` and `-webkit-overflow-scrolling` are read and have nothing to do: renderfi draws no tap highlight, no callout and no text zoom, and every scroller glides. These have no counterpart yet: `-webkit-text-stroke` (and its longhands), `-webkit-text-emphasis`, `-webkit-box-reflect`, `-webkit-mask-box-image`, `-webkit-text-security`.

```css
.title { display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; overflow: hidden }
.brand { background-image: linear-gradient(90deg, #f0a, #0af); -webkit-background-clip: text; -webkit-text-fill-color: transparent }
```

A box has one overflow mode: the stronger of `overflow-x` and `overflow-y` (`scroll` or `auto`, then `hidden` or `clip`, then `visible`).

`margin`, `padding`, `gap`, `overflow`, `grid-row`, `grid-column`, `transition` and `animation` are also properties of their own (for code and markup attributes: `ui.set(node, "padding", "4 8")`). On a node, a longhand set next to them wins for its side; `set_style` and the `style` attribute keep the web's rule, the last one wins.
A stylesheet that uses none of their longhands pays nothing for the split.

```css
.card { margin: 0 auto; padding: 1em 2em; flex: 1 1 20rem; inset: 0; gap: 8px 16px }
.card { margin-top: 2rem; padding-inline: 12px; overflow: hidden scroll; font: italic 600 1.2em/1.5 sans }
.grid > .wide { grid-area: 1 / 1 / 2 / 4; place-self: center stretch }
```

## What is not supported

renderfi follows modern CSS. Legacy layout (tables, floats) is left out on purpose: Grid and Flex do that work.
Each row says what you write, what happens, and what to use.

**Left out on purpose for now.** These are rare in web apps and hard to do well. They are not planned for now; each has a way around it:

| feature | what happens | use instead |
|---|---|---|
| `grid-template-rows: masonry` | a warning; the track list is not used | flex columns, `columns` with `break-inside: avoid` on the cards |
| Indic shaping (Devanagari, Bengali, Tamil ...) | the letters are drawn one after the other, without reordering or conjuncts | a text provider of a plugin that shapes the family ([plugins](plugins.md#text-shaping-and-glyph-outlines)) |
| upright Chinese, Japanese and Korean in vertical text; a vertical caret in text fields | the glyphs turn with the line; fields edit horizontally | horizontal text for input |
| `filter: url(#f)` (an SVG filter on a node) | not drawn | the filter functions: `blur()`, `drop-shadow()`, `saturate()` ... |
| `text-emphasis` | unknown property | `text-decoration`, or a `::before` mark |
| `initial-letter` | unknown property | `::first-letter` with a larger `font-size` and `line-height` |
| `hanging-punctuation` | unknown property | a negative `text-indent` |
| a positioned node above later content further up the tree | later in-flow nodes outside its parent draw over it | `z-index` on the node or an ancestor, or the top layer |

**Layout**

| you write | what happens | use instead |
|---|---|---|
| `float`, `clear` | unknown property | flex or grid or an inline box in a `text` node for a picture in text |
| `display: table-row`, `table-cell`, `border-collapse`, `border-spacing` (`display: table` on one element works: a box as wide as its content, see [Display and lists](#display-and-lists)) | error / unknown property | `display: grid` or the [HTML preset](porting-from-the-web.md) puts `<table>` on a grid or the data-grid widget for big tables |
| `span name`, `grid-template-rows: masonry` | `span 1` / warning (the track list is not used) | `span` with a number, or flex columns |
| a box with children that flows across columns | it breaks between its children, one level deep; its background and border are drawn around its first piece only | `break-inside: avoid` on the box (see [columns](#columns)) |
| `text-orientation: upright`, `mixed` with Chinese, Japanese or Korean | the glyphs are turned with the line, not upright | not supported (see [writing modes](#writing-modes)) |
| a scroll container in `writing-mode: vertical-rl` | scrolls toward the right only | `vertical-lr`, or a horizontal scroll container around the vertical box |

**Selectors and at-rules**

| you write | what happens | use instead |
|---|---|---|
| `::spelling-error`, `::highlight()` and other pseudo-elements | the rule is skipped with an error | `::before`, `::after`, `::first-line`, `::first-letter`, `::marker`, `::placeholder`, `::selection`, `::backdrop`, `::part(name)` or a real child |
| `:visited` | never matches | a class |
| `content: image-set()`, `content: element()` | no generated node | `url()` or a gradient |
| `@namespace`, `@page`, `@charset` | the rule is skipped with an error | leave them out |
| `@font-face` with WOFF2 | a warning or the next `src` is tried | a `.ttf`, `.otf` or `.woff` file |
| `@media (resolution)`, `device-width` | the block is skipped with an error | size queries or pictures follow the scale by themselves |
| `@container` style queries, `@container` inside `@container` | the block is skipped with an error | size queries on one container |

**Paint, text and motion**

| you write | what happens | use instead |
|---|---|---|
| `shape-outside` | unknown property | it shapes the text around a float: renderfi has no floats |
| `font-family: Arial` | **silently** the built-in `sans` unless system fonts are on and Arial is installed, or an `@font-face` names it | `ui.enable_system_fonts()` or `@font-face`, and end the list with `sans` or `mono` |
| `font-feature-settings` of GPOS features other than `kern` (`cpsp`, `palt`, `halt`) | read, no effect | not supported |
| `font-variant-alternates: swash(name)`, `@font-feature-values` | `swash()` and the other forms are read, no effect; the at-rule is skipped | `font-feature-settings: "swsh" 2` |
| `font-palette`, `@font-palette-values` | unknown property; the at-rule is skipped | the font's first palette is used |
| `hyphens: auto` on text that is not English | not hyphenated (only English patterns); text without `lang` is taken as English | put `&shy;` in long words |
| `white-space-collapse: collapse` on text set from code or a `text` attribute | spaces and line breaks are kept | collapse them in the text you set |
| `text-box` on a box | does nothing | set it on the text node |
| variable CFF fonts (CFF2) | their default instance is drawn | TrueType variable fonts |
| `em` in a keyframe of a node whose `font-size` the keyframes change | measured with the font size without the keyframes | px, or move the font size on a parent |

Properties and values that are not supported give warnings:

```css bad
.card { shape-outside: circle(50%); float: left; display: table-cell; grid-template-rows: masonry }
```

```text
CSS: unknown property 'shape-outside'
CSS: unknown property 'float'
CSS: display: table-cell: expected a enum value, got string
grid-template-rows: masonry is not supported; place the items in rows or columns, or use flex columns
```

Selectors and at-rules that are not supported are errors when the sheet is parsed:

```css bad
.card::spelling-error { color: red }
@namespace svg url(http://www.w3.org/2000/svg);
@media (overflow-block: scroll) { .card { color: white } }
```

```text
1:6: the pseudo-element '::spelling-error' is not supported; supported: ::before, ::after, ::first-line, ::first-letter, ::marker, ::placeholder, ::selection, ::backdrop, ::details-content, ::file-selector-button, ::part(name), ::-webkit-scrollbar and its parts, ::view-transition-old(name) and the other view transition parts; the rule was skipped
2:1: unsupported at-rule '@namespace' was skipped; supported: @media, @keyframes, @import, @layer, @supports, @container, @property, @font-face, @scope, @starting-style, @position-try, @counter-style, @custom-media; renderfi has no XML namespaces: leave it out
3:8: unsupported media feature '(overflow-block)'; supported: width, height (min-/max- and the range form like (width >= 600px)), aspect-ratio, orientation, resolution (min-/max-, -webkit-device-pixel-ratio), prefers-color-scheme, prefers-contrast, prefers-reduced-motion, prefers-reduced-transparency, window-focus, forced-colors, hover, any-hover, pointer, any-pointer, color, scripting, update, dynamic-range, video-dynamic-range, renderfi-mode, window-material, (--name) of @custom-media; joined with and, or, not and commas; the @media block was skipped
```
