# The showcase app

`apps/showcase` shows every CSS animation, transition and visual effect that renderfi supports, every widget of rf-widgets, and how to skin them. Each demo runs live on a stage, and its CSS and markup are in code editors below the stage. When you edit them, the stage changes as you type.

```sh
cargo run --release -p showcase
SHOWCASE_DEMO=keyframes/spinner cargo run --release -p showcase   # open one demo at the start
RF_SKIN=harbor RF_COLOR_SCHEME=light cargo run --release -p showcase  # start with a skin and its light side
```

The same app runs in a browser with every demo (`scripts/build_web.sh showcase`, see [the web platform](../platforms/web.md)). There the page's address opens one demo at the start: `index.html?demo=text/math`.

## What is in it

The list at the left has the demos in groups:

| group | demos |
|---|---|
| Transitions | colours, an accordion (`height` to and from `auto`), padding, border-radius, border-width and opacity, transforms, `transform-origin`, `font-size`, `gap` and `flex-grow`, every easing side by side (`ease`, `linear`, `cubic-bezier` presets, `steps()`), springs with `linear()`, enter and exit (`@starting-style`, `allow-discrete` for `display` and `overlay`), a view transition (a card that morphs into a page) |
| Keyframes | loading spinners, pulse, bounce, shake, typewriter (`steps`), marquee, a staggered entrance (delays), iteration counts (`infinite`, `alternate`, `forwards`), a chain of animations |
| Hover and press | buttons that lift, sink and ripple, with focus rings; cards that lift, tilt and zoom |
| Layout | a grid that reflows when a filter hides cards, a keyed list whose rows come, leave (`:exiting`) and glide, `order`, the tree-view widget (a template per kind, guides, lazy folders, drag and drop, slides), cards that line up with `subgrid`, anchor positioning (tooltips, a menu as wide as its button, popovers that flip with `position-try-fallbacks`), writing modes and logical properties, `display: contents`, cards in columns with `break-inside: avoid`, fields that grow with `field-sizing: content` |
| Scrolling | a snapping carousel, smooth `scroll_into_view`, sticky headers, parallax layers, overscroll and the rubber band, scroll-driven animations (a reading progress bar on `scroll()`, pictures that come in with `view()`), `::-webkit-scrollbar` |
| Text | decorations, ellipsis, multi-column flow, colour cycling, emoji and right-to-left text, fonts (`@font-face`, OpenType features, a variable axis), languages that switch while the app runs, list markers (`@counter-style`, `::marker`), quotes (`open-quote`, `quotes: auto` by `lang`), `::first-letter` and `::first-line`, `text-wrap: balance` and `pretty`, `hyphens: auto`, font features with switches, `text-decoration-skip-ink` |
| Modern CSS | `:has()`, `::before` and `::after`, container queries with a drag handle, `clamp()`, `aspect-ratio`, the top layer (`top-layer`, where popups go), `@scope`, `attr()` with types and `sibling-index()`, `contrast-color()` and `if()` |
| Web parity | fixes that a port of a React app found, one card each with what a browser does: boxes in a text that break like words, two full-width boxes on lines of their own, a scroll box that counts a moved box; date, time and combo fields in the page's font with its focus ring, `accent-color`; a drag from any element scrolls, a swipe while a list flings, a drawer with `gesture-claim`; `on-transitionend`, `on-animationiteration` and `on-animationend` with counters; pulsing rows out of view that sleep and a long feed, with the numbers of `Ui::stats`; a theme editor with `--rf-accent`, a page's own `--accent`, a `var()` that does not fit. For the HTML-preset cases, run web-parity: a whole web page that Chrome opens too ([apps/web-parity](../../apps/web-parity/README.md)) |
| Components | a card component with props, scoped style and `::part()` |
| Effects | glass (`backdrop-filter`), Liquid Glass (the glass material of renderfi over a feed: the four profiles of the rim, a light you turn and raise, a lens whose size makes its thickness, buttons that flow together and glow when pressed, a popover that materializes, a large panel that a bright block spills onto, and the Regular and Clear variants), filters, blend modes, masks, `clip-path`, a 3D card flip, a cube, cover flow, morphs (a button to a pill, a card to its detail panel, icon to icon, a sliding tab indicator, a menu and a search field that open), gradients, shadows, borders and outline, text shadows, font weights, `border-image`, `clip-path` shapes that morph (`path()`, `shape()`), mask layers (`mask-composite`, `mask-mode`), every blend mode |
| Widgets | one demo per widget family of rf-widgets, with its states (normal, disabled, invalid, mixed) side by side: buttons, checkbox and toggle, radio and segmented, slider, number field, text fields (`input`, `password-field`, `search-field`, `textarea`), rich text, select and combo-box, date, time and colour pickers, progress and spinner, tabs, accordion, breadcrumbs, menus and context menus, toolbar, tooltips, toasts, dialogs, tree view, data grid, property grid, docking, code editor, node graph, time ruler, carousel, a kanban board (`sortable`: drag and drop inside the app, reorder by keys), splitter and scroll area, charts and Markdown |
| Images and SVG | image files (PNG, JPEG, animated GIF, APNG and WebP), CSS `object-fit`, `object-position` and `image-rendering: pixelated`, a render target filled from a live panel, inline SVG moved by CSS, icons from SVG files and the `icon` property, `image-set()` and `cross-fade()`, icons styled by CSS (`stroke`, `stroke-width`, `fill`) |
| Input | swipe gestures written as app code (a card to throw away and list rows that show buttons: `on-pan` and motion values), drops from other apps (`on-drop`, `drop-accept`, `:drop-target`), selecting and copying text (`user-select`, the edit menu), forms with rf-app-kit (`required`, `pattern`, `:user-invalid`, `field-error`), the keyboard (the focus order, `:focus-visible`, shortcuts, menus by keys) |
| Skinning | theme variables on `:root` (edit `--rf-accent` and the whole app follows), a skin written from nothing in plain CSS, `::part()` rules, new icons with the `icon` property, overrides for one widget or one panel, the dark and the light side next to each other |
| App parts | the accessibility tree of a form as text, markup that is not trusted in a sandbox with its policy, a widget written in the app (a native widget), how to open the developer tools, an rf-store list bound to live queries, rf-net requests to a server inside the program, script sections (a pointer to the AngelScript example) |

