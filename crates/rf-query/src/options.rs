//! The options of queries and mutations: what `useQuery`,
//! `useInfiniteQuery` and `useMutation` take.

use crate::client::{QueryClient, QueryResult};
use crate::error::QueryError;
use crate::key::QueryKey;
use renderfi::Ui;
use rf_util::Json;
use rf_util::cancel::CancelToken;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::time::Duration;

/// What a fetcher returns: a future of the data (React Query's
/// `queryFn` returns a promise).
pub type QueryFuture = Pin<Box<dyn Future<Output = Result<Json, QueryError>>>>;

pub(crate) type QueryFn = Rc<dyn Fn(QueryContext) -> QueryFuture>;
pub(crate) type MutationFn = Rc<dyn Fn(Json) -> QueryFuture>;

/// Which way a fetch of an infinite query goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// The query itself: the data, or every page of an infinite query again.
    Refetch,
    /// `fetchNextPage`.
    Next,
    /// `fetchPreviousPage`.
    Previous,
}

/// What a fetcher gets: React Query's `QueryFunctionContext`
/// (`{ queryKey, signal, pageParam, direction }`).
#[derive(Clone, Debug)]
pub struct QueryContext {
    pub key: QueryKey,
    /// Ends when the fetch is cancelled (`cancel_queries`, a refetch that
    /// replaces it). Give it to `rf_net::Request::signal`. A request whose
    /// future is dropped stops anyway.
    pub signal: CancelToken,
    /// The page to fetch, for an infinite query; `Null` else.
    pub page_param: Json,
    pub direction: Direction,
}

/// When a query is fetched again on mount, focus or reconnect: React
/// Query's `false`, `true` and `'always'`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refetch {
    Never,
    /// When the data is stale (`true`, the default).
    IfStale,
    Always,
}

impl From<bool> for Refetch {
    fn from(b: bool) -> Refetch {
        if b { Refetch::IfStale } else { Refetch::Never }
    }
}

/// `retry: (failureCount, error) => boolean`.
pub type RetryTest = Rc<dyn Fn(u32, &QueryError) -> bool>;

/// How often a failed fetch is tried again (`retry`).
#[derive(Clone)]
pub enum Retry {
    /// `retry: false` or `0`.
    Never,
    /// `retry: 3`: at most this many more tries.
    Times(u32),
    /// `retry: true`.
    Forever,
    /// `retry: (failureCount, error) => boolean`.
    When(RetryTest),
}

impl Retry {
    /// `retry: (failureCount, error) => ...`. `failureCount` is the number
    /// of failures before this one (0 at the first failure).
    pub fn when(f: impl Fn(u32, &QueryError) -> bool + 'static) -> Retry {
        Retry::When(Rc::new(f))
    }

    pub(crate) fn allows(&self, failures: u32, e: &QueryError) -> bool {
        match self {
            Retry::Never => false,
            Retry::Times(n) => failures < *n,
            Retry::Forever => true,
            Retry::When(f) => f(failures, e),
        }
    }
}

impl From<u32> for Retry {
    fn from(n: u32) -> Retry {
        if n == 0 { Retry::Never } else { Retry::Times(n) }
    }
}

impl From<i32> for Retry {
    fn from(n: i32) -> Retry {
        Retry::from(n.max(0) as u32)
    }
}

impl From<bool> for Retry {
    fn from(b: bool) -> Retry {
        if b { Retry::Forever } else { Retry::Never }
    }
}

/// `retryDelay: (failureCount, error) => ms`, as a `Duration`.
pub type RetryDelay = Rc<dyn Fn(u32, &QueryError) -> Duration>;

/// React Query's default: 1 s, 2 s, 4 s ... at most 30 s.
pub fn default_retry_delay(failures: u32) -> Duration {
    Duration::from_millis((1000u64 << failures.min(5)).min(30_000))
}

/// Whether a fetch waits while the device is offline (`networkMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetworkMode {
    /// Fetch only while `env.online` is true; else the fetch is paused
    /// and starts at the reconnect (`'online'`, the default).
    #[default]
    Online,
    /// Fetch at once, online or not (`'always'`).
    Always,
}

/// `placeholderData: (previousData) => ...`.
pub type PlaceholderFn = Rc<dyn Fn(Option<&Json>) -> Option<Json>>;

