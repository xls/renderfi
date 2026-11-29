# Routes and history (`rf-router`)

A web app built with React Router shows one page of a route table at a time, changes the URL without a reload, and goes back and forward with the browser. **rf-router** gives a native renderfi app the same. It is an optional crate: the renderfi core does not use it.

Contents: [setup](#setup), [the route table](#the-route-table), [params and the query](#params-and-the-query), [links](#links), [the app loop](#the-app-loop), [back and forward](#back-and-forward), [scroll and focus](#scroll-and-focus), [deep links](#deep-links), [the web](#the-web), [work that belongs to a route](#work-that-belongs-to-a-route), [from C and other languages](#from-c-and-other-languages), [porting React Router](#porting-react-router), [limits](#limits).

## Setup

```toml
[dependencies]
rf-router = { path = "path/to/renderfi/crates/rf-router" }
```

Call `rf_router::register(&mut ui)` once, before you load markup that uses the router's node types: `routes`, `route`, `outlet` and `nav-link`. The C library does this for every context (feature `router`, in the default build).

## The route table

The table is markup. `<routes>` holds `<route>` elements, and the matched page shows in the `<routes>` node itself:

```rust
// from: crates/rf-router/src/tests.rs#router-markup
/// The route table of a small app: a layout with links, nested routes with
/// an outlet, a redirect, a file that loads at the first visit and a page
/// for every other path.
const APP: &str = r##"
<box id="app" style="flex-direction: column">
  <component name="user-page" props="id">
    <text class="title" role="heading">User {id}</text>
    <outlet/>
  </component>
  <box id="nav" style="flex-direction: row; gap: 8">
    <nav-link id="to-home" to="/">Home</nav-link>
    <nav-link id="to-users" to="/users">Users</nav-link>
    <nav-link id="to-ann" to="/users/ann?tab=posts">Ann</nav-link>
  </box>
  <routes id="pages">
    <route path="/" title="Home">
      <text id="home" role="heading">Home</text>
    </route>
    <route path="/users" title="Users">
      <box id="users-layout" style="flex-direction: row">
        <box id="list" style="height: 100; overflow: scroll; flex-direction: column">
          <box style="height: 1000; flex-shrink: 0"/>
        </box>
        <outlet id="detail"/>
      </box>
      <route index>
        <text id="pick">Pick a user</text>
      </route>
      <route path=":id" component="user-page" title="A user">
        <route path="posts/*">
          <text id="posts" text={route.params.splat}/>
        </route>
      </route>
    </route>
    <route path="/people/:id" redirect="/users/:id"/>
    <route path="/settings" src="pages/settings.rfml"/>
    <route path="*">
      <text id="not-found" text={route.path}/>
    </route>
  </routes>
</box>"##;
```

| attribute of `route` | what it does |
|---|---|
| `path` | The pattern, relative to the parent route: `/`, `users`, `:id`, `:lang?` (may be missing), `*` (the rest of the path). Static parts match without case. No path: a layout route; its children start from its parent's path. |
| `index` | An index route: it shows when the parent's path is matched exactly (`/users`). |
| (the markup inside) | What the route shows. It is a template: it is built when the route shows and destroyed when it goes. Nested `<route>` elements are not part of it. |
| `component` | Show an instance of this component instead. Its props with the names of params get their values. |
| `src` | Show the markup of this file (or URL) instead. It is loaded at the first visit, not before: React's `lazy()`. |
| `redirect` | Go to this URL instead, in place of the entry. `:name` parts are filled from the match: `/u/:id` to `/users/:id`. The query and the hash stay unless the target has its own. |
| `title` | The page title: the data path `route.title` and `router.title()`. |

- A route with children shows its content, and the matched child shows in the `<outlet/>` inside that content (React Router's `<Outlet/>`). A route with children and no content of its own puts the children into its parent's outlet.
- The best match wins, not the first one: a static part beats a param, a param beats a splat (`/users/new` before `/users/:id` before `/users/*`). Equal matches: the first one.
- `path="*"` is the page for every path that nothing else matches (not found). Without it a path that no route matches shows nothing, and `route.found` is false.
- A level that stays keeps its nodes: going from `/users/1` to `/users/2` keeps the users layout and its scroll place; only the levels below it are built again. A component of a level that stays gets its new params as props.

A table can also be made in code: `Router::with_table(RouteTable::from_routes([Route::new("/").component("home"), ...]))`. The content then shows in the first `<routes>` (or `<outlet>`) node of the UI, or the node given to `router.set_routes_node(node)`.

## Params and the query

The router writes the location into data paths, so markup shows them with bindings and no code:

| data path | value |
|---|---|
| `route.path` | `/users/7` |
| `route.url` | `/users/7?tab=posts#bio` |
| `route.search`, `route.hash` | `tab=posts`, `bio` |
| `route.params.<name>` | a param: `route.params.id` is `7`. The splat `*` is `route.params.splat`. |
| `route.query.<key>` | the first value of a query key, decoded: `route.query.tab` |
| `route.pattern` | `/users/:id` |
| `route.title`, `route.found` | the route's title; false when no route matched |
| `route.can-back`, `route.can-forward` | for Back and Forward buttons: `disabled={...}` |

Params and query keys of the last page that the new page has not are set to "". Code reads the same with `router.params()`, `router.param("id")`, `router.query("tab")`, `router.location()` and `router.pattern()`. `router.set_data_root("nav")` writes to `nav.*` instead.

## Links

- `<nav-link to="/users/7">` is React Router's `<Link>` and `<NavLink>`: a click goes there, and the link of the current page has the class `active` and `aria-current="page"`. A link is active on its own path and on the paths below it (`/users` at `/users/7`); `/` and links with `end` only on their own path. `replace` changes the current entry instead of adding one.
- `to` is relative to the current path, as React Router's `relative="path"`: `7` from `/users` is `/users/7`, `..` goes up, `?page=2` keeps the path, `#part` keeps the path and the query.
- `<a href>` of the HTML preset follows the web's rules for relative URLs and is active in the same way. A link with `target="_blank"`, a URL with a scheme (`https:`, `mailto:`) and a click with Ctrl, Cmd or Shift are not the router's: the app gets the `link` action and opens it (`rfOpenUrl`).
- Any node navigates with an action name: `on-click="navigate:/settings"`, `on-click="router:back"`, `on-click="router:forward"`.

## The app loop

The UI never calls the app, and neither does the router. Give it the actions and the input; it changes the UI and tells you what happened:

```rust
// from: apps/showcase/src/feature_demo.rs#router-demo
        // the router of the demo: its table is the <routes> of the markup
        self.router = with_class(ui, root, "pages").first().map(|&routes| {
            let mut router = rf_router::Router::new();
            router.set_routes_node(routes);
            router.start(ui, "/");
            router
        });
```

| call | when |
|---|---|
| `router.start(&mut ui, url)` | once, after the markup is loaded: reads the table and shows the first page |
| `router.handle(&mut ui, &action)` | for each action: true when it was a link or a back or forward action |
| `router.input(&mut ui, &input)` | for each input, before `ui.input`: true when it was back or forward (do not pass it on) |
| `router.poll(&mut ui)` | once per turn of the loop while `router.needs_poll()`: content from a URL that came later, scroll places that need a layout, a browser's moves |
| `router.take_navigations()` | the pages shown since the last call (`from`, `to`, `kind`, `pattern`, `params`, `found`): load their data here |
| `router.navigate(&mut ui, href)`, `replace`, `back`, `forward`, `go(n)` | moves from code (`useNavigate`) |

## Back and forward

The history is a list of entries, as in a browser: a new page drops the entries after the current one. `router.history()` lists them, and `router.set_state(Some(text))` keeps the app's own state with the current entry (`history.state`).

`router.input` takes Alt+Left and Alt+Right, Cmd+[ and Cmd+] (and Cmd+Left, Cmd+Right) on macOS, and the mouse's side buttons (8 is back, 9 is forward, as `rf_platform::MouseButton::Other` gives them).

## Scroll and focus

- When the user leaves an entry, the router keeps the scroll places of the scroll containers in the routes (and of the ones around the routes) and the focused node. Back and forward build the page again and bring both back, once the page has a layout.
- A new page starts at the top. With a hash (`/docs#install`) the node with that id is the `:target` and scrolls into view.
- A new page takes the focus, so keyboard and screen reader users start there: a node with `autofocus` (or `data-autofocus`), else the first heading (`role="heading"`, `<h1>`), else the page itself. The first page leaves the focus where it is. `router.focus_on_navigate = false` turns this off.

## Deep links

- `rf_router::start_url(std::env::args(), "myapp")` reads the start URL from the program's arguments: `--url=/users/3`, `--url /users/3`, or a URL of the app's scheme (`myapp://users/3`), as the OS passes it on Linux and Windows. None: start at your default.
- While the app runs, the OS sends links of its scheme as `rf_platform::AppEvent::OpenUrls` (macOS) or as a new start of the program: give them to `router.open_url(&mut ui, url, "myapp")`. A URL of another scheme gives false.
- Registering the scheme with the OS is part of the app's package: see [the platforms](../platforms/macos.md).

## The web

In a web build `Router::browser()` and `router.start_browser(&mut ui)` use the page's real URL and the browser's History API: each new page is a `history.pushState`, back and forward are the browser's buttons, and the `popstate` comes through `router.poll`. The loader `web/renderfi.js` gives the router `env.rf_router_push`, `env.rf_router_go` and `env.rf_router_location`. Your web server must answer every path of the app with the app's page, as for any single page app. Without the browser host (`Router::new()`) the history lives in memory, also on the web.

## Work that belongs to a route

`router.signal()` is a [cancel token](async.md) that ends when the user leaves the route or its params change. `router.signal_at(level)` is the token of a layout level, which lives while its child routes change. Give it to requests and tasks, and leaving the page stops them:

```text
let fetch = client.fetch(Request::get(&format!("api/users/{id}")).signal(&router.signal()));
exec.spawn_in(&router.signal(), async move { Msg::User(fetch.await) });
```

The nodes of a route are destroyed when it goes, so `ui.scope(node)` of a node inside it ends as well.

## From C and other languages

`rfNavigate` with an `RfNavigateInfo` does all moves: `RF_NAVIGATE_START` (read the table of the markup and show the first page), `RF_NAVIGATE_PUSH`, `RF_NAVIGATE_REPLACE` and `RF_NAVIGATE_GO` (`delta`). With `scheme` set, `url` may be a deep link of the app's scheme. From the start on, the links and the back and forward input of the context are the router's: `rfInput` and `rfUpdate` give an `RF_ACTION_NAVIGATE` action for every new page (name: the URL) instead of the link's action. `rfGetRoute` gives the URL, the pattern, `found` and the history. The params are the data paths above: bind them in markup.

```rust
// from: crates/rf-capi/tests/async_router.rs#c-router
const APP: &str = r#"<box>
  <nav-link id="to-user" to="/users/7">User 7</nav-link>
  <routes>
    <route path="/"><text id="home">Home</text></route>
    <route path="/users/:id"><text id="user" text={route.params.id}/></route>
    <route path="*"><text id="missing">Not found</text></route>
  </routes>
</box>"#;
```

```python
# from: examples/python/async_fetch.py#py-router
ROUTES = """<box>
  <nav-link id="to-ann" to="/users/ann">Ann</nav-link>
  <routes>
    <route path="/"><text>Home</text></route>
    <route path="/users/:id"><text id="name" text={route.params.id}/></route>
  </routes>
</box>"""

def navigate(ctx, kind, url="", delta=0):
    info = rf.RfNavigateInfo(kind=kind, url=url, delta=delta)
    return rf._ok(lib, ctx, lib.rfNavigate(ctx, ctypes.byref(info)), "rfNavigate")

def router(ctx):
    root = rf.RfNode()
    p, n = rf.utf8(ROUTES)
    rf._ok(lib, ctx, lib.rfLoadMarkup(ctx, p, n, ctypes.byref(root)), "rfLoadMarkup")
    rf._ok(lib, ctx, lib.rfSetRoot(ctx, root), "rfSetRoot")
    navigate(ctx, rf.RF_NAVIGATE_START, "/")
    navigate(ctx, rf.RF_NAVIGATE_PUSH, "/users/ann")
    r = rf.RfRouteInfo()
    rf._ok(lib, ctx, lib.rfGetRoute(ctx, ctypes.byref(r)), "rfGetRoute")
    assert ctypes.string_at(r.pattern, r.patternLength) == b"/users/:id"
    assert r.canGoBack
    assert navigate(ctx, rf.RF_NAVIGATE_GO, delta=-1) == rf.RF_SUCCESS
    assert navigate(ctx, rf.RF_NAVIGATE_GO, delta=-1) == rf.RF_EMPTY  # nothing before the first page
    names = []
    a = rf.RfAction()
    while lib.rfNextAction(ctx, ctypes.byref(a)) == rf.RF_SUCCESS:
        if a.event == rf.RF_ACTION_NAVIGATE:
            names.append(ctypes.string_at(a.name, a.nameLength).decode())
    assert names == ["/", "/users/ann", "/"], names
    print("router: ok")
```

## Porting React Router

| React Router | renderfi |
|---|---|
| `<BrowserRouter>`, `createBrowserRouter` | `Router::new()` (native), `Router::browser()` (web) |
| `<Routes>`, `<Route path element>` | `<routes>`, `<route path>` with the markup inside, or `component="..."` |
| nested routes and `<Outlet/>` | nested `<route>` and `<outlet/>` |
| `<Route index>` | `<route index>` |
| `<Route path="*">` | `<route path="*">` |
| `<Navigate to replace/>`, loader `redirect()` | `<route redirect="/new/:id">` |
| `lazy(() => import(...))`, `route.lazy` | `<route src="pages/x.rfml">` |
| `<Link to>`, `<NavLink to end>` | `<nav-link to end>`; style `.active` |
| `useParams()`, `useSearchParams()`, `useLocation()` | `{route.params.id}`, `{route.query.q}`, `{route.url}` in markup; `router.param`, `router.query`, `router.location` in code |
| `useNavigate()(to, { replace })`, `navigate(-1)` | `router.navigate`, `router.replace`, `router.back`; `on-click="navigate:/x"`, `on-click="router:back"` |
| `<ScrollRestoration/>` | built in |
| route `loader` | load the data on `take_navigations()`, with `router.signal()` |
| `useBlocker`, `<Form>` actions, `errorElement` | none (see the limits) |

## Limits

- No blocking of a navigation (`useBlocker`), no route loaders and actions, no error element: load data in the app on `take_navigations()`.
- `<routes>` inside a route's content (descendant `<Routes>`) is not read; nest `<route>` elements and use `<outlet/>`.
- No view transitions: renderfi has no View Transitions API yet. When it gets one, a navigation can run inside it.
- Native back gestures (a two-finger swipe on a macOS trackpad, the edge swipe of a touch screen) do not come from the platform yet; an `on-swipe` on the page can call `router.back`.
- A base path for a web app that lives below `/` is not there: serve the app at the root of its host.
