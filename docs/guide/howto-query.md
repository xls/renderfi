# How to port React Query (TanStack Query) hooks

**Goal**: move the server data of a React app (`useQuery`, `useMutation`, `useInfiniteQuery`, the `queryClient` calls and a persisted cache) to a renderfi app, one hook to one call, with the same rules: the same keys, stale times, retries, optimistic updates and rollbacks.

The crate is `rf-query` (optional, not in the core). It keeps a cache of server data that all screens share, as React Query does. A use of a query writes its state into signals, so the markup reads `{todos.isPending}` and `<repeat each={todos.data}>` as the JSX read the hook's result. Fetches go through [rf-net](networking.md). The times run on the UI clock (`ui.now()`), so tests are exact and never sleep.

## Steps

### 1. Add the crate and make one client

```toml
[dependencies]
rf-query = { path = "../renderfi/crates/rf-query" }
rf-net = { path = "../renderfi/crates/rf-net" }
```

One `QueryClient` for the app, as one `new QueryClient()` for the web app. Give it the defaults the web gives (`QueryClient::with_defaults(Defaults { stale_time, gc_time, retry, .. })`), and the loop's waker, so an answer from the network wakes the loop: `client.set_waker(move || waker.wake())`.

In the loop, call `client.poll(&mut ui)` once per turn, before you draw. It takes the answers that came in, runs the timers that are due (retries, intervals, saving), runs the callbacks of mutations, and writes the signals of every use that changed. Let the loop sleep until `client.timeout(ui.now())` (`App::timeout` of rf-app). An idle client has no timer, so an idle app does no work.

```text
loop turn:  events -> actions -> client calls (mutate, fetch_next_page, invalidate_queries)
            -> client.poll(&mut ui) -> ui.update / draw
sleep:      until an event, the waker, or client.timeout(ui.now())
```

### 2. A `useQuery` is one `use_query`

`useQuery({ queryKey, queryFn, staleTime })` is `client.use_query(path, Query::new(key, fetcher).stale_time(..))`. The path is where the result goes in the signals. The fetcher is a closure that returns a future, so a test can give a fake one, and an app gives `rf_query::fetch_json(&api, Request::get(..))`. Two uses of one key share one fetch:

```rust
// from: crates/rf-query/tests/query.rs#use-query
#[test]
fn a_query_fetches_once_and_shares_its_data() {
    // const todos = useQuery({ queryKey: ["todos"], queryFn: fetchTodos, staleTime: 30_000 })
    let mut ui = ui();
    let mut client = QueryClient::new();
    let calls = Rc::new(Cell::new(0));
    let fetch_todos = {
        let calls = calls.clone();
        move |_ctx: rf_query::QueryContext| {
            calls.set(calls.get() + 1);
            async { Ok(Json::parse(r#"[{"id": 1, "title": "Milk"}, {"id": 2, "title": "Bread"}]"#).unwrap()) }
        }
    };
    let todos = Query::new(query_key!["todos"], fetch_todos).stale_time(Duration::from_secs(30));
    let list = client.use_query("todos", todos.clone());
    // a second component with the same key: one fetch for both (deduplication)
    let badge = client.use_query("badge", todos.clone().select(|d| Json::from(d.items().len())));
    assert!(client.result(list).is_pending());
    assert!(client.settle(&mut ui));
    assert_eq!(calls.get(), 1);
    // markup reads `<repeat each={todos.data}>` with `{item.title}`, and `{badge.data}`
    assert_eq!(ui.list_keys("todos.data"), ["1", "2"]);
    assert_eq!(text(&ui, "todos.data.2.title"), "Bread");
    assert_eq!(ui.data("badge.data"), Some(&Value::Int(2)));
    assert_eq!(text(&ui, "todos.status"), "success");
    // the screen closes and opens again within the stale time: no fetch
    client.unmount(list);
    let list = client.use_query("todos", todos.clone());
    client.settle(&mut ui);
    assert_eq!(calls.get(), 1);
    // after the stale time a new mount fetches again (the old data shows meanwhile)
    ui.set_time(31.0);
    client.unmount(list);
    let list = client.use_query("todos", todos);
    assert_eq!(client.result(list).data.map(|d| d.items().len()), Some(2));
    client.settle(&mut ui);
    assert_eq!(calls.get(), 2);
    client.unmount(badge);
}
```

- **Mount and unmount.** `use_query` is the mount of the component. The decision to fetch is made at the next poll. Keep the handle and call `client.unmount(handle)` when the screen goes, or give the query an owner token: `.owner(&ui.scope(node))` or `.owner(&router.signal())`. A query that nothing uses stays in the cache for its `gc_time`, then goes.
- **A blocking API client.** An app whose API client blocks (it waits for its answer) wraps the call in `rf_query::blocking(&ctx.signal, move |_| api.call())`: the call runs on a worker thread, the UI thread goes on, and a test's `settle` waits for the thread:

```rust
// from: crates/rf-query/tests/query.rs#blocking
#[test]
fn a_blocking_api_call_runs_on_a_worker_thread() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    // an API client of the app that blocks until its answer comes
    let (answer, inbox) = std::sync::mpsc::channel::<i64>();
    let inbox = std::sync::Arc::new(std::sync::Mutex::new(inbox));
    let count = Query::new("count", move |ctx: rf_query::QueryContext| {
        let inbox = inbox.clone();
        rf_query::blocking(&ctx.signal, move |_signal| {
            let n = inbox.lock().unwrap().recv().map_err(|_| QueryError::new("no answer"))?;
            Ok(Json::from(n))
        })
    });
    let h = client.use_query("count", count);
    client.poll(&mut ui);
    // the UI thread goes on while the call waits
    assert!(client.result(h).is_loading());
    answer.send(42).unwrap();
    assert!(client.settle(&mut ui));
    assert_eq!(client.result(h).data, Some(Json::from(42)));
}
```

- **Props that change.** A render with other options is `client.set_options(handle, query)`: a new key moves the use to that query. `client.set_enabled(handle, bool)` is `enabled: !!id`.

### 3. The markup reads the result

A use at the path `todos` writes these signals: `todos.status` (`"pending"`, `"error"`, `"success"`), `todos.fetchStatus`, `todos.isPending`, `todos.isLoading`, `todos.isFetching`, `todos.isRefetching`, `todos.isSuccess`, `todos.isError`, `todos.isPaused`, `todos.isQueued`, `todos.isPlaceholderData`, `todos.isFetched`, `todos.failureCount`, `todos.dataUpdatedAt`, `todos.error.message`, `todos.error.status`, and the data:

