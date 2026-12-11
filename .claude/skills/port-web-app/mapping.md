# What a web app's parts become

The parity matrix [docs/parity.md](../../../docs/parity.md) has the full lists with a proof for each row. This page is the short form for a port.

## React

| React | renderfi | read |
|---|---|---|
| a component | a markup `<component>` with `props`: no node of its own, and the web's CSS styles its inside | [components.md](../../../docs/guide/components.md), [the table of a port](../../../docs/guide/porting-from-the-web.md#components) |
| a prop that is an object, an array | a prop of kind `record`, `list`: the use gives a path (`task={item}`) | [components.md](../../../docs/guide/components.md#props-are-the-callers-expressions) |
| `className`, `style`, `...rest` on the root | nothing: these attributes of a use go to the root element | [components.md](../../../docs/guide/components.md#class-style-and-other-attributes) |
| a callback prop (`onToggle`) | an action of the component (`actions="toggle"`, sent with `on-click="@toggle"`, named by the use with `on-toggle=`) | [components.md](../../../docs/guide/components.md#actions-the-caller-names) |
| `children`, named children | `<slot>`, `<slot name="..">` | [components.md](../../../docs/guide/components.md#children-and-slots) |
| `useState` in one component | a signal of the page, given as a `bind` prop; or `state=` of a `scoped` component | [state.md](../../../docs/guide/state.md#state-of-a-component) |
| `useState` shared, a store (redux, zustand) | signals by path; code writes them with `ui.set_data` and `ui.set_list` | [state.md](../../../docs/guide/state.md), the region `state` of `crates/renderfi/examples/guide_port.rs` |
| `useMemo`, `useCallback`, dependency arrays | delete them: write the expression, or `ui.set_computed` | [state.md](../../../docs/guide/state.md#derived-values-and-computed-signals) |
| `useEffect` that sets state from other state | delete it: a derived value (an expression, a computed signal) | [state.md](../../../docs/guide/state.md#watches-work-outside-the-ui) |
| `useEffect` that does I/O | a watch (`ui.watch`), or the action that caused the change | [state.md](../../../docs/guide/state.md#watches-work-outside-the-ui) |
| a render | nothing: a write of a signal changes its readers | [state.md](../../../docs/guide/state.md#reading-and-writing) |
| JSX expressions (`{a ? b : c}`, `{n + 1}`, `{list.length}`) | the same in braces (a strict subset of JavaScript) | [state.md](../../../docs/guide/state.md#expressions) |
| `list.map(item => <Row key=.. />)` | `<repeat each={list}>` with `Row::new(key)` | [state.md](../../../docs/guide/state.md#lists) |
| a controlled input (`value`, `onChange`) | `text={bind path}` | [state.md](../../../docs/guide/state.md#two-way-binding) |
| `className={clsx(...)}`, `style={{'--x': v}}` | `class={["a", cond && "b"]}`, `--x={v}` | [state.md](../../../docs/guide/state.md#expressions) |
| `useInView` (react-intersection-observer), `<InView>`, `triggerOnce`, `rootMargin` | `in-view={bind path}` on the node, with `intersect-once`, `intersect-margin`, `intersect-root`; `on-intersect="name"` for an action | [observers.md](../../../docs/guide/observers.md) |
| `useMeasure` (react-use-measure), `useResizeObserver`, a `ResizeObserver` in an effect | `content-width={bind path}`, `content-height={bind path}`; `on-resize="name"` for an action. The value is in the signal in the same frame | [observers.md](../../../docs/guide/observers.md#a-layout-by-the-nodes-own-width) |
| infinite scroll with a sentinel | `on-intersect="feed.more"` on a node after the `repeat`; the app adds rows | [observers.md](../../../docs/guide/observers.md#porting-from-react) |
| a long list (react-window `FixedSizeList`) | `<repeat item-size="..">` in a scroll box | [virtual-lists.md](../../../docs/guide/virtual-lists.md) |
| rows of any height (react-window `VariableSizeList`, TanStack Virtual with `measureElement`, react-virtuoso) | `<repeat virtual estimate-size="..">`: rows are measured by themselves; `scroll_to_index`, `on-range` | [virtual-lists.md](../../../docs/guide/virtual-lists.md#the-attributes) |
| infinite loading (`endReached`, an IntersectionObserver sentinel at the end) | `on-end-reached` on the virtual `repeat`, then `splice_list` at the end | [virtual-lists.md](../../../docs/guide/virtual-lists.md#rows-of-any-height-and-more-at-the-end) |
| a chat (react-virtuoso `followOutput`, `firstItemIndex`, `startReached`) | `stick-to-end`, `on-start-reached`; prepending keeps the view by itself | [virtual-lists.md](../../../docs/guide/virtual-lists.md#a-chat) |
| a virtual grid (`FixedSizeGrid`, TanStack `lanes`) | `lanes` or `lane-size` on the virtual `repeat`; a wide table: the data-grid | [virtual-lists.md](../../../docs/guide/virtual-lists.md#a-grid) |
| sticky group headers (`GroupedVirtuoso`) | `sticky-field` | [virtual-lists.md](../../../docs/guide/virtual-lists.md#the-attributes) |
| `onClick={() => ...}` | `on-click="name"`; the app handles the action | [markup.md](../../../docs/guide/markup.md#events-and-actions) |
| `useEffect` that loads data (with an `AbortController` that aborts at unmount) | no effects with dependency lists: start the request where its reason happens (an action, `router.take_navigations()`), give it `router.signal()` or `ui.scope(node)`, and write loading, error and data signals from the task's message (or start it from a watch) | [async.md](../../../docs/guide/async.md#porting-react-data-fetching) |
| React Query, SWR (`useQuery`, `useMutation`, `useInfiniteQuery`, `queryClient.invalidateQueries`, `setQueryData`, a persisted cache) | rf-query: one call per hook with the same options (`client.use_query(path, Query::new(key, fetcher).stale_time(..))`); the result is signals under the path (`{todos.isPending}`, `<repeat each={todos.data}>`). Do not write the cache by hand | [howto-query.md](../../../docs/guide/howto-query.md) |
| `useRef` to a DOM node | `ui.find(id)` gives the node | [markup.md](../../../docs/guide/markup.md#the-same-tree-in-code) |
| a conditional (`cond && <X/>`) | `<show when={cond}>` | [state.md](../../../docs/guide/state.md#parts-that-are-there-or-not) |
| a node that animates in when it mounts | `@starting-style` with a `transition` | [css.md](../../../docs/guide/css.md#starting-style) |
| a node that animates out before it unmounts | `:exiting` rules; `<show>` and `<repeat>` remove their nodes this way, code uses `ui.remove(node)` | [css.md](../../../docs/guide/css.md#exit-motion-of-removed-nodes) |
| a context | a shared signal path or a prop of kind `bind`; `env.dark`, `env.width`, `env.locale`, `env.language`, `env.visible`, `env.focused`, `env.online` for the system | [state.md](../../../docs/guide/state.md#the-environment) |
| a context for the theme | CSS variables on `:root`, one stylesheet per theme | [themes-and-languages.md](../../../docs/guide/themes-and-languages.md) |
| a portal for a dialog or a menu | the `dialog`, menu and tooltip widgets | [widgets.md](../../../docs/guide/widgets.md#dialog) |
| `dialog.showModal()` and a `dialog::backdrop { ... }` rule | the `dialog` widget with `modal`; the same `dialog::backdrop` rule styles its backdrop | [css.md](../../../docs/guide/css.md#more-pseudo-elements-and-pseudo-classes) |
| React Router: `<Routes>`, `<Route path element>`, nested routes, `<Outlet/>`, `index`, `path="*"` | rf-router: `<routes>`, `<route path>` with the page's markup inside (or `component=`, or `src=` for a lazy page), `<outlet/>`, `index`, `path="*"`, `redirect=` | [navigation.md](../../../docs/guide/navigation.md#porting-react-router) |
| `<Link to>`, `<NavLink>`, `useNavigate`, `navigate(-1)` | `<nav-link to>` (class `active`), `<a href>` of the HTML preset, `router.navigate`, `on-click="router:back"`; give the router the app's actions and input | [navigation.md](../../../docs/guide/navigation.md#links) |
| `useParams`, `useSearchParams`, `useLocation` | the data paths `route.params.<name>`, `route.query.<key>`, `route.url` in markup; `router.param` in code | [navigation.md](../../../docs/guide/navigation.md#params-and-the-query) |
| `<ScrollRestoration/>`, focus after a navigation | built into the router | [navigation.md](../../../docs/guide/navigation.md#scroll-and-focus) |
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

## Effects that only renderfi has

| web | renderfi | read |
|---|---|---|
| Apple's Liquid Glass built from `backdrop-filter: url(#filter)` with an SVG displacement map, inset shadows for the edge light, and script for a light that moves | the same: renderfi draws SVG filters in `backdrop-filter` (`feDisplacementMap`, `feSpecularLighting`), and inset shadows. Keep `backdrop-filter: blur() saturate()` | [css.md](../../../docs/guide/css.md#effects) |
| an SVG "goo" filter that melts buttons together | the same SVG filter: `filter: url(#goo)` | [css.md](../../../docs/guide/css.md#effects) |

## Platform calls

| web | renderfi | read |
|---|---|---|
| `fetch`, axios | `rf_net::Client`, `Request` | [networking.md](../../../docs/guide/networking.md#porting-fetch-and-axios) |
| `fetch(url, { cache: "no-store" })`, the browser's HTTP cache, kept connections | `Request::cache(CacheMode::NoStore)` and the other modes; the HTTP cache and kept connections work by themselves; `rf_http::cache::enable_disk("my-app")` at the start keeps pictures over restarts; `client.forget_account(..)` at sign-out | [networking.md](../../../docs/guide/networking.md#connections-and-the-cache) |
| `AbortController`, `AbortSignal`, `AbortSignal.timeout`, `AbortSignal.any` | `CancelToken` (`cancel`, `with_timeout`, `child`, `any`), `Request::signal(&token)`, `exec.spawn_in(&token, ..)`; in C `rfCreateCancelGroup` and `RfFetchInfo.cancelGroup` | [async.md](../../../docs/guide/async.md) |
| the History API, `location`, `popstate` | rf-router's history: `router.back`, `router.location()`; on the web the browser's own (`Router::browser`) | [navigation.md](../../../docs/guide/navigation.md#the-web) |
| `WebSocket` | `client.websocket(url)` | [networking.md](../../../docs/guide/networking.md#websockets) |
| `EventSource` | `client.event_source(url)` | [networking.md](../../../docs/guide/networking.md#server-sent-events) |
| `localStorage` | `rf_net::Storage::open("my-app")`: `get_item`, `set_item`, `remove_item` | [networking.md](../../../docs/guide/networking.md#storage) |
| `sessionStorage` | a map in your state | |
| `document.visibilityState`, `document.hidden`, `visibilitychange`; `usePageVisibility` | `env.visible` in markup; `Event::Lifecycle` with `Lifecycle::Shown` and `Hidden` in the loop. A hidden window stops drawing and animating by itself: delete code that pauses animations or `requestAnimationFrame` loops while hidden | [app-lifecycle.md](../../../docs/guide/app-lifecycle.md#a-hidden-window-rests) |
| `freeze`, `resume`, `pagehide`, `pageshow` | `Lifecycle::Freeze` and `Resume` (system sleep and wake); `QuitRequested` for a `pagehide` that saves | [app-lifecycle.md](../../../docs/guide/app-lifecycle.md#the-events) |
| `beforeunload` with `preventDefault` ("you have unsaved changes") | `Lifecycle::QuitRequested`: save there; `platform.set_prevent_quit(dirty)` for the warning | [app-lifecycle.md](../../../docs/guide/app-lifecycle.md#before-the-app-quits) |
| `navigator.onLine`, `online`, `offline`; `useOnline` | `env.online` in markup; `Lifecycle::Online` and `Offline`; `platform.online()` | [app-lifecycle.md](../../../docs/guide/app-lifecycle.md#the-events) |
| `document.hasFocus()`, `window` `focus` and `blur` | `env.focused`; `Event::Focused` | [app-lifecycle.md](../../../docs/guide/app-lifecycle.md#the-events) |
| a layout (panel sizes, open tabs, react-resizable-panels `autoSaveId`, a window size) kept in `localStorage` | `rf_app::SavedState`: `set_dock` with `Dock::save`, `restore_window` and `observe` for the window, autosave | [app-lifecycle.md](../../../docs/guide/app-lifecycle.md#window-places-and-dock-layouts) |
| IndexedDB | not in renderfi (a store crate, rf-store, is planned): use files of your own and write a gap | |
| the clipboard | text fields do it; other formats through the window | [app-loop.md](../../../docs/guide/app-loop.md#clipboard) |
| a file input, a file dialog | `rf-services`, or `HtmlFiles` of rf-app for `<input type="file">` | [app-loop.md](../../../docs/guide/app-loop.md#desktop-services) |
| drag and drop of files | `on-drop` with `drop-accept` | [app-loop.md](../../../docs/guide/app-loop.md#drag-and-drop) |
| HTML5 drag and drop, dnd-kit, react-beautiful-dnd | `draggable` with `drag-data` and the same `on-drop` targets; lists that reorder: `sortable` of rf-widgets | [markup.md](../../../docs/guide/markup.md#drag-and-drop-inside-the-app), [widgets.md](../../../docs/guide/widgets.md#sortable) |
| use-gesture, pointer events, `setPointerCapture`, `touch-action` | `on-pan` (with the speed), `on-swipe`, `on-tap`, `on-long-press`, `on-pinch`, `gesture-axis`; `ui.set_pointer_capture`; CSS `touch-action` | [markup.md](../../../docs/guide/markup.md#gestures) |
| touch handlers (`ontouchstart`, `pointerType === "touch"`), mobile scroll, `@media (hover: none)` hover fixes | nothing to port: fingers scroll, fling, tap, long-press and pinch as in a phone's browser, and `:hover` does not stick. Keep `touch-action: none` on drawing surfaces; use `on-pinch` for zoom | [markup.md](../../../docs/guide/markup.md#touch-and-pens) |
| framer-motion and react-spring values (`useSpring`, `animate` with inertia) | `ui.set_motion` with a spring, a decay or a snap of a node's offset, scale, turn or opacity | [markup.md](../../../docs/guide/markup.md#motion-values) |
| `requestAnimationFrame` | CSS transitions and keyframes first; else the frame clock | [app-loop.md](../../../docs/guide/app-loop.md#the-frame-clock) |
| `ResizeObserver`, `IntersectionObserver` (root, rootMargin, threshold) | `ui.create_observer(&ObserverInfo { kind, .. })`, `ui.observe`, `ui.take_observer_entries()`; in C `rfCreateObserver`, `rfNextObserverEntry` | [observers.md](../../../docs/guide/observers.md#in-code) |
| `<img loading="lazy">` | `<image loading="lazy">` (`<img>` with the HTML preset) | [observers.md](../../../docs/guide/observers.md#lazy-content-build-a-row-when-it-comes-near) |
| `getBoundingClientRect` | `ui.layout(node)` | [scrolling.md](../../../docs/guide/scrolling.md#scrolling-from-code) |
| `ctx.measureText(text)`, a hidden span measured for a fitted title or a canvas label | `ui.measure_text(&MeasureTextInfo { text, style: "600 32px sans-serif", .. })`: width, height, lines, baseline, the same numbers as a span with that style, no layout pass (C: `rfMeasureText`, bindings: `ui.styles.measureText`) | [css.md](../../../docs/guide/css.md#measuring-text-in-code) |
| `scrollIntoView`, `scrollTo` | `ui.scroll_into_view`, `ui.scroll_to` | [scrolling.md](../../../docs/guide/scrolling.md#scrolling-from-code) |
| `matchMedia("(prefers-color-scheme: dark)")` | `@media` in CSS; `ui.set_preferred_color_scheme` to choose | [css.md](../../../docs/guide/css.md#media) |
| `useMediaQuery("(max-width: 600px)")`, `window.matchMedia(q).matches` with a `change` listener, a `useIsMobile` hook | a media signal: `ui.set_media_signal("phone", "(width < 600px)")` once at the start, then `<show when={media.phone}>` or `class={media.phone ? "compact" : ""}` in the markup: no state and no listener in code. Code reads `ui.data("media.phone")`; a watch on `media.phone` is the `change` event. Layout that only changes styles stays `@media` in CSS. In the QuickJS host `window.matchMedia` works as it is | [css.md](../../../docs/guide/css.md#in-code-matchmedia-and-media-signals) |
| `Intl.NumberFormat`, `toLocaleString()`, `toFixed` for money | `formatNumber(x, {style: "currency", currency: "EUR"})` in the markup, with the same options | [locale-formatting.md](../../../docs/guide/locale-formatting.md#in-markup) |
| `Intl.DateTimeFormat`, `toLocaleDateString()`, `formatRange` | `formatDate(d, {dateStyle: "medium", timeZone: "..."})`, `formatDateRange(a, b, {...})`; `d` is ms since 1970 or ISO text | [locale-formatting.md](../../../docs/guide/locale-formatting.md#in-markup) |
| `Intl.RelativeTimeFormat`, `Intl.PluralRules`, `Intl.ListFormat` | `relativeTime(-3, "day", {numeric: "auto"})`, `plural(n, {one: "# item", other: "# items"})`, `formatList(list, "field")` | [locale-formatting.md](../../../docs/guide/locale-formatting.md) |
| date-fns, dayjs, moment (`format`, `fromNow`, time zones) | `formatDate` with a style or the parts; `relativeTime` with a difference computed in code; `{timeZone: ...}`. A fixed pattern string has no Intl form: pick the parts | [locale-formatting.md](../../../docs/guide/locale-formatting.md#from-date-fns-dayjs-and-moment) |
| react-i18next, i18next (`t`, plurals with `count`), `navigator.language` | one `lang/<code>.lang` file per resource file: flatten the nested JSON to dotted keys (`menu.file = File`); `t("key")` is `text-key="key"` (also `label-key`, `placeholder-key`, `tooltip-key`); `{{name}}` is `{name}` with `text-args="name=.."`; `key_one`, `key_other` are `key.one`, `key.other` with `text-args="count=.."`; `i18n.changeLanguage("de")` is `env.language = "de"` or `ui.use_language`; `fallbackLng` is the markup's own text. The UI picks the table that matches the system's languages; the widgets' own words (OK, Cancel, Today, the edit menu, month names) follow it by themselves, so port only the app's texts; `env.locale`, `ui.set_locale` | [themes-and-languages.md](../../../docs/guide/themes-and-languages.md#languages), [locale-formatting.md](../../../docs/guide/locale-formatting.md#the-locale-of-the-ui) |
| a Web Worker | a thread; it sends changes with `ui.data_sender()` or `ui.remote()` | [app-loop.md](../../../docs/guide/app-loop.md#threads) |
| `<canvas>` drawing | the `canvas` node with a `Drawing`, or a native widget | [drawing.md](../../../docs/guide/drawing.md#canvas) |

## The browser's objects in a binding

A port in C++, Python, Swift or AngelScript finds the API in objects like the browser's ([c-and-bindings.md](../../../docs/guide/c-and-bindings.md#objects)). Python writes the names in snake_case.

| web | binding |
|---|---|
| `document.querySelector`, `getElementById`, `createElement` | `ui.querySelector(sel)`, `ui.getNodeById(id)`, `ui.createNode(info)` |
| an `Element`: `setAttribute`, `style`, `getBoundingClientRect`, `appendChild`, `textContent`, `focus` | a `Node`: `node.set(name, value)`, `node.setStyle(css)`, `node.layout()`, `node.appendChild(child)`, `node.textContent()`, `node.focus()` |
| `element.scrollTo`, `scrollIntoView` | `node.scroll.to(...)`, `node.scroll.intoView(...)` |
| `document.styleSheets`, `matchMedia`, `measureText` | `ui.styles` (`ui.styles.matchMedia(q)`, `ui.styles.setMediaSignal({name, query})`, `ui.styles.measureText({text, style})`) |
| `fetch`, `WebSocket`, `AbortController` | `ui.net` |
| `localStorage` | `ui.storage` |
| `location`, `history` | `ui.router` |
| `Intl` | `ui.locale` |
| `ResizeObserver`, `IntersectionObserver` | `ui.observers` |
| `document.startViewTransition`, `element.animate` | `ui.motion` |
| `setTimeout` | `ui.setTimer(name, ms, repeat)` |
| `window` (size, title, clipboard) | `Window` |

## Rich text editors (Lexical, Slate, TipTap, ProseMirror)

| web | renderfi | read |
|---|---|---|
| `<div contenteditable>`, `plaintext-only` | `contenteditable="true"`, `contenteditable="plaintext-only"`; the content is blocks of styled text made into real nodes (`p`, `h2`, `ul`, `li`, `strong` ...) | [rich-text.md](../../../docs/guide/rich-text.md) |
| `editor.getHTML()`, `setContent`, a controlled editor value | the `markup` property, `markup={bind path}`, `TextCommand::SetMarkup` | [rich-text.md](../../../docs/guide/rich-text.md#the-markup) |
| `execCommand`, `editor.chain().focus().toggleBold().run()`, Lexical commands | `ui.text_edit(&TextEditInfo { command, .. })`, then `ui.focus(...)` | [rich-text.md](../../../docs/guide/rich-text.md#commands-and-the-toolbar) |
| `editor.isActive('bold')`, `queryCommandState` | `ui.text_format(None)` | [rich-text.md](../../../docs/guide/rich-text.md#commands-and-the-toolbar) |
| `beforeinput` + `preventDefault`, `input`, `selectionchange` | `ui.set_before_input` (false cancels), `on-input`, `on-selectionchange` | [rich-text.md](../../../docs/guide/rich-text.md#beforeinput-cancel-an-edit) |
| `window.getSelection()`, `setBaseAndExtent` | `ui.editable_selection`, `ui.select_in_editable` | [rich-text.md](../../../docs/guide/rich-text.md#the-selection-api) |

What ports directly: the StarterKit schema (paragraph, heading, blockquote, lists, bold, italic, strike, code, link), the keys, undo, paste of HTML, the toolbar. What needs adapting: node views and decorators (images, mentions, tables, embeds), collaborative editing, and editors that keep their own model (Slate): either use renderfi's model and commands, or cancel every edit in the beforeinput callback and write the app's model back with `markup`. Record each adapted part in `PORTING_GAPS.md`.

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
