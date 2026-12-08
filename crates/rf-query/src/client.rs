//! The client: the cache of queries, the uses of queries and mutations,
//! the fetches and the timers. One per app, on the UI thread.

use crate::bind;
use crate::error::QueryError;
use crate::key::{Filter, Kind, QueryKey, RefetchType};
use crate::options::{Defaults, Direction, Mutation, NetworkMode, Pages, Placeholder, Priority, Query, QueryContext, QueryFn, Refetch, Retry, RetryDelay, secs};
use crate::persist::PersistState;
use renderfi::{PageState, Ui, Value};
use rf_net::{TaskId, UiExecutor};
use rf_util::Json;
use rf_util::cancel::CancelToken;
use rf_util::promise::{Promise, Resolver};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// The `status` of a query: is there data?
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// No data yet.
    #[default]
    Pending,
    /// The last fetch failed (data from before may still be there).
    Error,
    Success,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Pending => "pending",
            Status::Error => "error",
            Status::Success => "success",
        }
    }
}

/// The `fetchStatus` of a query: is a fetch on its way?
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FetchStatus {
    Fetching,
    /// A fetch waits for the network (`env.online` is false).
    Paused,
    #[default]
    Idle,
}

impl FetchStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            FetchStatus::Fetching => "fetching",
            FetchStatus::Paused => "paused",
            FetchStatus::Idle => "idle",
        }
    }
}

/// The `status` of a mutation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MutationStatus {
    #[default]
    Idle,
    Pending,
    Success,
    Error,
}

impl MutationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            MutationStatus::Idle => "idle",
            MutationStatus::Pending => "pending",
            MutationStatus::Success => "success",
            MutationStatus::Error => "error",
        }
    }
}

/// What `useQuery` returns, for code. Markup reads the same as signals
/// (see the crate docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueryResult {
    pub status: Status,
    pub fetch_status: FetchStatus,
    /// The data after `select`, or the placeholder.
    pub data: Option<Json>,
    pub error: Option<QueryError>,
    /// UI clock seconds (`ui.now()`) of the last good answer.
    pub data_updated_at: f64,
    pub error_updated_at: f64,
    pub failure_count: u32,
    pub failure_reason: Option<QueryError>,
    pub is_placeholder_data: bool,
    pub is_fetched: bool,
    pub is_stale: bool,
    pub has_next_page: bool,
    pub has_previous_page: bool,
    pub is_fetching_next_page: bool,
    pub is_fetching_previous_page: bool,
    pub is_fetch_next_page_error: bool,
    pub is_fetch_previous_page_error: bool,
    /// The fetch waits for a slot (`Defaults::max_fetches`). It counts as
    /// fetching.
    pub is_queued: bool,
}

impl QueryResult {
    /// The first page of an infinite query's data (`data.pages[0]`), or
    /// the data of another query.
    pub fn first_page(&self) -> Option<&Json> {
        let d = self.data.as_ref()?;
        match d.get("pages") {
            Json::Arr(pages) => pages.first(),
            _ => Some(d),
        }
    }

    pub fn is_pending(&self) -> bool {
        self.status == Status::Pending
    }
    pub fn is_success(&self) -> bool {
        self.status == Status::Success
    }
    pub fn is_error(&self) -> bool {
        self.status == Status::Error
    }
    pub fn is_fetching(&self) -> bool {
        self.fetch_status == FetchStatus::Fetching
    }
    pub fn is_paused(&self) -> bool {
        self.fetch_status == FetchStatus::Paused
    }
    /// The first fetch: no data and a fetch on its way.
    pub fn is_loading(&self) -> bool {
        self.is_pending() && self.is_fetching()
    }
    /// A fetch on its way while there is data.
    pub fn is_refetching(&self) -> bool {
        self.is_fetching() && !self.is_pending()
    }
    pub fn is_loading_error(&self) -> bool {
        self.is_error() && self.data.is_none()
    }
    pub fn is_refetch_error(&self) -> bool {
        self.is_error() && self.data.is_some()
    }
}

/// What `useMutation` returns, for code.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MutationResult {
    pub status: MutationStatus,
    pub data: Option<Json>,
    pub error: Option<QueryError>,
    pub variables: Option<Json>,
    /// What `on_mutate` returned.
    pub context: Json,
    pub failure_count: u32,
    pub failure_reason: Option<QueryError>,
    /// UI clock seconds of the last `mutate`.
    pub submitted_at: f64,
}

impl MutationResult {
    pub fn is_idle(&self) -> bool {
        self.status == MutationStatus::Idle
    }
    pub fn is_pending(&self) -> bool {
        self.status == MutationStatus::Pending
    }
    pub fn is_success(&self) -> bool {
        self.status == MutationStatus::Success
    }
    pub fn is_error(&self) -> bool {
        self.status == MutationStatus::Error
    }
}

/// A use of a query (a `useQuery` of a mounted component).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct QueryHandle(u64);

/// A use of a mutation (a `useMutation`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MutationHandle(u64);

/// What a fetch gave.
enum Fetched {
    Data(Json),
    /// All pages of an infinite query, fetched again.
    Pages(Json),
    Page { param: Json, page: Json, previous: bool },
}

enum Msg {
    Query { hash: String, id: u64, result: Result<Fetched, QueryError> },
    Mutation { run: u64, attempt: u64, result: Result<Json, QueryError> },
}

pub(crate) struct InFlight {
    id: u64,
    token: CancelToken,
    task: Option<TaskId>,
    retry_at: Option<f64>,
    paused: bool,
    /// Waits for a slot (`Defaults::max_fetches`).
    queued: bool,
    direction: Direction,
    /// Failures of this fetch so far.
    failures: u32,
}

/// A query of the cache.
pub(crate) struct Entry {
    pub key: QueryKey,
    fetch: Option<QueryFn>,
    pages: Option<Pages>,
    retry: Retry,
    retry_delay: RetryDelay,
    pub gc_time: f64,
    stale_time: f64,
    network_mode: NetworkMode,
    pub data: Option<Json>,
    pub data_updated_at: f64,
    error: Option<QueryError>,
    error_updated_at: f64,
    error_direction: Option<Direction>,
    pub status: Status,
    failure_count: u32,
    failure_reason: Option<QueryError>,
    invalidated: bool,
    pub fetched: bool,
    inflight: Option<InFlight>,
    pub observers: Vec<u64>,
    pub gc_at: Option<f64>,
    waiters: Vec<Resolver<Result<Json, QueryError>>>,
    /// The priority of a fetch with no use (a prefetch).
    priority: Priority,
    cancel_on_unmount: bool,
    /// Rows written here that a fetch may not have yet (`keep_row`), with
    /// the UI time they go at.
    kept: Vec<(Json, f64)>,
    row_key: String,
    items: String,
}

impl Entry {
    pub(crate) fn new(key: QueryKey, d: &Defaults) -> Entry {
        Entry {
            key,
            fetch: None,
            pages: None,
            retry: d.retry.clone(),
            retry_delay: d.retry_delay.clone(),
            gc_time: secs(d.gc_time),
            stale_time: secs(d.stale_time),
            network_mode: d.network_mode,
            data: None,
            data_updated_at: 0.0,
            error: None,
            error_updated_at: 0.0,
            error_direction: None,
            status: Status::Pending,
            failure_count: 0,
            failure_reason: None,
            invalidated: false,
            fetched: false,
            inflight: None,
            observers: Vec::new(),
            gc_at: None,
            waiters: Vec::new(),
            priority: Priority::VISIBLE,
            cancel_on_unmount: d.cancel_on_unmount,
            kept: Vec::new(),
            row_key: "id".into(),
            items: String::new(),
        }
    }

    /// The options of the newest use win, as in React Query.
    fn take_options(&mut self, q: &Query, d: &Defaults) {
        self.fetch = Some(q.fetch.clone());
        self.pages = q.pages.clone();
        self.retry = q.retry.clone().unwrap_or_else(|| d.retry.clone());
        self.retry_delay = q.retry_delay.clone().unwrap_or_else(|| d.retry_delay.clone());
        self.gc_time = q.gc_time.unwrap_or(secs(d.gc_time));
        self.stale_time = q.stale_time.unwrap_or(secs(d.stale_time));
        self.network_mode = q.network_mode.unwrap_or(d.network_mode);
        self.priority = q.priority;
        self.cancel_on_unmount = q.cancel_on_unmount.unwrap_or(d.cancel_on_unmount);
        self.row_key = q.row_key.clone();
        self.items = q.items.clone().unwrap_or_default();
    }