- an object is a path for each field: `{user.data.name}`;
- an array is a list for `<repeat>`. A row's key is the item's `id` (`.row_key("uuid")` for another field), its fields are the item's fields. A nested object is fields with dots (`{item.author.name}`), an array in an item is its length (`{item.tags.length}`);
- an infinite query with `.items("items")` writes the items of all pages as one list, `todos.items`, and `todos.hasNextPage`, `todos.isFetchingNextPage`, `todos.pageCount`.

Only what changed is written. Code reads the same with `client.result(handle)`, a `QueryResult` with `is_loading()`, `is_error()`, `data` and the rest.

```html
<box style="flex-direction: column; gap: 4">
  <show when={todos.isLoading}><text>Loading...</text></show>
  <show when={todos.isError}><text class="error">{todos.error.message}</text></show>
  <repeat each={todos.items} style="flex-direction: column">
    <text class={item.pending ? "todo pending" : "todo"}>{item.title}</text>
  </repeat>
  <show when={todos.hasNextPage}>
    <button on-click="todos.more"><text>{todos.isFetchingNextPage ? "Loading more..." : "Load more"}</text></button>
  </show>
  <button on-click="todos.add" disabled={addTodo.isPending}><text>Add</text></button>
  <show when={addTodo.isError}><text class="toast">{addTodo.error.message}</text></show>
</box>
```

### 4. A `useMutation` with an optimistic update and a rollback

`useMutation({ mutationFn, onMutate, onError, onSuccess, onSettled })` is `client.use_mutation(path, Mutation::new(fetcher).on_mutate(..).on_error(..)...)`, and `mutation.mutate(vars)` is `client.mutate(handle, vars)`. The callbacks get the client as their first argument, where the web code calls `queryClient`. `on_mutate` runs at once inside `mutate`: it cancels the fetches of the list, keeps the data there was, and puts the new row in. What it returns is the context the other callbacks get. `on_error` puts the old data back. `on_settled` invalidates the list, so it is read again from the server. Here is a whole screen, with its loop as rf-testkit runs it:

```rust
// from: crates/rf-query/tests/screen.rs#screen
/// The screen's code: the React component's hooks, one call each.
struct TodoScreen {
    client: QueryClient,
    todos: QueryHandle,
    add: MutationHandle,
}

impl TodoScreen {
    fn new(api: &Client) -> TodoScreen {
        let mut client = QueryClient::new();
        // const todos = useInfiniteQuery({
        //   queryKey: ["todos"],
        //   queryFn: ({ pageParam }) => api.get(`todos?cursor=${pageParam}`),
        //   initialPageParam: 0,
        //   getNextPageParam: last => last.nextCursor,
        // })
        let list_api = api.clone();
        let todos = Query::new(query_key!["todos"], move |ctx: QueryContext| {
            let cursor = ctx.page_param.to_string();
            fetch_json(&list_api, Request::get("todos").query(&[("cursor", cursor)]))
        })
        .infinite(0, |last, _pages, _param| Some(last.get("nextCursor").clone()))
        .items("items"); // markup: <repeat each={todos.items}>
        let todos = client.use_infinite_query("todos", todos);

        // const addTodo = useMutation({
        //   mutationFn: todo => api.post("todos", todo),
        //   onMutate: async todo => {
        //     await queryClient.cancelQueries({ queryKey: ["todos"] })
        //     const before = queryClient.getQueryData(["todos"])
        //     queryClient.setQueryData(["todos"], old => withFirst(old, { ...todo, id: "new", pending: true }))
        //     return { before }
        //   },
        //   onError: (err, todo, ctx) => queryClient.setQueryData(["todos"], ctx.before),
        //   onSettled: () => queryClient.invalidateQueries({ queryKey: ["todos"] }),
        // })
        let post_api = api.clone();
        let add = Mutation::new(move |todo: Json| fetch_json(&post_api, Request::post("todos").json(&todo)))
            .on_mutate(|qc, todo| {
                qc.cancel_queries(query_key!["todos"]);
                let before = qc.get_query_data(&query_key!["todos"]).cloned().unwrap_or_default();
                let mut row = todo.clone();
                row.set("id", "new").set("pending", true);
                qc.set_query_data(query_key!["todos"], |old| old.map(|d| with_first(d, row)));
                Json::obj([("before", before)])
            })
            .on_error(|qc, _err, _todo, ctx| {
                let before = ctx.get("before").clone();
                qc.set_query_data(query_key!["todos"], |_| Some(before));
            })
            .on_settled(|qc, _data, _err, _todo, _ctx| qc.invalidate_queries(query_key!["todos"]));
        let add = client.use_mutation("addTodo", add);
        TodoScreen { client, todos, add }
    }
}

/// `{ ...old, pages: [{ ...first, items: [item, ...first.items] }, ...rest] }`
fn with_first(old: &Json, item: Json) -> Json {
    let mut data = old.clone();
    if let Json::Obj(fields) = &mut data
        && let Some((_, Json::Arr(pages))) = fields.iter_mut().find(|(k, _)| k == "pages")
        && let Some(first) = pages.first_mut()
    {
        let mut items = first.get("items").items().to_vec();
        items.insert(0, item);
        first.set("items", Json::Arr(items));
    }
    data
}

/// The app's loop, as rf-testkit runs it: each frame polls the client
/// before the UI is drawn, and the actions of the markup call the hooks'
/// functions.
impl Driver for TodoScreen {
    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.client.poll(ui)
    }

    fn handle(&mut self, ui: &mut Ui, action: &Action) {
        match &*action.name {
            "todos.more" => {
                self.client.fetch_next_page(self.todos);
            }
            "todos.add" => {
                let title = ui.data("draft").and_then(|v| v.as_str()).unwrap_or("").to_string();
                self.client.mutate(self.add, Json::obj([("title", Json::from(title))]));
            }
            "todos.refresh" => self.client.invalidate_queries(query_key!["todos"]),
            _ => {}
        }
    }

    fn wake_at(&self) -> Option<f64> {
        self.client.wake_at()
    }
}

/// Wait until the queries settle, then draw a frame.
fn settle(app: &mut TestApp<TodoScreen>) {
    assert!(app.app.client.settle(&mut app.ui), "the queries did not settle");
    app.frame();
}
```