/// What a query shows while it has no data yet (`placeholderData`).
#[derive(Clone)]
pub enum Placeholder {
    /// `placeholderData: value`.
    Data(Json),
    /// `placeholderData: keepPreviousData`: the data of the key before
    /// (a page of a list while the next page loads).
    KeepPrevious,
    /// `placeholderData: (previousData) => ...`.
    With(PlaceholderFn),
}

/// `keepPreviousData` of React Query, for [`Query::placeholder`].
pub fn keep_previous_data() -> Placeholder {
    Placeholder::KeepPrevious
}

/// `getNextPageParam(lastPage, allPages, lastPageParam)`: `None` or
/// `Some(Json::Null)` when there is no page more.
pub type PageParamFn = Rc<dyn Fn(&Json, &[Json], &Json) -> Option<Json>>;

/// The page options of an infinite query.
#[derive(Clone)]
pub(crate) struct Pages {
    pub initial: Json,
    pub next: PageParamFn,
    pub previous: Option<PageParamFn>,
    pub max_pages: Option<usize>,
}

/// The order in which waiting fetches start when the client has a limit
/// of fetches at once ([`Defaults::max_fetches`]): the larger first, the
/// older first among equals. A query's priority is the largest of its
/// uses; [`QueryClient::set_priority`] changes it while the fetch waits
/// (a section that scrolls into view). Any number works; three are named.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Priority(pub i32);

impl Priority {
    /// On the screen now (the default).
    pub const VISIBLE: Priority = Priority(2);
    /// Close to the screen: a prefetch.
    pub const NEAR: Priority = Priority(1);
    /// Some time later.
    pub const LATER: Priority = Priority(0);
}

impl Default for Priority {
    fn default() -> Priority {
        Priority::VISIBLE
    }
}

impl From<i32> for Priority {
    fn from(n: i32) -> Priority {
        Priority(n)
    }
}

/// The options of the whole client: `new QueryClient({ defaultOptions })`.
#[derive(Clone)]
pub struct Defaults {
    /// `staleTime` (0: data is stale at once). `Duration::MAX` is `Infinity`.
    pub stale_time: Duration,
    /// `gcTime`: how long a query that nothing uses stays in the cache (5 min).
    pub gc_time: Duration,
    /// `retry` of queries (3).
    pub retry: Retry,
    /// `retryDelay` of queries and mutations.
    pub retry_delay: RetryDelay,
    pub refetch_on_mount: Refetch,
    pub refetch_on_window_focus: Refetch,
    pub refetch_on_reconnect: Refetch,
    pub network_mode: NetworkMode,
    /// `retry` of mutations (none).
    pub mutation_retry: Retry,
    /// At most this many query fetches run at once; the others wait and
    /// start by their [`Priority`]. None: no limit (React Query has none).
    /// Mutations never wait.
    pub max_fetches: Option<usize>,
    /// When the last use of a query unmounts, a fetch that runs is
    /// cancelled too (its future is dropped, so an rf-net request stops),
    /// as React Query does when the query function read its `signal`.
    /// A fetch that waits (for a slot, a retry or the network) is always
    /// dropped then.
    pub cancel_on_unmount: bool,
}

impl Default for Defaults {
    fn default() -> Defaults {
        Defaults {
            stale_time: Duration::ZERO,
            gc_time: Duration::from_secs(300),
            retry: Retry::Times(3),
            retry_delay: Rc::new(|n, _| default_retry_delay(n)),
            refetch_on_mount: Refetch::IfStale,
            refetch_on_window_focus: Refetch::IfStale,
            refetch_on_reconnect: Refetch::IfStale,
            network_mode: NetworkMode::Online,
            mutation_retry: Retry::Never,
            max_fetches: None,
            cancel_on_unmount: false,
        }
    }
}

/// Seconds of a duration; `Duration::MAX` is infinite.
pub(crate) fn secs(d: Duration) -> f64 {
    if d == Duration::MAX { f64::INFINITY } else { d.as_secs_f64() }
}

/// `select: data => ...`.
pub type SelectFn = Rc<dyn Fn(&Json) -> Json>;

/// Code that writes a result into signals of its own (instead of the
/// data paths that rf-query writes): `(ui, path, result)`.
pub type ShowFn = Rc<dyn Fn(&mut Ui, &str, &QueryResult)>;