Some demos use CSS that is still being merged (the effects work, `linear()` easing). The app tries each such demo when it starts, in a UI of its own. When this build gives an error or a warning for the demo's CSS or markup, the demo shows a card that names the missing work, with the problems, in place of a broken picture. The list marks it "soon". When the work lands, the same demo lights up with no change to the app. You can still read and edit its CSS: when an edit makes it work, the stage shows it.

## The controls

| control | what it does |
|---|---|
| Replay | builds the demo again, so one-shot animations (an entrance, a chain) run again |
| Reset | puts back the demo's own CSS and markup |
| Speed | runs the UI clock from 0.1x to 2x: every animation, transition and scroll glide in the window slows down or speeds up |
| Stress | shows the demo 50, 200 or 500 times, each copy scaled down, to see that the frame rate holds |
| Reduced motion | what a user who asks the system for less motion sees: it calls `ui.set_reduced_motion`, so scrolls jump and the demos' `@media (prefers-reduced-motion: reduce)` rules hold. Large motion fades or stops; the spinners keep turning, slower |
| Profiler | the profiler (also Ctrl+Shift+P): the time of each frame, per part |
| Code | hides the CSS and markup below the stage, so the demo gets the whole height (a phone), and shows them again. Drag the bar above them to make them taller or shorter; a finger drags it too |
| skin, Dark | the skin (Default, Harbor, Mono, Slate, Tokyo, or Platform: the skin made for this system) and its dark or light side. It restyles the whole app: the list, the bar, the editors and the demo |

The line at the top right shows the frame rate, the time of the last frame, the number of copies and the number of nodes on the stage. `RF_SHOW_FPS=1` adds the frame rate overlay of rf-app. In a debug build (or with `RF_MODE=debug`), Ctrl+Shift+C picks an element for the inspector and Ctrl+Shift+E starts the layout editor.

Try the stress switch on a demo that animates only `transform` and `opacity` (the spinners, the parallax, the marquee). Such animations are nearly free: the compositing layers move the picture that was already drawn, and nothing is styled or laid out again. A demo that animates `width`, `height` or `font-size` lays out again in every frame, so its cost grows with the number of copies.

## Editing

The CSS tab is the demo's stylesheet. An edit applies 0.3 seconds after the last key (on the clock at the current speed): the app calls `ui.set_stylesheet("demo", css)`.