The test in the same file (`a_screen_lists_pages_posts_optimistically_rolls_back_and_refreshes`) holds the mock server's answers to see the row before the answer, then lets them go and checks the rollback, the toast and the refresh.

**Test each step alone.** A fake fetcher that answers at once ends in the same poll as the press: the mutation's answer, the rollback of `on_error` and the refetch of `on_settled` all land there. The optimistic row then never reaches the signals, and a test of a screen with no rollback at all passes too. `rf_query::testing::Gate` holds each answer until the test releases it by key: wrap the fetchers with `gate.query(..)` and `gate.mutation("name", ..)`, then see the optimistic row, release the mutation and see the rollback alone, release the refetch and see the end:

```rust
// from: crates/rf-query/tests/query.rs#optimistic-gate
#[test]
fn an_optimistic_row_and_its_rollback_each_reach_the_signals() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    // A gate holds each answer until the test lets it go. With fake fetchers
    // that answer at once, the mutation's answer, its rollback and the
    // refetch of on_settled all land in one poll: the optimistic row never
    // reaches the signals, and a test without a rollback passes too.
    let gate = Gate::new();
    let server = Rc::new(RefCell::new(vec![Json::obj([("id", Json::from(1)), ("title", Json::from("Milk"))])]));
    let s = server.clone();
    let list = gate.query(move |_| {
        let rows = Json::Arr(s.borrow().clone());
        async move { Ok(rows) }
    });
    client.use_query("todos", Query::new("todos", list));
    let add = Mutation::new(gate.mutation("add", |_todo| async { Err::<Json, _>(QueryError::status(500, "The server said no")) }))
        .on_mutate(|qc, todo| {
            qc.cancel_queries("todos");
            let before = qc.get_query_data(&"todos".into()).cloned().unwrap_or_default();
            let mut row = todo.clone();
            row.set("id", "new");
            qc.set_query_data("todos", |old| old.map(|d| Json::Arr([vec![row], d.items().to_vec()].concat())));
            before
        })
        .on_error(|qc, _err, _todo, before| {
            qc.set_query_data("todos", |_| Some(before.clone()));
        })
        .on_settled(|qc, _, _, _, _| qc.invalidate_queries("todos"));
    let add = client.use_mutation("add", add);
    client.poll(&mut ui);
    gate.release("todos");
    assert!(client.settle(&mut ui));
    assert_eq!(ui.list_keys("todos.data"), ["1"]);

    // 1. the press: the optimistic row is in the signals, the post waits
    client.mutate(add, Json::obj([("title", Json::from("Tea"))]));
    client.poll(&mut ui);
    assert_eq!(ui.list_keys("todos.data"), ["new", "1"]);
    assert_eq!(text(&ui, "todos.data.new.title"), "Tea");
    assert_eq!(ui.data("add.isPending"), Some(&Value::Bool(true)));

    // 2. the refusal: the rollback alone (the refetch of on_settled waits)
    gate.release("add");
    client.poll(&mut ui);
    assert_eq!(ui.list_keys("todos.data"), ["1"]); // fails without on_error
    assert_eq!(text(&ui, "add.error.message"), "The server said no");
    assert_eq!(names(gate.waiting()), ["todos"]);

    // 3. the refetch
    gate.release("todos");
    assert!(client.settle(&mut ui));
    assert_eq!(ui.list_keys("todos.data"), ["1"]);
}
```

### 5. A `useInfiniteQuery` is a query with pages

`Query::new(key, fetcher).infinite(initialPageParam, getNextPageParam)`. The fetcher reads the page from `ctx.page_param`. The data is `{ "pages": [...], "pageParams": [...] }`, as on the web, so `setQueryData` code that maps `old.pages` ports as it is. `fetch_next_page` while a fetch of the query is on its way does nothing, so a "load more" that fires twice loads one page. An invalidated infinite query reads all its pages again, in order:

```rust
// from: crates/rf-query/tests/query.rs#infinite
#[test]
fn an_infinite_query_pages_and_refetches_every_page() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    // three pages of two items: { items: [...], nextCursor }
    let server_version = Rc::new(Cell::new(1));
    let v = server_version.clone();
    let fetch_page = move |ctx: rf_query::QueryContext| {
        let (cursor, version) = (ctx.page_param.as_i64().unwrap_or(0), v.get());
        let items: Vec<Json> = (cursor * 2..cursor * 2 + 2).map(|i| Json::obj([("id", Json::from(i)), ("v", Json::from(version))])).collect();
        let next = if cursor < 2 { Json::from(cursor + 1) } else { Json::Null };
        async move { Ok(Json::obj([("items", Json::Arr(items)), ("nextCursor", next)])) }
    };
    // useInfiniteQuery({ queryKey: ["feed"], queryFn, initialPageParam: 0, getNextPageParam: last => last.nextCursor })
    let feed = Query::new("feed", fetch_page).infinite(0, |last, _pages, _param| Some(last.get("nextCursor").clone())).items("items");
    let h = client.use_infinite_query("feed", feed);
    client.settle(&mut ui);
    assert_eq!(ui.list_keys("feed.items"), ["0", "1"]);
    assert_eq!(ui.data("feed.hasNextPage"), Some(&Value::Bool(true)));
    // "load more"; a second press while it loads does nothing
    assert!(client.fetch_next_page(h));
    assert!(!client.fetch_next_page(h));
    client.poll(&mut ui);
    assert!(client.fetch_next_page(h));
    client.settle(&mut ui);
    assert_eq!(ui.list_keys("feed.items"), ["0", "1", "2", "3", "4", "5"]);
    assert_eq!(ui.data("feed.hasNextPage"), Some(&Value::Bool(false)));
    assert!(!client.fetch_next_page(h));
    // invalidate: all three pages are fetched again, in order
    server_version.set(2);
    client.invalidate_queries("feed");
    client.settle(&mut ui);
    assert_eq!(ui.data("feed.pageCount"), Some(&Value::Int(3)));
    assert_eq!(ui.data("feed.items.5.v"), Some(&Value::Int(2)));
    assert_eq!(client.get_query_data(&"feed".into()).unwrap().get("pageParams"), &Json::arr([0, 1, 2]));
}

// region: first-page
#[test]
fn a_field_of_the_first_page_is_a_signal() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    // each page says how many comments the thread has: data?.pages[0]?.total
    let thread = Query::new("thread", |ctx: rf_query::QueryContext| {
        let n = ctx.page_param.as_i64().unwrap_or(0);
        async move { Ok(Json::obj([("items", Json::arr([n])), ("total", Json::from(12)), ("next", Json::from(n + 1))])) }
    })
    .infinite(0, |last, _, _| Some(last.get("next").clone()))
    .items("items")
    .first_page_field("total");
    let h = client.use_infinite_query("thread", thread);
    client.settle(&mut ui);
    assert_eq!(ui.data("thread.total"), Some(&Value::Int(12)));
    assert_eq!(client.result(h).first_page().map(|p| p.get("total")), Some(&Json::from(12)));
}
```