/// The options of one query: the object that `useQuery` and
/// `useInfiniteQuery` take. Start with [`Query::new`] and add what the web
/// code sets; what it does not set comes from the client's [`Defaults`].
#[derive(Clone)]
pub struct Query {
    pub(crate) key: QueryKey,
    pub(crate) fetch: QueryFn,
    pub(crate) pages: Option<Pages>,
    pub(crate) enabled: bool,
    pub(crate) stale_time: Option<f64>,
    pub(crate) gc_time: Option<f64>,
    pub(crate) retry: Option<Retry>,
    pub(crate) retry_delay: Option<RetryDelay>,
    pub(crate) refetch_on_mount: Option<Refetch>,
    pub(crate) refetch_on_window_focus: Option<Refetch>,
    pub(crate) refetch_on_reconnect: Option<Refetch>,
    pub(crate) refetch_interval: Option<f64>,
    pub(crate) refetch_interval_in_background: bool,
    pub(crate) network_mode: Option<NetworkMode>,
    pub(crate) select: Option<SelectFn>,
    pub(crate) placeholder: Option<Placeholder>,
    pub(crate) initial_data: Option<Json>,
    pub(crate) initial_data_updated_at: Option<f64>,
    pub(crate) row_key: String,
    pub(crate) items: Option<String>,
    pub(crate) owner: Option<CancelToken>,
    pub(crate) show: Option<ShowFn>,
    pub(crate) priority: Priority,
    pub(crate) cancel_on_unmount: Option<bool>,
    pub(crate) page_fields: Vec<String>,
}

impl Query {
    /// `{ queryKey, queryFn }`. The fetcher gets a [`QueryContext`] and
    /// returns a future of the data, for example
    /// `move |_| rf_query::fetch_json(&api, Request::get("todos"))`.
    pub fn new<F, Fut>(key: impl Into<QueryKey>, fetch: F) -> Query
    where
        F: Fn(QueryContext) -> Fut + 'static,
        Fut: Future<Output = Result<Json, QueryError>> + 'static,
    {
        Query {
            key: key.into(),
            fetch: Rc::new(move |ctx| Box::pin(fetch(ctx))),
            pages: None,
            enabled: true,
            stale_time: None,
            gc_time: None,
            retry: None,
            retry_delay: None,
            refetch_on_mount: None,
            refetch_on_window_focus: None,
            refetch_on_reconnect: None,
            refetch_interval: None,
            refetch_interval_in_background: false,
            network_mode: None,
            select: None,
            placeholder: None,
            initial_data: None,
            initial_data_updated_at: None,
            row_key: "id".into(),
            items: None,
            owner: None,
            show: None,
            priority: Priority::VISIBLE,
            cancel_on_unmount: None,
            page_fields: Vec::new(),
        }
    }

    /// Write a field of the first page as `<path>.<field>` (a total, a
    /// title): the web's `data?.pages[0]?.total`. For a query that is not
    /// infinite, the field of the data. Call it once per field.
    pub fn first_page_field(mut self, field: &str) -> Query {
        self.page_fields.push(field.into());
        self
    }

    /// The fetch priority of this use (see [`Priority`]).
    pub fn priority(mut self, p: impl Into<Priority>) -> Query {
        self.priority = p.into();
        self
    }

    /// Cancel a running fetch when the last use unmounts (see
    /// [`Defaults::cancel_on_unmount`]).
    pub fn cancel_on_unmount(mut self, on: bool) -> Query {
        self.cancel_on_unmount = Some(on);
        self
    }

    /// An infinite query (`useInfiniteQuery`): `initialPageParam` and
    /// `getNextPageParam(lastPage, allPages, lastPageParam)`. The data is
    /// `{ "pages": [...], "pageParams": [...] }`, as on the web.
    pub fn infinite(mut self, initial_page_param: impl Into<Json>, next: impl Fn(&Json, &[Json], &Json) -> Option<Json> + 'static) -> Query {
        self.pages = Some(Pages { initial: initial_page_param.into(), next: Rc::new(next), previous: None, max_pages: None });
        self
    }

    /// `getPreviousPageParam(firstPage, allPages, firstPageParam)`, for
    /// `fetchPreviousPage`.
    pub fn previous_page(mut self, previous: impl Fn(&Json, &[Json], &Json) -> Option<Json> + 'static) -> Query {
        if let Some(p) = &mut self.pages {
            p.previous = Some(Rc::new(previous));
        }
        self
    }