- A sheet that does not parse changes nothing: the problems show as marks in the editor and in the status line, and the last good sheet stays on the stage.
- A property or value this build does not know is a warning (`ui.take_warnings()`): the status line shows it. Each warning is reported once per run.

The Markup tab is the demo's markup. An edit builds the stage again: errors show in the editor and the status line, and the old stage stays until the markup is right.

Both editors have code completion from the running app (`rf-complete`, see [Completion for RFML and CSS](code-editor.md#completion-for-rfml-and-css)):

- Typing shows lists: tags, attributes and their values in the Markup tab; properties, values, selectors and `var()` names in the CSS tab. The classes and ids of the demo's markup complete in the CSS tab.
- The pointer on a tag, an attribute or a property shows its doc.
- Every color has a small square before it. A click on the square opens the color picker, and the stage follows each pick.
- A number can be dragged sideways. The stage follows the drag.
- The pointer on an image path shows the picture.

### Skins

The skin switch calls `skin::set`, which replaces one stylesheet; the Dark switch moves the class `dark` or `light` on the root. Nothing is built again: the demo on the stage keeps its nodes and its state, and the editors keep their text. The next frame styles the app again. A switch takes about 1 to 3 ms for the new sheet, the styles and the layout of the whole app with a widget demo open, before drawing (the test `a_skin_switch_restyles_without_building_again` prints the times).

## How a demo works

A demo is two files in `apps/showcase/assets/demos/<group>/`: `name.css` and `name.rfml`. The markup has one root, by custom a `box` with the classes `demo` and a short name of the demo, and the CSS starts every selector with that name, so the demo styles nothing outside its stage:

```html
<box class="demo k-pulse">
  <box class="ring"/>
</box>
```

```css
.k-pulse .ring { width: 40; height: 40; border-radius: 20; animation: k-pulse-ring 1.6s ease-out infinite }
@keyframes k-pulse-ring { from { transform: scale(1); opacity: 1 } to { transform: scale(2.4); opacity: 0 } }
```

Give the keyframes a name with the same start too: `@keyframes` names are the same for the whole UI.

The app's sheet gives `.demo` a column layout with padding and gaps, and the classes `row`, `col`, `label` and `hint`; for the widget demos also `widget-card` (a panel), `widget-states` (a row that wraps) and `widget-state` (a label above a widget). The skin's variables (`--rf-fg`, `--rf-muted`, `--rf-panel`, `--rf-line`, `--rf-accent`, `--rf-accent-fg`) follow the skin and its dark or light side.

A demo has no code. Its markup sends actions that the app answers:

| action | what the app does |
|---|---|
| `on-click="toggle"` | toggles the class `on` on the node |
| `on-click="pick"` | puts the class `on` on the node and takes it from its siblings |
| `on-click="scroll:.row-30"` | glides the first node that matches the selector, in the same copy of the demo, into view |
| `on-click="open:layout/tree"` | opens another demo |
| `on-click="toast:info"` | shows a toast: `info`, `success`, `warning` or `error` |
| `on-click="dialog:.save"` | opens the `dialog` that matches the selector, in the same copy of the demo |
| `on-click="menu:.edit-menu"` | opens the `context-menu` that matches, under the node |

A few widgets show app data, so the app fills them when it builds the stage (`apps/showcase/src/widget_demo.rs` and `tree_demo.rs`): every `tree-view` gets a small file system, every `data-grid` a table of orders, a `property-grid` the values of a lamp (its markup names the schema `lamp`), and every `dock` is taken over by a `Dock`.

The demos of the app's parts need code too (`apps/showcase/src/feature_demo.rs`): it loads image and font files, draws the render target, checks forms with rf-app-kit, loads the page of the sandbox demo, writes the accessibility tree as text, keeps the store of the rf-store demo and the in-program server of the rf-net demo. Their markup sends `say:TEXT` (show TEXT in the `.said` text of the copy), `drop.show`, `lang:de`, `a11y.read`, `form:submit`, `sandbox.load`, `store.add`, `store.toggle:KEY`, `store.clear` and `net.get:PATH`. The app's own widget, `dot-rating`, is in `apps/showcase/src/own_widget.rs`.

The CSS does the rest. Rules such as `.switch.on + .body`, `.demo:has(.switch.on) .card` or `.head.on + .body { height: auto }` follow the class, and transitions make the change move:

```html
<box class="demo t-color">
  <button class="switch try" on-click="toggle"><text>Change the colours</text></button>
  <box class="swatch"><text>background-color</text></box>
</box>
```

```css
.t-color .swatch { background-color: var(--rf-panel, #26282d); transition: background-color 700ms ease }
.t-color:has(.switch.on) .swatch { background-color: #e5534b }
```

Mark the main control (or the element to hover) with the class `try`: the tests click it before they look at the picture. In a widget demo it is the widget whose popup the tests open. Do not rely on `id`s in a demo, because the stress switch makes many copies of it. A `splitter` that names an `id` still works on the first copy.

The reduced motion switch calls `ui.set_reduced_motion`, as the system setting does. renderfi does not stop CSS animations and transitions by itself, like a browser. Each demo says in its own CSS what it does with less motion, in an `@media (prefers-reduced-motion: reduce)` block (see [@media](css.md#media)). Stop large motion (slides, bounces, a marquee, parallax, a shake) or turn it into a fade. Let a spinner go on, perhaps slower. The accordion, for example, opens at once and fades its body in:

```css
@media (prefers-reduced-motion: reduce) {
  .t-accordion .body { opacity: 0; transition: opacity 200ms linear }
  .t-accordion .head.on + .body { opacity: 1 }
}
```

A rule in the block must weigh as much as the rule it changes (or more), because it comes later in the sheet.

## Adding a demo

1. Write `apps/showcase/assets/demos/<group>/<name>.css` and `<name>.rfml`. The group is one of the folders in `GROUPS` in `apps/showcase/src/demos.rs`, or a new one you add there.
2. Add a line to `DEMOS` in the same file: `live("<group>/<name>", "Title", "one line about it")`. For a demo that uses CSS that is still being merged, write `waits(..., "the work it needs")` instead: it shows the card until this build has that CSS. A demo of widgets at rest, whose picture does not change by itself, is `still(...)`.
3. Run `cargo test --release -p showcase`. The test `every_demo_runs_without_warnings_and_moves` opens every demo, clicks its `.try` element, steps the clock and fails when the demo gives a CSS warning or its picture does not change over time (a `still` demo only must give no warning). A demo that is not `waits` must work on this build.

A new widget type in rf-widgets needs a demo: the test `every_widget_type_has_a_demo` fails when a type that apps use (its doc does not say "Made by") is in the markup or the CSS of no Widgets or Skinning demo.

The files are in the binary (`build.rs` embeds `assets/` with rf-bundle). While you work on a demo, `RF_ASSETS_DIR=apps/showcase/assets` reads them from the folder instead, and Reset loads your new version.

## The tests

`apps/showcase/tests/showcase.rs` drives the app headless with `rf-testkit`:

- every demo opens, has no CSS warnings, does not panic and changes its picture over time; demos that wait show their card;
- golden frames (`tests/golden`: a text of the stage's nodes and a pixel hash, no PNG files) of the easings, the spinner, the filtered grid and the container queries at fixed times;
- typing into the CSS editor applies the CSS after the pause, shows a warning and a parse error, and Reset puts the demo's CSS back;
- typing in the two editors shows completion lists from the registry, and a pick of the color picker changes the CSS and the stage (`tests/assist.rs`);
- a broken markup edit shows its problem;
- the stress switch makes 200 copies and back;
- with reduced motion the easings demo stands still but the spinners still turn, and the switch makes the easings move again;
- the filter of the list;
- every widget type of rf-widgets is in a demo;
- every skin (and Platform), dark and light, opens every Widgets, Skinning, Input and App parts demo (and the Languages, top layer and icons demos) without a warning;
- a skin switch restyles the app without building the stage again, and prints how long it takes;
- golden frames of the buttons, checkbox, select and retro skin demos in each skin.
- the demos of the app's parts work: a form sent empty marks its fields, the accessibility tree is shown, the sandbox drops an action its policy does not list, a store write moves a row, the language switches and comes back, the own widget sends its action, the render target is made, and the in-program server answers;
- every demo has its two files, and every file belongs to a demo.

Run them with `cargo test --release -p showcase`. After a change that is meant to change the golden frames, run them with `RF_BLESS=1` once to store the new ones.