A field of the first page (`data?.pages[0]?.total`) is `.first_page_field("total")`: the signal `<path>.total`. In code, `client.result(h).first_page()`.

```rust
// from: crates/rf-query/tests/query.rs#first-page
#[test]
fn a_field_of_the_first_page_is_a_signal() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    // each page says how many comments the thread has: data?.pages[0]?.total
    let thread = Query::new("thread", |ctx: rf_query::QueryContext| {
        let n = ctx.page_param.as_i64().unwrap_or(0);
        async move { Ok(Json::obj([("items", Json::arr([n])), ("total", Json::from(12)), ("next", Json::from(n + 1))])) }
    })
    .infinite(0, |last, _, _| Some(last.get("next").clone()))
    .items("items")
    .first_page_field("total");
    let h = client.use_infinite_query("thread", thread);
    client.settle(&mut ui);
    assert_eq!(ui.data("thread.total"), Some(&Value::Int(12)));
    assert_eq!(client.result(h).first_page().map(|p| p.get("total")), Some(&Json::from(12)));
}
```

A `repeat` with `on-end-reached="todos.more"` loads the next page when the list's end comes into view ([virtual lists](virtual-lists.md)).

### 6. Keep the cache between runs

`<PersistQueryClientProvider persistOptions={{ persister, maxAge, buster }}>` is `client.persist(Persister::new(storage).max_age(..).buster(..))`. The storage is rf-net's `Storage` (`rf_net::Storage::open("my-app")?`: a file in the app's settings folder, `localStorage` on the web), or anything with the `PersistStorage` trait. The saved cache is restored at the next poll, before the uses decide to fetch: the screen shows what it showed last at once, and stale data is read again behind it. A saved cache older than `max_age`, or with another `buster` (give the build's version), is thrown away:

```rust
// from: crates/rf-query/tests/query.rs#persist
#[test]
fn the_cache_is_saved_and_restored_with_a_max_age_and_a_buster() {
    let storage = MemoryStorage::new();
    let wall = Rc::new(Cell::new(1_000_000.0)); // seconds since 1970, fixed
    let persister = |storage: &MemoryStorage, wall: &Rc<Cell<f64>>, buster: &str| {
        let w = wall.clone();
        Persister::new(storage.clone()).key("app.query-cache").max_age(Duration::from_secs(24 * 3600)).buster(buster).wall_clock(move || w.get())
    };
    let calls = Rc::new(Cell::new(0));
    let todos = Query::new("todos", counting(&calls)).stale_time(Duration::from_secs(60));
    // the first run fetches, and saves after the throttle time (1 s)
    {
        let mut ui = ui();
        let mut client = QueryClient::new();
        client.persist(persister(&storage, &wall, "build-1"));
        client.use_query("todos", todos.clone());
        client.settle(&mut ui);
        assert_eq!(client.wake_at(), Some(1.0));
        ui.set_time(1.0);
        client.poll(&mut ui);
        assert!(storage.get_item_for_test("app.query-cache").contains("\"buster\":\"build-1\""));
    }
    // the next run, 30 s later: the screen shows the saved data at once, and it is fresh
    wall.set(wall.get() + 30.0);
    {
        let mut ui = ui();
        let mut client = QueryClient::new();
        client.persist(persister(&storage, &wall, "build-1"));
        let h = client.use_query("todos", todos.clone());
        client.settle(&mut ui);
        assert_eq!(calls.get(), 1);
        assert_eq!(client.result(h).data.unwrap().get("n"), &Json::from(1));
    }
    // a new build (another buster): the saved cache is thrown away
    {
        let mut ui = ui();
        let mut client = QueryClient::new();
        client.persist(persister(&storage, &wall, "build-2"));
        client.use_query("todos", todos.clone());
        client.settle(&mut ui);
        assert_eq!(calls.get(), 2);
        assert!(storage.get_item_for_test("app.query-cache").is_empty());
    }
}
```

Only queries with data are saved; `.should_persist(|key| ...)` is `dehydrateOptions.shouldDehydrateQuery`. The saved text has the web's shape (`buster`, `timestamp`, `clientState.queries`). Call `client.save_now()` when the app quits, and `client.remove_persisted()` with `client.clear()` at a sign-out.

### 7. Fetch what is on the screen first

React Query starts every fetch at once. An app with many sections (a home screen of rails) may want a limit, and the sections on the screen first. `Defaults { max_fetches: Some(4), .. }` lets at most four query fetches run at once; the others wait (`isQueued` is true, and they count as fetching) and start by their `Priority`: the largest first, the oldest first among equals. `Priority::VISIBLE` (the default), `Priority::NEAR` and `Priority::LATER` are named; any number works (`Priority(5)`). A query's priority is the largest of its uses, and `client.set_priority(handle, p)` changes it while the fetch waits. Mutations never wait.

Give each section's use its priority from an observer: `on-intersect="news.near"` with `intersect-margin="800px"` on the section ([observers](observers.md)), and the action calls `client.set_priority(news, Priority::NEAR)`; when it is in view, `Priority::VISIBLE`.

```rust
// from: crates/rf-query/tests/query.rs#priority
#[test]
fn fetches_wait_for_a_slot_and_start_by_priority() {
    let mut ui = ui();
    // at most one fetch at once
    let mut client = QueryClient::with_defaults(Defaults { max_fetches: Some(1), ..Defaults::default() });
    let gate = Gate::new();
    let _rail = client.use_query("rail", held(&gate, "rail").priority(Priority::LATER));
    let _news = client.use_query("news", held(&gate, "news").priority(Priority::NEAR));
    let shows = client.use_query("shows", held(&gate, "shows").priority(Priority::LATER));
    client.poll(&mut ui);
    // the most urgent starts; the others wait in the queue, and say so
    assert_eq!(names(gate.started()), ["news"]);
    assert!(client.result(shows).is_queued && client.result(shows).is_fetching());
    assert_eq!(ui.data("shows.isQueued"), Some(&Value::Bool(true)));
    // the shows section scrolls into view while it waits (on-intersect)
    client.set_priority(shows, Priority::VISIBLE);
    gate.release("news");
    client.poll(&mut ui);
    assert_eq!(names(gate.started()), ["news", "shows"]);
    gate.release("shows");
    client.poll(&mut ui);
    assert_eq!(names(gate.started()), ["news", "shows", "rail"]);
    gate.release("rail");
    assert!(client.settle(&mut ui));
}
```

### 8. A screen that closes stops its fetches

When the last use of a query unmounts (`client.unmount`, an owner token that ends, `set_options` with another key), a fetch of it that waits (for a slot, a retry or the network) is dropped, as React Query stops its retries. A fetch that runs goes on and fills the cache, unless `.cancel_on_unmount(true)` (or `Defaults::cancel_on_unmount`): then its future is dropped, its `ctx.signal` ends and its rf-net request stops, as React Query cancels a query function that read its `signal`. A fetch that a `fetch_query` promise waits for is kept.

```rust
// from: crates/rf-query/tests/query.rs#unmount
#[test]
fn a_screen_that_closes_drops_its_waiting_fetches_and_may_cancel_running_ones() {
    let mut ui = ui();
    let mut client = QueryClient::with_defaults(Defaults { max_fetches: Some(1), ..Defaults::default() });
    let gate = Gate::new();
    let feed = client.use_query("feed", held(&gate, "feed").cancel_on_unmount(true));
    let more = client.use_query("more", held(&gate, "more"));
    client.poll(&mut ui);
    assert_eq!(names(gate.started()), ["feed"]);
    // the screen closes: the waiting fetch goes, and the running one is
    // cancelled (its signal ends, its rf-net request stops)
    client.unmount(more);
    client.unmount(feed);
    assert!(gate.signal("feed").unwrap().is_cancelled());
    assert_eq!(client.is_fetching(Filter::all()), 0);
    client.poll(&mut ui);
    assert_eq!(names(gate.started()), ["feed"]);
    assert!(client.settle(&mut ui));
    // without cancel_on_unmount a running fetch goes on and fills the cache
    let other = client.use_query("other", held(&gate, "other"));
    client.poll(&mut ui);
    client.unmount(other);
    assert!(!gate.signal("other").unwrap().is_cancelled());
    gate.release("other");
    client.poll(&mut ui);
    assert_eq!(client.get_query_data(&"other".into()), Some(&Json::from("other")));
    // a retry that waits is dropped too
    let tries = Rc::new(Cell::new(0));
    let t = tries.clone();
    let broken = client.use_query("broken", Query::new("broken", move |_| {
        t.set(t.get() + 1);
        async { Err::<Json, _>(QueryError::new("down")) }
    }));
    client.poll(&mut ui);
    assert_eq!(client.wake_at(), Some(1.0));
    client.unmount(broken);
    ui.set_time(1.0);
    client.poll(&mut ui);
    assert_eq!((tries.get(), client.wake_at()), (1, None));
}
```

### 9. Results into an rf-store collection

The signals of a use are the usual way to show a query. An app whose screens read a local [rf-store](data-store.md) (live queries with their own filters and sort, the data grid, a store that the old data layer filled) can keep it: give the query a `show` function that puts the result into a collection. `show` takes the place of the `<path>.data` signals; the status signals (`isPending`, `error.message` ...) are written as always. The writes go through the store's `Writer`, so they apply at the next `store.apply()` as one transaction. The function is small and belongs to the app, because it knows the collection's fields:

```rust
// from: crates/rf-query/tests/store.rs#to-store
/// A `show` function for a query: each new result puts its items into a
/// collection of the store, with the fields the collection has, and takes
/// out the records that are not in the result any more. `items` names the
/// array in the data ("" for data that is the array; for an infinite query
/// the field of each page). The writes go through the store's `Writer`, so
/// they apply at the next `store.apply()`, as one transaction.
fn to_store(writer: rf_store::Writer, collection: &str, fields: &[&str], items: &str) -> impl Fn(&mut Ui, &str, &QueryResult) + 'static {
    let (collection, items) = (collection.to_string(), items.to_string());
    let fields: Vec<String> = fields.iter().map(|f| f.to_string()).collect();
    let written: RefCell<HashSet<Key>> = RefCell::default();
    move |_ui, _path, result| {
        let Some(data) = &result.data else { return };
        let pages: Vec<&Json> = if data.get("pages").is_null() { vec![data] } else { data.get("pages").items().iter().collect() };
        let rows: Vec<&Json> = pages.iter().flat_map(|p| if items.is_empty() { p.items() } else { p.get(&items).items() }).collect();
        let mut now = HashSet::new();
        writer.write(|tx| {
            for row in &rows {
                let key = match row.get("id") {
                    Json::Int(i) => Key::Int(*i),
                    Json::Str(s) => Key::from(s.as_str()),
                    _ => continue,
                };
                let values: Vec<(&str, Value)> = fields.iter().map(|f| (f.as_str(), rf_query::bind::value_of(row.get(f)))).collect();
                tx.put(&collection, key.clone(), values);
                now.insert(key);
            }
            for gone in written.borrow().difference(&now) {
                tx.delete(&collection, gone.clone());
            }
        });
        *written.borrow_mut() = now;
    }
}

#[test]
fn a_query_fills_a_store_collection() {
    let mut store = Store::new();
    store.define(Schema::new("todos").field("title", FieldKind::Text).field("done", FieldKind::Bool)).unwrap();
    let open = store.live(&rf_store::Query::new("todos").filter(rf_store::Filter::eq("done", false)).sort("title")).unwrap();
    let server = Rc::new(RefCell::new(Json::parse(r#"[{"id": 1, "title": "Milk", "done": false}, {"id": 2, "title": "Bread", "done": true}, {"id": 3, "title": "Eggs", "done": false}]"#).unwrap()));
    let s = server.clone();
    let todos = Query::new(query_key!["todos"], move |_| {
        let answer = s.borrow().clone();
        async move { Ok(answer) }
    })
    .show(to_store(store.writer(), "todos", &["title", "done"], ""));
    let mut ui = Ui::new();
    ui.set_time(0.0);
    let mut client = QueryClient::new();
    client.use_query("todos", todos);
    // the app's loop: the client's poll, then the store's apply
    client.settle(&mut ui);
    store.apply();
    assert_eq!(open.len(), 2);
    // the status signals are written as always; the data is in the store
    assert_eq!(ui.data("todos.isSuccess"), Some(&Value::Bool(true)));
    assert_eq!(ui.data("todos.data"), None);
    // the server changes: a refetch puts, patches and takes out records
    *server.borrow_mut() = Json::parse(r#"[{"id": 1, "title": "Milk", "done": true}, {"id": 4, "title": "Tea", "done": false}]"#).unwrap();
    client.invalidate_queries(query_key!["todos"]);
    client.settle(&mut ui);
    store.apply();
    assert_eq!(store.count("todos"), 2);
    let title = store.field("todos", "title").unwrap();
    assert_eq!(open.read().iter().map(|r| r.text(title).to_string()).collect::<Vec<_>>(), ["Tea"]);
    assert!(store.get("todos", &Key::Int(3)).is_none());
}
```

Keep the mutations in rf-query (optimistic updates with `set_query_data` reach the store through the same `show`), and do not write the same collection from other code, or a refetch takes those records out.

### 10. Reads that a CDN keeps

"Optimistic update, then `invalidateQueries` on settled" assumes that the refetch reads the server's state after the write. When the reads are cached by a CDN or a proxy (`Cache-Control: s-maxage=..`), the refetch can get the list from before the write, and the new row goes away again, until the cache expires. The web app has the same bug; a port is the time to fix it.

`client.keep_row(key, row, max_age)` keeps a row in the list of a query until a fetch brings a row with the same key field (`id`, or the query's `row_key`), or until `max_age` passes. The row is put at the start of the list now and into each fetched answer that does not have it yet. Call it in `on_success` with the server's row. The list is the data itself, the field `.items(..)` of the data, or for an infinite query that field of the first page.

```rust
// from: crates/rf-query/tests/query.rs#keep-row
#[test]
fn a_new_row_stays_until_the_cached_list_has_it() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    // the list as a CDN serves it (s-maxage): it lags behind the writes
    let cdn = Rc::new(RefCell::new(vec![Json::obj([("id", Json::from(1)), ("title", Json::from("Milk"))])]));
    let c = cdn.clone();
    let h = client.use_query(
        "todos",
        Query::new("todos", move |_| {
            let rows = Json::Arr(c.borrow().clone());
            async move { Ok(rows) }
        }),
    );
    // the server answers the post with the new row
    let add = Mutation::new(|todo: Json| async move {
        let mut row = todo;
        row.set("id", 2);
        Ok(row)
    })
    .on_success(|qc, row, _todo, _ctx| qc.keep_row("todos", row.clone(), Duration::from_secs(60)))
    .on_settled(|qc, _, _, _, _| qc.invalidate_queries("todos"));
    let add = client.use_mutation("add", add);
    client.settle(&mut ui);
    client.mutate(add, Json::obj([("title", Json::from("Tea"))]));
    client.settle(&mut ui);
    // the refetch came from the CDN's old copy, and the new row stays
    assert_eq!(ui.list_keys("todos.data"), ["2", "1"]);
    // the CDN catches up: its row takes the place of the kept one
    cdn.borrow_mut().insert(0, Json::obj([("id", Json::from(2)), ("title", Json::from("Tea!"))]));
    client.invalidate_queries("todos");
    client.settle(&mut ui);
    assert_eq!(text(&ui, "todos.data.2.title"), "Tea!");
    // it is not kept any more: a list without it is shown as it is
    cdn.borrow_mut().remove(0);
    client.refetch(h);
    client.settle(&mut ui);
    assert_eq!(ui.list_keys("todos.data"), ["1"]);
    // a kept row goes after its max age too
    client.keep_row("todos", Json::obj([("id", Json::from(3)), ("title", Json::from("Rice"))]), Duration::from_secs(60));
    client.poll(&mut ui);
    assert_eq!(ui.list_keys("todos.data"), ["3", "1"]);
    ui.set_time(61.0);
    client.refetch(h);
    client.settle(&mut ui);
    assert_eq!(ui.list_keys("todos.data"), ["1"]);
}
```

Another way: no refetch at all after a write. Put the server's answer into the cache with `set_query_data` (the web app's comments do that), and invalidate only the reads that the CDN does not keep.

### 11. One idempotency key per write

A web app that sends an `Idempotency-Key` with its writes keeps one key per intent (a hook like `useIntentKey`): a second press, or a retry after no answer, of the same write sends the same key, so the server does the write once and replays its first answer. `rf_query::IntentKey` is that: `intent.key(&input)` in the mutation's fetcher gives the same key for the same input until the write settles, and `intent.settle(err)` in `on_settled` lets the key go after a success or a refusal. After an answer that was lost (no answer, a timeout, 408, a 5xx, a 409 `IN_PROGRESS`: `rf_query::answer_lost`) it keeps the key, so the retry cannot write twice:

```rust
// from: crates/rf-query/tests/query.rs#intent
#[test]
fn a_write_keeps_its_idempotency_key_until_its_answer_is_known() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    let gate = Gate::new();
    // what the server saw: the Idempotency-Key header of each post
    let sent = Rc::new(RefCell::new(Vec::<String>::new()));
    let answers = Rc::new(RefCell::new(vec![Err(QueryError::status(503, "busy")), Ok(Json::from("posted")), Err(QueryError::status(400, "too long")), Ok(Json::from("posted"))]));
    // const intent = useIntentKey(); useMutation({ mutationFn: body => post(body, intent.header(body)), onSettled: (_, e) => intent.settle(e) })
    let intent = rf_query::IntentKey::new();
    let (i, s, a) = (intent.clone(), sent.clone(), answers.clone());
    let post = Mutation::new(gate.mutation("post", move |body: Json| {
        s.borrow_mut().push(i.key(&body)); // .header("Idempotency-Key", &key) on the request
        let answer = a.borrow_mut().remove(0);
        async move { answer }
    }))
    .on_settled({
        let intent = intent.clone();
        move |_qc, _data, err, _body, _ctx| intent.settle(err)
    });
    let post = client.use_mutation("post", post);
    let mut send = |body: &str| {
        client.mutate(post, Json::obj([("body", Json::from(body))]));
        gate.release_all();
        client.settle(&mut ui);
    };
    send("Nice!"); // 503: the answer was lost, the post may have landed
    send("Nice!"); // the retry sends the same key: the server replays its answer
    send("Too long text"); // a refusal: the key goes
    send("Too long text"); // so the next try is a new write
    let sent = sent.borrow();
    assert_eq!(sent[0], sent[1]);
    assert_ne!(sent[1], sent[2]);
    assert_ne!(sent[2], sent[3]);
    assert!(!intent.is_held());
}
```

## React Query → rf-query

| React Query | rf-query |
|---|---|
| `new QueryClient({ defaultOptions: { queries, mutations } })` | `QueryClient::with_defaults(Defaults { stale_time, gc_time, retry, retry_delay, refetch_on_mount, refetch_on_window_focus, refetch_on_reconnect, network_mode, mutation_retry })` |
| `<QueryClientProvider>`, `useQueryClient()` | the app owns the client; callbacks get it as `qc` |
| `queryKey: ["todos", id, { page }]` | `query_key!["todos", id, Json::obj([("page", Json::from(page))])]`; `"todos".into()` for one part. The order of an object's fields does not count |
| `useQuery({ queryKey, queryFn })` | `client.use_query("todos", Query::new(key, fetcher))`; unmount: `client.unmount(h)` or `.owner(&token)` |
| `queryFn: ({ queryKey, signal, pageParam }) => ...` | `move \|ctx: QueryContext\| async move { .. }`: `ctx.key`, `ctx.signal` (a `CancelToken`), `ctx.page_param` |
| a `queryFn` around an API client that blocks (no web equivalent) | `rf_query::blocking(&ctx.signal, move \|_\| api.call())`: a worker thread |
| `fetch(url).then(r => r.json())`, axios | `rf_query::fetch_json(&client, Request::get(url))`: a 4xx or 5xx is a `QueryError` with `status`, the body in `data` and its `message` |
| `staleTime: 30_000`, `staleTime: Infinity` | `.stale_time(Duration::from_millis(30_000))`, `.stale_time(Duration::MAX)` |
| `gcTime` (`cacheTime` in v4) | `.gc_time(d)` (5 minutes by default) |
| `enabled: !!id` | `.enabled(b)`; later `client.set_enabled(h, b)` |
| `retry: 3`, `retry: false`, `retry: (n, err) => ..` | `.retry(3)`, `.retry(false)`, `.retry(Retry::when(\|n, err\| ..))` (3 by default for queries, none for mutations) |
| `retryDelay: n => Math.min(1000 * 2 ** n, 30000)` | the default; `.retry_delay(\|n, err\| Duration::..)`. The waits are on the UI clock |
| `refetchOnWindowFocus`, `refetchOnReconnect`, `refetchOnMount` (`true`, `false`, `'always'`) | `.refetch_on_window_focus(..)`, `.refetch_on_reconnect(..)`, `.refetch_on_mount(..)` with `true`, `false` or `Refetch::Always`. Focus is `env.focused`, the network is `env.online` |
| `refetchInterval`, `refetchIntervalInBackground` | `.refetch_interval(d)` (waits while `env.visible` is false), `.refetch_interval_in_background(true)` |
| `networkMode: 'online'`, `'always'` | `NetworkMode::Online` (a fetch waits while offline: `fetchStatus` is `"paused"`), `NetworkMode::Always` |
| deduplication of fetches of one key | the same: uses of one key share one fetch |
| `select: data => ..` | `.select(\|d\| ..)`: per use, the cache keeps the whole data |
| `placeholderData: value`, `keepPreviousData`, `(prev) => ..` | `.placeholder(Placeholder::Data(v))`, `.placeholder(keep_previous_data())`, `Placeholder::With(..)`; `isPlaceholderData` |
| `initialData`, `initialDataUpdatedAt` | `.initial_data(v)`, `.initial_data_updated_at(ui_secs)` |
| `data`, `error`, `status`, `fetchStatus`, `isPending`, `isLoading`, `isFetching`, `isRefetching`, `isSuccess`, `isError`, `isPaused`, `failureCount`, `dataUpdatedAt` | the signals `<path>.data`, `<path>.error.message` ... (step 3); in code `client.result(h)` |
| `refetch()` | `client.refetch(h)` |
| a key that changes with a prop | `client.set_options(h, query)` (or `client.set_key(h, key)` when the fetcher reads `ctx.key`) |
| `useQueries({ queries })` | one `use_query` for each |
| `useInfiniteQuery({ initialPageParam, getNextPageParam, getPreviousPageParam, maxPages })` | `Query::new(..).infinite(initial, \|last, pages, last_param\| ..).previous_page(..).max_pages(n)`, then `client.use_infinite_query(path, q)` |
| `data?.pages[0]?.total` | `.first_page_field("total")` writes `<path>.total`; `result.first_page()` |
| `data.pages.flatMap(p => p.items)` | `.items("items")` writes `<path>.items` |
| `fetchNextPage()`, `fetchPreviousPage()`, `hasNextPage`, `isFetchingNextPage` | `client.fetch_next_page(h)`, `client.fetch_previous_page(h)`; the signals `hasNextPage`, `isFetchingNextPage` ... |
| `useMutation({ mutationFn, mutationKey })` | `client.use_mutation("path", Mutation::new(\|vars\| ..).key(k))` |
| `mutate(vars)`, `mutateAsync(vars)`, `reset()` | `client.mutate(h, vars)` (the result comes at a poll), `client.reset_mutation(h)` |
| `onMutate: async vars => { ...; return ctx }` | `.on_mutate(\|qc, vars\| { ..; ctx })`: it runs at once in `mutate`; no `await` is needed |
| `onError: (err, vars, ctx) => ..` | `.on_error(\|qc, err, vars, ctx\| ..)`: the rollback |
| `onSuccess: (data, vars, ctx) => ..`, `onSettled: (data, err, vars, ctx) => ..` | `.on_success(\|qc, data, vars, ctx\| ..)`, `.on_settled(\|qc, data, err, vars, ctx\| ..)` |
| `isPending`, `isError`, `error`, `data`, `variables`, `submittedAt` of a mutation | the signals `<path>.isPending`, `<path>.error.message`, `<path>.data`, `<path>.variables` ...; in code `client.mutation_result(h)` |
| `queryClient.invalidateQueries({ queryKey, exact, refetchType, predicate })` | `client.invalidate_queries(key)`, or `Filter::key(k).exact().refetch_type(RefetchType::All).predicate(..)`. A key matches every key it starts |
| `queryClient.setQueryData(key, updater)` | `client.set_query_data(key, \|old\| Some(new))`; `None` changes nothing |
| `queryClient.getQueryData(key)` | `client.get_query_data(&key)` |
| `queryClient.setQueriesData(filters, updater)`, `getQueriesData(filters)` | `client.set_queries_data(filter, \|old\| ..)`, `client.get_queries_data(filter)` |
| `queryClient.cancelQueries(filters)` | `client.cancel_queries(filter)`: the fetch stops, its late answer is dropped |
| `queryClient.refetchQueries`, `removeQueries`, `resetQueries`, `clear` | `client.refetch_queries`, `client.remove_queries`, `client.reset_queries`, `client.clear` |
| `queryClient.prefetchQuery`, `fetchQuery`, `ensureQueryData` | `client.prefetch_query(q)`, `client.fetch_query(q)` and `client.ensure_query_data(q)` (a `Promise`) |
| `useIsFetching()`, `useIsMutating()` | `client.is_fetching(filter)`, `client.is_mutating(key)`; as signals: `client.status_signals("net")` writes `net.isFetching` and `net.isMutating` |
| `queryClient.getQueryState(key).isInvalidated`, `isStale` | `client.is_stale(&key)` |
| a limit of fetches at once, sections on the screen first (no React Query option) | `Defaults { max_fetches: Some(n), .. }`, `.priority(Priority::NEAR)`, `client.set_priority(h, p)`; `isQueued` |
| cancel on unmount (`signal` read in the `queryFn`) | waiting fetches are always dropped; `.cancel_on_unmount(true)` or `Defaults::cancel_on_unmount` for running ones |
| a list read through a CDN that lags behind a write (no React Query option) | `qc.keep_row(key, server_row, max_age)` in `on_success`, step 10 |
| a local store fed by the server data (rf-store) | `.show(to_store(store.writer(), "todos", &["title"], ""))`, step 9 |
| an `Idempotency-Key` per intent (`useIntentKey` of the app) | `let intent = IntentKey::new()`; `intent.key(&vars)` in the fetcher, `intent.settle(err)` in `on_settled`; `answer_lost(err)`, `new_key()` |
| `persistQueryClient`, `PersistQueryClientProvider` | `client.persist(Persister::new(storage))` |
| `createSyncStoragePersister({ storage, key, throttleTime })`, `createAsyncStoragePersister` | `Persister::new(rf_net::Storage::open("app")?).key(k).throttle(d)` |
| `maxAge`, `buster`, `dehydrateOptions.shouldDehydrateQuery` | `.max_age(d)`, `.buster(s)`, `.should_persist(\|key\| ..)` |
| `persister.removeClient()` | `client.remove_persisted()` |

## Check it works

Test a screen headless, with a fake fetcher or rf-net's `MockTransport`. `client.settle(&mut ui)` polls until no fetch and no mutation is on its way. It waits for answers from rf-net's worker threads, and it moves the UI clock (`ui.set_time`) to each retry, so a test of retries takes no time:

```rust
// from: crates/rf-query/tests/query.rs#retry
#[test]
fn a_failed_fetch_is_tried_again_with_backoff_on_the_ui_clock() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    let tries = Rc::new(Cell::new(0));
    let t = tries.clone();
    // fails twice, then answers
    let flaky = move |_| {
        t.set(t.get() + 1);
        let n = t.get();
        async move { if n < 3 { Err(QueryError::status(503, "busy")) } else { Ok(Json::from("ok")) } }
    };
    let h = client.use_query("q", Query::new("flaky", flaky));
    client.poll(&mut ui);
    assert_eq!(tries.get(), 1);
    // the first retry waits 1 s, the second 2 s (React Query's default delay)
    assert_eq!(client.wake_at(), Some(1.0));
    assert_eq!(client.result(h).failure_count, 1);
    assert!(client.result(h).is_fetching()); // still fetching while it waits
    // settle moves the UI clock to each retry: no sleep
    assert!(client.settle(&mut ui));
    assert_eq!(tries.get(), 3);
    assert_eq!(ui.now(), 3.0);
    assert_eq!(client.result(h).data, Some(Json::from("ok")));
    assert_eq!(client.result(h).failure_count, 0);
    // idle: no timer, no wake
    assert_eq!(client.wake_at(), None);
}
```

- With rf-testkit, put the client in your `Driver`: `frame` calls `client.poll(ui)`, `wake_at` returns `client.wake_at()`. After an action, call `client.settle(&mut app.ui)` and then `app.frame()` (the `settle` function of the screen above).
- To see the state between a press and the answer, hold the answer: wrap the fake fetchers with a `rf_query::testing::Gate` (step 4), or let a mock handler wait for the test (the `Server::hold` of `crates/rf-query/tests/screen.rs`). A held answer never settles by itself: release it before `client.settle`, or use `client.poll`. `gate.started()` lists the fetches in the order they started, `gate.waiting()` the ones held.
- Run the tests: `cargo test --release -p rf-query`.

## Common mistakes

- **No poll.** Nothing moves without `client.poll(&mut ui)` in the loop: answers wait, signals stay as they were.
- **No waker.** Without `client.set_waker`, an answer waits for the next input or timer of the loop.
- **Time between polls.** The client reads the clock at each poll. A call between polls (`fetch_query` after `ui.set_time` in a test) uses the time of the last poll.
- **`set_key` with a fetcher that holds old values.** A fetcher made with `id` in it fetches that `id` again. Make a new `Query` and call `set_options`, or read the key from `ctx.key`.
- **An optimistic update without `cancel_queries`.** A fetch that was on its way can land after `set_query_data` and overwrite the new row. Call `qc.cancel_queries(key)` first in `on_mutate`, as on the web.
- **Milliseconds.** The web's times are milliseconds; rf-query takes a `Duration`: `staleTime: 30_000` is `Duration::from_millis(30_000)`.

What rf-query does not have: Suspense (`useSuspenseQuery`), the callbacks of one `mutate(vars, { onSuccess })` call (put them on the `Mutation`), `structuralSharing` and `notifyOnChangeProps` (not needed: only changed signals are written), an `isStale` signal (staleness changes with time; read `client.is_stale(&key)`), `queryKeyHashFn`, `meta`, the devtools, and a cache shared between windows or processes. Write a gap to the port's `PORTING_GAPS.md` when an app needs one of them.
