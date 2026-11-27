# CSS

renderfi follows current CSS and supports a documented subset. If you know CSS, write what you know and check this page for what is missing.
Bad input never crashes: a bad rule is skipped and reported, a bad value is reported once as a warning (`ui.take_warnings()`).

## Where CSS comes from

| source | how | strength |
|---|---|---|
| a type's default | set by the type (for example `button` is a row with `cursor: pointer`) | weakest |
| inherited value | `color`, `font-*`, `line-height`, `text-align`, `direction`, `white-space`, `text-rendering`, `cursor` come from the parent | |
| `<style>` in markup | rules for the whole UI. The sheet belongs to the root it was loaded with | |
| `<link rel="stylesheet" href="app.css"/>` in markup | a file from the [assets](assets.md), in order with the `<style>` blocks | |
| `ui.set_stylesheet(name, css)`, `ui.set_stylesheet_file(name, path)` | a named sheet. Sheets apply in the order they were first added. Setting a name again replaces the sheet and keeps its place | |
| `style="..."`, attributes, `ui.set(...)`, `ui.set_style(...)` | set on the node itself, like an inline style | strongest |

Inside the sheets, the normal cascade applies: `!important`, then specificity (ids, then classes/attributes/states, then types), then source order.
Values set on the node itself (inline style, attributes, code) beat all sheet rules and cannot use `var()`.

`ui.set_stylesheet` returns `Err(Vec<Diagnostic>)` for a bad sheet and changes nothing. `ui.remove_stylesheet(name)` removes one.

`@import "theme.css";` (or `@import url(theme.css);`) at the top of a sheet loads that [asset file](assets.md) first: its rules come before the sheet's own, so the importing sheet wins. Files that import each other are reported once and skipped. In files, problems are warnings with the file and line, and the rules that parse are used.

## Selectors

