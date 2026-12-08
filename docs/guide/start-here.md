# Start here: what does what

Your app has a part. This table says which crate, function or markup does it in renderfi, and where the guide says more. Read the row, then the page it links. A port of a web app also follows the skill `port-web-app`.

| your app has | in renderfi | read |
|---|---|---|
| state (`useState`, `useReducer`) | signals: `ui.set_data("user.name", "Ada")`, `{user.name}` in the markup, computed signals, two-way `bind` | [state.md](state.md#reading-and-writing) |
| a store (Redux, Zustand), a local database | `rf-store`: `rf_store::Store`, live queries (`LiveQuery`), views that write list signals, saving | [data-store.md](data-store.md) |
| lists (`items.map(...)`) | `<repeat each={todos}>`, `ui.set_list`, `ui.splice_list`, `ui.patch_row`; rows keep their nodes | [state.md](state.md#lists) |
| nested lists (a list in each row) | `<repeat each={item.tasks}>` inside the row; the list signal is `projects.<key>.tasks` (`ui.set_list("projects.a.tasks", rows)`) | [state.md](state.md#lists) |
| long lists (react-window, TanStack Virtual) | `repeat` with `item-size` or `virtual`: only the rows in view have nodes | [virtual-lists.md](virtual-lists.md) |
| `ResizeObserver`, `IntersectionObserver` | `content-width={bind path}`, `on-resize`, `on-intersect`, `in-view`; in code `ui.create_observer(&ObserverInfo)` | [observers.md](observers.md) |
| `MutationObserver` | none: only the app changes the tree. Watch the signal that changes it: `ui.watch(Watch::path("todos"), ...)` | [state.md](state.md#watches-work-outside-the-ui) |
| timers (`setTimeout`, `setInterval`) | Rust: keep the due time, read `ui.now()`, and let the loop sleep until then (`AppWindow::timeout`). C and the bindings: `rfSetTimer` gives an `RF_ACTION_TIMER` action. The QuickJS host has `setTimeout` | [app-loop.md](app-loop.md#the-frame-clock), [c-and-bindings.md](c-and-bindings.md#what-the-c-api-can-do), [typescript.md](typescript.md#async-promises-timers-fetch) |
| `fetch`, axios, WebSockets, Server-Sent Events | `rf-net`: `rf_net::Client::fetch`, `Client::websocket` | [networking.md](networking.md) |
| React Query, SWR (`useQuery`, `useMutation`, `useInfiniteQuery`, `invalidateQueries`, a persisted cache) | `rf-query`: `client.use_query(path, Query::new(key, fetcher))`, results as signals | [howto-query.md](howto-query.md) |
| `localStorage` | `rf_net::Storage::open("app")`; more data: the saving of `rf-store` | [networking.md](networking.md#storage) |
| translations (i18next, react-intl messages) | language tables (`.lang` files), `ui.use_language("de")` | [themes-and-languages.md](themes-and-languages.md#languages) |
| numbers and dates (`Intl`) | `rf-intl`: `rf_intl::NumberFormat`, `rf_intl::DateTimeFormat`; placeholders with a format in markup | [locale-formatting.md](locale-formatting.md) |
| time zones | `rf_intl::TimeZone::find("America/New_York")`, `TimeZone::local()`, `zone.offset_at(unix_seconds)`; the `timeZone` option of a format | [locale-formatting.md](locale-formatting.md#time-zones) |
| date math (date-fns, dayjs, moment) | `rf_intl::parse_iso`, `rf_intl::days_from_civil`, `rf_intl::civil_from_days` | [locale-formatting.md](locale-formatting.md#from-date-fns-dayjs-and-moment) |
| routing (React Router) | `rf-router`: `rf_router::register(&mut ui)`, `<routes>`, `<route>`, `<outlet>`, `<nav-link>` | [navigation.md](navigation.md) |
| forms | the HTML preset's `<form>` and `<input>`, `bind` for the value; rules and messages: `rf_app_kit::register(&mut ui)`, `required`, `pattern`, `<field-error>` | [porting-from-the-web.md](porting-from-the-web.md#forms), [app-kit.md](app-kit.md#form-validation) |
| animation (CSS, framer-motion) | CSS `transition`, `@keyframes`, view transitions; springs and flings: `ui.set_motion(&MotionInfo)` | [css.md](css.md#transitions), [markup.md](markup.md#motion-values) |
| gestures (use-gesture) | `on-pan`, `on-swipe`, `on-tap`, `on-long-press`, `on-pinch`, `on-rotate` | [markup.md](markup.md#gestures) |
| media queries (`useMediaQuery`) | `@media` in CSS; in code `ui.set_media_signal("phone", "(width < 600px)")`, `ui.match_media(q)` | [css.md](css.md#in-code-matchmedia-and-media-signals) |
| text measuring (`measureText`, a hidden span) | `ui.measure_text(&MeasureTextInfo)` | [css.md](css.md#measuring-text-in-code) |
| the clipboard | copy and paste work by themselves in fields; the window side is `rf_app::ClipboardHost`, the answer `Ui::paste` | [app-loop.md](app-loop.md#clipboard) |
| drag and drop (react-dnd, dnd-kit) | `draggable` and `drag-data` on the source, `on-drop` and `drop-accept` on the target, `on-drag`; from other apps `rf_app::answer_drag` | [markup.md](markup.md#drag-and-drop-inside-the-app), [app-loop.md](app-loop.md#drag-and-drop) |
| the browser's developer tools | the inspector: `rf_app::tools::install(&mut ui)`, then Ctrl+Shift+I; `rf-inspect` for scripts and agents | [inspecting.md](inspecting.md) |
| a profiler | the same tools: Ctrl+Shift+P; `rf_app::tools::with_profiler` | [inspecting.md](inspecting.md#turn-it-on-in-your-app) |
| tests (Testing Library, Playwright) | `rf-testkit`: `rf_testkit::TestApp`, locators (`role`, `text`, `css`), goldens | [testing.md](testing.md) |
