//! Helpers for tests of screens that use rf-query.
//!
//! [`Gate`] holds the answers of fetchers until the test lets them go. A
//! fake fetcher that answers at once ends in the same poll as the request:
//! a mutation's `on_settled` refetch then lands before the optimistic row
//! ever reaches the signals, and a test without a rollback can still pass.
//! With a gate the test sees each step alone: the optimistic row, then the
//! answer (or the rollback), then the refetch.

use crate::error::QueryError;
use crate::key::QueryKey;
use crate::options::{QueryContext, QueryFuture};
use rf_util::Json;
use rf_util::cancel::CancelToken;
use rf_util::promise::{Promise, Resolver};
use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;

struct Held {
    key: QueryKey,
    release: Resolver<()>,
    signal: Option<CancelToken>,
}

#[derive(Default)]
struct State {
    open: bool,
    held: Vec<Held>,
    started: Vec<QueryKey>,
}

/// Holds the answers of the fetchers it wraps, by key, until the test
/// releases them. A new gate is closed: every answer waits.
///
/// ```
/// use rf_query::testing::Gate;
/// use rf_query::{Query, QueryClient, query_key};
/// use rf_util::Json;
///
/// let mut ui = renderfi::Ui::new();
/// let mut client = QueryClient::new();
/// let gate = Gate::new();
/// let h = client.use_query("todos", Query::new(query_key!["todos"], gate.query(|_| async { Ok(Json::from(1)) })));
/// client.poll(&mut ui);
/// assert!(client.result(h).is_loading()); // the answer waits in the gate
/// assert_eq!(gate.release(query_key!["todos"]), 1);
/// client.settle(&mut ui);
/// assert_eq!(client.result(h).data, Some(Json::from(1)));
/// ```
#[derive(Clone, Default)]
pub struct Gate {
    state: Rc<RefCell<State>>,
}

impl Gate {
    /// A closed gate.
    pub fn new() -> Gate {
        Gate::default()
    }

    /// From now on answers pass at once (the ones held still wait).
    pub fn open(&self) {
        self.state.borrow_mut().open = true;
    }

    /// From now on answers wait.
    pub fn close(&self) {
        self.state.borrow_mut().open = false;
    }

    /// A query fetcher whose answers wait in the gate under the query's key.
    pub fn query<F, Fut>(&self, fetch: F) -> impl Fn(QueryContext) -> QueryFuture + 'static
    where
        F: Fn(QueryContext) -> Fut + 'static,
        Fut: Future<Output = Result<Json, QueryError>> + 'static,
    {
        let gate = self.clone();
        move |ctx: QueryContext| {
            let (key, signal) = (ctx.key.clone(), ctx.signal.clone());
            let fut = fetch(ctx);
            gate.hold(key, Some(signal), fut)
        }
    }

    /// A mutation fetcher whose answers wait in the gate under `name`.
    pub fn mutation<F, Fut>(&self, name: &str, fetch: F) -> impl Fn(Json) -> QueryFuture + 'static
    where
        F: Fn(Json) -> Fut + 'static,
        Fut: Future<Output = Result<Json, QueryError>> + 'static,
    {
        let (gate, key) = (self.clone(), QueryKey::from(name));
        move |vars: Json| {
            let fut = fetch(vars);
            gate.hold(key.clone(), None, fut)
        }
    }

    fn hold(&self, key: QueryKey, signal: Option<CancelToken>, fut: impl Future<Output = Result<Json, QueryError>> + 'static) -> QueryFuture {
        let mut s = self.state.borrow_mut();
        s.started.push(key.clone());
        if s.open {
            return Box::pin(fut);
        }
        let (wait, release) = Promise::new();
        s.held.push(Held { key, release, signal });
        Box::pin(async move {
            let answer = fut.await;
            let _ = wait.await;
            answer
        })
    }

    /// Let the held answers of the queries whose key starts with `key` go
    /// (a mutation's name is its key). Returns how many. They arrive at
    /// the next poll.
    pub fn release(&self, key: impl Into<QueryKey>) -> usize {
        let key = key.into();
        let mut s = self.state.borrow_mut();
        let (go, keep): (Vec<Held>, Vec<Held>) = std::mem::take(&mut s.held).into_iter().partition(|h| h.key.starts_with(&key));
        s.held = keep;
        let n = go.len();
        for h in go {
            h.release.resolve(());
        }
        n
    }

    /// Let every held answer go.
    pub fn release_all(&self) -> usize {
        self.release(QueryKey::default())
    }

    /// The keys of the answers that wait, oldest first (not the ones of
    /// cancelled fetches).
    pub fn waiting(&self) -> Vec<QueryKey> {
        self.state.borrow().held.iter().filter(|h| !h.signal.as_ref().is_some_and(|s| s.is_cancelled())).map(|h| h.key.clone()).collect()
    }

    /// The keys of every fetch that started, in order.
    pub fn started(&self) -> Vec<QueryKey> {
        self.state.borrow().started.clone()
    }

    /// The cancel token of the oldest held fetch of `key` (cancelled when
    /// the query stops it).
    pub fn signal(&self, key: impl Into<QueryKey>) -> Option<CancelToken> {
        let key = key.into();
        self.state.borrow().held.iter().find(|h| h.key.starts_with(&key)).and_then(|h| h.signal.clone())
    }
}
