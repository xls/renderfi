# What a web app's parts become

The parity matrix [docs/parity.md](../../../docs/parity.md) has the full lists with a proof for each row. This page is the short form for a port.

## React

| React | renderfi | read |
|---|---|---|
| a component that shows props | a markup `<component>` with `props` | [components.md](../../../docs/guide/components.md) |
| a callback prop (`onToggle`) | an action of the component (`actions="toggle"`, sent with `on-click="@toggle"`) | [components.md](../../../docs/guide/components.md#actions) |
| `children`, named children | `<slot>`, `<slot name="..">` | [components.md](../../../docs/guide/components.md#slots) |
| `useState`, a store (redux, zustand) | fields of your own struct; `show` sets the data | the region `state` of `crates/renderfi/examples/guide_port.rs` |
| a render | `ui.set_data(path, value)` and `ui.set_list(path, rows)`: only bound properties change | [markup.md](../../../docs/guide/markup.md#data-binding) |
| `list.map(item => <Row key=.. />)` | `<repeat each={list}>` with `Row::new(key)` | [markup.md](../../../docs/guide/markup.md#data-binding) |
| a long list (react-window) | `<repeat row-height="..">` in a scroll box, or the data-grid | [cookbook.md](../../../docs/guide/cookbook.md#a-very-long-list) |
| `onClick={() => ...}` | `on-click="name"`; the app handles the action | [markup.md](../../../docs/guide/markup.md#events-and-actions) |
| `useEffect` that loads data | start a request when the screen is shown; the answer comes back on the UI thread | [networking.md](../../../docs/guide/networking.md#requests-in-the-event-loop) |
| `useRef` to a DOM node | `ui.find(id)` gives the node | [markup.md](../../../docs/guide/markup.md#the-same-tree-in-code) |
| a conditional (`cond && <X/>`) | a class or the `hidden` attribute from data, or add and remove the node in code | [markup.md](../../../docs/guide/markup.md#data-binding) |
| a node that animates in when it mounts | `@starting-style` with a `transition` | [css.md](../../../docs/guide/css.md#starting-style) |
| a node that animates out before it unmounts | `ui.remove(node)` and `:exiting` rules; `<repeat>` rows leave this way | [css.md](../../../docs/guide/css.md#exit-motion-of-removed-nodes) |
| a context for the theme | CSS variables on `:root`, one stylesheet per theme | [themes-and-languages.md](../../../docs/guide/themes-and-languages.md) |
| a portal for a dialog or a menu | the `dialog`, menu and tooltip widgets | [widgets.md](../../../docs/guide/widgets.md#dialog) |
| a router | not in renderfi: keep the screen in your state and show one screen box. Write a gap when the app needs history | [parity.md](../../../docs/parity.md) |
| react-hook-form, validation | rf-app-kit forms | [app-kit.md](../../../docs/guide/app-kit.md#form-validation) |
| a UI kit (Radix, MUI) | rf-widgets | [widgets.md](../../../docs/guide/widgets.md) |

## Motion libraries

| web | renderfi | read |
|---|---|---|
| Framer Motion `initial` / `animate` on mount | `@starting-style { .x { opacity: 0 } }` and `.x { transition: opacity 200ms }` | [css.md](../../../docs/guide/css.md#starting-style) |
| Framer Motion `<AnimatePresence>` with `exit={{ opacity: 0 }}` | `ui.remove(node)`; `.x:exiting { opacity: 0 }` with a transition, or an `animation` that ends | [css.md](../../../docs/guide/css.md#exit-motion-of-removed-nodes) |
| `AnimatePresence mode="popLayout"` | `.x:exiting { position: absolute }`, and `transition: layout` on the others | [css.md](../../../docs/guide/css.md#exit-motion-of-removed-nodes) |
| Framer Motion `layout` on list items | `transition: layout 300ms ease` (the box glides; its size does not scale) | [css.md](../../../docs/guide/css.md#layout-glides) |
| Framer Motion `layoutId` (a shared element that morphs) | the same `view-transition-name` before and after, and the change inside `ui.start_view_transition` | [css.md](../../../docs/guide/css.md#view-transitions) |
| React Transition Group `CSSTransition` (`-enter`, `-enter-active`, `-exit-active`) | enter: `@starting-style`; exit: `:exiting`; the `timeout` is the transition's duration | [css.md](../../../docs/guide/css.md#transitions) |
| `display: none` with `transition-behavior: allow-discrete`, popovers with `overlay` | the same | [css.md](../../../docs/guide/css.md#exit-with-allow-discrete) |
| `document.startViewTransition(() => update())`, `::view-transition-old(root)` | `ui.start_view_transition(\|ui\| update(ui))`, the same pseudo-elements | [css.md](../../../docs/guide/css.md#view-transitions) |
| `useReducedMotion`, `@media (prefers-reduced-motion)` | `@media (prefers-reduced-motion: reduce)`; view transitions and glides follow the setting by themselves | [css.md](../../../docs/guide/css.md#media) |

## Platform calls

| web | renderfi | read |
|---|---|---|
| `fetch`, axios, `AbortController` | `rf_net::Client`, `Request`, `abort_handle()` | [networking.md](../../../docs/guide/networking.md#porting-fetch-and-axios) |
| `WebSocket` | `client.websocket(url)` | [networking.md](../../../docs/guide/networking.md#websockets) |
| `EventSource` | `client.event_source(url)` | [networking.md](../../../docs/guide/networking.md#server-sent-events) |
| `localStorage` | `rf_net::Storage::open("my-app")`: `get_item`, `set_item`, `remove_item` | [networking.md](../../../docs/guide/networking.md#storage) |
| `sessionStorage` | a map in your state | |
| IndexedDB | not in renderfi (a store crate, rf-store, is planned): use files of your own and write a gap | |
| the clipboard | text fields do it; other formats through the window | [app-loop.md](../../../docs/guide/app-loop.md#clipboard) |
| a file input, a file dialog | `rf-services`, or `HtmlFiles` of rf-app for `<input type="file">` | [app-loop.md](../../../docs/guide/app-loop.md#desktop-services) |
| drag and drop of files | `on-drop` with `drop-accept` | [app-loop.md](../../../docs/guide/app-loop.md#drag-and-drop) |
| HTML5 drag and drop, dnd-kit, react-beautiful-dnd | `draggable` with `drag-data` and the same `on-drop` targets; lists that reorder: `sortable` of rf-widgets | [markup.md](../../../docs/guide/markup.md#drag-and-drop-inside-the-app), [widgets.md](../../../docs/guide/widgets.md#sortable) |
| use-gesture, pointer events, `setPointerCapture`, `touch-action` | `on-pan` (with the speed), `on-swipe`, `on-tap`, `on-long-press`, `on-pinch`, `gesture-axis`; `ui.set_pointer_capture`; CSS `touch-action` | [markup.md](../../../docs/guide/markup.md#gestures) |
| framer-motion and react-spring values (`useSpring`, `animate` with inertia) | `ui.set_motion` with a spring, a decay or a snap of a node's offset, scale, turn or opacity | [markup.md](../../../docs/guide/markup.md#motion-values) |
| `requestAnimationFrame` | CSS transitions and keyframes first; else the frame clock | [app-loop.md](../../../docs/guide/app-loop.md#the-frame-clock) |
| `getBoundingClientRect` | `ui.layout(node)` | [scrolling.md](../../../docs/guide/scrolling.md#scrolling-from-code) |
| `scrollIntoView`, `scrollTo` | `ui.scroll_into_view`, `ui.scroll_to` | [scrolling.md](../../../docs/guide/scrolling.md#scrolling-from-code) |
| `matchMedia("(prefers-color-scheme: dark)")` | `@media` in CSS; `ui.set_preferred_color_scheme` to choose | [css.md](../../../docs/guide/css.md#media) |
| a Web Worker | a thread; it sends changes with `ui.data_sender()` or `ui.remote()` | [app-loop.md](../../../docs/guide/app-loop.md#threads) |
| `<canvas>` drawing | the `canvas` node with a `Drawing`, or a native widget | [drawing.md](../../../docs/guide/drawing.md#canvas) |

The network example is `examples/net_demo/src/lib.rs`: a list from a JSON API, a form that posts, a live WebSocket feed. Its test, `examples/net_demo/tests/demo.rs`, runs it with no window.

## Commands on Windows

The cargo commands are the same in PowerShell and cmd. The shell scripts have twins:

```bat
scripts\bootstrap.cmd
cargo run --release -p renderfi --example guide_port
cargo run --release -p net-demo
```

```powershell
scripts\bootstrap.ps1
$env:RF_TOOLS = "1"; cargo run --release -p showcase
```

In PowerShell set a variable with `$env:NAME = "value"` before the command. In cmd use `set NAME=value`.
