# The inventory of a web app

Make these lists before you write code. Mark each line `done`, `partial` or `missing` with [docs/parity.md](../../../docs/parity.md). Put the inventory at the top of the port's `PORTING_GAPS.md`, so the user sees the whole picture.

## What to list

| list | what to write per item | where to look in the web app |
|---|---|---|
| screens | name, route, a screenshot size | the router's routes, the pages folder |
| components | name, props, callbacks, children, state of its own | the components folder |
| state | each store, context and `useState` that more than one component reads | stores, contexts, hooks |
| routes | path, parameters, guards | the router setup |
| network | each call: method, URL, body, how the answer is used; WebSockets; event streams | `fetch`, axios, query hooks |
| server data (React Query, SWR) | each `useQuery`, `useInfiniteQuery` and `useMutation`: its key, options (`staleTime`, `enabled`, `select`, `retry`), callbacks (`onMutate`, `onError`, `onSettled`) and the keys it invalidates or sets; the client's `defaultOptions`; the persister and its `maxAge` and `buster` | search for `useQuery`, `useMutation`, `queryClient.`, `queryKey` |
| storage | each key of `localStorage`, `sessionStorage`, IndexedDB, cookies | search for `Storage` and `indexedDB` |
| CSS features | layout modes, at-rules, selectors, functions, units, animations | every stylesheet; search for `@`, `:has`, `float`, `position: sticky` |
| browser APIs | observers, pointer capture, drag and drop, clipboard, timers, media, canvas | search for `Observer`, `addEventListener`, `navigator.` |
| libraries | each UI library and what it does for the app | `package.json` |
| assets | fonts, pictures, icons, languages | the public folder, imports |

## A template

```text
# Inventory of <app>

## Screens
| screen | route | size compared | status |
|---|---|---|---|
| Task list | / | 480 x 360 | done |

## Components
| component | props | callbacks | port as | status |
|---|---|---|---|---|
| TaskItem | task | onToggle, onRemove | <component name="task-item"> (no node of its own) | done |

## State
| state | read by | port as |
|---|---|---|
| tasks | App, TaskItem | a field of the app's struct, shown with set_list |

## Network and storage
| call or key | port as | status |
|---|---|---|
| localStorage "tasks" | rf_net::Storage | done |

## CSS features and browser APIs
| feature | parity matrix | status |
|---|---|---|
| color-mix() | part 1 | done |
| IntersectionObserver for lazy pictures | part 2 | done: `<image loading="lazy">`, or `in-view={bind path}` on the row |

## Libraries
| library | used for | port as | status |
|---|---|---|---|
| react-router | two routes | rf-router: `<routes>` with two `<route>` elements | done |
```

## How to find the CSS features fast

Load every stylesheet of the web app into a `Ui` and print the problems. The errors and warnings are the list of CSS that needs work:

1. `ui.set_stylesheet(name, css)` returns the parse problems (selectors and at-rules that are not supported).
2. Load the built HTML of a screen with the preset, call `ui.update(w, h)`, then `ui.take_warnings()`: it lists the properties and values that were skipped.

The region `load` of `crates/renderfi/examples/guide_port.rs` loads a web stylesheet this way.
