# Web platform parity

This page says what of the web platform renderfi has. It is for people and agents who port a web app (see the skill `port-web-app` in `.claude/skills/port-web-app/SKILL.md`).

renderfi follows **modern** HTML and CSS. Legacy features are left out on purpose: they are `not planned: legacy`, and the row says what to write instead.

## How to read it

Each row has five cells: the web feature, the renderfi equivalent with a link to the guide, the status, a test or an example that proves it, and the demos of the showcase app that show it (`apps/showcase`, see [the showcase](guide/showcase.md)). A demo is named by its id, the path of its files under `apps/showcase/assets/demos`: `pictures/svg` is `pictures/svg.rfml` and `pictures/svg.css`. Run one with `SHOWCASE_DEMO=pictures/svg cargo run --release -p showcase`.

| status | meaning |
|---|---|
| `done` | it works as on the web, or the equivalent does the same job |
| `partial` | a part works. The row says what is missing or what is not known |
| `missing` | renderfi does not have it. The row names a workaround when there is one |
| `not planned: legacy` | left out on purpose. The row says what to use |

The page is checked by the test `the_parity_matrix_is_true` in `crates/renderfi/tests/guide.rs`, so it cannot go stale:

- A `done` or `partial` row links to the guide and names a file that exists.
- In part 1 and part 4 the CSS in the first cell is tried. A code span with `{` is loaded as a stylesheet, and one with a colon and a space is set as a declaration. In a `done` row it must load with no problem. In a `missing` or `not planned: legacy` row it must give a problem. So a property that starts to work fails the test until its row says so.
- Every demo in the demo cell is in the list of the showcase (`apps/showcase/src/demos.rs`), and its two files exist.
- Every CSS property of `type node` in `spec/renderfi.rfspec` is named in part 1 (a web property) or in part 4 (a property that only renderfi has), or it is a markup attribute (a list in the test).
- The summary below is made from the tables.

The files in the proof cell are tests that use the feature. A longhand property may be tested there through its shorthand (`border-right-width` through `border`), and a few longhands are named by no test: for those the proof is the check above.

The check proves that the engine takes a feature. It does not prove that every case of the feature looks as in a browser. When a port finds a difference, record it in the port's `PORTING_GAPS.md` and change the row here.

## Summary

<!-- the summary is made from the tables; RF_GUIDE_SYNC=1 cargo test -p renderfi --test guide writes it new -->

| part | done | partial | missing | not planned: legacy |
|---|---|---|---|---|
| 1. CSS | 53 | 16 | 28 | 3 |
| 2. DOM and platform APIs | 24 | 20 | 6 | 1 |
| 3. Library patterns | 24 | 5 | 2 | 0 |
| 4. Renderfi-only features | 14 | 0 | 0 | 0 |

<!-- end of the summary -->

The largest missing parts for a port of a React app:

- **No events from layout and scrolling**: no ResizeObserver, IntersectionObserver or scroll event. The app reads `ui.layout(node)` and `ui.scroll_offset(node)` after an update.
- **No animation events and no animation handles**: no `animationend` or `transitionend`, no `element.animate()`, no `@starting-style`, no scroll-driven animations, no view transitions.
- **No touch events**: a touch screen comes in as one pointer and as finger scrolls, so there is no multi-touch of your own; pinches and turns come as one gesture event (from the platform on macOS only for now). Gestures, `touch-action`, pointer capture and drag and drop inside the app are there.
- **No query cache:** rf-store keeps local data with live queries, but there is no fetch cache like React Query.
- **No video and no rich text editor** (`contenteditable`).
- **CSS**: no anchor positioning, no `writing-mode`, no `border-image`, no `::first-line` and `::first-letter`, no counters, no `oklch()` and `lab()` colors, no `dvh` units, no single transform properties (`translate`, `rotate`, `scale`).

## 1. CSS

### Layout

