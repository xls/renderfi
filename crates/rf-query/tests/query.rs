//! The rules of React Query, one test each, with fake fetchers and the UI
//! clock. Nothing sleeps: retries and intervals move `ui.set_time`.

use renderfi::{PageState, Ui, Value};
use rf_query::{
    Defaults, Filter, MemoryStorage, Mutation, NetworkMode, Persister, Priority, Query, QueryClient, QueryError, QueryKey, Refetch, Retry, keep_previous_data, query_key,
};
use rf_query::testing::Gate;
use rf_util::Json;
use rf_util::promise::Promise;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

fn ui() -> Ui {
    let mut ui = Ui::new();
    ui.set_time(0.0);
    ui
}

/// A fetcher that counts its calls and answers `{"n": <call>}`.
fn counting(calls: &Rc<Cell<u32>>) -> impl Fn(rf_query::QueryContext) -> std::future::Ready<Result<Json, QueryError>> + 'static {
    let calls = calls.clone();
    move |_| {
        calls.set(calls.get() + 1);
        std::future::ready(Ok(Json::obj([("n", Json::from(calls.get()))])))
    }
}

fn text(ui: &Ui, path: &str) -> String {
    match ui.data(path) {
        Some(Value::String(s)) => s.to_string(),
        Some(v) => format!("{v:?}"),
        None => String::new(),
    }
}

// region: use-query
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
// endregion

#[test]
fn a_disabled_query_waits_until_it_is_enabled() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    let calls = Rc::new(Cell::new(0));
    let h = client.use_query("user", Query::new(query_key!["user", 1], counting(&calls)).enabled(false));
    client.settle(&mut ui);
    assert_eq!(calls.get(), 0);
    let r = client.result(h);
    assert!(r.is_pending() && !r.is_fetching() && !r.is_loading());
    client.set_enabled(h, true);
    client.settle(&mut ui);
    assert_eq!(calls.get(), 1);
    // refetch works also on a disabled use
    client.set_enabled(h, false);
    client.refetch(h);
    client.settle(&mut ui);
    assert_eq!(calls.get(), 2);
}

// region: retry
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
// endregion

#[test]
fn a_fetch_that_keeps_failing_ends_in_error_after_three_retries() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    let h = client.use_query("q", Query::new("broken", |_| async { Err::<Json, _>(QueryError::status(500, "down")) }));
    assert!(client.settle(&mut ui));
    let r = client.result(h);
    assert!(r.is_error() && r.is_loading_error());
    assert_eq!(r.failure_count, 4);
    assert_eq!(ui.now(), 1.0 + 2.0 + 4.0);
    assert_eq!(text(&ui, "q.error.message"), "down");
    assert_eq!(ui.data("q.error.status"), Some(&Value::Int(500)));
    // retry: false and a function
    let h2 = client.use_query("q2", Query::new("broken2", |_| async { Err::<Json, _>(QueryError::new("x")) }).retry(false));
    client.settle(&mut ui);
    assert_eq!(client.result(h2).failure_count, 1);
    let h3 = client.use_query("q3", Query::new("broken3", |_| async { Err::<Json, _>(QueryError::status(404, "gone")) }).retry(Retry::when(|_, e| e.status >= 500)));
    client.settle(&mut ui);
    assert_eq!(client.result(h3).failure_count, 1);
}