    /// Fetched data with the kept rows that it does not have yet, at the
    /// start of the list. A kept row that the fetch has, or whose time
    /// passed, is let go.
    fn with_kept(&mut self, mut data: Json, now: f64) -> Json {
        if self.kept.is_empty() {
            return data;
        }
        let (key, items) = (self.row_key.clone(), self.items.clone());
        let has: Vec<Json> = list_rows(&data, &items).iter().map(|r| r.get(&key).clone()).collect();
        self.kept.retain(|(row, until)| *until > now && !has.contains(row.get(&key)));
        merge_rows(&mut data, &self.kept, &key, &items);
        data
    }

    fn is_stale(&self, stale_time: f64, now: f64) -> bool {
        self.data.is_none() || self.invalidated || (stale_time.is_finite() && now - self.data_updated_at >= stale_time)
    }

    fn fetching(&self) -> bool {
        self.inflight.as_ref().is_some_and(|f| !f.paused)
    }

    /// Back to a query with no data and no fetch.
    fn reset(&mut self) {
        if let Some(f) = self.inflight.take() {
            f.token.cancel();
        }
        self.data = None;
        self.error = None;
        self.error_direction = None;
        self.status = Status::Pending;
        self.failure_count = 0;
        self.failure_reason = None;
        self.invalidated = false;
        self.fetched = false;
        self.data_updated_at = 0.0;
        self.error_updated_at = 0.0;
    }
}

struct Observer {
    path: String,
    query: Query,
    hash: String,
    interval_at: Option<f64>,
    shown: Option<QueryResult>,
    /// What was written at `<path>.data` (or `.items`).
    shown_data: Option<Json>,
    /// The data shown last that was not a placeholder (`keepPreviousData`).
    previous: Option<Json>,
}

struct MutObs {
    path: String,
    m: Mutation,
    latest: Option<u64>,
    shown: Option<MutationResult>,
}

struct Run {
    obs: u64,
    m: Mutation,
    vars: Json,
    ctx: Json,
    status: MutationStatus,
    data: Option<Json>,
    error: Option<QueryError>,
    submitted_at: f64,
    failures: u32,
    failure_reason: Option<QueryError>,
    task: Option<TaskId>,
    retry_at: Option<f64>,
    attempt: u64,
}