    /// `maxPages`: an infinite query keeps at most this many pages.
    pub fn max_pages(mut self, n: usize) -> Query {
        if let Some(p) = &mut self.pages {
            p.max_pages = Some(n.max(1));
        }
        self
    }

    /// `enabled`: false, and the query does not fetch by itself (a
    /// `refetch` still does).
    pub fn enabled(mut self, enabled: bool) -> Query {
        self.enabled = enabled;
        self
    }

    /// `staleTime`. `Duration::MAX` is `Infinity`.
    pub fn stale_time(mut self, d: Duration) -> Query {
        self.stale_time = Some(secs(d));
        self
    }

    /// `gcTime`.
    pub fn gc_time(mut self, d: Duration) -> Query {
        self.gc_time = Some(secs(d));
        self
    }

    /// `retry`: `false`, a number, `true`, or [`Retry::when`].
    pub fn retry(mut self, r: impl Into<Retry>) -> Query {
        self.retry = Some(r.into());
        self
    }

    /// `retryDelay: (failureCount, error) => ...`.
    pub fn retry_delay(mut self, f: impl Fn(u32, &QueryError) -> Duration + 'static) -> Query {
        self.retry_delay = Some(Rc::new(f));
        self
    }

    /// `refetchOnMount`: `false`, `true` or [`Refetch::Always`].
    pub fn refetch_on_mount(mut self, r: impl Into<Refetch>) -> Query {
        self.refetch_on_mount = Some(r.into());
        self
    }

    /// `refetchOnWindowFocus`. It reads `env.focused`.
    pub fn refetch_on_window_focus(mut self, r: impl Into<Refetch>) -> Query {
        self.refetch_on_window_focus = Some(r.into());
        self
    }

    /// `refetchOnReconnect`. It reads `env.online`.
    pub fn refetch_on_reconnect(mut self, r: impl Into<Refetch>) -> Query {
        self.refetch_on_reconnect = Some(r.into());
        self
    }

    /// `refetchInterval`. It waits while the window cannot be seen
    /// (`env.visible`), unless [`Query::refetch_interval_in_background`].
    pub fn refetch_interval(mut self, d: Duration) -> Query {
        self.refetch_interval = Some(secs(d)).filter(|s| *s > 0.0 && s.is_finite());
        self
    }

    /// `refetchIntervalInBackground`.
    pub fn refetch_interval_in_background(mut self, on: bool) -> Query {
        self.refetch_interval_in_background = on;
        self
    }

    /// `networkMode`.
    pub fn network_mode(mut self, m: NetworkMode) -> Query {
        self.network_mode = Some(m);
        self
    }

    /// `select: data => ...`: what this use shows of the cached data. The
    /// cache keeps the whole data.
    pub fn select(mut self, f: impl Fn(&Json) -> Json + 'static) -> Query {
        self.select = Some(Rc::new(f));
        self
    }

    /// `placeholderData`.
    pub fn placeholder(mut self, p: Placeholder) -> Query {
        self.placeholder = Some(p);
        self
    }

    /// `initialData`: put in the cache when the query has no data yet. It
    /// counts as fetched now, unless [`Query::initial_data_updated_at`].
    pub fn initial_data(mut self, data: Json) -> Query {
        self.initial_data = Some(data);
        self
    }

    /// `initialDataUpdatedAt`, in seconds of the UI clock (`ui.now()`).
    pub fn initial_data_updated_at(mut self, at: f64) -> Query {
        self.initial_data_updated_at = Some(at);
        self
    }

    /// The field of a list item that is the key of its row (default `id`),
    /// React's `key={item.id}`. Items without it are keyed by their place.
    pub fn row_key(mut self, field: &str) -> Query {
        self.row_key = field.into();
        self
    }

    /// For an infinite query: the field of a page that holds its items.
    /// The items of all pages are written as one list, `<path>.items`, for
    /// `<repeat each={path.items}>` (the web's
    /// `data.pages.flatMap(p => p.items)`). `""`: each page is an array.
    /// For a plain query it names the list in the data for
    /// [`QueryClient::keep_row`](crate::QueryClient::keep_row) (the data is
    /// written at `<path>.data` as always).
    pub fn items(mut self, field: &str) -> Query {
        self.items = Some(field.into());
        self
    }