#[test]
fn focus_and_reconnect_fetch_stale_queries_and_offline_fetches_wait() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    let calls = Rc::new(Cell::new(0));
    let h = client.use_query("q", Query::new("feed", counting(&calls)));
    client.settle(&mut ui);
    assert_eq!(calls.get(), 1);
    // the window loses and gets the focus: stale (staleTime 0), so it is fetched
    ui.set_page_state(PageState { focused: false, ..PageState::default() });
    client.poll(&mut ui);
    ui.set_page_state(PageState::default());
    client.settle(&mut ui);
    assert_eq!(calls.get(), 2);
    // offline: a refetch waits (fetchStatus "paused"), and starts at the reconnect
    ui.set_page_state(PageState { online: false, ..PageState::default() });
    client.poll(&mut ui);
    client.refetch(h);
    client.poll(&mut ui);
    assert!(client.result(h).is_paused());
    assert_eq!(text(&ui, "q.fetchStatus"), "paused");
    assert_eq!(calls.get(), 2);
    assert!(client.settle(&mut ui)); // a paused fetch does not keep settle waiting
    ui.set_page_state(PageState::default());
    client.settle(&mut ui);
    assert_eq!(calls.get(), 3);
    // networkMode 'always' fetches offline; refetchOnWindowFocus false does not refetch
    ui.set_page_state(PageState { online: false, ..PageState::default() });
    let a = client.use_query("a", Query::new("always", counting(&calls)).network_mode(NetworkMode::Always).refetch_on_window_focus(false));
    client.settle(&mut ui);
    assert!(client.result(a).is_success());
}

#[test]
fn an_interval_fetches_while_the_window_is_seen_and_an_idle_client_has_no_timer() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    let calls = Rc::new(Cell::new(0));
    let h = client.use_query("q", Query::new("clock", counting(&calls)).refetch_interval(Duration::from_secs(10)));
    client.settle(&mut ui);
    assert_eq!((calls.get(), client.wake_at()), (1, Some(10.0)));
    ui.set_time(10.0);
    client.settle(&mut ui);
    assert_eq!(calls.get(), 2);
    // hidden: the interval goes on but does not fetch
    ui.set_page_state(PageState { visible: false, ..PageState::default() });
    ui.set_time(20.0);
    client.settle(&mut ui);
    assert_eq!(calls.get(), 2);
    client.unmount(h);
    ui.set_time(30.0);
    client.poll(&mut ui);
    assert_eq!(client.wake_at(), None);
}

#[test]
fn a_query_nothing_uses_goes_after_its_gc_time() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    let calls = Rc::new(Cell::new(0));
    let q = Query::new("q", counting(&calls)).gc_time(Duration::from_secs(60));
    let h = client.use_query("q", q.clone());
    client.settle(&mut ui);
    client.unmount(h);
    ui.set_time(59.0);
    client.poll(&mut ui);
    assert!(client.get_query_data(&"q".into()).is_some());
    // gc needs no timer of its own: it runs at a poll that comes anyway
    assert_eq!(client.wake_at(), None);
    ui.set_time(60.0);
    client.poll(&mut ui);
    assert!(client.get_query_data(&"q".into()).is_none());
}

#[test]
fn select_placeholder_and_keep_previous_data() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    // page 1 answers at once, page 2 when the test says so
    let held = Rc::new(RefCell::new(Vec::new()));
    let page = |n: i64| {
        let held = held.clone();
        let fetch = move |_| {
            let answer = Ok(Json::obj([("page", Json::from(n))]));
            let p = if n == 1 {
                Promise::ready(answer)
            } else {
                let (p, r) = Promise::new();
                held.borrow_mut().push((r, answer));
                p
            };
            async move { p.await.unwrap_or(Err(QueryError::cancelled())) }
        };
        Query::new(query_key!["list", n], fetch).placeholder(keep_previous_data())
    };
    let h = client.use_query("list", page(1));
    client.settle(&mut ui);
    // the component renders with page 2: new options (set_key is enough when the fetcher reads ctx.key)
    client.set_options(h, page(2));
    client.poll(&mut ui);
    // until page 2 is there, page 1 shows, marked as a placeholder
    let r = client.result(h);
    assert!(r.is_placeholder_data && r.is_success());
    assert_eq!(r.data.unwrap().get("page"), &Json::from(1));
    assert_eq!(ui.data("list.isPlaceholderData"), Some(&Value::Bool(true)));
    let (resolver, answer) = held.borrow_mut().remove(0);
    resolver.resolve(answer);
    client.settle(&mut ui);
    assert_eq!(ui.data("list.data.page"), Some(&Value::Int(2)));
    assert_eq!(ui.data("list.isPlaceholderData"), Some(&Value::Bool(false)));
    // a placeholder value goes through select
    let p = client.use_query("p", Query::new("slow", |_| std::future::pending()).placeholder(rf_query::Placeholder::Data(Json::from(1))).select(|d| Json::from(d.as_i64().unwrap_or(0) * 10)));
    client.poll(&mut ui);
    assert_eq!(client.result(p).data, Some(Json::from(10)));
}

