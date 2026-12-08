# Async work: cancel tokens, promises, scopes

A web app starts slow work (a `fetch`, a search, a parse) and stops it with an `AbortController` when the user leaves the screen or types a new query. renderfi has the same parts, without a runtime and without crates from crates.io:

| part | where | the web's name |
|---|---|---|
| `CancelToken` | `rf_util::cancel` (also `renderfi::CancelToken`, `rf_net::CancelToken`) | `AbortController` and `AbortSignal` in one type |
| `Promise<T>` | `rf_util::promise` | `Promise`: a value that comes later; a Rust `Future` |
| `spawn_blocking` | `rf_util::promise` | a Web Worker for one job |
| `Ui::scope(node)` | renderfi | the `AbortController` a component makes in `useEffect` and aborts at unmount |
| `Request::signal`, `UiExecutor::spawn_in` | rf-net | `fetch(url, { signal })` |
| `rfCreateCancelGroup`, `rfCancel`, `RfFetchInfo.cancelGroup` | the C API | the same for C and the bindings |

Results come on the owner thread: futures run in the `UiExecutor` (or your own executor) on the UI thread, and C callbacks run in `rfUpdate`. No UI code needs a lock.

## Cancel tokens

- `CancelToken::new()`; `token.cancel()` ends it (`controller.abort()`), `token.is_cancelled()` and `token.reason()` read it (`signal.aborted`, `signal.reason`), `token.check()?` stops a loop (`throwIfAborted`).
- `CancelToken::with_timeout(d)` ends by itself with `CancelReason::Timeout` (`AbortSignal.timeout`). A request in it ends with `Error::Timeout`.
- `token.child()` ends with its parent and can also end alone: one token for the app, a child per screen, a child per search. `CancelToken::any(&[a, b])` ends with the first of them (`AbortSignal.any`).
- `token.on_cancel(f)` runs `f` once, on the thread that cancels; dropping the returned `Listener` removes it. `token.cancelled().await` waits for it, and `token.run(fut).await` gives `Err(reason)` when the token ends first (the future is dropped, and requests it waits for stop with it).
- A token costs one allocation; a child that is dropped leaves nothing behind in its parent.

One token stops a group of requests:

```rust
// from: crates/rf-net/tests/mock.rs#signal
#[test]
fn a_cancel_token_stops_a_group_of_requests() {
    let (mock, client) = setup();
    mock.on("GET", "/v1/slow", |_| MockResponse::text("late").pause(Duration::from_secs(5)));
    mock.on("GET", "/v1/fast", |_| MockResponse::text("now"));
    // one token for a screen: every request of the screen stops with it
    let screen = rf_net::CancelToken::new();
    let a = client.fetch(Request::get("slow").signal(&screen));
    let b = client.fetch(Request::get("slow").signal(&screen.child()));
    let done = client.fetch(Request::get("fast").signal(&screen)).wait().unwrap();
    let t = Instant::now();
    screen.cancel();
    assert_eq!(a.wait().unwrap_err(), Error::Cancelled);
    assert_eq!(b.wait().unwrap_err(), Error::Cancelled);
    assert!(t.elapsed() < Duration::from_secs(2));
    // a request that ended before the cancel keeps its answer
    assert_eq!(done.text(), "now");
    // a token that ended before the request: it never starts
    assert_eq!(client.fetch(Request::get("fast").signal(&screen)).wait().unwrap_err(), Error::Cancelled);
    assert_eq!(mock.requests().iter().filter(|r| r.url.ends_with("/fast")).count(), 1);
    // AbortSignal.timeout: a timed out token is Error::Timeout
    let limit = rf_net::CancelToken::with_timeout(Duration::from_millis(50));
    assert_eq!(client.fetch(Request::get("slow").signal(&limit)).wait().unwrap_err(), Error::Timeout);
}
```

## Tasks that stop with a screen

`exec.spawn_in(&token, async { ... })` is a task of the `UiExecutor` that is dropped when the token ends: it gives no message, and the requests it waits for are cancelled.

```rust
// from: crates/rf-net/src/exec.rs#spawn-in
    #[test]
    fn a_cancelled_token_drops_its_tasks_without_a_message() {
        let exec: UiExecutor<u32> = UiExecutor::new(|| {});
        let screen = CancelToken::new();
        let shared = crate::fetch::Shared::new(None);
        let fetch = crate::Fetch::new(shared.clone());
        exec.spawn_in(&screen, async move { fetch.await.map(|_| 1).unwrap_or(2) });
        exec.spawn_in(&screen.child(), std::future::pending::<u32>());
        exec.spawn(async { 3 });
        assert_eq!(exec.run(), [3]);
        assert_eq!(exec.len(), 2);
        // leaving the screen: both tasks go, and the request with them
        screen.cancel();
        assert!(exec.has_ready());
        assert!(exec.run().is_empty());
        assert!(exec.is_empty());
        assert!(shared.is_cancelled());
    }
```

## Scopes: work owned by a node

`ui.scope(node)` is a token that ends with `CancelReason::Gone` when the node is destroyed: at once by `ui.destroy`, else at the next update (a row of a `repeat` that goes, a route that is left). It is the hook point for "cancel on unmount": the work belongs to the part of the UI it is for. It costs nothing while no scope exists; keep one per screen or panel, not one per row.

