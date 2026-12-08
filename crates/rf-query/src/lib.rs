//! rf-query: React Query (TanStack Query) for renderfi apps.
//!
//! A web app keeps its server data in React Query: `useQuery`,
//! `useMutation` and `useInfiniteQuery` read and write a cache that all
//! screens share. rf-query is that cache, with the same names and the same
//! rules, so a port translates each hook into one call:
//!
//! | web | rf-query |
//! |---|---|
//! | `new QueryClient({ defaultOptions })` | [`QueryClient::with_defaults`] |
//! | `useQuery({ queryKey, queryFn, ... })` | `client.use_query("path", Query::new(key, fetcher)...)` |
//! | `useInfiniteQuery(...)` | `client.use_infinite_query("path", Query::new(..).infinite(..))` |
//! | `useMutation({ mutationFn, onMutate, ... })` | `client.use_mutation("path", Mutation::new(..)...)`, then `client.mutate(h, vars)` |
//! | `queryClient.invalidateQueries`, `setQueryData`, `cancelQueries` ... | the methods of the same names |
//! | `PersistQueryClientProvider` | [`QueryClient::persist`] with a [`Persister`] |
//!
//! The guide page `docs/guide/howto-query.md` has the whole table.
//!
//! # Signals, not re-renders
//!
//! A use writes its state into signals under the path it is given, and
//! markup reads them as JSX reads the hook's result: `{todos.isPending}`,
//! `{todos.error.message}`, `<repeat each={todos.data}>`:
//!
//! - `status`, `fetchStatus`, `isPending`, `isLoading`, `isFetching`,
//!   `isRefetching`, `isSuccess`, `isError`, `isPaused`,
//!   `isPlaceholderData`, `isFetched`, `isLoadingError`, `isRefetchError`,
//!   `failureCount`, `dataUpdatedAt`, `errorUpdatedAt`, `error.message`,
//!   `error.status`;
//! - `data`: the JSON as signals ([`bind`]): an object is a path per field,
//!   an array is a list for `<repeat>` keyed by the items' `id`;
//! - an infinite query also has `hasNextPage`, `hasPreviousPage`,
//!   `isFetchingNextPage`, `isFetchingPreviousPage`,
//!   `isFetchNextPageError`, `pageCount`, and with [`Query::items`] the
//!   items of all pages as one list `items`;
//! - a mutation has `status`, `isIdle`, `isPending`, `isSuccess`,
//!   `isError`, `failureCount`, `submittedAt`, `error.message`, `data` and
//!   `variables`.
//!
//! Only what changed is written, and only the nodes that read it change.
//!
//! # The loop and the clock
//!
//! The app calls [`QueryClient::poll`] once per turn of its loop, before it
//! draws. Fetches are futures on rf-net's [`UiExecutor`](rf_net::UiExecutor):
//! an answer from the network wakes the loop ([`QueryClient::set_waker`]),
//! and the next poll takes it. Times (stale time, retries, intervals, gc)
//! are on the UI clock, `ui.now()`, so a test with `ui.set_time` is exact
//! and never sleeps. An idle client has no timers and starts no work:
//! [`QueryClient::wake_at`] is None. A headless test waits for the queries
//! with [`QueryClient::settle`].
//!
//! ```
//! use renderfi::Ui;
//! use rf_query::{Query, QueryClient, query_key};
//! use rf_util::Json;
//!
//! let mut ui = Ui::new();
//! ui.set_time(0.0);
//! let mut client = QueryClient::new();
//! // a fetcher is a closure that returns a future; tests give a fake one
//! let user = client.use_query("user", Query::new(query_key!["user", 1], |_| async { Ok(Json::obj([("name", Json::from("Ann"))])) }));
//! assert!(client.settle(&mut ui));
//! assert_eq!(client.result(user).data.unwrap().get("name").as_str(), Some("Ann"));
//! assert_eq!(ui.data("user.data.name").and_then(|v| v.as_str()), Some("Ann"));
//! assert_eq!(ui.data("user.isSuccess"), Some(&renderfi::Value::Bool(true)));
//! ```

pub mod bind;
mod client;
mod error;
mod intent;
mod key;
mod net;
mod options;
mod persist;
pub mod testing;

pub use client::{FetchStatus, MutationHandle, MutationResult, MutationStatus, QueryClient, QueryHandle, QueryResult, Status};
pub use error::QueryError;
pub use intent::{IntentKey, answer_lost, new_key};
pub use key::{Filter, KeyTest, Kind, QueryKey, RefetchType};
pub use net::{blocking, fetch_json};
pub use options::{
    Defaults, Direction, Mutation, NetworkMode, OnError, OnMutate, OnSettled, OnSuccess, PageParamFn, Placeholder, PlaceholderFn, Priority, Query, QueryContext, QueryFuture, Refetch, Retry, RetryDelay, RetryTest, SelectFn, ShowFn, default_retry_delay,
    keep_previous_data,
};
pub use persist::{MemoryStorage, PersistStorage, Persister};
pub use rf_util::Json;
