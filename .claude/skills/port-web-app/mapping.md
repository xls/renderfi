# What a web app's parts become

The parity matrix [docs/parity.md](../../../docs/parity.md) has the full lists with a proof for each row. This page is the short form for a port.

## React

| React | renderfi | read |
|---|---|---|
| a component that shows props | a markup `<component>` with `props` | [components.md](../../../docs/guide/components.md) |
| a callback prop (`onToggle`) | an action of the component (`actions="toggle"`, sent with `on-click="@toggle"`) | [components.md](../../../docs/guide/components.md#actions) |
| `children`, named children | `<slot>`, `<slot name="..">` | [components.md](../../../docs/guide/components.md#slots) |
| `useState` in one component | `state=` of the component | [state.md](../../../docs/guide/state.md#state-of-a-component) |
| `useState` shared, a store (redux, zustand) | signals by path; code writes them with `ui.set_data` and `ui.set_list` | [state.md](../../../docs/guide/state.md), the region `state` of `crates/renderfi/examples/guide_port.rs` |
| `useMemo`, `useCallback`, dependency arrays | delete them: write the expression, or `ui.set_computed` | [state.md](../../../docs/guide/state.md#derived-values-and-computed-signals) |
| `useEffect` that sets state from other state | delete it: a derived value (an expression, a computed signal) | [state.md](../../../docs/guide/state.md#watches-work-outside-the-ui) |
| `useEffect` that does I/O | a watch (`ui.watch`), or the action that caused the change | [state.md](../../../docs/guide/state.md#watches-work-outside-the-ui) |
| a render | nothing: a write of a signal changes its readers | [state.md](../../../docs/guide/state.md#reading-and-writing) |
| JSX expressions (`{a ? b : c}`, `{n + 1}`, `{list.length}`) | the same in braces (a strict subset of JavaScript) | [state.md](../../../docs/guide/state.md#expressions) |
| `list.map(item => <Row key=.. />)` | `<repeat each={list}>` with `Row::new(key)` | [state.md](../../../docs/guide/state.md#lists) |
| a controlled input (`value`, `onChange`) | `text={bind path}` | [state.md](../../../docs/guide/state.md#two-way-binding) |
| `className={clsx(...)}`, `style={{'--x': v}}` | `class={["a", cond && "b"]}`, `--x={v}` | [state.md](../../../docs/guide/state.md#expressions) |
| a long list (react-window) | `<repeat row-height="..">` in a scroll box, or the data-grid | [cookbook.md](../../../docs/guide/cookbook.md#a-very-long-list) |
| `onClick={() => ...}` | `on-click="name"`; the app handles the action | [markup.md](../../../docs/guide/markup.md#events-and-actions) |
| `useEffect` that loads data (with an `AbortController` that aborts at unmount) | no effects with dependency lists: start the request where its reason happens (an action, `router.take_navigations()`), give it `router.signal()` or `ui.scope(node)`, and write loading, error and data signals from the task's message (or start it from a watch) | [async.md](../../../docs/guide/async.md#porting-react-data-fetching) |
| React Query, SWR (loading, error, retry, stale data) | the same pattern with three signals; a retry loop in the task; keep the old data while it reloads. No shared cache: write a gap when the app needs one | [async.md](../../../docs/guide/async.md#porting-react-data-fetching) |
| `useRef` to a DOM node | `ui.find(id)` gives the node | [markup.md](../../../docs/guide/markup.md#the-same-tree-in-code) |
| a conditional (`cond && <X/>`) | `<show when={cond}>` | [state.md](../../../docs/guide/state.md#parts-that-are-there-or-not) |
| a context | a shared signal path or a prop of kind `bind`; `env.dark`, `env.width`, `env.locale`, `env.language` for the system | [state.md](../../../docs/guide/state.md#the-environment) |
| a context for the theme | CSS variables on `:root`, one stylesheet per theme | [themes-and-languages.md](../../../docs/guide/themes-and-languages.md) |
| a portal for a dialog or a menu | the `dialog`, menu and tooltip widgets | [widgets.md](../../../docs/guide/widgets.md#dialog) |
| React Router: `<Routes>`, `<Route path element>`, nested routes, `<Outlet/>`, `index`, `path="*"` | rf-router: `<routes>`, `<route path>` with the page's markup inside (or `component=`, or `src=` for a lazy page), `<outlet/>`, `index`, `path="*"`, `redirect=` | [navigation.md](../../../docs/guide/navigation.md#porting-react-router) |
| `<Link to>`, `<NavLink>`, `useNavigate`, `navigate(-1)` | `<nav-link to>` (class `active`), `<a href>` of the HTML preset, `router.navigate`, `on-click="router:back"`; give the router the app's actions and input | [navigation.md](../../../docs/guide/navigation.md#links) |
| `useParams`, `useSearchParams`, `useLocation` | the data paths `route.params.<name>`, `route.query.<key>`, `route.url` in markup; `router.param` in code | [navigation.md](../../../docs/guide/navigation.md#params-and-the-query) |
| `<ScrollRestoration/>`, focus after a navigation | built into the router | [navigation.md](../../../docs/guide/navigation.md#scroll-and-focus) |
| react-hook-form, validation | rf-app-kit forms | [app-kit.md](../../../docs/guide/app-kit.md#form-validation) |
| a UI kit (Radix, MUI) | rf-widgets | [widgets.md](../../../docs/guide/widgets.md) |

## Platform calls

| web | renderfi | read |
|---|---|---|
| `fetch`, axios | `rf_net::Client`, `Request` | [networking.md](../../../docs/guide/networking.md#porting-fetch-and-axios) |
| `AbortController`, `AbortSignal`, `AbortSignal.timeout`, `AbortSignal.any` | `CancelToken` (`cancel`, `with_timeout`, `child`, `any`), `Request::signal(&token)`, `exec.spawn_in(&token, ..)`; in C `rfCreateCancelGroup` and `RfFetchInfo.cancelGroup` | [async.md](../../../docs/guide/async.md) |
| the History API, `location`, `popstate` | rf-router's history: `router.back`, `router.location()`; on the web the browser's own (`Router::browser`) | [navigation.md](../../../docs/guide/navigation.md#the-web) |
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
| `Intl.NumberFormat`, `toLocaleString()`, `toFixed` for money | `formatNumber(x, {style: "currency", currency: "EUR"})` in the markup, with the same options | [locale-formatting.md](../../../docs/guide/locale-formatting.md#in-markup) |
| `Intl.DateTimeFormat`, `toLocaleDateString()`, `formatRange` | `formatDate(d, {dateStyle: "medium", timeZone: "..."})`, `formatDateRange(a, b, {...})`; `d` is ms since 1970 or ISO text | [locale-formatting.md](../../../docs/guide/locale-formatting.md#in-markup) |
| `Intl.RelativeTimeFormat`, `Intl.PluralRules`, `Intl.ListFormat` | `relativeTime(-3, "day", {numeric: "auto"})`, `plural(n, {one: "# item", other: "# items"})`, `formatList(list, "field")` | [locale-formatting.md](../../../docs/guide/locale-formatting.md) |
| date-fns, dayjs, moment (`format`, `fromNow`, time zones) | `formatDate` with a style or the parts; `relativeTime` with a difference computed in code; `{timeZone: ...}`. A fixed pattern string has no Intl form: pick the parts | [locale-formatting.md](../../../docs/guide/locale-formatting.md#from-date-fns-dayjs-and-moment) |
| react-i18next, i18next (`t`, plurals with `count`), `navigator.language` | language files with `text-key`; plurals as `key.one`, `key.other` and `text-args="count=.."`; the UI picks the table that matches the system's languages; `env.locale`, `ui.set_locale` | [themes-and-languages.md](../../../docs/guide/themes-and-languages.md#languages), [locale-formatting.md](../../../docs/guide/locale-formatting.md#the-locale-of-the-ui) |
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