```rust
// from: crates/renderfi/src/scope.rs#scope
    #[test]
    fn a_scope_ends_when_its_node_or_an_ancestor_goes() {
        let mut ui = Ui::new();
        let root = ui.load_markup(r#"<box><box id="page"><box id="panel"/></box><box id="side"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        let (page, panel, side) = (ui.find("page").unwrap(), ui.find("panel").unwrap(), ui.find("side").unwrap());
        let a = ui.scope(panel);
        assert_eq!(ui.scope(panel), a);
        let b = ui.scope(side);
        let child = a.child();
        assert_eq!(ui.scope_count(), 2);
        // the parent of the panel goes: at once
        ui.destroy(page).unwrap();
        assert_eq!(a.reason(), Some(CancelReason::Gone));
        assert!(child.is_cancelled());
        assert!(!b.is_cancelled());
        assert_eq!(ui.scope_count(), 1);
        // a gone node gives an ended token
        assert!(ui.scope(panel).is_cancelled());
        // removed another way: the next update ends it
        ui.context_mut().destroy(side).unwrap();
        ui.update(100.0, 100.0);
        assert_eq!(b.reason(), Some(CancelReason::Gone));
        assert_eq!(ui.scope_count(), 0);
    }
```

The router gives the same per route: `router.signal()` (see [routes and history](navigation.md#work-that-belongs-to-a-route)).

## Promises and blocking work

- `let (promise, resolver) = Promise::new();` then `resolver.resolve(v)` from any thread. A resolver dropped without a value ends the promise with `CancelReason::Gone`.
- `promise.await` (any executor), `promise.try_take()` once per frame, or `promise.wait()` on a worker thread.
- `spawn_blocking(&token, |t| work(t))` runs slow work on a worker thread and gives a promise; when the token ends first, the promise ends at once with the reason. The web has no threads: there the work runs at once.
- `promise.with_signal(&token)` ends a promise with the token's reason.

## From C and the bindings

- `rfCreateCancelGroup` with an `RfCancelGroupInfo`: a `parent` group, a `node` (the group ends with `RF_CANCEL_REASON_GONE` when the node is destroyed) and `timeoutMs`. `rfCancel` ends it, `rfGetCancelReason` reads it, `rfDestroyCancelGroup` forgets the handle.
- `RfFetchInfo.cancelGroup`: the request stops with `RF_NET_ERROR_CANCELLED` (or `RF_NET_ERROR_TIMEOUT`) when the group ends. A request that ended before keeps its answer.
- `rfFetch` gives a handle at once; its callback gets the events in `rfUpdate`, on the owner thread, and the last one is `RF_FETCH_EVENT_DONE`. `rfFetchCancel` stops one request.
- The spec marks `rfFetch` with `async=callback key=callback:type done=RF_FETCH_EVENT_DONE`, so the bindings make an awaitable call of it: `ui.net.fetch_async(info)` in Python (an asyncio future inside a running loop, else a `concurrent.futures.Future`), `rf::fetchAsync(ctx, &info)` in C++ (a `std::future<rf::FetchEventAnswer>`), `ui.net.fetchAsync(&info)` in Swift (`async throws`). The answer holds the handle (read the body with `rfFetchGetBody`, `ui.net.fetchGetBody` in the bindings, then release it), a copy of the last event and its message.

```python
# from: examples/python/async_fetch.py#py-async
async def pump(ui, *futures):
    """The event loop of the app: update delivers the requests' events (on
    this thread); asyncio runs the code that awaits them."""
    while not all(f.done() for f in futures):
        ui.update(300.0, 200.0)
        await asyncio.sleep(0.005)


async def load_items(ui, url, group):
    """useEffect(() => { fetch(url, { signal }) ... }) without the effect:
    the request is started by the code that needs it and stops with its group."""
    done = ui.net.fetch_async(rf.RfFetchInfo(url=url, cancelGroup=group))
    await pump(ui, done)
    answer = await done
    try:
        if answer.event.error != rf.RF_NET_OK:
            return "error: " + answer.texts["message"]
        return ui.net.fetch_get_body(answer.handle).decode()  # the bytes, copied
    finally:
        ui.net.fetch_release(answer.handle)
```

## Porting React data fetching

renderfi has no effects with dependency lists. Start work where the reason for it happens (an action, a navigation, a frame that shows a screen) and tie it to a token:

| React | renderfi |
|---|---|
| `useEffect(() => { const c = new AbortController(); fetch(url, { signal: c.signal }).then(setData); return () => c.abort() }, [id])` | on the action or `take_navigations()` that changes `id`: `client.fetch(Request::get(url).signal(&router.signal()))` in `exec.spawn_in(&scope, ...)`; the task's message sets the data with `ui.set_data` |
| unmount aborts | `ui.scope(node)`, `router.signal()`: they end when the node or the route goes |
| a search box that aborts the last request | keep a child token; `old.cancel()` and a new `parent.child()` for each query |
| `AbortSignal.timeout(5000)` | `CancelToken::with_timeout(Duration::from_secs(5))` or `Request::timeout` |
| `Promise.race`, `AbortSignal.any` | `token.run(fut)`, `CancelToken::any` |
| loading, error and data state (`useQuery`, `useSWR`) | three signals the task writes: `user.loading`, `user.error`, `user.name`; markup binds them (`class`, `display`, `text`) |
| retry | a loop in the task: `for attempt in 0..3 { match fetch.await { Ok(r) => break, Err(e) if attempt < 2 => continue, ... } }` |
| stale data while it reloads (SWR) | keep the old data paths, set `user.loading` to true, set the new data when it comes |
| a cache shared by screens (React Query, SWR): `useQuery`, `useMutation`, `invalidateQueries` | [rf-query](howto-query.md): the same hooks and rules, one call each, with the results as signals |

The data paths are [signals](state.md): a task that ends writes `user.loading`, `user.error` and `user.name`, and every expression and binding that reads them changes, with no diff. A [watch](state.md#watches-work-outside-the-ui) may start the request when a signal changes (a search query); give the request a child token and cancel the last one first, so only the newest answer arrives.