#[test]
fn invalidate_marks_stale_by_prefix_and_fetches_the_queries_in_use() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    let (a, b, c) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let stale = Duration::MAX; // staleTime: Infinity
    client.use_query("one", Query::new(query_key!["todos", 1], counting(&a)).stale_time(stale));
    let two = client.use_query("two", Query::new(query_key!["todos", 2], counting(&b)).stale_time(stale));
    client.use_query("user", Query::new(query_key!["user"], counting(&c)).stale_time(stale));
    client.settle(&mut ui);
    client.unmount(two);
    client.invalidate_queries(query_key!["todos"]);
    client.settle(&mut ui);
    // ["todos", 1] is in use: fetched again; ["todos", 2] is only stale; ["user"] is untouched
    assert_eq!((a.get(), b.get(), c.get()), (2, 1, 1));
    assert!(client.is_stale(&query_key!["todos", 2]));
    assert!(!client.is_stale(&query_key!["user"]));
    // an exact filter and a predicate
    client.invalidate_queries(Filter::key(query_key!["todos"]).exact());
    client.invalidate_queries(Filter::all().predicate(|k| k.parts()[0] == Json::from("user")));
    client.settle(&mut ui);
    assert_eq!((a.get(), c.get()), (2, 2));
}

#[test]
fn cancel_queries_stops_a_fetch_and_its_late_answer_is_dropped() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    let resolvers = Rc::new(RefCell::new(Vec::new()));
    let r = resolvers.clone();
    let held = move |_| {
        let (p, res) = Promise::new();
        r.borrow_mut().push(res);
        async move { p.await.unwrap_or(Err(QueryError::cancelled())) }
    };
    let h = client.use_query("q", Query::new("held", held));
    client.poll(&mut ui);
    assert!(client.result(h).is_fetching());
    client.set_query_data("held", |_| Some(Json::from("mine")));
    client.cancel_queries("held");
    client.poll(&mut ui);
    assert!(!client.result(h).is_fetching());
    resolvers.borrow_mut().remove(0).resolve(Ok(Json::from("old answer")));
    client.poll(&mut ui);
    assert_eq!(client.result(h).data, Some(Json::from("mine")));
    assert_eq!(text(&ui, "q.data"), "mine");
}

#[test]
fn set_query_data_get_and_set_queries_data_remove_and_reset() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    client.set_query_data(query_key!["todo", 1], |_| Some(Json::obj([("done", Json::from(false))])));
    client.set_query_data(query_key!["todo", 2], |_| Some(Json::obj([("done", Json::from(false))])));
    client.set_queries_data(query_key!["todo"], |old| {
        let mut new = old.clone();
        new.set("done", true);
        Some(new)
    });
    let all = client.get_queries_data(query_key!["todo"]);
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|(_, d)| d.get("done") == &Json::from(true)));
    // an updater that returns None changes nothing (undefined on the web)
    assert!(client.set_query_data(query_key!["todo", 1], |_| None).is_none());
    client.remove_queries(query_key!["todo", 1]);
    assert!(client.get_query_data(&query_key!["todo", 1]).is_none());
    let calls = Rc::new(Cell::new(0));
    let h = client.use_query("t", Query::new(query_key!["todo", 2], counting(&calls)).stale_time(Duration::MAX));
    client.settle(&mut ui);
    assert_eq!(calls.get(), 0); // fresh data from set_query_data
    client.reset_queries(query_key!["todo"]);
    assert!(client.result(h).is_loading());
    client.settle(&mut ui);
    assert_eq!(calls.get(), 1);
}