| web feature | renderfi | status | proof | demo |
|---|---|---|---|---|
| `display: block`, `display: flex`, `display: grid`, `display: inline`, `display: inline-block`, `display: inline-flex`, `display: inline-grid`, `display: none` | the same; the default of `box` is `flex`, the HTML preset gives `div` the web's `block`: [Layout](guide/css.md#layout) | done | `crates/rf-layout/src/tests/block.rs`, `crates/renderfi/tests/css_parity.rs` | |
| `display: contents` | works; the box around the children is kept for hover and background: [porting](guide/porting-from-the-web.md#what-is-different-from-a-browser) | partial | `crates/rf-layout/src/tests/web.rs` | |
| `display: flow-root`, `display: list-item` | `display: block` with `overflow: hidden`; the `li` of the HTML preset | missing | | |
| `position: relative`, `position: absolute`, `position: fixed`, `position: sticky`, `position: static`, `left`, `top`, `right`, `bottom`, `inset: 0`, `inset-inline-start`, `inset-inline-end` | the same. `fixed` under a `filter` is placed against the window: [Position and stacking](guide/css.md#position-and-stacking) | done | `crates/renderfi/src/placing_tests.rs`, `crates/rf-layout/src/tests/web.rs`, `crates/renderfi/tests/css_parity.rs` | `scrolling/sticky` |
| `z-index: 1` | works on every node. A positioned node with `auto` is not lifted above later nodes: write `z-index: 0`: [Position and stacking](guide/css.md#position-and-stacking) | partial | `crates/renderfi/src/placing_tests.rs`, `crates/renderfi/src/web_tests.rs` | |
| `width`, `height`, `min-width`, `max-width`, `min-height`, `max-height`, `aspect-ratio: 16 / 9`, `width: min-content`, `width: max-content`, `width: fit-content` | the same: [Sizes](guide/css.md#sizes) | done | `crates/rf-layout/src/tests/web.rs`, `crates/renderfi/tests/css_parity.rs`, `crates/renderfi/src/web_tests.rs` | `modern/aspect`, `modern/clamp` |
| `box-sizing: content-box` | works. The default is `border-box` for every node, not `content-box`: [porting](guide/porting-from-the-web.md#what-is-different-from-a-browser) | partial | `crates/rf-layout/src/tests/web.rs`, `crates/renderfi/src/web_tests.rs` | |
| `margin`, `margin-top`, `margin-right`, `margin-bottom`, `margin-left`, `padding`, `padding-top`, `padding-right`, `padding-bottom`, `padding-left`, `margin: 0 auto` | the same: [Layout](guide/css.md#layout) | done | `crates/rf-layout/src/tests/block.rs`, `crates/renderfi/src/incremental_tests.rs`, `crates/rf-layout/src/tests.rs` | |
| `margin-inline-start`, `margin-inline-end`, `padding-inline-start`, `padding-inline-end`, `margin-inline: auto`, `padding-block: 4px`, `inset-inline: 0` | the logical properties follow `direction`: [Right to left](guide/css.md#right-to-left) | done | `crates/rf-layout/src/tests/rtl.rs`, `crates/renderfi/tests/css_parity.rs`, `crates/renderfi/src/rtl_tests.rs`, `crates/renderfi/src/web_tests.rs` | |
| `flex-direction`, `flex-wrap`, `justify-content`, `align-items`, `align-self`, `align-content`, `flex-grow`, `flex-shrink`, `flex-basis`, `flex: 1`, `flex-flow: row wrap`, `order`, `gap`, `row-gap`, `column-gap`, `place-items: center`, `place-content: center`, `place-self: center` | Flexbox: [Flex extras](guide/css.md#flex-extras) | done | `crates/rf-layout/src/tests/web.rs`, `crates/renderfi/tests/css_parity.rs`, `crates/renderfi/src/incremental_tests.rs`, `crates/renderfi/src/web_tests.rs` | `transitions/flex`, `layout/order` |
| `grid-template-columns: repeat(auto-fill, minmax(120px, 1fr))`, `grid-template-rows`, `grid-template-areas`, `grid-auto-columns`, `grid-auto-rows`, `grid-auto-flow: row dense`, `grid-column: 1 / span 2`, `grid-row`, `grid-row-start`, `grid-row-end`, `grid-column-start`, `grid-column-end`, `grid-area: 1 / 1 / 2 / 3`, `justify-items`, `justify-self` | CSS Grid. `grid-auto-flow` also reads `dense`, `column dense` and renderfi's `row-dense`, `column-dense`: [Grid](guide/css.md#grid) | done | `crates/rf-layout/src/tests/grid.rs`, `crates/renderfi/tests/css_parity.rs`, `crates/renderfi/src/web_tests.rs` | |
| `grid-template-columns: subgrid`, `grid-template-rows: masonry` | give the tracks again | missing | | |
| `column-count`, `column-width`, `columns: 2`, `column-fill`, `column-span`, `column-rule-width`, `column-rule-style`, `column-rule-color`, `break-inside: avoid` | multi-column. It breaks between children and between the lines of a text node; a box with children stays whole: [Columns](guide/css.md#columns) | partial | `crates/rf-layout/src/tests/multicol.rs`, `crates/renderfi/src/columns_tests.rs` | `text/columns` |
| `break-before: column`, `break-after: column` | one node per paragraph | missing | | |
| `container-type: inline-size`, `container-name` | container queries: [@container](guide/css.md#container) | done | `crates/renderfi/tests/css_parity.rs`, `crates/renderfi/src/web_tests.rs` | `modern/container` |
| `overflow`, `overflow-x`, `overflow-y` | `visible`, `hidden`, `clip`, `scroll`, `auto`. A box has one mode: the stronger of the two axes: [Scrolling](guide/scrolling.md#the-css) | partial | `crates/rf-layout/src/tests/overflow.rs`, `crates/renderfi/src/scroll_tests.rs`, `crates/renderfi/src/web_tests.rs` | |
| `scroll-behavior: smooth`, `overscroll-behavior: contain`, `scroll-snap-type: x mandatory`, `scroll-snap-align: center`, `scroll-padding: 8px` | the same: [Scrolling](guide/scrolling.md#the-css) | done | `crates/renderfi/src/scroll_tests.rs` | `scrolling/snap`, `scrolling/scroll-to`, `scrolling/overscroll` |
| `scrollbar-gutter: stable`, `scrollbar-gutter: stable both-edges` | the same: the container keeps room for its bar as padding, so the bar never covers content. The built-in tree-view has it: [Scroll bars](guide/scrolling.md#scroll-bars) | done | `crates/renderfi/src/scroll_tests.rs` (`a_stable_gutter_keeps_room_for_the_bar_also_when_it_is_not_shown`), `crates/rf-widgets/tests/tree_view.rs` (`toggles_are_not_under_the_scroll_bar`) | |
| `scroll-margin: 8px`, `scrollbar-width: thin`, `scrollbar-color: red blue` | scroll bars are styled as parts: [Scroll bars](guide/scrolling.md#scroll-bars) | missing | | |
| `visibility: hidden` | the same, also `collapse`: [Paint](guide/css.md#paint) | done | `crates/renderfi/src/tests.rs`, `crates/renderfi/src/web_tests.rs` | |
| `contain: paint`, `contain: strict`, `contain: layout`, `contain: size`, `contain: content`, `content-visibility: auto`, `contain-intrinsic-size: auto 24px` | the same: [Containment](guide/css.md#containment). The layout also stops by itself at the first box that keeps its size | done | `crates/renderfi/src/skip_tests.rs`, `crates/rf-layout/src/tests/incremental.rs` | |
| `writing-mode: vertical-rl` | `direction` and the logical properties | missing | | |
| `anchor-name: --a`, `position-anchor: --a` | anchor positioning: the widgets place their popups in code | missing | | |
| `float: left`, `clear: both` | Flex or Grid; an inline box in a text node for a picture in text | not planned: legacy | | |
| `display: table`, `border-collapse: collapse`, `border-spacing: 2px`, `table-layout: fixed` | no table layout. The HTML preset puts `table` on a grid; the data-grid widget for big tables | not planned: legacy | | |

### Paint and effects

| web feature | renderfi | status | proof | demo |
|---|---|---|---|---|
| `background-color`, `background-image: linear-gradient(to right, red, blue)`, `background-image: radial-gradient(circle, red, blue)`, `background-image: conic-gradient(red, blue)`, `background-size`, `background-position`, `background-repeat`, `background-clip`, `background-origin`, `background: red` | the same, with several layers: [Backgrounds](guide/css.md#backgrounds) | done | `crates/renderfi/src/deco_tests.rs`, `crates/renderfi/tests/css_parity.rs` | `effects/gradients` |
| `background-attachment: fixed`, `background-blend-mode: multiply` | none | missing | | |
| `border: 1px solid red`, `border-width`, `border-style: dashed`, `border-color`, `border-top-width`, `border-right-width`, `border-bottom-width`, `border-left-width`, `border-top-style`, `border-right-style`, `border-bottom-style`, `border-left-style`, `border-top-color`, `border-right-color`, `border-bottom-color`, `border-left-color` | the same: [Borders and outlines](guide/css.md#borders-and-outlines) | done | `crates/renderfi/src/deco_tests.rs` | `effects/borders` |
| `border-radius`, `border-top-left-radius`, `border-top-right-radius`, `border-bottom-right-radius`, `border-bottom-left-radius`, `border-radius: 10px / 20px` | the same: [Borders and outlines](guide/css.md#borders-and-outlines) | done | `crates/renderfi/src/deco_tests.rs`, `crates/renderfi/tests/css_parity.rs` | |
| `outline: 2px solid red`, `outline-width`, `outline-style`, `outline-color`, `outline-offset` | the same. Not drawn around the pieces of an inline link: [Borders and outlines](guide/css.md#borders-and-outlines) | done | `crates/renderfi/src/deco_tests.rs` | `effects/borders`, `input/keyboard` |
| `border-image: none` | `border-style`, a background picture | missing | | |
| `box-shadow: 0 1px 2px black, inset 0 0 4px red` | the same, several shadows: [Box shadow](guide/css.md#box-shadow) | done | `crates/renderfi/src/deco_tests.rs` | `effects/shadows` |
| `opacity: 0.5`, `mix-blend-mode: multiply`, `filter: blur(4px)`, `backdrop-filter: blur(8px)`, `will-change: transform` | the same: [Effects](guide/css.md#effects) | done | `crates/renderfi/src/layer_tests.rs` | `effects/filters`, `effects/glass`, `effects/blend` |
| `mask-image`, `mask-size`, `mask-position`, `mask-repeat` | one mask layer. The shorthand `mask`, `mask-mode` and `mask-composite` are missing: [Effects](guide/css.md#effects) | partial | `crates/renderfi/src/layer_tests.rs`, `crates/renderfi/src/deco_tests.rs` | `effects/mask` |
| `clip-path: circle(50%)` | `polygon()`, `circle()`, `ellipse()`, `inset()`; not `path()`: [Effects](guide/css.md#effects) | partial | `crates/renderfi/src/layer_tests.rs` | `effects/clip-path` |
| `transform: rotate(10deg) scale(1.2)`, `transform: matrix(1, 0, 0, 1, 10, 10)`, `transform-origin` | the same: [Transform](guide/css.md#transform) | done | `crates/renderfi/src/tests.rs` | `transitions/transform`, `transitions/origin` |
| `perspective: 600px`, `perspective-origin`, `transform-style: preserve-3d`, `backface-visibility: hidden`, `transform: rotateY(40deg) translateZ(10px)` | the same: [3D transforms](guide/css.md#3d-transforms) | done | `crates/renderfi/src/space3d_tests.rs` | `effects/flip`, `effects/cube` |
| `translate: 10px`, `rotate: 10deg`, `scale: 1.2` | the single transform properties: write `transform` | missing | | |
| `cursor: pointer`, `pointer-events: none`, `user-select: none`, `caret-color: red` | the same: [Identity, input and motion](guide/css.md#identity-input-and-motion) | done | `crates/renderfi/src/tests.rs`, `crates/renderfi/src/web_tests.rs` | `input/selection` |
| `touch-action: none`, `touch-action: pan-y`, `touch-action: pan-x pan-y` | the pans a scroll container may take from a drag that starts on the node: mouse drags of `scroll-drag` containers and finger scrolls; it splits the axes with the gesture recognizers (`pinch-zoom` changes nothing): [Scrolling](guide/css.md#scrolling) | done | `crates/renderfi/src/gesture_tests.rs` (`touch_action_limits_the_pans_of_scroll_containers`), `crates/rf-widgets/tests/carousel.rs` (`a_vertical_drag_scrolls_the_list_around_the_carousel`) | `input/swipe`, `widgets/carousel` |
| `resize: both`, `appearance: none`, `accent-color: red`, `color-scheme: dark` | a `splitter` resizes; widgets are styled by their parts ([skinning](guide/skinning.md)) | missing | | |
| `object-fit: cover`, `object-position: center`, `image-rendering: pixelated` | the `fit` attribute of `image` ([drawing](guide/drawing.md#image)) | missing | | `pictures/fit` |
| `isolation: isolate` | `z-index: 0` | missing | | |

### Text and fonts

| web feature | renderfi | status | proof | demo |
|---|---|---|---|---|
| `color`, `font-size`, `font-weight`, `font-family`, `font-style`, `font: 16px sans`, `line-height`, `letter-spacing`, `word-spacing` | the same. A family that is not there is the built-in `sans`, with no warning: [Text](guide/css.md#text) | done | `crates/rf-text/tests/layout.rs`, `crates/renderfi/tests/css_parity.rs`, `crates/renderfi/src/incremental_tests.rs` | `transitions/font-size`, `effects/weights` |
| `text-align: justify`, `text-indent`, `text-transform: uppercase`, `white-space: pre-wrap`, `word-break: break-all`, `overflow-wrap: anywhere`, `text-overflow: ellipsis`, `line-clamp: 2`, `text-wrap: balance`, `vertical-align: middle` | the same: [Text extras](guide/css.md#text-extras) | done | `crates/rf-text/tests/web.rs`, `crates/renderfi/tests/css_parity.rs`, `crates/renderfi/src/web_tests.rs` | `text/ellipsis` |
| `text-decoration: underline wavy red`, `text-decoration-line`, `text-decoration-style`, `text-decoration-color`, `text-decoration-thickness`, `text-shadow: 0 1px 2px black` | the same: [Text extras](guide/css.md#text-extras) | done | `crates/renderfi/tests/golden.rs`, `crates/renderfi/src/web_tests.rs`, `crates/renderfi/src/incremental_tests.rs`, `crates/renderfi/src/deco_tests.rs` | `text/decoration` |
| `direction: rtl`, `unicode-bidi: isolate` | the same, with the bidi algorithm: [Right to left](guide/css.md#right-to-left) | done | `crates/rf-text/tests/bidi.rs`, `crates/renderfi/src/rtl_tests.rs` | `text/scripts`, `text/languages` |
| `font-variant-ligatures: none`, `font-variant-numeric: tabular-nums`, `font-variation-settings`, `text-rendering` | the same; variable TrueType fonts: [Fonts, emoji and other scripts](guide/css.md#fonts-emoji-and-other-scripts) | done | `crates/rf-text/tests/ligatures.rs`, `crates/rf-text/tests/variable.rs`, `crates/renderfi/src/web_tests.rs`, `crates/renderfi/src/tests.rs` | `text/fonts` |
| `font-feature-settings` | only `liga`, `clig`, `rlig` and `tnum` have an effect: [what is not supported](guide/css.md#what-is-not-supported) | partial | `crates/rf-text/tests/ligatures.rs`, `crates/renderfi/src/web_tests.rs` | `text/fonts` |
| `hyphens` | `auto` works like `manual`: only soft hyphens break: [what is not supported](guide/css.md#what-is-not-supported) | partial | `crates/rf-text/tests/web.rs`, `crates/rf-text/tests/layout.rs` | |
| `text-underline-offset: 2px`, `tab-size: 4`, `font-kerning: none`, `font-stretch: condensed`, `font-variant-caps: small-caps`, `text-emphasis: dot` | none | missing | | |
| inline elements with a border, padding or margin | the color, font, decoration and background of an inline element are drawn; its border, padding and margin are not. Use `display: inline-block`: [porting](guide/porting-from-the-web.md#what-is-different-from-a-browser) | partial | `crates/renderfi/src/html_tests.rs` | |
| complex scripts | Latin, Greek, Cyrillic, Arabic and Hebrew with bidi, emoji. Indic shaping is not done: [Fonts, emoji and other scripts](guide/css.md#fonts-emoji-and-other-scripts); a text provider of a plugin can shape a family its own way: [Text: shaping and glyph outlines](guide/plugins.md#text-shaping-and-glyph-outlines) | partial | `crates/rf-text/tests/rtl.rs`, `crates/rf-text/tests/emoji.rs` | `text/scripts` |

### Selectors

| web feature | renderfi | status | proof | demo |
|---|---|---|---|---|
| `.a .b > .c + .d ~ .e, #f, * { color: red }` | type, class, id, universal, the four combinators, lists: [Selectors](guide/css.md#selectors) | done | `crates/rf-markup/tests/selectors.rs` | |
| `[data-x] { color: red }`, `[href^="http"] { color: red }`, `[class*="btn" i] { color: red }` | attribute selectors with every operator. They match values set on the node, not type defaults: [Selectors](guide/css.md#selectors) | done | `crates/rf-markup/tests/selectors.rs` | |
| `.a:hover { color: red }`, `.a:active { color: red }`, `.a:focus { color: red }`, `.a:focus-visible { color: red }`, `.a:focus-within { color: red }` | the same: [Selectors](guide/css.md#selectors) | done | `crates/renderfi/src/tests.rs`, `crates/renderfi/tests/css_parity.rs`, `crates/rf-markup/tests/selectors.rs` | `interaction/buttons`, `input/keyboard` |
| `.a:disabled { color: red }`, `.a:enabled { color: red }`, `.a:checked { color: red }`, `.a:read-only { color: red }`, `.a:read-write { color: red }`, `.a:placeholder-shown { color: red }`, `.a:valid { color: red }`, `.a:invalid { color: red }`, `.a:user-invalid { color: red }` | the same; validity comes from rf-app-kit's forms: [Selectors](guide/css.md#selectors) | done | `crates/rf-markup/tests/selectors.rs`, `crates/rf-app-kit/tests/forms.rs`, `crates/rf-markup/tests/cascade.rs`, `crates/renderfi/src/web_tests.rs` | `input/forms`, `widgets/checkbox` |
| `.a:required { color: red }`, `.a:optional { color: red }`, `.a:indeterminate { color: red }`, `.a:in-range { color: red }`, `.a:default { color: red }` | attribute selectors: `[required]` | missing | | |
| `.a:first-child { color: red }`, `.a:last-child { color: red }`, `.a:only-child { color: red }`, `.a:nth-child(2n+1 of .b) { color: red }`, `.a:nth-last-child(2) { color: red }`, `.a:first-of-type { color: red }`, `.a:nth-of-type(2) { color: red }`, `.a:empty { color: red }`, `:root { color: red }` | the same: [Selectors](guide/css.md#selectors) | done | `crates/rf-markup/tests/selectors.rs`, `crates/rf-markup/tests/cascade.rs` | |
| `.a:not(.b, .c) { color: red }`, `:is(.a, .b) .c { color: red }`, `:where(.a) .c { color: red }`, `.a:has(> .b) { color: red }` | the same: [Selectors](guide/css.md#selectors) | done | `crates/rf-markup/tests/selectors.rs`, `crates/renderfi/tests/css_parity.rs` | |
| `.a { &:hover { color: red } .b { color: blue } }` | nesting: [Nesting](guide/css.md#nesting) | done | `crates/rf-markup/tests/nesting.rs`, `crates/renderfi/tests/css_parity.rs` | |
| `.a:lang(en) { color: red }`, `.a:dir(rtl) { color: red }`, `.a:link { color: red }`, `.a:any-link { color: red }`, `.a:target { color: red }` | the same; the app names the target with `ui.set_target`: [More pseudo-elements and pseudo-classes](guide/css.md#more-pseudo-elements-and-pseudo-classes) | done | `crates/rf-markup/tests/selectors.rs` | |
| the pseudo-class for visited links | it never matches: an app has no history of visits. Use a class | missing | | |
| `.a::before { content: "x" }`, `.a::after { content: attr(data-x) }` | they make real child nodes. `content` takes strings and `attr()`; counters, `url()` and quotes are missing: [::before and ::after](guide/css.md#before-and-after) | partial | `crates/renderfi/src/web_tests.rs` | `modern/pseudo` |
| `li::marker { color: red }`, `.a::placeholder { color: red }`, `.a::selection { color: red }` | the same: [More pseudo-elements and pseudo-classes](guide/css.md#more-pseudo-elements-and-pseudo-classes) | done | `crates/renderfi/src/html_tests.rs`, `crates/renderfi/src/web_tests.rs`, `crates/rf-markup/tests/css.rs` | `input/selection` |
| `.a::first-line { color: red }`, `.a::first-letter { color: red }`, `.a::backdrop { color: red }` | a real child node; the dialog's backdrop is a part | missing | | |
| `:host { color: red }`, `:host(.wide) .title { color: red }`, `my-card::part(title) { color: red }` | components with scoped style: [Scoped style](guide/components.md#scoped-style) | done | `crates/renderfi/src/component_tests.rs`, `crates/renderfi/tests/remote_ui.rs` | `components/card`, `skinning/parts` |
| `::slotted(.a) { color: red }` | a rule outside the component styles the light children | missing | | |
| `.a:popover-open { color: red }`, `.a:modal { color: red }`, `.a:fullscreen { color: red }` | the class `.open` of the widgets; `[modal]` | missing | | |

### At-rules

| web feature | renderfi | status | proof | demo |
|---|---|---|---|---|
| `@media (min-width: 600px) { .a { color: red } }`, `@media (width >= 600px) and (orientation: landscape) { .a { color: red } }` | size queries, also the range form: [@media](guide/css.md#media) | done | `crates/rf-markup/tests/media.rs`, `crates/renderfi/tests/css_parity.rs` | |
| `@media (prefers-color-scheme: dark) { .a { color: red } }`, `@media (prefers-reduced-motion: reduce) { .a { color: red } }`, `@media (prefers-contrast: more) { .a { color: red } }`, `@media (hover: hover) and (pointer: fine) { .a { color: red } }` | they follow the system; the app can set them: [@media](guide/css.md#media) | done | `crates/rf-markup/tests/media.rs` | `skinning/schemes`, `keyframes/spinner` |
| `@media (min-resolution: 2dppx) { .a { color: red } }` | pictures follow the scale by themselves (`image-set()`, SVG) | missing | | |
| `@container (min-width: 300px) { .a { color: red } }` | size queries on one container, with the units `cqw` and `cqh`: [@container](guide/css.md#container) | done | `crates/renderfi/tests/css_parity.rs`, `crates/rf-markup/tests/css.rs` | `modern/container` |
| `@container style(--x: 1) { .a { color: red } }` | style queries; also a `@container` inside a `@container` | missing | | |
| `@supports (display: grid) { .a { color: red } }` | the same, with `not`, `and`, `or` and `selector()`: [@supports](guide/css.md#supports) | done | `crates/rf-markup/tests/css.rs` | |
| `@layer base, app; @layer base { .a { color: red } }` | cascade layers: [@layer](guide/css.md#layer) | done | `crates/rf-markup/tests/cascade.rs`, `crates/rf-markup/tests/css.rs` | |
| `@property --x { syntax: "<length>"; inherits: false; initial-value: 0px }` | typed custom properties, so a variable can animate: [@property](guide/css.md#property) | done | `crates/rf-markup/tests/css.rs` | |
| `@keyframes k { from { opacity: 0 } to { opacity: 1 } }` | the same: [Keyframes and animation](guide/css.md#keyframes-and-animation) | done | `crates/renderfi/src/tests.rs` | `keyframes/bounce`, `keyframes/chain` |
| the at-rules for font files and imports | `@font-face` reads TTF, OTF and WOFF, not WOFF2. `@import` loads from the asset source: [Fonts, emoji and other scripts](guide/css.md#fonts-emoji-and-other-scripts), [assets](guide/assets.md#files-from-markup-and-css) | partial | `crates/rf-text/tests/fonts.rs`, `crates/renderfi/examples/guide_assets.rs` | `text/fonts` |
| `@scope (.card) { .title { color: red } }` | works. The lower limit (`to (.b)`) is left out with an error: [what is not supported](guide/css.md#what-is-not-supported) | partial | `crates/rf-markup/tests/scope.rs`, `crates/rf-markup/tests/css.rs` | |
| `@starting-style { .a { opacity: 0 } }` | none: an enter animation is a keyframe animation on the new node | missing | | |
| `@counter-style x { system: cyclic; symbols: "*" }`, `@view-transition { navigation: auto }`, `@page { margin: 1cm }` | none; there is no printing | missing | | |
| `@namespace svg url(http://www.w3.org/2000/svg);`, `@charset "utf-8"; .a { color: red }` | leave them out: there are no XML namespaces, and text is UTF-8 | not planned: legacy | | |

### Values and units

| web feature | renderfi | status | proof | demo |
|---|---|---|---|---|
| `width: calc(100% - 2rem)`, `width: min(50%, 300px)`, `width: max(50%, 300px)`, `width: clamp(10px, 50%, 300px)` | the same: [calc()](guide/css.md#calc) | done | `crates/rf-markup/tests/css.rs`, `crates/renderfi/tests/css_parity.rs` | `modern/clamp` |
| `width: calc(sin(30deg) * 10px)`, `width: round(10.4px, 1px)`, `width: mod(10px, 3px)` | the math functions beyond `calc`, `min`, `max` and `clamp` | missing | | |
| `width: 2em`, `width: 2rem`, `width: 10vw`, `height: 10vh`, `width: 10vmin`, `width: 2ch`, `width: 2ex`, `width: 50%`, `width: 10cqw` | the same; a plain number is px: [Value forms](guide/css.md#value-forms) | done | `crates/rf-markup/tests/css.rs`, `crates/renderfi/tests/css_parity.rs` | |
| `height: 100dvh`, `height: 100svh`, `height: 100lvh` | `vh`: a window has no bars that come and go | missing | | |
| `color: rgb(0 0 0 / 50%)`, `color: hsl(120 50% 50%)`, `color: hwb(120 10% 10%)`, `color: color-mix(in srgb, red 20%, blue)`, `color: rebeccapurple`, `color: currentColor`, `color: transparent` | the same: [Value forms](guide/css.md#value-forms) | done | `crates/rf-markup/tests/css.rs`, `crates/renderfi/tests/css_parity.rs` | `transitions/color` |
| `color: oklch(0.7 0.1 120)`, `color: oklab(0.5 0.1 -0.1)` | the same: [Value forms](guide/css.md#value-forms) | done | `crates/rf-core/src/color.rs` | |
| `color: lab(50 20 20)`, `color: light-dark(black, white)`, `color: rgb(from red r g b)` | `oklab()`, `oklch()`, `rgb()`, `hsl()`; theme variables per side; `color-mix()` | missing | | |
| `.a { --x: 4px; width: var(--x, 8px) }` | custom properties, inherited, with fallbacks. Not in `style="..."`: [Custom properties and var()](guide/css.md#custom-properties-and-var) | done | `crates/rf-markup/tests/cascade.rs`, `crates/renderfi/src/tests.rs` | |
| `width: env(safe-area-inset-left)` | none | missing | | |
| `color: inherit`, `color: initial`, `color: unset`, `color: revert`, `.a { color: red !important }` | the same. `inherit` uses the parent's computed value for text properties and its declared value for others: [inherit, initial, unset, revert](guide/css.md#inherit-initial-unset-revert) | partial | `crates/rf-markup/tests/cascade.rs` | |
| counters: `counter-reset: n`, `counter-increment: n` | the `ol` markers of the HTML preset | missing | | |

### Animations

| web feature | renderfi | status | proof | demo |
|---|---|---|---|---|
| `transition: opacity 200ms ease-in-out`, `transition-property`, `transition-duration`, `transition-timing-function: cubic-bezier(0.2, 0, 0, 1)`, `transition-delay` | the same, also to and from `auto` sizes: [Transitions](guide/css.md#transitions) | done | `crates/renderfi/src/tests.rs`, `crates/renderfi/src/glide_tests.rs`, `crates/renderfi/src/web_tests.rs` | `transitions/box`, `transitions/accordion` |
| `transition-timing-function: steps(4, end)`, `transition-timing-function: linear(0, 0.5 30%, 1)` | the same; `linear()` gives spring-like curves: [Transitions](guide/css.md#transitions) | done | `crates/renderfi/src/tests.rs` | `transitions/easings`, `transitions/springs` |
| `transition-behavior` | read, with no effect: discrete properties do not transition: [Transitions](guide/css.md#transitions) | partial | `crates/renderfi/src/tests.rs` | |
| `@keyframes k { to { opacity: 0 } } .a { animation: k 1s infinite alternate }`, `animation-name`, `animation-duration`, `animation-timing-function`, `animation-delay`, `animation-iteration-count`, `animation-direction`, `animation-fill-mode`, `animation-play-state: paused` | the same: [Keyframes and animation](guide/css.md#keyframes-and-animation) | done | `crates/renderfi/src/tests.rs`, `apps/showcase/tests/showcase.rs`, `crates/renderfi/src/web_tests.rs` | `keyframes/iterations`, `keyframes/stagger` |
| FLIP and layout animations | `transition: layout 200ms`: a node glides when the layout moves it (only renderfi has it): [Keyframes and animation](guide/css.md#keyframes-and-animation) | done | `crates/renderfi/src/glide_tests.rs` | `layout/filter` |
| `animation-timeline: scroll()`, `animation-composition: add`, `view-transition-name: a`, `offset-path: circle(50%)` | scroll-driven animations, view transitions and motion paths | missing | | |

## 2. DOM and platform APIs

| web feature | renderfi | status | proof | demo |
|---|---|---|---|---|
| Pointer Events (`pointerdown`, `pointermove`, `pointerup`, `pointercancel`) | `on-press`, `on-release`, `on-click`, `on-double-click`, `on-hover`, `on-drag`, and the gesture recognizers (`on-pan` with the speed, `on-tap`, `on-long-press` ...) give actions; mouse, pen and touch are one pointer. No pointer type, pressure or pointer id, so no multi-touch of your own: [Events and actions](guide/markup.md#events-and-actions) | partial | `crates/renderfi/src/tests.rs` (`press_and_click_actions_carry_the_modifier_keys`), `crates/renderfi/src/gesture_tests.rs` | `input/swipe` |
| `setPointerCapture`, implicit capture of form controls | `ui.set_pointer_capture(Some(node))` (C: `rfSetPointerCapture`): the moves, the release and the click go to the node until the button goes up; a pan, an `on-drag` drag (sliders, number fields), scroll bars, splitters and native widgets that take the press hold the pointer by themselves. While a node holds it, `:hover` and `:active` stay on it and the nodes above it, no other node gets `:hover` or `on-hover` events, and the cursor stays its cursor; after the release the node under the pointer hovers at once. A text selection and drag and drop do not hold the pointer: [Events and actions](guide/markup.md#events-and-actions) | done | `crates/renderfi/src/gesture_tests.rs` (`pointer_capture_keeps_the_release_and_the_click`, `a_drag_holds_the_hover_and_the_cursor`, `a_pan_and_a_splitter_hold_the_hover`), `crates/renderfi/src/native_tests.rs` (`pointer_events_are_local_and_a_used_press_captures`), `crates/rf-widgets/tests/widgets.rs` (`dragging_a_slider_holds_the_hover`) | |
| pointer lock | `window.set_pointer_lock` with relative motion: [Pointer lock](guide/app-loop.md#pointer-lock) | done | `crates/rf-platform/tests/pointer_lock.rs` | |
| touch events, `touch-action`, pinch | no touch events: a touch screen is one pointer and scrolls and flings through the scroll input, limited by `touch-action`. Pinches and turns are `Input::Pinch` for `on-pinch` and `on-rotate`; the platforms send them on macOS only: [Gestures](guide/markup.md#gestures) | partial | `crates/renderfi/src/scroll_tests.rs` (`a_finger_on_a_touch_screen_drags_and_flings`), `crates/renderfi/src/gesture_tests.rs` (`pinches_and_turns_go_to_the_node_under_the_fingers`) | |
| wheel and scroll events | wheel input scrolls. There is no scroll action: the app reads `ui.scroll_offset(node)`: [Scrolling from code](guide/scrolling.md#scrolling-from-code) | partial | `crates/renderfi/src/tests.rs` (`wheel_scrolls_and_clamps`) | |
| keyboard events | `on-key` gives the key and the modifiers; menu items have shortcuts. No key-up action, no repeat flag, no physical key code: [Events and actions](guide/markup.md#events-and-actions) | partial | `crates/renderfi/src/tests.rs` (`focus_tab_keys_hover_nowrap_and_access_state`) | `input/keyboard` |
| IME, composition events | text fields take input methods. The app gets no composition events: [Input methods](guide/app-loop.md#input-methods-ime) | partial | `crates/renderfi/src/tests.rs` (`ime_preedit_in_text_field`) | |
| HTML5 drag and drop | in the app: `draggable` with `drag-data` (a typed payload) carries data to the same `on-drop` targets as drags from other apps (`drop-accept`, `:drop-target`), with a picture under the pointer (`drag-preview`), auto-scroll near edges, Escape, and on to the app's other windows. The HTML preset maps `ondragstart`, `ondrop` and the other drag attributes; there is no `dataTransfer` object. From and to other apps: `on-drop`, `window.start_drag`: [Drag and drop inside the app](guide/markup.md#drag-and-drop-inside-the-app) | done | `crates/renderfi/src/dnd_tests.rs` (`a_card_moves_to_another_list`), `crates/rf-app/tests/drag_windows.rs`, `crates/renderfi/src/tests.rs` (`a_drop_gives_file_paths_or_text`) | `widgets/kanban`, `input/drop`, `layout/tree` |
| ResizeObserver | no event. Read `ui.layout(node)` after an update, or use `@container` in CSS | missing | | |
| IntersectionObserver | no event. Pictures decode when they come into view by themselves, and a `repeat` with `row-height` builds only the rows in view: [Many pictures](guide/assets.md#many-pictures-photo-grids-and-thumbnails) | partial | `crates/renderfi/tests/image_cache.rs` | |
| MutationObserver | none: only the app changes the tree | missing | | |
| `requestAnimationFrame` | the frame clock: `Event::Frame`, `window.request_frame`, `ui.is_animating()`; a native widget asks with `request_frame`: [The frame clock](guide/app-loop.md#the-frame-clock) | done | `crates/rf-app/tests/frame_clock.rs`, `crates/renderfi/src/native_tests.rs` | |
| Web Animations (`element.animate()`), `animationend`, `transitionend` | CSS transitions and keyframes. No animation handle and no end events. Tools can seek and pause all animations: [Keyframes and animation](guide/css.md#keyframes-and-animation) | partial | `crates/renderfi/src/tests.rs` (`keyframe_animations`) | |
| `matchMedia`, `prefers-color-scheme` | `@media` in CSS; `ui.set_preferred_color_scheme`, `platform.appearance()`. No call that tests a media query text: [@media](guide/css.md#media) | partial | `crates/rf-markup/tests/media.rs` | |
| focus management (`focus()`, `blur()`, `activeElement`, `tabindex`, `autofocus`, `inert`, focus traps) | `ui.focus(Some(node))`, `ui.focused()`, `focusable`, `inert`, `modal` scopes, `:focus-visible`. A positive `tabindex` order is not supported: [Focus scopes and inert](guide/markup.md#focus-scopes-and-inert) | done | `crates/renderfi/src/tests.rs` (`a_modal_scope_traps_tab_and_gives_the_focus_back`) | `input/keyboard` |
| `fetch`, axios, `AbortController` | rf-net: `Client`, `Request`, `abort_handle()`: [Porting fetch and axios](guide/networking.md#porting-fetch-and-axios) | done | `crates/rf-net/tests/mock.rs`, `examples/net_demo/tests/demo.rs` | `app/net` |
| `AbortSignal`, `AbortSignal.timeout`, `AbortSignal.any`, abort at unmount | `CancelToken` with children and time limits, `Request::signal`, `UiExecutor::spawn_in`, `Ui::scope(node)`; C: `rfCreateCancelGroup`, `RfFetchInfo.cancelGroup`; awaitable `fetch_async` in Python, C++ and Swift: [Async work](guide/async.md) | done | `crates/rf-util/src/cancel.rs`, `crates/rf-net/tests/mock.rs` (`a_cancel_token_stops_a_group_of_requests`), `crates/rf-capi/tests/async_router.rs`, `examples/python/async_fetch.py` | |
| `Promise`, a worker for one job | `rf_util::promise::Promise` (a `Future`) and `spawn_blocking` with a cancel token: [Async work](guide/async.md#promises-and-blocking-work) | done | `crates/rf-util/src/promise.rs` | |
| WebSocket | `client.websocket(url)`: [WebSockets](guide/networking.md#websockets) | done | `crates/rf-net/tests/mock.rs` (`websocket_messages_ping_and_close`) | |
| EventSource | `client.event_source(url)`: [Server-Sent Events](guide/networking.md#server-sent-events) | done | `crates/rf-net/tests/mock.rs` (`event_source_reconnects_with_the_last_id`) | |
| `localStorage` | `rf_net::Storage`: [Storage](guide/networking.md#storage) | done | `crates/rf-net/tests/mock.rs` (`storage_in_memory`) | |
| `sessionStorage`, IndexedDB, the Cache API | rf-store: typed collections saved in a crash-safe log, SQLite, or IndexedDB on the web (not tried in a browser yet): [Data store](guide/data-store.md) | partial | `examples/store_sync/tests/store_sync.rs` | |
| the Clipboard API | text fields copy and paste by themselves; other formats (HTML, PNG, files) through `window.set_clipboard_data`: [Clipboard](guide/app-loop.md#clipboard) | done | `crates/rf-app/tests/clipboard.rs`, `crates/renderfi/examples/guide_app.rs` | `input/selection` |
| `getBoundingClientRect`, `elementFromPoint` | `ui.layout(node)`, `ui.screen_rect(node)`, `ui.hit_test(x, y)`: [Scrolling from code](guide/scrolling.md#scrolling-from-code) | done | `crates/renderfi/src/tests.rs` (`node_to_screen_follows_scrolling_and_transforms`) | |
| `scrollIntoView`, `scrollTo` | `ui.scroll_into_view`, `ui.scroll_to`: [Scrolling from code](guide/scrolling.md#scrolling-from-code) | done | `crates/renderfi/src/scroll_tests.rs` (`scroll_to_and_into_view`) | `scrolling/scroll-to` |
| `getComputedStyle`, `classList`, `element.style` | `ui.computed`, `ui.add_class`, `ui.toggle_class`, `ui.set_style`, `ui.css_var`. A custom property cannot be set on one node from code: [Reading a variable in code](guide/themes-and-languages.md#reading-a-variable-in-code) | partial | `crates/renderfi/src/tests.rs` (`css_variables_can_be_read_by_code`) | |
| `innerHTML`, `createElement`, `appendChild` | `ui.load_markup`, `ui.add`, `ui.append_child`, the builder: [The same tree in code](guide/markup.md#the-same-tree-in-code) | done | `crates/renderfi/examples/guide_data.rs` | |
| Shadow DOM, web components, `<template>`, `<slot>` | markup components with scoped style, slots and `::part`: [Components](guide/components.md) | done | `crates/renderfi/src/component_tests.rs` | `components/card` |
| `setTimeout`, `setInterval` | C: `rfSetTimer` gives a timer action. Rust has no timer on the `Ui`: use the timeout of `wait_events`: [What the C API can do](guide/c-and-bindings.md#what-the-c-api-can-do) | partial | `crates/rf-capi/tests/plugins.rs` | |
| the History API, `location`, routing | rf-router: a history with back and forward (keys, mouse buttons), scroll places and focus per entry, deep links; on the web the browser's History API and URL. No native back gestures yet: [Routes and history](guide/navigation.md) | partial | `crates/rf-router/src/tests.rs`, `crates/rf-capi/tests/async_router.rs` | `app/router` |
| `window.open`, several windows, popups | `platform.create_window`, `rf_app::AppWindow`, popup windows: [Several windows and popups](guide/app-loop.md#several-windows-and-popups) | done | `apps/multiwindow/tests/multiwindow.rs` | `widgets/menus` |
| `alert`, `confirm`, `prompt`, `<dialog>` and `showModal()` | the `dialog` widget; `modal` with `open`: [dialog](guide/widgets.md#dialog) | done | `crates/rf-widgets/tests/overlays.rs`, `crates/rf-widgets/tests/html.rs` | `widgets/dialog` |
| file inputs, the File System Access API, the Notification API | rf-services: file dialogs, notifications, single instance, URL schemes. Run on Linux; Windows and macOS are type-checked: [Desktop services](guide/app-loop.md#desktop-services) | partial | `crates/rf-services/tests/linux.rs` | |
| the Fullscreen API, window state | `window.set_fullscreen`, `set_size`, `set_position`. No call to maximize or minimize; no test found: [The platform window](guide/app-loop.md#the-platform-window) | partial | `crates/rf-platform/src/lib.rs` | |
| Canvas 2D | the `canvas` node with a `Drawing` (a list of commands, not a context with state): [canvas](guide/drawing.md#canvas) | done | `crates/renderfi/examples/guide_draw.rs` | |
| WebGL, WebGPU in a page | render targets that the app's GPU code fills, and CPU 3D views: [Render targets](guide/drawing.md#render-targets) | partial | `crates/rf-capi/tests/plugins.rs`, `crates/renderfi/examples/guide_view3d.rs` | `pictures/render-target`, `effects/cube` |
| inline SVG, SVG pictures | the `svg` node, `ui.add_svg`, inline `<svg>` in the HTML preset. An SVG subset: [svg](guide/drawing.md#svg) | partial | `crates/renderfi/tests/svg_suite.rs` | `pictures/svg`, `pictures/icons` |
| `<video>`, `<audio>` | placeholders that show the poster, with a warning. rf-audio plays and mixes sound from code: [porting](guide/porting-from-the-web.md#what-is-different-from-a-browser) | partial | `crates/renderfi/src/html_elements_tests.rs`, `crates/rf-audio/tests/engine.rs` | |
| Web Workers | threads. They change the UI through `ui.signal_sender()` and `ui.remote()`; `platform.waker()` wakes the loop: [Threads](guide/app-loop.md#threads) | done | `crates/renderfi/src/tests.rs` (`data_from_other_threads`) | |
| `Intl.NumberFormat` | `formatNumber(x, {...})` in expressions, `rf_intl::Locale::format_number`, `rfFormat`: decimal, percent, currency (symbol, narrow symbol, code, name, accounting), units (short, long, narrow), compact (short, long), scientific, engineering, digits, grouping, signs, rounding modes and increments, numbering systems; 34 locales from CLDR 48. No `formatToParts`, no number ranges: [Locale formatting](guide/locale-formatting.md) | done | `crates/rf-intl/tests/browser.rs` | |
| `Intl.DateTimeFormat` | `formatDate(d, {...})`, `formatDateRange`: `dateStyle`, `timeStyle`, the component options, `hour12` and `hourCycle`, `timeZoneName`, IANA zones from the system's tz data (Windows: its time zone API; the web: the browser's), `formatRange`. Gregorian calendar only, no `dayPeriod` option, no `formatToParts`: [Locale formatting](guide/locale-formatting.md#time-zones) | partial | `crates/rf-intl/tests/browser.rs`, `crates/rf-intl/src/tz.rs` | |
| `Intl.RelativeTimeFormat`, `Intl.PluralRules`, `Intl.ListFormat` | `relativeTime(v, "day", {numeric: "auto"})`, `plural(n)`, `plural(n, {one: ..., other: ...})`, `formatList(list, "field")`; plural forms in language tables (`key.one`, `key.few`, `count=`): [Locale formatting](guide/locale-formatting.md#plural-forms-in-language-tables) | done | `crates/rf-intl/tests/browser.rs`, `crates/renderfi/src/locales.rs` | |
| `Intl.Collator`, `localeCompare` | `rf_intl::Locale::compare` and `sort`: base letters, accents, case, `numeric`, the letters some languages sort apart. Not the full Unicode Collation Algorithm: [What differs](guide/locale-formatting.md#what-differs-from-a-browser) | partial | `crates/rf-intl/src/collate.rs` | |
| `Intl.DisplayNames`, `Intl.Segmenter`, `Intl.DurationFormat` | none | missing | | |
| `navigator.language`, `navigator.languages`, `languagechange` | `env.locale` and `env.language`; the system's languages and regional format on every platform, followed while the app runs; `Ui::set_locale`, `RF_LANG`, `RF_LOCALE`: [The locale of the UI](guide/locale-formatting.md#the-locale-of-the-ui) | done | `crates/renderfi/src/locales.rs`, `crates/rf-platform/src/locale.rs` | |
| ARIA, the accessibility tree | `role`, `label` and the `aria-*` attributes; bridges to the screen readers of Linux, Windows, macOS and the web: [Accessibility attributes](guide/markup.md#accessibility-attributes) | done | `crates/rf-access/tests/features.rs` | `app/accessibility` |
| the Selection API, `contenteditable` | text selection with `user-select`, text fields, `textarea`, the code editor. No `contenteditable`, no rich text editor: [Selecting text](guide/widgets.md#selecting-text) | partial | `crates/rf-widgets/tests/text_select.rs` | `input/selection` |
| the Popover API, CSS anchor positioning | none. The widgets (menu, select, tooltip, combo-box) place their popups in code | missing | | `modern/top-layer` |
| the View Transitions API | none | missing | | |
| Gamepad, Geolocation, WebRTC, service workers | none | missing | | |
| synchronous XHR, `document.write`, mutation events, `document.all`, quirks mode | leave them out: rf-net is asynchronous, and markup is loaded with `ui.load_markup` | not planned: legacy | | |

## 3. Library patterns

| web feature | renderfi | status | proof | demo |
|---|---|---|---|---|
| gesture libraries (use-gesture) | recognizers on any node: `on-pan` (the offset and the speed), `on-swipe`, `on-tap`, `on-double-tap`, `on-long-press`, `on-pinch`, `on-rotate`, with `gesture-axis` and `gesture-threshold`; nested recognizers and scroll containers split the axes: [Gestures](guide/markup.md#gestures) | done | `crates/renderfi/src/gesture_tests.rs` (`a_horizontal_swipe_inside_a_vertical_list`) | `input/swipe` |
| drag and drop kits (dnd-kit, react-beautiful-dnd) | `sortable` of rf-widgets: lists and grids, several lists of one group, the items glide aside, a drag picture, auto-scroll, reorder by keys: [sortable](guide/widgets.md#sortable) | done | `crates/rf-widgets/tests/sortable.rs` | `widgets/kanban`, `layout/tree`, `widgets/dock` |
| virtual lists (react-window, TanStack Virtual) | `repeat` with `row-height`, the data-grid, the tree-view. Rows of a `repeat` have one fixed height: [A very long list](guide/cookbook.md#a-very-long-list) | done | `crates/renderfi/src/tests.rs` (`virtual_repeat_builds_only_visible_rows`), `crates/rf-widgets/tests/data_grid.rs` | |
| animation libraries (framer-motion, react-spring, GSAP) | CSS transitions, keyframes, `linear()` easing, layout glides, and motion values from code: springs, decays and snaps of a node's offset, scale, turn and opacity, with an end action ([Motion values](guide/markup.md#motion-values)). No exit animations, no timelines: [Transitions](guide/css.md#transitions) | partial | `crates/renderfi/src/glide_tests.rs`, `crates/renderfi/src/gesture_tests.rs` (`a_spring_moves_the_node_without_a_layout_and_ends_with_an_action`) | `transitions/springs`, `keyframes/chain`, `input/swipe` |
| routers (react-router) | rf-router: a route table in markup with nested routes, `<outlet/>`, index, redirects, a not-found route, lazy pages (`src`), params and the query as data paths, `<nav-link>` with `active`. No loaders, actions or blockers: [Routes and history](guide/navigation.md) | done | `crates/rf-router/src/tests.rs`, `crates/rf-router/src/table.rs` | `app/router` |
| form libraries (react-hook-form, formik) | rf-app-kit forms: rules, patterns, messages, `:user-invalid`, submit. No schema library: [Form validation](guide/app-kit.md#form-validation) | done | `crates/rf-app-kit/tests/forms.rs` | `input/forms` |
| state stores (redux, zustand, jotai, MobX) | signals by path: code writes them (`ui.set_data`, typed `Signal<T>`), markup reads them, computed signals for derived values, watches for work outside the UI; or rf-store with live queries and undo: [State](guide/state.md), [Data store](guide/data-store.md) | done | `crates/renderfi/src/signal_tests.rs`, `crates/renderfi/examples/guide_state.rs`, `crates/renderfi/examples/guide_port.rs` | `app/state`, `app/store` |
| React `useState`, `useReducer` | `state=` of a component for local state; a signal for shared state; a reducer is the app's code for an action, which writes signals: [State of a component](guide/state.md#state-of-a-component) | done | `crates/renderfi/src/signal_tests.rs` (`component_state_and_handlers`) | `app/state` |
| React `useMemo`, `useCallback`, dependency arrays | none needed: an expression in markup or a computed signal finds what it reads, is kept, and runs only when it is read and stale: [Derived values](guide/state.md#derived-values-and-computed-signals) | done | `crates/renderfi/src/signal_tests.rs` (`a_computed_signal_runs_only_when_it_is_read_and_stale`) | |
| React `useEffect` | state from other state: a derived value. Work outside the UI (save, fetch): a watch, once per frame: [Watches](guide/state.md#watches-work-outside-the-ui) | done | `crates/renderfi/src/signal_tests.rs` (`watches_run_once_per_frame_after_the_ui`) | |
| JSX expressions (`{a ? b : c}`, `{cond && <X/>}`, `{list.length}`, `clsx(...)`) | expressions in braces (a strict subset of JavaScript), `<show when>`, `len(list)`, `class={["a", cond && "b"]}`: [Expressions](guide/state.md#expressions) | done | `crates/renderfi/src/expr_tests.rs`, `crates/renderfi/src/signal_tests.rs` (`expressions_in_attributes_and_text`) | `app/state` |
| controlled inputs (`value` and `onChange`) | `text={bind path}`, `checked={bind path}`, `value={bind path}`: [Two-way binding](guide/state.md#two-way-binding) | done | `crates/renderfi/src/signal_tests.rs` (`two_way_binding_of_an_input`) | `app/state` |
| React context, SwiftUI `@Environment` | a shared signal path or a prop of kind `bind`; the system as `env.dark`, `env.width`, `env.locale`, `env.language`; themes as CSS variables: [The environment](guide/state.md#the-environment) | done | `crates/renderfi/src/signal_tests.rs` (`env_signals_follow_the_ui`) | |
| inline custom properties (`style={{'--x': v}}`, `el.style.setProperty`) | `--x={expression}`, `style="--x: 3px"`, `ui.set_css_var`; the subtree inherits them: [Custom properties from signals](guide/state.md#custom-properties-from-signals) | done | `crates/renderfi/src/signal_tests.rs` (`custom_properties_on_a_node_and_bound_to_signals`) | |
| data fetching and caching (TanStack Query, SWR) | rf-net fetches with cancel tokens tied to screens and routes; loading, error and data as signals that markup reads. No shared cache, no built-in retry and no dedup of requests: [Porting React data fetching](guide/async.md#porting-react-data-fetching) | partial | `crates/rf-net/tests/mock.rs` | |
| component kits (Radix, shadcn, MUI) | rf-widgets: dialog, toast, tooltip, menus, tabs, accordion, select, combo-box, slider, checkbox, toggle, radio, segmented, date, time and color pickers, progress, breadcrumbs, toolbar, carousel: [Widgets](guide/widgets.md) | done | `crates/rf-widgets/tests/widgets.rs`, `crates/rf-widgets/tests/overlays.rs`, `crates/rf-widgets/tests/pack2.rs` | `widgets/buttons`, `widgets/select` |
| tables and grids (TanStack Table, AG Grid) | the data-grid: a million rows, selection, editing, sorting, copy and paste: [Data grid](guide/data-grid.md) | done | `crates/rf-widgets/tests/data_grid.rs` | `widgets/data-grid` |
| charts (recharts, chart.js) | rf-charts: line, area, bar, scatter, pie, sparkline; the `canvas` node for others: [chart](guide/charts-and-markdown.md#chart) | done | `crates/rf-charts/tests/charts.rs` | `widgets/charts` |
| code editors (CodeMirror, Monaco) | the `code-editor` widget with syntax colors, folding, many carets, find, language servers: [Code editor](guide/code-editor.md) | done | `crates/rf-widgets/tests/code_editor.rs` | `widgets/code-editor` |
| rich text editors (Slate, TipTap) | none. `textarea` edits plain text | missing | | |
| i18n (react-i18next) | `text-key`, language files, placeholders with formats, plural forms (`key.one`, `key.other`), the language that best matches the system's, right to left: [Languages](guide/themes-and-languages.md#languages) | done | `crates/renderfi/src/tests.rs` (`languages_and_placeholders`) | `text/languages` |
| CSS modules, CSS-in-JS, styled-components | scoped style in components, `@scope`, `@layer`, named stylesheets: [Scoped style](guide/components.md#scoped-style) | done | `crates/renderfi/src/component_tests.rs`, `crates/rf-markup/tests/scope.rs` | `components/card` |
| Tailwind and other utility class frameworks | none in renderfi. The CSS file that the framework builds loads like any stylesheet, as far as part 1 has its features; escaped class names (`.w-1\/2`) work: [Selectors](guide/css.md#selectors) | partial | `crates/rf-markup/tests/selectors.rs` | |
| icon sets (lucide, heroicons) | inline `<svg>`, `ui.add_svg` with `<svg src>`, tinted with `currentColor`: [svg](guide/drawing.md#svg) | done | `crates/renderfi/src/tests.rs` (`svg_nodes_size_draw_and_tint`) | `pictures/icons`, `skinning/icons` |
| portals and overlays | the overlay widgets (dialog, menu, tooltip, toast), `position: fixed`, `z-index`, popup windows. No general top layer: [Position and stacking](guide/css.md#position-and-stacking) | partial | `crates/rf-widgets/tests/overlays.rs` | `modern/top-layer`, `widgets/drawer` |
| Suspense, lazy loading, error boundaries | `include` and pictures from a URL load without blocking, with `:loading`, `on-load` and `on-error`. No error boundaries: problems come back as diagnostics: [Loading from the network](guide/assets.md#loading-from-the-network) | partial | `crates/renderfi/src/assets/tests.rs` | |
| resizable panels, docking | `splitter`; the dock of rf-widgets: [Docking](guide/widgets.md#docking) | done | `crates/rf-widgets/tests/dock.rs` | `widgets/dock`, `widgets/splitter` |
| date pickers, color pickers, toasts | widgets of rf-widgets: [date-picker and time-picker](guide/widgets.md#date-picker-and-time-picker) | done | `crates/rf-widgets/tests/overlays.rs` | `widgets/pickers`, `widgets/toast` |
| command palettes (cmdk) | none. The building blocks are the combo-box and the search-field | missing | | |
| Markdown, syntax colors, math (react-markdown, KaTeX) | rf-markdown, rf-syntax, rf-math: [markdown](guide/charts-and-markdown.md#markdown), [Math](guide/math.md) | done | `crates/rf-markdown/tests/render.rs`, `crates/rf-math/tests/tex.rs` | `widgets/markdown`, `widgets/code-editor`, `text/math` |
| undo and redo libraries | rf-app-kit: commands and a stack, undo for a UI: [Undo and redo](guide/app-kit.md#undo-and-redo) | done | `crates/renderfi/examples/guide_appkit.rs` | `widgets/text-fields` |

## 4. Renderfi-only features

These features have no form on the web, or they have a standard form that renderfi reads as well. A port can ignore them: write the standard form. Use them only when the web cannot do the job. The status of every row is `done`. The column "renderfi" says what to write, and the first cell says what the web has instead.

The test checks that every CSS property of `type node` in `spec/renderfi.rfspec` is a web property (part 1), a markup attribute or named here. A new property that only renderfi has fails the test until it has a row here. The CSS in a row must load without a problem.

| renderfi-only | renderfi, and the standard form | status | proof | demo |
|---|---|---|---|---|
| `background-gradient-to: #8a5cff` | a vertical gradient from `background-color`. Write `background-image: linear-gradient(...)` instead: [Paint](guide/css.md#paint) | done | `crates/rf-markup/tests/cascade.rs` | |
| `window-material: blur` | the blur behind a transparent window. The web has `backdrop-filter` only inside a page: [@media](guide/css.md#media) | done | `crates/renderfi/src/material.rs` | |
| `scroll-drag: mouse` | a mouse drag scrolls the container and flings on. The web does this with script: [Scrolling](guide/scrolling.md) | done | `crates/renderfi/src/scroll_tests.rs` | |
| `caret-offset` (an attribute) | the cursor of a node that shows text but is not a field, such as a terminal: [Accessibility attributes](guide/markup.md#accessibility-attributes) | done | `crates/rf-access/tests/features.rs` | |
| `debug-only` (an attribute) | the element is made only in debug and editor mode: [Modes](guide/markup.md#modes-debug-only-and-editor-only) | done | `crates/renderfi/src/inspect_tests.rs` | |
| `editor-only` (an attribute) | the element is made only in editor mode: [Modes](guide/markup.md#modes-debug-only-and-editor-only) | done | `crates/renderfi/src/inspect_tests.rs` | |
| `.zone:drop-target { color: red }` | a node that takes a drag from outside matches while the drag is over it. The web has no such class; it uses `dragenter` and `dragleave`: [app loop](guide/app-loop.md) | done | `crates/renderfi/src/tests.rs` | |
| `.card:dragging { opacity: 0.5 }` | a node matches while it is dragged: a pan, an `on-drag` drag, a drag of a `draggable` node, an item a sortable lifted. The web has no such class; it sets a class in `dragstart` and `dragend`: [Selectors](guide/css.md#selectors) | done | `crates/renderfi/src/dnd_tests.rs` | `widgets/kanban` |
| `width: 120` | a number without a unit is pixels. The web needs `px` (except for `0`): [Value forms](guide/css.md#value-forms) | done | `crates/renderfi/src/web_tests.rs` | |
| `font-family: mono` | the words `sans` and `mono` name the built-in fonts. The web writes `sans-serif` and `monospace`, which work too: [Fonts](guide/css.md#fonts-emoji-and-other-scripts) | done | `crates/renderfi/src/web_tests.rs` | |
| `placeholder-color: #888` | the same as `::placeholder { color: #888 }`: [Pseudo-elements](guide/css.md#more-pseudo-elements-and-pseudo-classes) | done | `crates/renderfi/src/web_tests.rs` | `input/selection` |
| `selection-color: red`, `selection-background-color: blue` | the same as `::selection { color: red; background-color: blue }`: [Pseudo-elements](guide/css.md#more-pseudo-elements-and-pseudo-classes) | done | `crates/renderfi/src/web_tests.rs` | `input/selection` |
| `font-smooth: grayscale` | the same as `-webkit-font-smoothing: antialiased` (`subpixel` is `subpixel-antialiased`): [Crisp text](guide/css.md#crisp-text) | done | `crates/renderfi/src/web_tests.rs` | |
| `grid-auto-flow: row-dense`, `grid-auto-flow: column-dense` | the same as `grid-auto-flow: row dense` and `column dense`: [Grid](guide/css.md#grid) | done | `crates/renderfi/src/web_tests.rs` | |
