# Port React Query hooks with rf-query

Server data that the web app keeps in React Query (TanStack Query) goes to `rf-query`, one call per hook. Do not write a cache, a retry loop, an invalidation list or an optimistic update by hand: that was the largest cost and the main source of bugs of an earlier port. The guide is [howto-query.md](../../../docs/guide/howto-query.md); its table names the call for each option and `queryClient` method.

1. **One client** for the app: `QueryClient::with_defaults(Defaults { .. })` with the web's `defaultOptions` (times are a `Duration`: `staleTime: 30_000` is `Duration::from_millis(30_000)`). Set its waker, and call `client.poll(&mut ui)` once per turn of the loop, before drawing; the loop sleeps until `client.timeout(ui.now())`.
2. **A `useQuery`** becomes `client.use_query("path", Query::new(query_key![..], fetcher)...)` where the screen mounts, and `client.unmount(h)` (or `.owner(&token)`) where it goes. Keep the key the same array as on the web. The fetcher is `move |ctx| rf_query::fetch_json(&api, Request::get(..))`; around an API client that blocks, `move |ctx| rf_query::blocking(&ctx.signal, move |_| api.call())`.
3. **The JSX that reads the hook** reads the signals under the path: `data.title` is `{path.data.title}`, `data.map(..)` is `<repeat each={path.data}>`, `isPending`, `isError`, `error.message` keep their names. An infinite query with `.items("items")` gives `<repeat each={path.items}>` and `path.hasNextPage`.
4. **A `useMutation`** becomes `client.use_mutation("path", Mutation::new(fetcher).on_mutate(..).on_error(..).on_settled(..))`; the callbacks get the client as `qc` and keep the web's code: `qc.cancel_queries(key)`, `qc.get_query_data(&key)`, `qc.set_query_data(key, |old| ..)`, `qc.invalidate_queries(key)`. The button's action calls `client.mutate(h, vars)`.
5. **An idempotency key per write** (a `useIntentKey` hook, `idem()` headers): `rf_query::IntentKey`, `intent.key(&vars)` in the fetcher and `intent.settle(err)` in `on_settled` (guide step 11).
6. **A persisted cache** (`PersistQueryClientProvider`) is `client.persist(Persister::new(rf_net::Storage::open("app")?).max_age(..).buster(BUILD_ID))`.
7. **A hand-made fetch queue** (jobs with Visible, Near and Later priorities, a few workers, jobs dropped when a screen closes) is `Defaults { max_fetches: Some(n), .. }` with `.priority(Priority::NEAR)` per use and `client.set_priority(h, Priority::VISIBLE)` from the section's `on-intersect` action. Waiting fetches of a query whose last use unmounts are dropped; `.cancel_on_unmount(true)` also stops a running one.
8. **A screen that reads an rf-store collection** (a port's old data layer, a data grid) keeps it: the query's `.show(..)` puts each result into the collection (the recipe `to_store` in step 9 of the guide page).
9. **Test each screen headless**: a fake fetcher or rf-net's `MockTransport`, then `client.settle(&mut ui)` (it moves the UI clock to retries). Wrap fake fetchers in a `rf_query::testing::Gate` to test an optimistic update: with answers that come at once, the optimistic row and the rollback never reach the signals, and a screen without a rollback passes. The screen test `crates/rf-query/tests/screen.rs` is the model.

Traps:

- A component whose `queryKey` reads a prop: when the prop changes, call `client.set_options(h, new_query)` (the fetcher holds the old values); `set_key` only when the fetcher reads `ctx.key`.
- `onMutate` without `qc.cancel_queries(key)` first: an older answer can overwrite the optimistic row.
- `onSettled: invalidateQueries` after a post, with reads cached by a CDN (`s-maxage`): the refetch can bring the list from before the post and the new row goes away. Use `qc.keep_row(key, row, max_age)` in `on_success` (guide step 10), or put the server's answer in with `set_query_data` and do not refetch that list.
- Nothing moves without `poll`: answers wait and signals stay. Calls between polls use the time of the last poll.
- Write a gap to `PORTING_GAPS.md` for what rf-query does not have (the list is at the end of the guide page): Suspense, callbacks per `mutate` call, the devtools.