#[test]
fn fetch_query_prefetch_and_ensure_query_data() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    let calls = Rc::new(Cell::new(0));
    let q = Query::new("detail", counting(&calls)).stale_time(Duration::from_secs(60));
    client.prefetch_query(q.clone());
    client.settle(&mut ui);
    assert_eq!(calls.get(), 1);
    // fresh: from the cache at once
    let mut p = client.fetch_query(q.clone());
    assert_eq!(p.try_take().unwrap().unwrap().unwrap().get("n"), &Json::from(1));
    ui.set_time(61.0);
    client.poll(&mut ui); // calls between polls use the time of the last poll
    let mut p = client.fetch_query(q.clone());
    assert!(p.try_take().is_none());
    client.settle(&mut ui);
    assert_eq!(p.try_take().unwrap().unwrap().unwrap().get("n"), &Json::from(2));
    // ensure: stale data is fine
    ui.set_time(500.0);
    let mut p = client.ensure_query_data(q);
    assert_eq!(p.try_take().unwrap().unwrap().unwrap().get("n"), &Json::from(2));
}

#[test]
fn a_mutation_rolls_back_on_error_and_retries_when_asked() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    client.set_query_data("count", |_| Some(Json::from(1)));
    let fail = Rc::new(Cell::new(true));
    let f = fail.clone();
    let add = Mutation::new(move |by: Json| {
        let fail = f.get();
        async move { if fail { Err(QueryError::status(409, "no")) } else { Ok(by) } }
    })
    .on_mutate(|qc, by| {
        qc.cancel_queries("count");
        let before = qc.get_query_data(&"count".into()).cloned().unwrap_or(Json::Null);
        qc.set_query_data("count", |old| Some(Json::from(old.and_then(Json::as_i64).unwrap_or(0) + by.as_i64().unwrap_or(0))));
        before
    })
    .on_error(|qc, _e, _by, before| {
        qc.set_query_data("count", |_| Some(before.clone()));
    });
    let h = client.use_mutation("add", add);
    client.poll(&mut ui);
    assert_eq!(ui.data("add.isIdle"), Some(&Value::Bool(true)));
    client.mutate(h, 5);
    assert_eq!(client.get_query_data(&"count".into()), Some(&Json::from(6)));
    client.settle(&mut ui);
    assert_eq!(client.get_query_data(&"count".into()), Some(&Json::from(1)));
    assert_eq!(text(&ui, "add.error.message"), "no");
    assert_eq!(ui.data("add.variables"), Some(&Value::Int(5)));
    assert_eq!(client.is_mutating(None), 0);
    // the server takes it now; a mutation key counts in is_mutating
    let ok = Mutation::new(|v: Json| async move { Ok(v) }).key(query_key!["inc"]).retry(2);
    let h2 = client.use_mutation("ok", ok);
    fail.set(false);
    client.mutate(h2, 1);
    assert_eq!(client.is_mutating(Some(&query_key!["inc"])), 1);
    client.settle(&mut ui);
    assert!(client.mutation_result(h2).is_success());
    client.reset_mutation(h2);
    client.poll(&mut ui);
    assert_eq!(text(&ui, "ok.status"), "idle");
}

// region: infinite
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
// endregion
// endregion