    /// The use ends when the token ends (`ui.scope(node)`, a route's
    /// `router.signal()`): the unmount of the component.
    pub fn owner(mut self, token: &CancelToken) -> Query {
        self.owner = Some(token.clone());
        self
    }

    /// Write the data into signals with code of your own, instead of the
    /// `<path>.data` (or `<path>.items`) paths. The status signals are
    /// written as always.
    pub fn show(mut self, f: impl Fn(&mut Ui, &str, &QueryResult) + 'static) -> Query {
        self.show = Some(Rc::new(f));
        self
    }

    pub fn key(&self) -> &QueryKey {
        &self.key
    }
}

/// `onMutate(variables)`: the return value is the context the other
/// callbacks get (the data to roll back to).
pub type OnMutate = Rc<dyn Fn(&mut QueryClient, &Json) -> Json>;
/// `onSuccess(data, variables, context)`.
pub type OnSuccess = Rc<dyn Fn(&mut QueryClient, &Json, &Json, &Json)>;
/// `onError(error, variables, context)`.
pub type OnError = Rc<dyn Fn(&mut QueryClient, &QueryError, &Json, &Json)>;
/// `onSettled(data, error, variables, context)`.
pub type OnSettled = Rc<dyn Fn(&mut QueryClient, Option<&Json>, Option<&QueryError>, &Json, &Json)>;

/// The options of a mutation: the object that `useMutation` takes.
#[derive(Clone)]
pub struct Mutation {
    pub(crate) fetch: MutationFn,
    pub(crate) key: Option<QueryKey>,
    pub(crate) on_mutate: Option<OnMutate>,
    pub(crate) on_success: Option<OnSuccess>,
    pub(crate) on_error: Option<OnError>,
    pub(crate) on_settled: Option<OnSettled>,
    pub(crate) retry: Option<Retry>,
    pub(crate) retry_delay: Option<RetryDelay>,
    pub(crate) row_key: String,
}

impl Mutation {
    /// `{ mutationFn: variables => ... }`.
    pub fn new<F, Fut>(fetch: F) -> Mutation
    where
        F: Fn(Json) -> Fut + 'static,
        Fut: Future<Output = Result<Json, QueryError>> + 'static,
    {
        Mutation {
            fetch: Rc::new(move |vars| Box::pin(fetch(vars))),
            key: None,
            on_mutate: None,
            on_success: None,
            on_error: None,
            on_settled: None,
            retry: None,
            retry_delay: None,
            row_key: "id".into(),
        }
    }

    /// `mutationKey`, for `is_mutating`.
    pub fn key(mut self, key: impl Into<QueryKey>) -> Mutation {
        self.key = Some(key.into());
        self
    }

    /// `onMutate: async (variables) => { ...; return context }`. It runs at
    /// once in `mutate`, before the request: the optimistic update.
    pub fn on_mutate(mut self, f: impl Fn(&mut QueryClient, &Json) -> Json + 'static) -> Mutation {
        self.on_mutate = Some(Rc::new(f));
        self
    }

    /// `onSuccess: (data, variables, context) => ...`.
    pub fn on_success(mut self, f: impl Fn(&mut QueryClient, &Json, &Json, &Json) + 'static) -> Mutation {
        self.on_success = Some(Rc::new(f));
        self
    }

    /// `onError: (error, variables, context) => ...`: the rollback.
    pub fn on_error(mut self, f: impl Fn(&mut QueryClient, &QueryError, &Json, &Json) + 'static) -> Mutation {
        self.on_error = Some(Rc::new(f));
        self
    }

    /// `onSettled: (data, error, variables, context) => ...`.
    pub fn on_settled(mut self, f: impl Fn(&mut QueryClient, Option<&Json>, Option<&QueryError>, &Json, &Json) + 'static) -> Mutation {
        self.on_settled = Some(Rc::new(f));
        self
    }

    /// `retry` (mutations do not retry by default).
    pub fn retry(mut self, r: impl Into<Retry>) -> Mutation {
        self.retry = Some(r.into());
        self
    }

    /// `retryDelay`.
    pub fn retry_delay(mut self, f: impl Fn(u32, &QueryError) -> Duration + 'static) -> Mutation {
        self.retry_delay = Some(Rc::new(f));
        self
    }

    /// The key field of list items in `<path>.data` and `<path>.variables`.
    pub fn row_key(mut self, field: &str) -> Mutation {
        self.row_key = field.into();
        self
    }
}