/// The wake of the client: fetches that end on other threads wake the
/// app's loop through it, and `settle` waits on it.
struct Wake {
    count: Mutex<u64>,
    cond: Condvar,
    user: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl Wake {
    fn notify(&self) {
        *self.count.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        self.cond.notify_all();
        let user = self.user.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(f) = user {
            f();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn count(&self) -> u64 {
        *self.count.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Wait until the count is past `seen`, at most `limit`.
    #[cfg(not(target_arch = "wasm32"))]
    fn wait_past(&self, seen: u64, limit: Duration) -> bool {
        let start = rf_util::time::Instant::now();
        let mut count = self.count.lock().unwrap_or_else(|e| e.into_inner());
        while *count == seen {
            let Some(left) = limit.checked_sub(start.elapsed()) else { return false };
            count = self.cond.wait_timeout(count, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        true
    }
}

/// React Query's `QueryClient`, with the hooks as methods: the cache of
/// server data for the whole app.
///
/// It belongs to the UI thread. The app calls [`QueryClient::poll`] once
/// per turn of its loop, before it draws: answers that came in go into the
/// cache, timers that are due run (retries, intervals, saving), and the
/// signals of every use that changed are written. Every other call only
/// changes the cache and starts work; nothing waits.
pub struct QueryClient {
    pub(crate) defaults: Defaults,
    pub(crate) entries: BTreeMap<String, Entry>,
    observers: BTreeMap<u64, Observer>,
    mutations: BTreeMap<u64, MutObs>,
    runs: BTreeMap<u64, Run>,
    exec: UiExecutor<Msg>,
    wake: Arc<Wake>,
    pub(crate) now: f64,
    page: Option<PageState>,
    next_id: u64,
    mounts: Vec<u64>,
    dirty: BTreeSet<u64>,
    dirty_mutations: BTreeSet<u64>,
    next_timer: f64,
    pub(crate) next_gc: f64,
    pub(crate) persist: Option<PersistState>,
    status_path: Option<String>,
}

impl Default for QueryClient {
    fn default() -> QueryClient {
        QueryClient::new()
    }
}

impl QueryClient {
    /// `new QueryClient()` with React Query's defaults.
    pub fn new() -> QueryClient {
        QueryClient::with_defaults(Defaults::default())
    }

    /// `new QueryClient({ defaultOptions })`.
    pub fn with_defaults(defaults: Defaults) -> QueryClient {
        let wake = Arc::new(Wake { count: Mutex::new(0), cond: Condvar::new(), user: Mutex::new(None) });
        let w = wake.clone();
        QueryClient {
            defaults,
            entries: BTreeMap::new(),
            observers: BTreeMap::new(),
            mutations: BTreeMap::new(),
            runs: BTreeMap::new(),
            exec: UiExecutor::new(move || w.notify()),
            wake,
            now: 0.0,
            page: None,
            next_id: 1,
            mounts: Vec::new(),
            dirty: BTreeSet::new(),
            dirty_mutations: BTreeSet::new(),
            next_timer: f64::INFINITY,
            next_gc: f64::INFINITY,
            persist: None,
            status_path: None,
        }
    }

    pub fn defaults(&self) -> &Defaults {
        &self.defaults
    }

    /// The function that wakes the app's loop when an answer comes in, on
    /// any thread (`rf_platform::Waker::wake`). Without it the answer waits
    /// for the next turn of the loop.
    pub fn set_waker(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        *self.wake.user.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(wake));
    }

    /// Write `<path>.isFetching` and `<path>.isMutating` (the counts of
    /// `useIsFetching()` and `useIsMutating()`) at each poll.
    pub fn status_signals(&mut self, path: &str) {
        self.status_path = Some(path.to_string());
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn online(&self) -> bool {
        self.page.is_none_or(|p| p.online)
    }

    pub(crate) fn schedule_at(&mut self, at: f64) {
        if at < self.next_timer {
            self.next_timer = at;
        }
    }

    pub(crate) fn mark_dirty(&mut self, ids: Vec<u64>) {
        self.dirty.extend(ids);
    }

    /// Mark the uses of a query for a new write of their signals.
    fn touch(&mut self, hash: &str) {
        if let Some(e) = self.entries.get(hash) {
            self.dirty.extend(e.observers.iter().copied());
        }
    }

    // ---- uses of queries ------------------------------------------------------------

    /// `useQuery(options)` of a component that mounts: the query's state
    /// goes to signals under `path` (see the crate docs). The fetch, if one
    /// is needed, starts at the next [`QueryClient::poll`]. Keep the handle
    /// and call [`QueryClient::unmount`] when the screen goes (or give the
    /// query an [`owner`](Query::owner)).
    pub fn use_query(&mut self, path: &str, query: Query) -> QueryHandle {
        let id = self.id();
        let hash = query.key.hash();
        self.observers.insert(id, Observer { path: path.to_string(), query, hash, interval_at: None, shown: None, shown_data: None, previous: None });
        self.attach(id);
        QueryHandle(id)
    }

    /// `useInfiniteQuery(options)`: the same as [`QueryClient::use_query`]
    /// with a query made with [`Query::infinite`].
    pub fn use_infinite_query(&mut self, path: &str, query: Query) -> QueryHandle {
        debug_assert!(query.pages.is_some(), "use_infinite_query: the query has no Query::infinite");
        self.use_query(path, query)
    }

    /// Put a use into the cache: its query, its options, the initial data.
    /// The decision to fetch is made at the next poll (`mount`).
    fn attach(&mut self, id: u64) {
        let Some(o) = self.observers.get(&id) else { return };
        let (hash, q) = (o.hash.clone(), o.query.clone());
        let now = self.now;
        let e = self.entries.entry(hash.clone()).or_insert_with(|| Entry::new(q.key.clone(), &self.defaults));
        e.take_options(&q, &self.defaults);
        if !e.observers.contains(&id) {
            e.observers.push(id);
        }
        e.gc_at = None;
        if e.data.is_none()
            && let Some(d) = &q.initial_data
        {
            e.data = Some(d.clone());
            e.status = Status::Success;
            e.data_updated_at = q.initial_data_updated_at.unwrap_or(now);
        }
        self.mounts.push(id);
        self.dirty.insert(id);
    }

    /// The use leaves its query: a query that nothing uses is removed after
    /// its `gcTime`.
    fn detach(&mut self, id: u64, hash: &str) {
        let now = self.now;
        if let Some(e) = self.entries.get_mut(hash) {
            e.observers.retain(|&o| o != id);
            if e.observers.is_empty() {
                let at = now + e.gc_time;
                e.gc_at = Some(at);
                self.next_gc = self.next_gc.min(at);
                // nothing shows the answer any more: a fetch that waits goes,
                // one that runs goes when asked (React Query's cancel on unmount)
                let drop = e.waiters.is_empty()
                    && e.inflight.as_ref().is_some_and(|f| f.queued || f.paused || f.retry_at.is_some() || (f.task.is_some() && e.cancel_on_unmount));
                if drop && let Some(f) = e.inflight.take() {
                    f.token.cancel();
                    if let Some(t) = f.task {
                        self.exec.cancel(t);
                    }
                }
            }
        }
    }

    /// The fetch priority of a use, while it waits too (a section that
    /// scrolls into view: `Priority::VISIBLE`).
    pub fn set_priority(&mut self, handle: QueryHandle, priority: impl Into<Priority>) {
        if let Some(o) = self.observers.get_mut(&handle.0) {
            o.query.priority = priority.into();
        }
    }

    /// The priority of a query: the largest of its uses, or its own.
    fn priority_of(&self, e: &Entry) -> Priority {
        e.observers.iter().filter_map(|id| self.observers.get(id)).map(|o| o.query.priority).max().unwrap_or(e.priority)
    }

    /// Start waiting fetches while there are free slots, the most urgent first.
    fn pump(&mut self) {
        let Some(max) = self.defaults.max_fetches else { return };
        loop {
            let running = self.entries.values().filter(|e| e.inflight.as_ref().is_some_and(|f| f.task.is_some())).count();
            if running >= max.max(1) {
                return;
            }
            let next = self
                .entries
                .iter()
                .filter_map(|(h, e)| e.inflight.as_ref().filter(|f| f.queued).map(|f| (self.priority_of(e), std::cmp::Reverse(f.id), h)))
                .max()
                .map(|(_, _, h)| h.clone());
            let Some(h) = next else { return };
            self.launch_with(&h, true);
            self.touch(&h);
        }
    }

    /// At the poll after a use was put in: fetch when the query has no
    /// data, or when it is stale and `refetchOnMount` says so.
    fn mount(&mut self, id: u64) {
        let Some(o) = self.observers.get_mut(&id) else { return };
        o.interval_at = o.query.refetch_interval.map(|i| self.now + i);
        let (hash, enabled, interval_at) = (o.hash.clone(), o.query.enabled, o.interval_at);
        let stale_time = o.query.stale_time.unwrap_or(secs(self.defaults.stale_time));
        let on_mount = o.query.refetch_on_mount.unwrap_or(self.defaults.refetch_on_mount);
        if let Some(at) = interval_at {
            self.schedule_at(at);
        }
        let Some(e) = self.entries.get(&hash) else { return };
        let fetch = enabled
            && (e.data.is_none()
                || match on_mount {
                    Refetch::Never => false,
                    Refetch::IfStale => e.is_stale(stale_time, self.now),
                    Refetch::Always => true,
                });
        if fetch {
            self.start_fetch(&hash, Direction::Refetch, false);
        }
    }

    /// The component unmounts: the use ends. A fetch on its way goes on and
    /// fills the cache.
    pub fn unmount(&mut self, handle: QueryHandle) {
        if let Some(o) = self.observers.remove(&handle.0) {
            self.detach(handle.0, &o.hash);
            self.dirty.remove(&handle.0);
        }
    }

    /// New options for a use: what a render with other options does in
    /// React. A new key moves the use to that query (and keeps the data it
    /// showed, with [`keep_previous_data`](crate::keep_previous_data)).
    pub fn set_options(&mut self, handle: QueryHandle, query: Query) {
        let Some(o) = self.observers.get_mut(&handle.0) else { return };
        let hash = query.key.hash();
        if hash != o.hash {
            let old = std::mem::replace(&mut o.hash, hash);
            o.query = query;
            self.detach(handle.0, &old);
            self.attach(handle.0);
            return;
        }
        let was_enabled = o.query.enabled;
        let interval = o.query.refetch_interval;
        o.query = query;
        let restart = (!was_enabled && o.query.enabled) || interval != o.query.refetch_interval;
        self.attach(handle.0);
        if !restart {
            self.mounts.retain(|&m| m != handle.0);
        }
    }

    /// A new key for a use, with the same fetcher. For a fetcher that reads
    /// the key from its [`QueryContext`]; a fetcher that holds the old
    /// values needs [`QueryClient::set_options`] with a new [`Query`].
    pub fn set_key(&mut self, handle: QueryHandle, key: impl Into<QueryKey>) {
        let Some(o) = self.observers.get(&handle.0) else { return };
        let mut q = o.query.clone();
        q.key = key.into();
        self.set_options(handle, q);
    }

    /// `enabled` of a use.
    pub fn set_enabled(&mut self, handle: QueryHandle, enabled: bool) {
        let Some(o) = self.observers.get(&handle.0) else { return };
        if o.query.enabled == enabled {
            return;
        }
        let q = o.query.clone().enabled(enabled);
        self.set_options(handle, q);
    }

    /// `refetch()` of a use: fetch now, also when disabled. A fetch on its
    /// way is replaced (`cancelRefetch`).
    pub fn refetch(&mut self, handle: QueryHandle) {
        if let Some(hash) = self.observers.get(&handle.0).map(|o| o.hash.clone()) {
            self.start_fetch(&hash, Direction::Refetch, true);
        }
    }

    /// `fetchNextPage()` of an infinite query. False when there is no next
    /// page or a fetch of the query is on its way (a second "load more"
    /// while one loads does nothing).
    pub fn fetch_next_page(&mut self, handle: QueryHandle) -> bool {
        self.fetch_page(handle, Direction::Next)
    }

    /// `fetchPreviousPage()`.
    pub fn fetch_previous_page(&mut self, handle: QueryHandle) -> bool {
        self.fetch_page(handle, Direction::Previous)
    }

    fn fetch_page(&mut self, handle: QueryHandle, dir: Direction) -> bool {
        let Some(hash) = self.observers.get(&handle.0).map(|o| o.hash.clone()) else { return false };
        let Some(e) = self.entries.get(&hash) else { return false };
        if e.pages.is_none() || e.inflight.is_some() {
            return false;
        }
        if e.data.is_none() {
            return self.start_fetch(&hash, Direction::Refetch, false);
        }
        if page_param(e, dir).is_none() {
            return false;
        }
        self.start_fetch(&hash, dir, false)
    }

    /// The state of a use now: what the hook returns.
    pub fn result(&self, handle: QueryHandle) -> QueryResult {
        self.compute(handle.0)
    }

    fn compute(&self, id: u64) -> QueryResult {
        let Some(o) = self.observers.get(&id) else { return QueryResult::default() };
        let select = |d: &Json| o.query.select.as_ref().map_or_else(|| d.clone(), |s| s(d));
        let mut r = QueryResult::default();
        if let Some(e) = self.entries.get(&o.hash) {
            r.status = e.status;
            r.data = e.data.as_ref().map(select);
            r.error = e.error.clone();
            r.data_updated_at = e.data_updated_at;
            r.error_updated_at = e.error_updated_at;
            r.failure_count = e.failure_count;
            r.failure_reason = e.failure_reason.clone();
            r.is_fetched = e.fetched;
            r.fetch_status = match &e.inflight {
                Some(f) if f.paused => FetchStatus::Paused,
                Some(_) => FetchStatus::Fetching,
                None => FetchStatus::Idle,
            };
            r.is_queued = e.inflight.as_ref().is_some_and(|f| f.queued);
            r.is_stale = e.is_stale(o.query.stale_time.unwrap_or(e.stale_time), self.now);
            if e.pages.is_some() {
                r.has_next_page = page_param(e, Direction::Next).is_some();
                r.has_previous_page = page_param(e, Direction::Previous).is_some();
                let dir = e.inflight.as_ref().map(|f| f.direction);
                r.is_fetching_next_page = dir == Some(Direction::Next);
                r.is_fetching_previous_page = dir == Some(Direction::Previous);
                r.is_fetch_next_page_error = e.status == Status::Error && e.error_direction == Some(Direction::Next);
                r.is_fetch_previous_page_error = e.status == Status::Error && e.error_direction == Some(Direction::Previous);
            }
        }
        if r.data.is_none() && r.status == Status::Pending {
            let placeholder = match &o.query.placeholder {
                Some(Placeholder::Data(j)) => Some(select(j)),
                Some(Placeholder::KeepPrevious) => o.previous.clone(),
                Some(Placeholder::With(f)) => f(o.previous.as_ref()).map(|d| select(&d)),
                None => None,
            };
            if let Some(d) = placeholder {
                r.data = Some(d);
                r.status = Status::Success;
                r.is_placeholder_data = true;
            }
        }
        r
    }

    // ---- fetches ------------------------------------------------------------------

    /// Start a fetch of a query, or join the one on its way. With
    /// `cancel_refetch` a fetch on its way is replaced when there is data
    /// (React Query's `cancelRefetch`).
    fn start_fetch(&mut self, hash: &str, dir: Direction, cancel_refetch: bool) -> bool {
        let id = self.id();
        let Some(e) = self.entries.get_mut(hash) else { return false };
        if e.fetch.is_none() {
            return false;
        }
        if let Some(f) = &e.inflight {
            if !cancel_refetch || e.data.is_none() {
                return false;
            }
            f.token.cancel();
            if let Some(t) = f.task {
                self.exec.cancel(t);
            }
        }
        e.inflight = Some(InFlight { id, token: CancelToken::new(), task: None, retry_at: None, paused: false, queued: false, direction: dir, failures: 0 });
        self.launch(hash);
        self.touch(hash);
        true
    }

    /// Run one try of the fetch of a query.
    fn launch(&mut self, hash: &str) {
        self.launch_with(hash, false);
    }

    /// One try; `now`: start it even with a limit of fetches (the pump
    /// found a slot). With a limit, a try waits in the queue first.
    fn launch_with(&mut self, hash: &str, now: bool) {
        let online = self.online();
        let limited = self.defaults.max_fetches.is_some();
        let Some(e) = self.entries.get_mut(hash) else { return };
        let (Some(dir), Some(fetch)) = (e.inflight.as_ref().map(|f| f.direction), e.fetch.clone()) else { return };
        // the param of the page to fetch: none left, and there is nothing to do
        let param = match (&e.pages, dir) {
            (Some(_), Direction::Next | Direction::Previous) => match page_param(e, dir) {
                Some(p) => p,
                None => {
                    e.inflight = None;
                    return;
                }
            },
            _ => Json::Null,
        };
        let Some(f) = e.inflight.as_mut() else { return };
        f.retry_at = None;
        if !online && e.network_mode == NetworkMode::Online {
            f.paused = true;
            f.queued = false;
            return;
        }
        f.paused = false;
        if limited && !now {
            f.queued = true;
            return;
        }
        f.queued = false;
        let ctx = QueryContext { key: e.key.clone(), signal: f.token.clone(), page_param: Json::Null, direction: f.direction };
        let fut: Pin<Box<dyn Future<Output = Result<Fetched, QueryError>>>> = match (&e.pages, f.direction) {
            (None, _) => {
                let fut = fetch(ctx);
                Box::pin(async move { fut.await.map(Fetched::Data) })
            }
            (Some(p), Direction::Refetch) => {
                // every page again, from the first page param, as React Query does
                let (first, count) = match &e.data {
                    Some(d) => (d.get("pageParams").items().first().cloned().unwrap_or_else(|| p.initial.clone()), d.get("pages").items().len().max(1)),
                    None => (p.initial.clone(), 1),
                };
                let next = p.next.clone();
                Box::pin(async move {
                    let (mut pages, mut params) = (Vec::new(), Vec::new());
                    let mut param = first;
                    loop {
                        let page = fetch(QueryContext { page_param: param.clone(), ..ctx.clone() }).await?;
                        pages.push(page);
                        params.push(param.clone());
                        if pages.len() >= count {
                            break;
                        }
                        match next(pages.last().unwrap_or(&Json::Null), &pages, &param) {
                            Some(n) if !n.is_null() => param = n,
                            _ => break,
                        }
                    }
                    Ok(Fetched::Pages(Json::obj([("pages", Json::Arr(pages)), ("pageParams", Json::Arr(params))])))
                })
            }
            (Some(_), dir) => {
                let fut = fetch(QueryContext { page_param: param.clone(), ..ctx });
                Box::pin(async move { fut.await.map(|page| Fetched::Page { param, page, previous: dir == Direction::Previous }) })
            }
        };
        let (h, id) = (hash.to_string(), f.id);
        f.task = Some(self.exec.spawn(async move { Msg::Query { hash: h, id, result: fut.await } }));
    }

    fn finish_query(&mut self, hash: String, id: u64, result: Result<Fetched, QueryError>) {
        let now = self.now;
        let Some(e) = self.entries.get_mut(&hash) else { return };
        let Some(f) = e.inflight.as_mut().filter(|f| f.id == id) else { return };
        f.task = None;
        match result {
            Ok(fetched) => {
                let new = match fetched {
                    Fetched::Data(d) | Fetched::Pages(d) => d,
                    Fetched::Page { param, page, previous } => merge_page(e.data.as_ref(), param, page, previous, e.pages.as_ref().and_then(|p| p.max_pages)),
                };
                e.inflight = None;
                for w in e.waiters.drain(..) {
                    w.resolve(Ok(new.clone()));
                }
                let new = e.with_kept(new, now);
                if e.data.as_ref() != Some(&new) {
                    e.data = Some(new);
                }
                e.data_updated_at = now;
                e.status = Status::Success;
                e.error = None;
                e.error_direction = None;
                e.failure_count = 0;
                e.failure_reason = None;
                e.invalidated = false;
                e.fetched = true;
                self.persist_touch();
            }
            Err(err) => {
                let failures = f.failures;
                if e.retry.allows(failures, &err) {
                    let at = now + secs((e.retry_delay)(failures, &err));
                    f.failures += 1;
                    f.retry_at = Some(at);
                    e.failure_count = f.failures;
                    e.failure_reason = Some(err);
                    self.schedule_at(at);
                } else {
                    let dir = f.direction;
                    e.inflight = None;
                    for w in e.waiters.drain(..) {
                        w.resolve(Err(err.clone()));
                    }
                    e.status = Status::Error;
                    e.error = Some(err.clone());
                    e.error_updated_at = now;
                    e.error_direction = Some(dir);
                    e.failure_count = failures + 1;
                    e.failure_reason = Some(err);
                    e.fetched = true;
                }
            }
        }
        self.touch(&hash);
    }

    // ---- the cache ----------------------------------------------------------------

    /// `queryClient.getQueryData(key)`.
    pub fn get_query_data(&self, key: &QueryKey) -> Option<&Json> {
        self.entries.get(&key.hash()).and_then(|e| e.data.as_ref())
    }

    /// `queryClient.getQueriesData(filters)`: the key and data of every
    /// query that has data.
    pub fn get_queries_data(&self, filter: impl Into<Filter>) -> Vec<(QueryKey, Json)> {
        let f = filter.into();
        self.matching(&f).into_iter().filter_map(|h| self.entries.get(&h).and_then(|e| e.data.clone().map(|d| (e.key.clone(), d)))).collect()
    }

    /// `queryClient.setQueryData(key, updater)`. The updater gets the data
    /// there is (None: none) and returns the new data; None changes nothing
    /// (`undefined` on the web). The uses of the query show it at the next
    /// poll. A fetch on its way is not stopped: call `cancel_queries` first
    /// in an optimistic update. Returns the new data.
    pub fn set_query_data(&mut self, key: impl Into<QueryKey>, update: impl FnOnce(Option<&Json>) -> Option<Json>) -> Option<Json> {
        let key = key.into();
        let hash = key.hash();
        let new = update(self.entries.get(&hash).and_then(|e| e.data.as_ref()))?;
        let now = self.now;
        if !self.entries.contains_key(&hash) {
            let mut e = Entry::new(key, &self.defaults);
            let at = now + e.gc_time;
            e.gc_at = Some(at);
            self.next_gc = self.next_gc.min(at);
            self.entries.insert(hash.clone(), e);
        }
        let e = self.entries.get_mut(&hash)?;
        e.data = Some(new.clone());
        e.data_updated_at = now;
        e.status = Status::Success;
        e.error = None;
        e.error_direction = None;
        e.invalidated = false;
        e.fetched = true;
        self.touch(&hash);
        self.persist_touch();
        Some(new)
    }

    /// Keep `row` in the list of the query `key` until a fetch brings a row
    /// with its key field (`id`, or the query's [`Query::row_key`]), or
    /// until `max_age` passes. It is put at the start of the list now, and
    /// again into each fetched answer that does not have it yet.
    ///
    /// For reads that a CDN keeps (`s-maxage`): "optimistic update, then
    /// invalidate on settled" refetches, and the CDN can answer with the
    /// list from before the write, so the new row would go away. Call this
    /// in `on_success` with the server's row: it stays until the CDN's copy
    /// has it. The list is the data itself, the field [`Query::items`] of
    /// it, or for an infinite query that field of the first page.
    pub fn keep_row(&mut self, key: impl Into<QueryKey>, row: Json, max_age: Duration) {
        let key = key.into();
        let hash = key.hash();
        let now = self.now;
        let Some(e) = self.entries.get_mut(&hash) else { return };
        let id = row.get(&e.row_key).clone();
        e.kept.retain(|(r, _)| r.get(&e.row_key) != &id);
        e.kept.push((row, now + secs(max_age)));
        if let Some(data) = e.data.take() {
            let mut data = data;
            let (k, items) = (e.row_key.clone(), e.items.clone());
            merge_rows(&mut data, &e.kept, &k, &items);
            e.data = Some(data);
        }
        self.touch(&hash);
        self.persist_touch();
    }

    /// `queryClient.setQueriesData(filters, updater)`: the updater runs for
    /// every query of the filter that has data.
    pub fn set_queries_data(&mut self, filter: impl Into<Filter>, update: impl Fn(&Json) -> Option<Json>) {
        let f = filter.into();
        for h in self.matching(&f) {
            let Some(key) = self.entries.get(&h).filter(|e| e.data.is_some()).map(|e| e.key.clone()) else { continue };
            self.set_query_data(key, |old| old.and_then(&update));
        }
    }

    /// `queryClient.invalidateQueries(filters)`: the queries are stale, and
    /// the ones in use are fetched again (see [`Filter::refetch_type`]). A
    /// fetch on its way is replaced, so the answer is from after the write.
    pub fn invalidate_queries(&mut self, filter: impl Into<Filter>) {
        let f = filter.into();
        for h in self.matching(&f) {
            let active = self.is_active(&h);
            if let Some(e) = self.entries.get_mut(&h) {
                e.invalidated = true;
            }
            self.touch(&h);
            let refetch = match f.refetch_type {
                RefetchType::Active => active,
                RefetchType::Inactive => !active,
                RefetchType::All => true,
                RefetchType::None => false,
            };
            if refetch {
                self.start_fetch(&h, Direction::Refetch, true);
            }
        }
    }

    /// `queryClient.refetchQueries(filters)`: fetch now (not the queries
    /// whose uses are all disabled).
    pub fn refetch_queries(&mut self, filter: impl Into<Filter>) {
        let f = filter.into();
        for h in self.matching(&f) {
            let disabled = self.entries.get(&h).is_some_and(|e| !e.observers.is_empty() && !e.observers.iter().any(|id| self.observers.get(id).is_some_and(|o| o.query.enabled)));
            if !disabled {
                self.start_fetch(&h, Direction::Refetch, true);
            }
        }
    }

    /// `queryClient.cancelQueries(filters)`: stop the fetches on their way.
    /// The data stays what it was. Call it in `on_mutate` before an
    /// optimistic `set_query_data`, so an older answer cannot overwrite it.
    pub fn cancel_queries(&mut self, filter: impl Into<Filter>) {
        let f = filter.into();
        for h in self.matching(&f) {
            let Some(e) = self.entries.get_mut(&h) else { continue };
            let Some(fl) = e.inflight.take() else { continue };
            fl.token.cancel();
            if let Some(t) = fl.task {
                self.exec.cancel(t);
            }
            for w in e.waiters.drain(..) {
                w.resolve(Err(QueryError::cancelled()));
            }
            self.touch(&h);
        }
    }

    /// `queryClient.removeQueries(filters)`: out of the cache. A query in
    /// use is emptied instead (its uses show no data until it is fetched).
    pub fn remove_queries(&mut self, filter: impl Into<Filter>) {
        let f = filter.into();
        for h in self.matching(&f) {
            self.cancel_queries(Filter::key(self.entries[&h].key.clone()).exact());
            if self.entries[&h].observers.is_empty() {
                self.entries.remove(&h);
            } else if let Some(e) = self.entries.get_mut(&h) {
                e.reset();
                self.touch(&h);
            }
        }
        self.persist_touch();
    }

    /// `queryClient.resetQueries(filters)`: back to no data (or the initial
    /// data of a use), and the queries in use are fetched again.
    pub fn reset_queries(&mut self, filter: impl Into<Filter>) {
        let f = filter.into();
        for h in self.matching(&f) {
            self.cancel_queries(Filter::key(self.entries[&h].key.clone()).exact());
            let initial = self.entries[&h].observers.iter().find_map(|id| self.observers.get(id).and_then(|o| o.query.initial_data.clone()));
            let now = self.now;
            if let Some(e) = self.entries.get_mut(&h) {
                e.reset();
                if let Some(d) = initial {
                    e.data = Some(d);
                    e.status = Status::Success;
                    e.data_updated_at = now;
                }
            }
            self.touch(&h);
            if self.is_active(&h) {
                self.start_fetch(&h, Direction::Refetch, true);
            }
        }
        self.persist_touch();
    }

    /// `queryClient.clear()`: the whole cache goes.
    pub fn clear(&mut self) {
        self.remove_queries(Filter::all());
    }

    /// `queryClient.prefetchQuery(options)`: fetch into the cache when the
    /// data is missing or stale, with no use (a screen that comes next).
    pub fn prefetch_query(&mut self, query: Query) {
        let hash = self.ensure_entry(&query);
        let stale = self.entries[&hash].is_stale(query.stale_time.unwrap_or(secs(self.defaults.stale_time)), self.now);
        if stale {
            self.start_fetch(&hash, Direction::Refetch, false);
        }
    }

    /// `queryClient.fetchQuery(options)`: the data, from the cache while it
    /// is fresh, else fetched. A promise: `await` it in a task, or read it
    /// with `try_take` after a poll.
    pub fn fetch_query(&mut self, query: Query) -> Promise<Result<Json, QueryError>> {
        let hash = self.ensure_entry(&query);
        let e = &self.entries[&hash];
        if let Some(d) = &e.data
            && !e.is_stale(query.stale_time.unwrap_or(secs(self.defaults.stale_time)), self.now)
        {
            return Promise::ready(Ok(d.clone()));
        }
        self.start_fetch(&hash, Direction::Refetch, false);
        let (promise, resolver) = Promise::new();
        match self.entries.get_mut(&hash) {
            Some(e) if e.inflight.is_some() => e.waiters.push(resolver),
            _ => {
                resolver.resolve(Err(QueryError::new("the query could not start a fetch")));
            }
        }
        promise
    }

    /// `queryClient.ensureQueryData(options)`: the data in the cache,
    /// stale or not; fetched only when there is none.
    pub fn ensure_query_data(&mut self, query: Query) -> Promise<Result<Json, QueryError>> {
        if let Some(d) = self.get_query_data(&query.key) {
            return Promise::ready(Ok(d.clone()));
        }
        self.fetch_query(query)
    }

    /// The query of `query` in the cache with its options; a new one with
    /// no use is removed after its `gcTime`.
    fn ensure_entry(&mut self, query: &Query) -> String {
        let hash = query.key.hash();
        let now = self.now;
        let e = self.entries.entry(hash.clone()).or_insert_with(|| Entry::new(query.key.clone(), &self.defaults));
        e.take_options(query, &self.defaults);
        if e.observers.is_empty() {
            let at = now + e.gc_time;
            e.gc_at = Some(at);
            self.next_gc = self.next_gc.min(at);
        }
        hash
    }

    /// `useIsFetching(filters)`: how many queries fetch now.
    pub fn is_fetching(&self, filter: impl Into<Filter>) -> usize {
        let f = filter.into();
        self.matching(&f).iter().filter(|h| self.entries[*h].fetching()).count()
    }

    /// `useIsMutating({ mutationKey })`: how many mutations are on their
    /// way (whose key starts with `key`; None: all).
    pub fn is_mutating(&self, key: Option<&QueryKey>) -> usize {
        self.runs.values().filter(|r| r.status == MutationStatus::Pending && key.is_none_or(|k| r.m.key.as_ref().is_some_and(|mk| mk.starts_with(k)))).count()
    }

    /// `queryClient.getQueryState(key).isInvalidated` or a stale time that
    /// passed: the query is fetched again at its next chance.
    pub fn is_stale(&self, key: &QueryKey) -> bool {
        self.entries.get(&key.hash()).is_none_or(|e| e.is_stale(e.stale_time, self.now))
    }

    /// True when a use with `enabled` uses the query.
    fn is_active(&self, hash: &str) -> bool {
        self.entries.get(hash).is_some_and(|e| e.observers.iter().any(|id| self.observers.get(id).is_some_and(|o| o.query.enabled)))
    }

    /// The hashes of the queries of a filter, in a fixed order.
    fn matching(&self, f: &Filter) -> Vec<String> {
        self.entries
            .iter()
            .filter(|(h, e)| {
                f.matches_key(&e.key)
                    && match f.kind {
                        Kind::All => true,
                        Kind::Active => self.is_active(h),
                        Kind::Inactive => !self.is_active(h),
                    }
                    && f.stale.is_none_or(|s| s == e.is_stale(e.stale_time, self.now))
                    && f.fetching.is_none_or(|x| x == e.fetching())
            })
            .map(|(h, _)| h.clone())
            .collect()
    }

    // ---- mutations ----------------------------------------------------------------

    /// `useMutation(options)`: the state of its last `mutate` goes to
    /// signals under `path`.
    pub fn use_mutation(&mut self, path: &str, m: Mutation) -> MutationHandle {
        let id = self.id();
        self.mutations.insert(id, MutObs { path: path.to_string(), m, latest: None, shown: None });
        self.dirty_mutations.insert(id);
        MutationHandle(id)
    }

    /// The component of a `useMutation` unmounts. A mutation on its way
    /// still ends and runs its callbacks.
    pub fn unmount_mutation(&mut self, handle: MutationHandle) {
        if let Some(mo) = self.mutations.remove(&handle.0)
            && let Some(r) = mo.latest
            && self.runs.get(&r).is_some_and(|r| r.status != MutationStatus::Pending)
        {
            self.runs.remove(&r);
        }
        self.dirty_mutations.remove(&handle.0);
    }

    /// `mutation.mutate(variables)`. `on_mutate` runs now (the optimistic
    /// update), the request starts, and the other callbacks run at the poll
    /// that gets the answer.
    pub fn mutate(&mut self, handle: MutationHandle, variables: impl Into<Json>) {
        let Some(mo) = self.mutations.get(&handle.0) else { return };
        let (m, before) = (mo.m.clone(), mo.latest);
        let vars = variables.into();
        if let Some(old) = before
            && self.runs.get(&old).is_some_and(|r| r.status != MutationStatus::Pending)
        {
            self.runs.remove(&old);
        }
        let run = self.id();
        self.runs.insert(
            run,
            Run { obs: handle.0, m: m.clone(), vars: vars.clone(), ctx: Json::Null, status: MutationStatus::Pending, data: None, error: None, submitted_at: self.now, failures: 0, failure_reason: None, task: None, retry_at: None, attempt: 0 },
        );
        if let Some(mo) = self.mutations.get_mut(&handle.0) {
            mo.latest = Some(run);
        }
        self.dirty_mutations.insert(handle.0);
        if let Some(on_mutate) = &m.on_mutate {
            let ctx = on_mutate(self, &vars);
            if let Some(r) = self.runs.get_mut(&run) {
                r.ctx = ctx;
            }
        }
        self.launch_run(run);
    }

    /// `mutation.reset()`: back to idle.
    pub fn reset_mutation(&mut self, handle: MutationHandle) {
        let Some(mo) = self.mutations.get_mut(&handle.0) else { return };
        if let Some(r) = mo.latest.take()
            && self.runs.get(&r).is_some_and(|r| r.status != MutationStatus::Pending)
        {
            self.runs.remove(&r);
        }
        self.dirty_mutations.insert(handle.0);
    }

    /// The state of the last `mutate` of a use.
    pub fn mutation_result(&self, handle: MutationHandle) -> MutationResult {
        let Some(r) = self.mutations.get(&handle.0).and_then(|mo| mo.latest).and_then(|r| self.runs.get(&r)) else { return MutationResult::default() };
        MutationResult {
            status: r.status,
            data: r.data.clone(),
            error: r.error.clone(),
            variables: Some(r.vars.clone()),
            context: r.ctx.clone(),
            failure_count: r.failures + u32::from(r.status == MutationStatus::Error),
            failure_reason: r.failure_reason.clone(),
            submitted_at: r.submitted_at,
        }
    }

    fn launch_run(&mut self, run: u64) {
        let attempt = self.id();
        let Some(r) = self.runs.get_mut(&run) else { return };
        r.retry_at = None;
        r.attempt = attempt;
        let fut = (r.m.fetch)(r.vars.clone());
        r.task = Some(self.exec.spawn(async move { Msg::Mutation { run, attempt, result: fut.await } }));
    }

    fn finish_run(&mut self, run: u64, attempt: u64, result: Result<Json, QueryError>) {
        let now = self.now;
        let retry = self.defaults.mutation_retry.clone();
        let delay = self.defaults.retry_delay.clone();
        let Some(r) = self.runs.get_mut(&run).filter(|r| r.attempt == attempt) else { return };
        r.task = None;
        self.dirty_mutations.insert(r.obs);
        let (m, vars, ctx) = (r.m.clone(), r.vars.clone(), r.ctx.clone());
        match result {
            Ok(data) => {
                r.status = MutationStatus::Success;
                r.data = Some(data.clone());
                r.error = None;
                if let Some(f) = &m.on_success {
                    f(self, &data, &vars, &ctx);
                }
                if let Some(f) = &m.on_settled {
                    f(self, Some(&data), None, &vars, &ctx);
                }
            }
            Err(err) => {
                let failures = r.failures;
                if m.retry.as_ref().unwrap_or(&retry).allows(failures, &err) {
                    let at = now + secs(m.retry_delay.as_ref().unwrap_or(&delay)(failures, &err));
                    r.failures += 1;
                    r.failure_reason = Some(err);
                    r.retry_at = Some(at);
                    self.schedule_at(at);
                    return;
                }
                r.status = MutationStatus::Error;
                r.error = Some(err.clone());
                r.failure_reason = Some(err.clone());
                if let Some(f) = &m.on_error {
                    f(self, &err, &vars, &ctx);
                }
                if let Some(f) = &m.on_settled {
                    f(self, None, Some(&err), &vars, &ctx);
                }
            }
        }
        // a run that is not the last of its use is not shown: it goes
        let obs = self.runs.get(&run).map(|r| r.obs);
        if obs.and_then(|o| self.mutations.get(&o)).and_then(|mo| mo.latest) != Some(run) {
            self.runs.remove(&run);
        }
    }

    // ---- the loop -----------------------------------------------------------------

    /// Once per turn of the app's loop, before it draws: restore a saved
    /// cache, start the fetches of new uses, react to `env.focused` and
    /// `env.online`, run the timers that are due (retries, intervals,
    /// saving), take the answers that came in (and run the callbacks of
    /// mutations), and write the signals of every use that changed. The
    /// clock is the UI's (`ui.now()`), so a test with `ui.set_time` is
    /// exact. True when a signal was written.
    pub fn poll(&mut self, ui: &mut Ui) -> bool {
        self.now = ui.now();
        let page = ui.page_state();
        let before = self.page.replace(page);
        self.restore_if_pending();
        // uses whose owner ended
        let ended: Vec<u64> = self.observers.iter().filter(|(_, o)| o.query.owner.as_ref().is_some_and(|t| t.is_cancelled())).map(|(&id, _)| id).collect();
        for id in ended {
            self.unmount(QueryHandle(id));
        }
        for id in std::mem::take(&mut self.mounts) {
            self.mount(id);
        }
        if let Some(b) = before {
            if page.online && !b.online {
                let paused: Vec<String> = self.entries.iter().filter(|(_, e)| e.inflight.as_ref().is_some_and(|f| f.paused)).map(|(h, _)| h.clone()).collect();
                for h in paused {
                    self.launch(&h);
                    self.touch(&h);
                }
                self.refetch_uses(|q, d| q.refetch_on_reconnect.unwrap_or(d.refetch_on_reconnect));
            }
            if page.focused && !b.focused {
                self.refetch_uses(|q, d| q.refetch_on_window_focus.unwrap_or(d.refetch_on_window_focus));
            }
        }
        if self.now >= self.next_timer {
            self.run_timers();
        }
        for _ in 0..16 {
            self.pump();
            let msgs = self.exec.run();
            if msgs.is_empty() {
                break;
            }
            for m in msgs {
                match m {
                    Msg::Query { hash, id, result } => self.finish_query(hash, id, result),
                    Msg::Mutation { run, attempt, result } => self.finish_run(run, attempt, result),
                }
            }
        }
        if self.now >= self.next_gc {
            self.collect();
        }
        self.save_if_due();
        let mut wrote = false;
        for id in std::mem::take(&mut self.dirty) {
            wrote |= self.write_query(ui, id);
        }
        for id in std::mem::take(&mut self.dirty_mutations) {
            wrote |= self.write_mutation(ui, id);
        }
        if let Some(p) = &self.status_path {
            let (f, m) = (self.entries.values().filter(|e| e.fetching()).count(), self.is_mutating(None));
            ui.set_data(&format!("{p}.isFetching"), Value::Int(f as i64));
            ui.set_data(&format!("{p}.isMutating"), Value::Int(m as i64));
        }
        wrote
    }

    /// Focus or reconnect: fetch the queries of the uses that ask for it.
    fn refetch_uses(&mut self, rule: impl Fn(&Query, &Defaults) -> Refetch) {
        let mut todo = Vec::new();
        for o in self.observers.values() {
            if !o.query.enabled {
                continue;
            }
            let Some(e) = self.entries.get(&o.hash) else { continue };
            let go = match rule(&o.query, &self.defaults) {
                Refetch::Never => false,
                Refetch::IfStale => e.is_stale(o.query.stale_time.unwrap_or(e.stale_time), self.now),
                Refetch::Always => true,
            };
            if go {
                todo.push(o.hash.clone());
            }
        }
        for h in todo {
            self.start_fetch(&h, Direction::Refetch, false);
        }
    }

    fn run_timers(&mut self) {
        let now = self.now;
        self.next_timer = f64::INFINITY;
        let mut later = Vec::new();
        let due: Vec<String> = self
            .entries
            .iter()
            .filter_map(|(h, e)| {
                let at = e.inflight.as_ref()?.retry_at?;
                if at <= now {
                    Some(h.clone())
                } else {
                    later.push(at);
                    None
                }
            })
            .collect();
        for h in due {
            self.launch(&h);
            self.touch(&h);
        }
        let runs: Vec<u64> = self
            .runs
            .iter()
            .filter_map(|(&id, r)| {
                let at = r.retry_at?;
                if at <= now {
                    Some(id)
                } else {
                    later.push(at);
                    None
                }
            })
            .collect();
        for id in runs {
            self.launch_run(id);
        }
        let visible = self.page.is_none_or(|p| p.visible);
        let mut fetch = Vec::new();
        for o in self.observers.values_mut() {
            let (Some(at), Some(every)) = (o.interval_at, o.query.refetch_interval) else { continue };
            if at > now {
                later.push(at);
                continue;
            }
            if o.query.enabled && (visible || o.query.refetch_interval_in_background) {
                fetch.push(o.hash.clone());
            }
            o.interval_at = Some(now + every);
            later.push(now + every);
        }
        for h in fetch {
            self.start_fetch(&h, Direction::Refetch, false);
        }
        if let Some(at) = self.persist.as_ref().and_then(|p| p.save_at).filter(|&at| at > now) {
            later.push(at);
        }
        for at in later {
            self.schedule_at(at);
        }
    }

    /// Remove the queries that nothing used for their `gcTime`.
    fn collect(&mut self) {
        let now = self.now;
        self.entries.retain(|_, e| !(e.observers.is_empty() && e.inflight.is_none() && e.gc_at.is_some_and(|t| t <= now)));
        self.next_gc = self.entries.values().filter_map(|e| e.gc_at.filter(|_| e.observers.is_empty())).fold(f64::INFINITY, f64::min);
    }

    /// The UI clock time (`ui.now()`) when [`QueryClient::poll`] has work
    /// that no answer brings: a retry, an interval, a save. None: only an
    /// answer or the app wakes it. A loop sleeps until then; rf-testkit's
    /// `Driver::wake_at` returns it.
    pub fn wake_at(&self) -> Option<f64> {
        if self.exec.has_ready() {
            return Some(self.now);
        }
        Some(self.next_timer).filter(|t| t.is_finite())
    }

    /// How long the loop may sleep at the UI time `now` (`App::timeout`).
    pub fn timeout(&self, now: f64) -> Option<Duration> {
        self.wake_at().map(|at| Duration::from_secs_f64((at - now).max(0.0)))
    }

    /// True while a fetch or a mutation is on its way (also one that waits
    /// to retry). A fetch paused for the network does not count.
    pub fn is_busy(&self) -> bool {
        self.entries.values().any(|e| e.fetching()) || self.runs.values().any(|r| r.status == MutationStatus::Pending)
    }

    /// True while a try runs now (not a retry that waits for its time).
    #[cfg(not(target_arch = "wasm32"))]
    fn running(&self) -> bool {
        self.entries.values().any(|e| e.inflight.as_ref().is_some_and(|f| f.task.is_some())) || self.runs.values().any(|r| r.task.is_some())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn next_retry(&self) -> Option<f64> {
        let q = self.entries.values().filter_map(|e| e.inflight.as_ref().and_then(|f| f.retry_at));
        let m = self.runs.values().filter_map(|r| r.retry_at);
        q.chain(m).reduce(f64::min)
    }

    /// For headless tests: poll until no fetch and no mutation is on its
    /// way, then return true. Answers from other threads (rf-net's mock
    /// transport) are waited for (10 s at most: then false). A retry that
    /// waits for its time moves the UI clock there (`ui.set_time`), so a
    /// test with retries runs in no time. Intervals and saves do not count.
    /// A fetcher that never ends (a promise the test holds) never settles:
    /// call `poll` in such a test.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn settle(&mut self, ui: &mut Ui) -> bool {
        const LIMIT: Duration = Duration::from_secs(10);
        let start = rf_util::time::Instant::now();
        for _ in 0..10_000 {
            let seen = self.wake.count();
            self.poll(ui);
            if !self.is_busy() {
                return true;
            }
            if self.running() {
                if self.exec.has_ready() {
                    continue;
                }
                let Some(left) = LIMIT.checked_sub(start.elapsed()) else { return false };
                if !self.wake.wait_past(seen, left) {
                    return false;
                }
                continue;
            }
            match self.next_retry() {
                Some(at) => ui.set_time(at.max(ui.now())),
                None => return true,
            }
        }
        false
    }

    // ---- signals ------------------------------------------------------------------

    fn write_query(&mut self, ui: &mut Ui, id: u64) -> bool {
        let r = self.compute(id);
        let Some(o) = self.observers.get_mut(&id) else { return false };
        if o.shown.as_ref() == Some(&r) {
            return false;
        }
        let p = o.path.clone();
        let set = |ui: &mut Ui, name: &str, v: Value| ui.set_data(&format!("{p}.{name}"), v);
        set(ui, "status", Value::from(r.status.as_str()));
        set(ui, "fetchStatus", Value::from(r.fetch_status.as_str()));
        set(ui, "isPending", Value::Bool(r.is_pending()));
        set(ui, "isLoading", Value::Bool(r.is_loading()));
        set(ui, "isFetching", Value::Bool(r.is_fetching()));
        set(ui, "isRefetching", Value::Bool(r.is_refetching()));
        set(ui, "isSuccess", Value::Bool(r.is_success()));
        set(ui, "isError", Value::Bool(r.is_error()));
        set(ui, "isPaused", Value::Bool(r.is_paused()));
        set(ui, "isQueued", Value::Bool(r.is_queued));
        set(ui, "isPlaceholderData", Value::Bool(r.is_placeholder_data));
        set(ui, "isFetched", Value::Bool(r.is_fetched));
        set(ui, "isLoadingError", Value::Bool(r.is_loading_error()));
        set(ui, "isRefetchError", Value::Bool(r.is_refetch_error()));
        set(ui, "failureCount", Value::Int(r.failure_count as i64));
        set(ui, "dataUpdatedAt", Value::Float(r.data_updated_at));
        set(ui, "errorUpdatedAt", Value::Float(r.error_updated_at));
        set(ui, "error.message", r.error.as_ref().map_or(Value::Null, |e| Value::from(e.message.as_str())));
        set(ui, "error.status", r.error.as_ref().map_or(Value::Null, |e| Value::Int(e.status as i64)));
        let infinite = o.query.pages.is_some();
        if infinite {
            set(ui, "hasNextPage", Value::Bool(r.has_next_page));
            set(ui, "hasPreviousPage", Value::Bool(r.has_previous_page));
            set(ui, "isFetchingNextPage", Value::Bool(r.is_fetching_next_page));
            set(ui, "isFetchingPreviousPage", Value::Bool(r.is_fetching_previous_page));
            set(ui, "isFetchNextPageError", Value::Bool(r.is_fetch_next_page_error));
            set(ui, "isFetchPreviousPageError", Value::Bool(r.is_fetch_previous_page_error));
            set(ui, "pageCount", Value::Int(r.data.as_ref().map_or(0, |d| d.get("pages").items().len()) as i64));
        }
        let first = r.first_page();
        for f in &o.query.page_fields {
            if let Some(part) = bind::path_part(f) {
                let (new, old) = (first.map(|p| p.get(f)), o.shown.as_ref().and_then(|s| s.first_page()).map(|p| p.get(f)));
                if new != old {
                    bind::write_json(ui, &format!("{p}.{part}"), new.unwrap_or(&Json::Null), old, &o.query.row_key);
                }
            }
        }
        if let Some(show) = &o.query.show {
            show(ui, &p, &r);
        } else {
            let (name, json) = match (&o.query.items, infinite) {
                (Some(field), true) => ("items", r.data.as_ref().map(|d| all_items(d, field))),
                _ => ("data", r.data.clone()),
            };
            if json != o.shown_data {
                let at = format!("{p}.{name}");
                match &json {
                    Some(j) => bind::write_json(ui, &at, j, o.shown_data.as_ref(), &o.query.row_key),
                    None => {
                        if let Some(old) = &o.shown_data {
                            bind::clear_json(ui, &at, old);
                        }
                    }
                }
                o.shown_data = json;
            }
        }
        if !r.is_placeholder_data && r.data.is_some() {
            o.previous = r.data.clone();
        }
        o.shown = Some(r);
        true
    }

    fn write_mutation(&mut self, ui: &mut Ui, id: u64) -> bool {
        let r = self.mutation_result(MutationHandle(id));
        let Some(mo) = self.mutations.get_mut(&id) else { return false };
        if mo.shown.as_ref() == Some(&r) {
            return false;
        }
        let p = mo.path.clone();
        let set = |ui: &mut Ui, name: &str, v: Value| ui.set_data(&format!("{p}.{name}"), v);
        set(ui, "status", Value::from(r.status.as_str()));
        set(ui, "isIdle", Value::Bool(r.is_idle()));
        set(ui, "isPending", Value::Bool(r.is_pending()));
        set(ui, "isSuccess", Value::Bool(r.is_success()));
        set(ui, "isError", Value::Bool(r.is_error()));
        set(ui, "failureCount", Value::Int(r.failure_count as i64));
        set(ui, "submittedAt", Value::Float(r.submitted_at));
        set(ui, "error.message", r.error.as_ref().map_or(Value::Null, |e| Value::from(e.message.as_str())));
        set(ui, "error.status", r.error.as_ref().map_or(Value::Null, |e| Value::Int(e.status as i64)));
        let old = mo.shown.take().unwrap_or_default();
        for (name, new, before) in [("data", &r.data, &old.data), ("variables", &r.variables, &old.variables)] {
            if new == before {
                continue;
            }
            let at = format!("{p}.{name}");
            match new {
                Some(j) => bind::write_json(ui, &at, j, before.as_ref(), &mo.m.row_key),
                None => {
                    if let Some(b) = before {
                        bind::clear_json(ui, &at, b);
                    }
                }
            }
        }
        mo.shown = Some(r);
        true
    }
}

/// The page param of the next (or previous) page of an infinite query;
/// None when there is no such page.
fn page_param(e: &Entry, dir: Direction) -> Option<Json> {
    let p = e.pages.as_ref()?;
    let d = e.data.as_ref()?;
    let (pages, params) = (d.get("pages").items(), d.get("pageParams").items());
    let param = match dir {
        Direction::Next => (p.next)(pages.last()?, pages, params.last().unwrap_or(&Json::Null)),
        Direction::Previous => (p.previous.as_ref()?)(pages.first()?, pages, params.first().unwrap_or(&Json::Null)),
        Direction::Refetch => Some(p.initial.clone()),
    };
    param.filter(|j| !j.is_null())
}

/// A page put at the end (or the start) of the pages there are.
fn merge_page(data: Option<&Json>, param: Json, page: Json, previous: bool, max: Option<usize>) -> Json {
    let mut pages = data.map(|d| d.get("pages").items().to_vec()).unwrap_or_default();
    let mut params = data.map(|d| d.get("pageParams").items().to_vec()).unwrap_or_default();
    if previous {
        pages.insert(0, page);
        params.insert(0, param);
    } else {
        pages.push(page);
        params.push(param);
    }
    if let Some(max) = max
        && pages.len() > max
    {
        let cut = pages.len() - max;
        if previous {
            pages.truncate(max);
            params.truncate(max);
        } else {
            pages.drain(..cut);
            params.drain(..cut);
        }
    }
    Json::obj([("pages", Json::Arr(pages)), ("pageParams", Json::Arr(params))])
}

/// The items of all pages as one array: `data.pages.flatMap(p => p[field])`.
fn all_items(data: &Json, field: &str) -> Json {
    let pages = data.get("pages").items();
    Json::Arr(pages.iter().flat_map(|p| if field.is_empty() { p.items() } else { p.get(field).items() }).cloned().collect())
}

/// The rows of the list in `data` (all pages of an infinite query).
fn list_rows<'a>(data: &'a Json, items: &str) -> Vec<&'a Json> {
    let pick = |p: &'a Json| if items.is_empty() { p.items() } else { p.get(items).items() };
    match data.get("pages") {
        Json::Arr(pages) => pages.iter().flat_map(pick).collect(),
        _ => pick(data).iter().collect(),
    }
}

/// Put `rows` at the start of the list in `data` (the first page of an
/// infinite query), each in the place of a row with the same key.
fn merge_rows(data: &mut Json, rows: &[(Json, f64)], key: &str, items: &str) {
    fn list<'a>(v: &'a mut Json, items: &str) -> Option<&'a mut Vec<Json>> {
        let v = if items.is_empty() {
            v
        } else {
            let Json::Obj(fields) = v else { return None };
            &mut fields.iter_mut().find(|(k, _)| k == items)?.1
        };
        if let Json::Arr(a) = v { Some(a) } else { None }
    }
    let target = if let Json::Obj(fields) = data
        && let Some((_, Json::Arr(pages))) = fields.iter_mut().find(|(k, _)| k == "pages")
    {
        pages.first_mut().and_then(|p| list(p, items))
    } else {
        list(data, items)
    };
    let Some(list) = target else { return };
    for (row, _) in rows {
        list.retain(|r| r.get(key) != row.get(key));
        list.insert(0, row.clone());
    }
}