#[test]
fn max_pages_and_previous_pages() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    let q = Query::new("nums", |ctx: rf_query::QueryContext| {
        let n = ctx.page_param.as_i64().unwrap_or(0);
        async move { Ok(Json::obj([("n", Json::from(n))])) }
    })
    .infinite(5, |_, _, p| Some(Json::from(p.as_i64().unwrap_or(0) + 1)))
    .previous_page(|_, _, p| p.as_i64().filter(|&n| n > 0).map(|n| Json::from(n - 1)))
    .max_pages(2);
    let h = client.use_infinite_query("nums", q);
    client.settle(&mut ui);
    client.fetch_next_page(h);
    client.settle(&mut ui);
    client.fetch_next_page(h);
    client.settle(&mut ui);
    assert_eq!(client.get_query_data(&"nums".into()).unwrap().get("pageParams"), &Json::arr([6, 7]));
    assert!(client.fetch_previous_page(h));
    client.settle(&mut ui);
    assert_eq!(client.get_query_data(&"nums".into()).unwrap().get("pageParams"), &Json::arr([5, 6]));
    assert!(client.result(h).has_previous_page);
}

// region: persist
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
// endregion

#[test]
fn a_saved_cache_older_than_max_age_is_thrown_away() {
    let storage = MemoryStorage::new();
    let wall = Rc::new(Cell::new(1000.0));
    let w = wall.clone();
    let make = move |s: &MemoryStorage| {
        let w = w.clone();
        Persister::new(s.clone()).max_age(Duration::from_secs(3600)).throttle(Duration::ZERO).wall_clock(move || w.get())
    };
    let mut ui = ui();
    let mut client = QueryClient::new();
    client.persist(make(&storage));
    client.set_query_data("a", |_| Some(Json::from(1)));
    client.poll(&mut ui);
    assert!(!storage.get_item_for_test("REACT_QUERY_OFFLINE_CACHE").is_empty());
    wall.set(1000.0 + 3601.0);
    let mut client = QueryClient::new();
    client.persist(make(&storage));
    client.poll(&mut ui);
    assert!(client.get_query_data(&QueryKey::from("a")).is_none());
}

#[test]
fn defaults_apply_to_every_query() {
    let mut ui = ui();
    let mut client = QueryClient::with_defaults(Defaults { stale_time: Duration::from_secs(10), refetch_on_mount: Refetch::Always, ..Defaults::default() });
    let calls = Rc::new(Cell::new(0));
    let q = Query::new("x", counting(&calls));
    let h = client.use_query("x", q.clone());
    client.settle(&mut ui);
    client.unmount(h);
    client.use_query("x", q);
    client.settle(&mut ui);
    assert_eq!(calls.get(), 2); // refetchOnMount: 'always'
    assert!(!client.is_stale(&"x".into()));
}

#[test]
fn an_owner_token_unmounts_the_use() {
    let mut ui = ui();
    let mut client = QueryClient::new();
    let screen = rf_util::cancel::CancelToken::new();
    let calls = Rc::new(Cell::new(0));
    client.use_query("x", Query::new("x", counting(&calls)).owner(&screen).refetch_interval(Duration::from_secs(5)));
    client.settle(&mut ui);
    screen.cancel();
    client.poll(&mut ui);
    ui.set_time(5.0);
    client.poll(&mut ui);
    assert_eq!(calls.get(), 1);
    assert_eq!(client.wake_at(), None);
}

/// A small helper of this test file: the text in a memory storage.
trait ItemText {
    fn get_item_for_test(&self, key: &str) -> String;
}

impl ItemText for MemoryStorage {
    fn get_item_for_test(&self, key: &str) -> String {
        rf_query::PersistStorage::get_item(self, key).unwrap_or_default()
    }
}

/// A fetcher held by the gate that answers with its key's name.
fn held(gate: &Gate, name: &str) -> Query {
    Query::new(
        name,
        gate.query(|ctx: rf_query::QueryContext| {
            let name = ctx.key.parts()[0].clone();
            async move { Ok(name) }
        }),
    )
}

fn names(keys: Vec<QueryKey>) -> Vec<String> {
    keys.iter().map(|k| k.parts()[0].as_str().unwrap_or("").to_string()).collect()
}

// region: priority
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
// endregion

// region: unmount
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
// endregion

// region: optimistic-gate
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
// endregion

// region: keep-row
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
// endregion

// region: blocking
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
// endregion

// region: intent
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
// endregion