| selector | example | notes |
|---|---|---|
| type | `box`, `text`, `slider` | the exact type name. `text` does not match `input` or `b` |
| universal | `*` | |
| id | `#save` | the `id` property |
| class | `.card` | one name from the `class` list. Several: `.a.b` |
| attribute exists | `[disabled]` | the property is set on the node (a flag or a non-empty value) |
| attribute equals | `[role=button]`, `[axis="row"]` | matches values set on the node, not type defaults |
| `:hover` | `.btn:hover` | the pointer is over the node or a child |
| `:active` | `.btn:active` | the primary button is down on the node or a child |
| `:focus` | `input:focus` | the node has the keyboard focus (not its children) |
| `:focus-visible` | `button:focus-visible` | the node has the focus and the user should see it: the focus came from the keyboard (Tab) or from code, or the node takes text. A press on a button gives `:focus` but not `:focus-visible`. Use it for focus rings |
| `:disabled` | `.btn:disabled` | `disabled` is true |
| `:checked` | `checkbox:checked` | `checked` is true |
| `:drop-target` | `.zone:drop-target` | a drag from another app or window is over the node and its `on-drop` takes it |
| `:valid`, `:invalid` | `input:invalid` | `validity` is `valid`, or `invalid` or `user-invalid` (form validation, see [App kit](app-kit.md#form-validation)) |
| `:user-invalid` | `input:user-invalid` | `validity` is `user-invalid`: wrong after the user changed it, or after a submit |
| `:first-child`, `:last-child` | `.row:last-child` | |
| `:root` | `:root { --accent: red }` | the node without a parent |
| `:loading` | `image:loading` | an `image`, `svg` or `include` waits for its file ([assets](assets.md)) |
| `:host`, `:host(.x)` | `:host(.wide) .title` | in a component's `<style scoped>`: the component node ([components](components.md#scoped-style)) |
| `::part(name)` | `card::part(subtitle)` | a node inside a component with `part="name"`, styled from outside ([components](components.md#scoped-style)) |
| descendant | `.panel text` | |
| child | `.toolbar > .btn` | |
| list | `.a, .b` | |

Compound selectors combine them: `button.primary:hover`, `#save[disabled]`.

```css
:root { --accent: #4a8cff }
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
```

**Not supported** (the rule is skipped and reported): `+` and `~` combinators, `:not()`, `:is()`, `:nth-child()`, `:first-of-type`, pseudo-elements other than `::part()` (`::before`, `::after`: use a real child node), attribute operators (`^=`, `$=`, `*=`, `~=`, `|=`), the `i` flag, escapes, CSS nesting.

```css bad
.a:not(.b) { color: #ff0000 }
.a + .b { color: #ff0000 }
.a::before { color: #ff0000 }
.a[href^=http] { color: #ff0000 }
@import url(theme.css);
@font-face { font-family: x }
```

```text
1:3: the pseudo-class ':not()' is not supported; supported: :hover, :active, :focus, :focus-visible, :disabled, :checked, :drop-target, :valid, :invalid, :user-invalid, :first-child, :last-child, :root, :loading, :host; the rule was skipped
2:4: the '+' (next-sibling) combinator is not supported; use a space (descendant) or '>' (child); the rule was skipped
3:3: pseudo-elements like '::before' are not supported (only ::part(name)); use a real child element; the rule was skipped
4:8: the '^=' attribute operator is not supported; use [attr] or [attr=value]; the rule was skipped
6:1: unsupported at-rule '@font-face' was skipped; supported: @media, @keyframes, @import; it is not supported yet
```

## Properties

Every property has a type, a default and flags. All can be set from CSS, from attributes and from code.
Values that are not valid for the property are a warning: `CSS: width: 2em: expected a length value, got string`.

### Layout

| property | values | default |
|---|---|---|
| `display` | `flex`, `block`, `grid`, `none`, `inline`, `inline-block`, `inline-flex` | `flex` |
| `position` | `relative`, `absolute` | `relative` |
| `left`, `top`, `right`, `bottom` | length | `auto` |
| `width`, `height`, `min-width`, `min-height`, `max-width`, `max-height` | length | `auto` |
| `margin`, `padding` | edges: 1 to 4 numbers (top right bottom left) | `0` |
| `margin-inline-start`, `margin-inline-end`, `padding-inline-start`, `padding-inline-end` | length. One side of `margin` or `padding`: the side where text starts (left, or right with `direction: rtl`) or ends. `auto` means not set. See [Right to left](#right-to-left) | `auto` |
| `flex-direction` | `row`, `column`, `row-reverse`, `column-reverse` | `row` |
| `flex-wrap` | `nowrap`, `wrap` | `nowrap` |
| `justify-content` | `flex-start`, `flex-end`, `center`, `space-between`, `space-around`, `space-evenly` | `flex-start` |
| `align-items` | `stretch`, `flex-start`, `flex-end`, `center` | `stretch` |
| `align-self` | `auto`, `stretch`, `flex-start`, `flex-end`, `center` | `auto` |
| `align-content` | `stretch`, `flex-start`, `flex-end`, `center`, `space-between`, `space-around` | `stretch` |
| `flex-grow`, `flex-shrink` | number | `0`, `1` |
| `flex-basis` | length | `auto` |
| `gap` | one number (rows and columns) | `0` |
| `grid-template-columns`, `grid-template-rows` | track list text | none |
| `grid-auto-columns`, `grid-auto-rows` | one track | `auto` |
| `grid-auto-flow` | `row`, `column`, `row-dense`, `column-dense` | `row` |
| `grid-column`, `grid-row` | placement text | `auto` |
| `justify-items` | `stretch`, `flex-start`, `flex-end`, `center` | `stretch` |
| `justify-self` | `auto`, `stretch`, `flex-start`, `flex-end`, `center` | `auto` |
| `overflow` | `visible`, `hidden`, `scroll` | `visible` |
| `vertical-align` | `baseline`, `middle`, `top`, `bottom` (for a box inside a `text`) | `baseline` |

### Paint

| property | values | default |
|---|---|---|
| `background-color` | color | transparent |
| `background-gradient-to` | color. With it, the background is a vertical gradient from `background-color` (top) to this color (bottom) | transparent |
| `background-image` | layers separated by commas: `linear-gradient(...)`, `radial-gradient(...)`, their `repeating-` forms, `url(name)`, or `none` (see [Backgrounds](#backgrounds)) | none |
| `background-size` | per layer: `auto`, `cover`, `contain`, or a width and a height | `auto` |
| `background-position` | per layer: one or two of `left`, `center`, `right`, `top`, `bottom`, a length or a percentage | the top left corner |
| `background-repeat` | per layer: `repeat`, `no-repeat`, `repeat-x`, `repeat-y` | `repeat` |
| `background` | shorthand: a color, or layers with an image, a place `/` a size and a repeat | |
| `border-width` | number (all four sides). In a stylesheet, two to four numbers set the sides | `0` |
| `border-color` | color. In a stylesheet, two to four colors set the sides | transparent |
| `border-style` | `solid`, `dashed`, `dotted`, `none`. In a stylesheet, two to four values set the sides | `solid` |
| `border-top-width`, `border-right-width`, `border-bottom-width`, `border-left-width` | a length in px, or `auto` (the value of `border-width`) | `auto` |
| `border-top-style`, `border-right-style`, `border-bottom-style`, `border-left-style` | `solid`, `dashed`, `dotted`, `none`, or `auto` (the value of `border-style`) | `auto` |
| `border-top-color`, `border-right-color`, `border-bottom-color`, `border-left-color` | color, or empty (the value of `border-color`) | empty |
| `border`, `border-top`, `border-right`, `border-bottom`, `border-left` | shorthand: a width, a style and a color in any order (see [Borders and outlines](#borders-and-outlines)) | |
| `border-radius` | one number. In a stylesheet also two to four numbers, and `a / b` for corners that are part of an ellipse | `0` |
| `border-top-left-radius`, `border-top-right-radius`, `border-bottom-right-radius`, `border-bottom-left-radius` | one length (a circle) or two (across, down), or empty (the value of `border-radius`) | empty |
| `outline-width` | number | `0` |
| `outline-style` | `none`, `solid`, `dashed`, `dotted` | `none` |
| `outline-color` | color. Fully transparent means the text color | the text color |
| `outline-offset` | number: the gap between the box and the outline. Negative: inside | `0` |
| `outline` | shorthand: a width, a style and a color in any order | |
| `box-shadow` | shadows separated by commas: `[inset] x y [blur [spread]] [color]`, or `none` (see [Box shadow](#box-shadow)) | none |
| `opacity` | number 0 to 1. A node with more than one child fades as one picture (see [Effects](#effects)) | `1` |
| `filter` | functions such as `blur(4px)`, `saturate(1.8)`, `drop-shadow(...)`, or `none` (see [Effects](#effects)) | none |
| `backdrop-filter` | the same functions, for what is behind the node | none |
| `mix-blend-mode` | `normal`, `multiply`, `screen`, `overlay`, `darken`, `lighten`, `color-dodge`, `color-burn`, `hard-light`, `soft-light`, `difference`, `exclusion` | `normal` |
| `mask-image` | `linear-gradient(...)`, `radial-gradient(...)`, `url(name)`, or `none` | none |
| `clip-path` | `inset(...)`, `circle(...)`, `ellipse(...)`, `polygon(...)`, or `none` | none |
| `will-change` | `transform`, `opacity`, `filter` (a comma list), or `auto` | `auto` |
| `transform` | up to six functions such as `translate`, `rotate`, `scale`, `skew`, `matrix`, `rotateY`, `translateZ`, `perspective`, or `none` (see [Transform](#transform) and [3D transforms](#3d-transforms)) | none |
| `transform-origin` | one or two of `left`, `center`, `right`, `top`, `bottom`, a length or a percentage, then an optional z length | the center |
| `perspective` | a length, or `none` (see [3D transforms](#3d-transforms)) | none |
| `perspective-origin` | one or two of `left`, `center`, `right`, `top`, `bottom`, a length or a percentage | the center |
| `transform-style` | `flat`, `preserve-3d` | `flat` |
| `backface-visibility` | `visible`, `hidden` | `visible` |

### Text

| property | values | default | inherited |
|---|---|---|---|
| `color` | color | `#e6e6e6` | yes |
| `font-size` | number (pixels) | `13` | yes |
| `font-weight` | `normal` (400), `bold` (700), or `100` to `900` in steps of 100 (see [Fonts, emoji and other scripts](#fonts-emoji-and-other-scripts)) | `normal` | yes |
| `text-shadow` | one or two shadows separated by commas: `x y [blur] [color]`, or `none` | none | yes |
| `font-style` | `normal`, `italic`, `oblique` | `normal` | yes |
| `font-family` | a list of families: `sans`, `mono`, or names like `"Noto Serif", serif` (see [Fonts, emoji and other scripts](#fonts-emoji-and-other-scripts)) | `sans` | yes |
| `line-height` | a multiple of `font-size`, like `1.25` (not pixels) | `1.25` | yes |
| `text-align` | `start`, `center`, `end`, `left`, `right`. `start` is left, or right for right-to-left text | `start` | yes |
| `direction` | `ltr`, `rtl` (see [Right to left](#right-to-left)) | `ltr` | yes |
| `unicode-bidi` | `normal`, `embed`, `isolate`, `bidi-override`, `plaintext` (for the text of a text node) | `normal` | no |
| `white-space` | `normal` (wrap to the width), `nowrap` (one line), `pre` (break only at line breaks in the text; in a `textarea` it also keeps each line on one line) | `normal` | yes |
| `font-smooth` | `auto`, `subpixel`, `grayscale`, `none` (see [Crisp text](#crisp-text)) | `auto` | yes |
| `text-rendering` | `auto`, `optimizeLegibility`, `geometricPrecision`, `optimizeSpeed` (spelled exactly like this) | `auto` | yes |

### Identity, input and motion

| property | values | default |
|---|---|---|
| `id`, `class` | text | empty |
| `dir` | `auto` (no effect), `ltr`, `rtl`: sets `direction` for the node and all below it, like the HTML attribute | `auto` |
| `cursor` | `default`, `pointer`, `text`, `move`, `ew-resize`, `ns-resize`, `grab`, `grabbing`, `not-allowed`, `crosshair` (inherited) | `default` |
| `pointer-events` | `auto`, `none` (the node and its children ignore the pointer) | `auto` |
| `disabled`, `checked` | true or false | false |
| `focusable` | true or false | false |
| `transition` | see below | none |
| `animation` | see below | none |

### Scrolling

| property | values | default |
|---|---|---|
| `scroll-behavior` | `auto`, `smooth` (programmatic scrolls glide) | `auto` |
| `overscroll-behavior` | `auto`, `contain`, `none` (chaining to the parent and the rubber band) | `auto` |
| `scroll-snap-type` | `none`, or `x`, `y`, `both`, then `mandatory` or `proximity` | `none` |
| `scroll-snap-align` | `none`, `start`, `center`, `end` (one or two values) | `none` |
| `scroll-padding` | edges: 1 to 4 numbers | `0` |

They are explained in [Scrolling](scrolling.md).

The handler properties (`on-click` ...) and the accessibility properties (`role`, `label` ...) are in [markup](markup.md#events-and-actions).

## Value forms

| form | where | examples |
|---|---|---|
| number | lengths, floats | `8`, `8px`, `0.5` |
| length | sizes and insets | `auto`, `120`, `120px`, `50%`, `-4px`, `calc(100% - 24px)` |
| edges | `margin`, `padding` | `8`, `4 8`, `4 8 2`, `4 8 2 1` |
| color | colors | `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb(255, 128, 0)`, `rgba(0, 0, 0, 0.4)`, `rgb(0 128 255 / 50%)`, `transparent`, `black`, `white`, `red`, `green`, `blue`, `gray`, `grey`, `orange`, `yellow` |
| keyword | enums | `column`, `space-between` |
| `var()` | any value | `var(--accent)`, `var(--accent, #4a8cff)` |

Units are pixels (logical pixels, the same on every screen) and percent. A bare number is pixels.
Percent is of the containing block. `em`, `rem`, `vw`, `vh` and `ch` are not supported.

Sizes are **border-box** everywhere: `width`, `min-*`, `max-*` and `flex-basis` include padding and border, as if every sheet began with `* { box-sizing: border-box }`.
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

### calc()

`calc()` takes pixels, percents and plain numbers with `+ - * /` and parentheses. `*` and `/` need a plain number on one side.
The result is kept as percent plus pixels, so it costs nothing extra in layout, and `px`, `%` and `calc()` animate into each other.

```css
.calc {
  width: calc(100% - 24px);
  height: calc((50% + 10px) * 2);
  margin: 0 8;
  flex-basis: calc(100% / 3);
}
```

### Custom properties and var()

`--name: value` defines a variable. It is inherited by the node's descendants. Define theme variables on `:root`.
`var(--name)` or `var(--name, fallback)` is replaced before the value is read. A variable that is missing and has no fallback drops the declaration. Cycles are invalid.
Variables are the way to make themes: see [themes and languages](themes-and-languages.md).

```css
:root { --bg: #1d1f23; --fg: #d8dbe0; --accent: #4a8cff; --gap: 8 }
.app { background-color: var(--bg); color: var(--fg); gap: var(--gap) }
.link { color: var(--link, var(--accent)) }
```

`var()` works in stylesheets and `<style>`. It does not work in `style="..."`, attributes or `ui.set` (those are not cascaded). A value like `var(--x)` there is an error.

```html bad
<box style="background-color: var(--panel)"/>
```

```text
1:6: attribute 'style': expected a color value, got string
```

(The message names `style` because the whole attribute failed. Look at the declarations inside it.)

### @media

Conditions on the window size, with `min-width`, `max-width`, `min-height` and `max-height` in pixels, joined with `and`. `screen` and `all` are allowed in front.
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

Not supported: comma lists, `not`, `or`, `orientation`, `prefers-color-scheme`, nested `@media`, `@supports`, `@import`, `@font-face`, `@container`.

### Grid

`display: grid` with `fr`, `px`, `%`, `auto`, `minmax()` and `repeat()`. Items are placed with `grid-column` and `grid-row` (`1 / 3`, `span 2`, `2`, `-1`) or auto-placed (dense too).
Not supported: named lines and areas, `auto-fill`, `auto-fit`, subgrid.

```css
.grid { display: grid; grid-template-columns: 120px 1fr minmax(80px, 200px); grid-auto-rows: auto; gap: 8 }
.wide { grid-column: 1 / 4 }
.tall { grid-row: span 2 }
.repeat { display: grid; grid-template-columns: repeat(3, 1fr) }
```

### Box shadow

A shadow is `x y [blur [spread]] [color]`. The default color is black with 30% alpha. Write several shadows with commas between them: the first one is on top. `none` removes all of them.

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
- `radial-gradient([circle | ellipse] [at x y,] color [place], ...)`. It runs from the center to the farthest corner.
- `repeating-linear-gradient(...)` and `repeating-radial-gradient(...)`. The stops start again after the last one. Use it for stripes and rings.
- `url(name)`. The same names as the `src` of an `image`: a name the app registered, or an asset file.

A place is `px` or `%` of the gradient line. Stops without a place are spread evenly. A gradient can have up to 20 stops.

```css
.sky { background-image: linear-gradient(to bottom, #1e3a8a, #60a5fa 60%, #fde68a) }
.spot { background-image: radial-gradient(circle at 30% 30%, #ffffff40, #ffffff00 60%) }
.stripes { background-image: repeating-linear-gradient(45deg, #00000000, #00000000 8px, #ffffff18 8px, #ffffff18 16px) }
.hero { background-image: linear-gradient(#00000000, #000000c0), url(hero.png); background-size: auto, cover; background-position: center }
```

A gradient without a `background-size` fills the border box. A picture has its own size and starts at the top left corner of the padding box. Change that with these properties. Each is a comma list with one value per layer. A list that is shorter than the list of images starts again from its first value.

- `background-size`: `auto`, `cover` (fills the box, some of the picture may be cut), `contain` (the whole picture fits), or a width and a height in `px`, `%` of the box or `auto`.
- `background-position`: one or two of `left`, `center`, `right`, `top`, `bottom`, a length or a percentage. `50%` puts the middle of the picture on the middle of the box.
- `background-repeat`: `repeat` (the default), `no-repeat`, `repeat-x`, `repeat-y`.

The `background` shorthand sets all of them and the color. Each layer has an image, a place, `/` and a size, and a repeat, in any order. The color goes in the last layer.

```css
.panel { background: #20242c }
.tile { background: url(dots.png) 0 0 / 16px 16px repeat, #101318 }
.banner { background: url(logo.png) right 12px / auto 24px no-repeat, linear-gradient(#2b3340, #1c222c) }
```

The background follows the corners of the box. Things to know:

- `background-gradient-to` still works. It is the same as a `linear-gradient` from `background-color` to that color.
- A gradient with a `background-size` is drawn as tiles. More than 1024 tiles in one box are not drawn: make the tiles larger, or use a repeating gradient.
- A background changes in a transition or in keyframes. Two gradients of the same kind with the same number of stops blend stop by stop. All other backgrounds cross-fade.
- Not supported: `background-attachment`, `background-origin`, `background-clip`, `conic-gradient`, the sizes `closest-side` and `farthest-side` of a radial gradient, and the keywords `space` and `round` of `background-repeat`.

### Borders and outlines

`border-width`, `border-color` and `border-style` set all four sides. Each side also has its own three properties, such as `border-top-width`, `border-top-style` and `border-top-color`. A side that sets nothing has the value for all sides.

`border-style` is `solid` (the default), `dashed`, `dotted` or `none`. A side with `none` is not drawn and takes no room.

The shorthands take a width, a style and a color in any order: `border` for all sides, and `border-top`, `border-right`, `border-bottom` and `border-left` for one side. As in CSS, a part that is left out gets its start value: the width 3 and the style `none`. So write the style. Without a color, `border-color` stays as it is.

```css
.field { border: 1px solid #3a3d44 }
.field:focus { border-color: #4a8cff }
.tab { border-bottom: 2px solid #4a8cff }
.drop { border: 2px dashed #ffffff60; border-radius: 8 }
.rule { border-top-width: 1px; border-color: #ffffff20 }
.frame { border-width: 1px 4px; border-color: #30343c #4a8cff }
```

Each corner can have its own radius. `border-radius` takes one to four values, from the top left corner clockwise. After a `/` come the radii down the sides: then a corner is a quarter of an ellipse. The corner properties take one length, or two (across, down).

```css
.tab { border-radius: 8px 8px 0 0 }
.leaf { border-radius: 24px 0 }
.pill { border-radius: 999 }
.egg { border-radius: 60px / 40px }
.note { border-top-left-radius: 16px; border-bottom-right-radius: 16px 8px }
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
- Not supported: `border-image`, the styles `double`, `groove`, `ridge`, `inset` and `outset`, percentages in `border-radius`, and `outline` with a different width per side.

### Crisp text

Text is fitted to the pixel rows (light hinting): the baseline, the height of small and capital letters and thin horizontal strokes land on whole pixels. Only heights move, so widths and the layout stay exactly the same. Light text on a dark background is strengthened a little, and the strokes of small text are made a little wider. Two inherited properties change this:

| `font-smooth` | text edges |
|---|---|
| `auto` | LCD (subpixel) smoothing when it works well, else gray |
| `subpixel` | LCD smoothing at any scale |
| `grayscale` | gray smoothing, no color fringes |
| `none` | pixels are on or off |

| `text-rendering` | glyph shapes |
|---|---|
| `auto`, `optimizeLegibility` | hinted: crisp |
| `geometricPrecision` | the exact outlines, no hinting. For text that is animated or zoomed, so it does not jump from row to row |
| `optimizeSpeed` | hinted, and never LCD smoothing |

LCD smoothing uses the red, green and blue stripes of the screen's pixels as extra resolution. It needs to know their order: the window layer reports it and the app passes it on with `ui.set_subpixel_order` (C: `rfSetSubpixelOrder`; apps that draw with `rf_app::Renderer` get this for free; `RF_SUBPIXEL=rgb` forces an order). Without an order all text is gray. `auto` uses LCD smoothing at a scale below 2. LCD text always falls back to gray where it would be wrong: text that is not opaque (an `opacity` or a color with alpha), a window that is not opaque, text inside a `transform` that turns, scales or animates, and GPUs without dual-source blending. Text inside such a transform is also drawn without hinting. A transform that only moves keeps LCD text. Each window has its own order: it can be on another screen.

`ui.set_text_contrast(0.0..=1.0)` (C: `rfSetTextContrast`) sets how much light text is strengthened and small strokes are widened. The default is `0.5`; `0` draws the plain outlines.

```css
:root { font-smooth: subpixel }
.photo-caption { font-smooth: grayscale }
.anim { text-rendering: geometricPrecision }
.pixel-font { font-smooth: none }
```

Set them on `:root` for the whole app. A theme can override them like any other rule.

### Fonts, emoji and other scripts

Two fonts are built in: `sans` (Noto Sans, regular and bold) and `mono` (Noto Sans Mono). With only these a UI looks the same on every machine. A bold or italic face that is missing is made from the regular one (bolder strokes, a slant), so `font-weight: bold` and `font-style: italic` always do something.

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

    let picture = ui.render(480, 170, 1.0); // or `ui.render_to_png(path, 480, 170, 1.0)`
    assert_eq!(picture.width(), 480);
    // What was found. The list is read on first use and kept in a cache file.
    if let Some(index) = ui.fonts().system_index() {
        println!("{} installed font faces", index.faces().len());
    }
    assert!(ui.take_warnings().is_empty());
}
```

Not supported yet: right-to-left layout and Arabic joining (the letters show, unjoined, left to right), the positioning of marks that a font does with `GPOS` (a decomposed "e" + accent can sit beside its letter), font weights other than normal and bold, `@font-face`, variable font axes. On Windows and macOS only the font folders are scanned.

### Right to left

Arabic and Hebrew are written from right to left. Text with such letters is put in the right order by itself (the Unicode bidirectional algorithm, UAX #9): an Arabic word inside an English sentence, or a number inside Hebrew, needs no CSS. Arabic letters join, and marks sit on their letters. Text without such letters is not touched and costs nothing.

`direction: rtl` (inherited) makes a node right to left. Use it for a UI in a right-to-left language, most simply as `dir="rtl"` on the root:

- **Text**: a paragraph starts at the right. `text-align: start` is the right side and `end` the left; `left` and `right` are always those sides. A bracket shows its mirror image, so `(` still opens.
- **Layout**: a flex `row` runs from right to left (`row-reverse` from left to right), and so do grid columns. In a `column`, `align-items: flex-start` is the right edge. A `block` child that is narrower than its parent sits at the right. An `absolute` box without `left` and `right` starts at the right edge.
- **Not mirrored**: `left` and `right`, the four numbers of `margin` and `padding`, and `transform`. Use `margin-inline-start`, `margin-inline-end`, `padding-inline-start` and `padding-inline-end` for a side that should follow the direction.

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

A function that does not exist gives a warning that lists the ones that do, and the node has no transform.

`transform-origin` animates like `transform` (in `transition` and in `@keyframes`).

Code that must know where a transformed node is on screen asks the UI: `ui.screen_rect(node)` is its box in the window, `ui.node_to_screen(node)` the transform from layout coordinates to the window, `ui.screen_to_node(node)` the way back for a pointer position. `ui.layout(node).rect` stays the layout box (not scrolled, not transformed).

A transform your code changes in every frame (a node that follows the pointer) is seen as animating from the second change on: its text is drawn from the same sprites until it rests, then sharp again.

```css
.arrow { transition: transform 200ms ease-in-out }
.closed > .arrow { transform: rotate(-90deg) }
.btn:active { transform: scale(0.95) }
.diamond { width: 10; height: 10; transform: rotate(45deg) }
.badge { transform: translate(50%, -50%) scale(1.2); transform-origin: top right }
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
- `preserve-3d`: the children stay in the node's 3D space. A face moved by `translateZ(50px)` inside a cube that turns is in front of the cube's plane and turns with it. The children are painted from back to front.

These make a `preserve-3d` node flat, as in a browser: `overflow` other than `visible`, `opacity` below 1, `filter`, `mix-blend-mode`, `mask-image`, `clip-path` and `will-change`.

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

Hit testing follows the picture. A click goes to the node that is drawn at that point, a hidden back face lets it through, and the front child of a `preserve-3d` node wins. For a node in a perspective, `ui.node_to_screen(node)` is only close, because a 2D transform cannot hold a perspective. It is exact at the middle of the node's box. Exact values come from `ui.node_to_screen_3d(node)`, a 3 x 3 matrix, and from `ui.screen_point_to_node(node, x, y)` for a pointer position. `ui.screen_rect(node)` is the box around the four corners.

Limits:

- Text inside a 3D transform is drawn gray, not with LCD smoothing, and it is not hinted.
- `preserve-3d` children are sorted by the depth of the middle of each box. Two planes that cross are not cut along the line where they meet. One of them is in front as a whole.
- Only the direct children of a `preserve-3d` node are sorted, each with its whole subtree.
- A node placed by a native widget (`place_clipped`) is flat.
- `perspective` and `transform-style` do not work as the default of a custom node type. Set them in CSS or on the node.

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

**`mix-blend-mode`** mixes the node's picture with what is behind it. The values are `normal`, `multiply`, `screen`, `overlay`, `darken`, `lighten`, `color-dodge`, `color-burn`, `hard-light`, `soft-light`, `difference` and `exclusion`.

```css
.tint { mix-blend-mode: multiply; background-color: #ffcc00 }
.glow-line { mix-blend-mode: screen }
```

**`mask-image`** hides parts of a node. The picture is stretched over the node's border box. Where the picture is transparent the node is hidden, where it is opaque the node shows. Only the alpha of the colours counts.

- `linear-gradient([angle | to side,] color [place], color [place], ...)`. Without a direction the line runs from top to bottom. `to right`, `to bottom left` and angles such as `45deg` work as in CSS.
- `radial-gradient([circle | ellipse] [at x y,] color [place], ...)`. The gradient runs from the centre to the farthest corner.
- `url(name)`. An image of the app, by the name an `image` node uses as `src`.

```css
.fade-out { mask-image: linear-gradient(to bottom, #000000 70%, transparent) }
.fade-sides { mask-image: linear-gradient(to right, transparent, #000000 15%, #000000 85%, transparent) }
.spot { mask-image: radial-gradient(circle at 50% 50%, #000000 40%, transparent 70%) }
```

**`clip-path`** cuts a node to a shape. Nothing outside the shape is drawn, and the pointer does not hit the node there. Lengths are `px` or `%` of the border box.

- `inset(top right bottom left round radius)`. One to four lengths, like `margin`. `round` is optional.
- `circle(radius at x y)`. Without a radius the circle touches the nearest side. Without a place it is in the middle.
- `ellipse(rx ry at x y)`.
- `polygon(x y, x y, ...)`. Three points or more.

```css
.avatar { clip-path: circle(50%) }
.reveal { clip-path: inset(0 100% 0 0); transition: clip-path 300ms ease-out }
.reveal.open { clip-path: inset(0 0 0 0) }
.egg { clip-path: ellipse(50% 40% at 50% 50%) }
.arrow-right { clip-path: polygon(0 0, 100% 50%, 0 100%) }
```

`inset()` and `circle()` cost nothing extra. An ellipse, a polygon, a mask, a filter and a blend mode draw the node into a picture of its own first (a layer).

**`will-change`** keeps a node's picture as a layer without an effect. Write `will-change: transform`, `opacity` or `filter`. While nothing inside the node changes, a fade or a move of the node does not draw its content again. Use it for a large panel that slides or fades. Do not put it on everything: each layer uses a texture.

```css
.drawer { will-change: transform; transition: transform 250ms ease-out }
.drawer.closed { transform: translateX(-100%) }
```

A node with an effect or a group opacity keeps its picture in the same way. An animation of `opacity`, `transform` or `filter` on such a node draws its content once.

Things to know:

- Text inside a layer is drawn gray, not with LCD smoothing.
- `filter`, `backdrop-filter` and `clip-path` animate. Filter lists blend function by function. A function that is missing in one list counts as one that changes nothing, so `filter: none` blends to `blur(8px)`. Lists with different functions at the same place switch at the end. Shapes of the same kind blend, polygons need the same number of points.
- A node type with a property of its own that is called `filter` (the search text of `tree-view`, `property-grid` and `combo-box`) keeps that meaning. Put the CSS filter on a `box` around it.
- Not supported: `mask-size`, `mask-position`, `mask-repeat`, several masks, `clip-path: path()` and `url()`, the blend modes `hue`, `saturation`, `color` and `luminosity`.

### Transitions

`transition: property duration [easing] [delay]`, several separated by commas. The property can be `all`. Times are `ms` or `s`. Easings are `linear`, `ease` (default), `ease-in`, `ease-out`, `ease-in-out`, `cubic-bezier(a, b, c, d)` and `steps(n)`.

Animatable properties: `background-color`, `background-gradient-to`, `border-color`, `border-width`, `border-radius`, `color`, `opacity`, `font-size`, `flex-grow`, `flex-shrink`, `width`, `height`, `min-width`, `min-height`, `max-width`, `max-height`, `flex-basis`, `left`, `top`, `right`, `bottom`, `gap`, `padding`, `margin`, `transform`, `transform-origin`, `perspective`, `perspective-origin`, `filter`, `backdrop-filter`, `clip-path`, `mask-image`, `mix-blend-mode`, `background-image`, `box-shadow`, `text-shadow`, `font-weight`, the four corner radii (`border-top-left-radius` and so on), the width and the color of each border side (`border-top-width`, `border-top-color` and so on), `outline-width`, `outline-color` and `outline-offset`.

How the new values blend:

- **Shadows** (`box-shadow`, `text-shadow`) blend shadow by shadow. A list that is shorter counts as filled up with shadows that show nothing, so `none` grows into a shadow.
- **Backgrounds** (`background-image`): two gradients of the same kind with the same number of stops blend stop by stop, with the angle and the center. All other pairs cross-fade.
- **`mask-image`** blends like a background when both are gradients with the same stops.
- **`font-weight`** goes through the numbers between. The text shows the nearest face on the way.
- **`transform`** blends function by function as long as both lists have the same kind of function at the same place. From the first pair that differs, the rest of both lists is blended as one matrix. So `translate(10px) rotate(20deg)` to `translate(50px) scale(2)` moves in a straight line.
- Some pairs have nothing in between: two blend modes, a picture and a gradient, an outer shadow and an `inset` one. A transition of `all` switches them at once. A transition that names the property, and keyframes, switch them half way.

A box can change its whole look in one transition. This button becomes a pill with a shadow:

```css
.morph { width: 48; height: 48; border-radius: 8; background-image: linear-gradient(#3b82f6, #2563eb); box-shadow: 0 1px 2px #00000060;
         transition: width 300ms ease-in-out, border-radius 300ms ease-in-out, background-image 300ms linear, box-shadow 300ms ease-out }
.morph.open { width: 220; border-radius: 24; background-image: linear-gradient(#a855f7, #7c3aed); box-shadow: 0 12px 32px #7c3aed80, inset 0 1px 0 #ffffff40 }
```
`px`, `%` and `calc()` lengths animate into each other. `width` and `height` also animate to and from `auto`. A size that goes to `auto` is measured once, when the transition starts, with the end values of every transition that runs then: a body that slides open while its `padding` grows ends at its full height, without a jump.

```css
.btn { background-color: #383b42; transition: background-color 150ms ease-out }
.btn:hover { background-color: #454953 }
.panel { transition: width 200ms ease-in-out, opacity 0.2s linear 50ms }
.fade { transition: all 1s }
.section { height: auto; transition: height 220ms ease-in-out }
.section.closed { height: 0 }
```

A transition starts at the first `update` that sees the change. The core runs it. While it runs, `ui.is_animating()` is true and the app loop should draw again soon.

### Keyframes and animation

`@keyframes name { from { ... } 50% { ... } to { ... } }` and `animation: name duration [easing] [delay] [count|infinite] [alternate] [forwards]`.
Only animatable properties change. The core runs the animation. No script runs per frame.

```css
@keyframes pulse { from { opacity: 1 } 50% { opacity: 0.4 } to { opacity: 1 } }
@keyframes slide { from { left: 0% } to { left: 70% } }
.pulse { animation: pulse 1s ease-in-out infinite }
.slide { position: absolute; width: 30%; animation: slide 1.2s ease-in-out infinite alternate }
.once { animation: pulse 300ms 2 forwards }
```

## What is not supported

| you may write | what happens | use instead |
|---|---|---|
| `border-radius: 50%` | error | a number in px: `999` makes a pill |
| `border-style: double`, `border-image` | error / unknown | `solid`, `dashed`, `dotted` |
| `conic-gradient(...)` | error | `linear-gradient`, `radial-gradient` |
| `flex: 1` | **silently ignored** | `flex-grow: 1` (and `flex-basis: 0` if needed) |
| `flex-flow`, `inset`, `overflow-x`, `overflow-y` | unknown property | the longhand properties |
| `margin: 0 auto`, `margin-left` | error / unknown | `align-self`, `justify-content`, a spacer `box` with `flex-grow: 1` |
| `padding-left` and other per-side forms | unknown property | `padding: t r b l`, or `padding-inline-start` and `padding-inline-end` |
| `em`, `rem`, `vw`, `vh`, `calc()` with other units | error | `px`, `%` |
| `font-weight: 550`, `bolder`, `lighter` | error | `100` to `900` in steps of 100 |
| `font-family: Arial` | **silently** the built-in `sans` unless system fonts are on and Arial is installed | `ui.enable_system_fonts()`, and end the list with `sans` or `mono` |
| `text-decoration`, `letter-spacing`, `text-overflow` | unknown property | not supported |
| `color: navy`, `hsl()`, `currentColor` | error | hex or `rgb()` |
| `opacity: 50%` | error | `0.5` |
| `position: fixed`, `sticky` | error | `absolute` in the root |
| `z-index` | unknown property | paint order is tree order: a later node paints on top |
| `visibility` | unknown property | `display: none` or `opacity: 0` |
| `overflow: auto` | error | `scroll` |
| `align-items: baseline`, `order`, `wrap-reverse` | error / unknown | not supported |
| `aspect-ratio`, `user-select` | unknown property | not supported yet (see [coming soon](README.md#coming-soon)) |

```css bad
.card { border-image: none; width: 2em; color: navy; margin: 0 auto; flex: 1; font-weight: 550; opacity: 50% }
```

```text
CSS: unknown property 'border-image'
CSS: width: 2em: expected a length value, got string
CSS: color: navy: expected a color value, got string
CSS: margin: 0 auto: expected a edges value, got string
CSS: unknown property 'flex'
CSS: font-weight: 550: expected a enum value, got string
CSS: opacity: 50%: expected a float value, got string
```

(`flex: 1` in a real stylesheet gives no warning at all. The check above is stricter on purpose.)

Two traps with numbers: `line-height: 20px` is read as `20` times the font size. `gap` takes one number, not two.
