//! A cache kept between runs: React Query's `persistQueryClient` with a
//! storage persister (`createSyncStoragePersister`,
//! `createAsyncStoragePersister`) and `PersistQueryClientProvider`.

use crate::client::{Entry, QueryClient, Status};
use crate::key::QueryKey;
use rf_util::Json;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

/// Where the saved cache is kept: keys and text values, like
/// `localStorage`. rf-net's [`Storage`](rf_net::Storage) is one (a file in
/// the app's settings folder, `localStorage` on the web); [`MemoryStorage`]
/// is one for tests.
pub trait PersistStorage {
    fn get_item(&self, key: &str) -> Option<String>;
    fn set_item(&mut self, key: &str, value: &str);
    fn remove_item(&mut self, key: &str);
}

impl PersistStorage for rf_net::Storage {
    fn get_item(&self, key: &str) -> Option<String> {
        rf_net::Storage::get_item(self, key)
    }
    fn set_item(&mut self, key: &str, value: &str) {
        if let Err(e) = rf_net::Storage::set_item(self, key, value) {
            rf_util::log_warn!("rf-query", "the query cache was not saved: {e}");
        }
    }
    fn remove_item(&mut self, key: &str) {
        if let Err(e) = rf_net::Storage::remove_item(self, key) {
            rf_util::log_warn!("rf-query", "the saved query cache was not removed: {e}");
        }
    }
}

/// A storage in memory. Clones share the items, so a test can give one
/// clone to a client and read or give the items to the next client (the
/// next run of the app).
#[derive(Clone, Default)]
pub struct MemoryStorage {
    items: Rc<RefCell<BTreeMap<String, String>>>,
}

impl MemoryStorage {
    pub fn new() -> MemoryStorage {
        MemoryStorage::default()
    }
}

impl PersistStorage for MemoryStorage {
    fn get_item(&self, key: &str) -> Option<String> {
        self.items.borrow().get(key).cloned()
    }
    fn set_item(&mut self, key: &str, value: &str) {
        self.items.borrow_mut().insert(key.to_string(), value.to_string());
    }
    fn remove_item(&mut self, key: &str) {
        self.items.borrow_mut().remove(key);
    }
}

/// How the cache is saved: the persister and the `persistOptions` of the
/// web.
pub struct Persister {
    storage: Box<dyn PersistStorage>,
    key: String,
    max_age: f64,
    buster: String,
    throttle: f64,
    filter: Option<crate::key::KeyTest>,
    wall_clock: Rc<dyn Fn() -> f64>,
}

impl Persister {
    /// A persister on `storage` with the web's defaults: the key
    /// `REACT_QUERY_OFFLINE_CACHE`, a max age of 24 hours, no buster, a
    /// save at most once a second.
    pub fn new(storage: impl PersistStorage + 'static) -> Persister {
        Persister {
            storage: Box::new(storage),
            key: "REACT_QUERY_OFFLINE_CACHE".into(),
            max_age: 24.0 * 3600.0,
            buster: String::new(),
            throttle: 1.0,
            filter: None,
            wall_clock: Rc::new(|| rf_util::time::unix_time().as_secs_f64()),
        }
    }

    /// The storage key (`key`).
    pub fn key(mut self, key: &str) -> Persister {
        self.key = key.into();
        self
    }

    /// `maxAge`: a saved cache older than this is thrown away.
    pub fn max_age(mut self, d: Duration) -> Persister {
        self.max_age = crate::options::secs(d);
        self
    }

    /// `buster`: a saved cache with another buster is thrown away. Give the
    /// build's version, so a new build never reads data of an old shape.
    pub fn buster(mut self, buster: &str) -> Persister {
        self.buster = buster.into();
        self
    }

    /// `throttleTime`: at most one save in this time.
    pub fn throttle(mut self, d: Duration) -> Persister {
        self.throttle = d.as_secs_f64();
        self
    }

    /// `dehydrateOptions.shouldDehydrateQuery`: which queries are saved
    /// (always only those with data).
    pub fn should_persist(mut self, f: impl Fn(&QueryKey) -> bool + 'static) -> Persister {
        self.filter = Some(Rc::new(f));
        self
    }

    /// The wall clock in seconds since 1970 (`Date.now() / 1000`). Tests
    /// give a fixed one.
    pub fn wall_clock(mut self, f: impl Fn() -> f64 + 'static) -> Persister {
        self.wall_clock = Rc::new(f);
        self
    }
}

pub(crate) struct PersistState {
    p: Persister,
    restore: bool,
    pub save_at: Option<f64>,
}

impl QueryClient {
    /// Keep the cache between runs (`<PersistQueryClientProvider
    /// persistOptions={...}>`). The saved cache is restored at the next
    /// poll, before the uses decide to fetch: a screen shows what it showed
    /// last at once, and stale data is fetched again behind it. After that,
    /// each change of data is saved (at most once per `throttle`).
    pub fn persist(&mut self, persister: Persister) {
        self.persist = Some(PersistState { p: persister, restore: true, save_at: None });
    }

    /// Save now (at the end of the app).
    pub fn save_now(&mut self) {
        let Some(state) = &mut self.persist else { return };
        state.save_at = None;
        let wall = (state.p.wall_clock)();
        let mut queries = Vec::new();
        for (hash, e) in &self.entries {
            let Some(data) = e.data.as_ref().filter(|_| e.status == Status::Success) else { continue };
            if state.p.filter.as_ref().is_some_and(|f| !f(&e.key)) {
                continue;
            }
            let at = wall - (self.now - e.data_updated_at);
            queries.push(Json::obj([
                ("queryKey", e.key.to_json()),
                ("queryHash", Json::from(hash.as_str())),
                ("state", Json::obj([("data", data.clone()), ("dataUpdatedAt", Json::from((at * 1000.0).round() as i64)), ("status", Json::from("success"))])),
            ]));
        }
        let saved = Json::obj([
            ("buster", Json::from(state.p.buster.as_str())),
            ("timestamp", Json::from((wall * 1000.0).round() as i64)),
            ("clientState", Json::obj([("queries", Json::Arr(queries)), ("mutations", Json::Arr(Vec::new()))])),
        ]);
        let key = state.p.key.clone();
        state.p.storage.set_item(&key, &saved.to_string());
    }

    /// Remove the saved cache (`persister.removeClient()`), for a sign-out
    /// or another account.
    pub fn remove_persisted(&mut self) {
        if let Some(state) = &mut self.persist {
            let key = state.p.key.clone();
            state.p.storage.remove_item(&key);
            state.save_at = None;
        }
    }

    pub(crate) fn restore_if_pending(&mut self) {
        let Some(state) = self.persist.as_mut().filter(|s| s.restore) else { return };
        state.restore = false;
        let key = state.p.key.clone();
        let Some(text) = state.p.storage.get_item(&key) else { return };
        let wall = (state.p.wall_clock)();
        let saved = match Json::parse(&text) {
            Ok(j) => j,
            Err(e) => {
                rf_util::log_warn!("rf-query", "the saved query cache does not parse: {e}");
                state.p.storage.remove_item(&key);
                return;
            }
        };
        let age = wall - saved.get("timestamp").as_f64().unwrap_or(0.0) / 1000.0;
        if saved.get("buster").as_str().unwrap_or("") != state.p.buster || age > state.p.max_age {
            state.p.storage.remove_item(&key);
            return;
        }
        let now = self.now;
        let mut restored = Vec::new();
        for q in saved.get("clientState").get("queries").items() {
            let key = QueryKey::from_json(q.get("queryKey"));
            let s = q.get("state");
            if s.get("status").as_str() != Some("success") {
                continue;
            }
            let at = now - (wall - s.get("dataUpdatedAt").as_f64().unwrap_or(0.0) / 1000.0);
            let hash = key.hash();
            let e = self.entries.entry(hash.clone()).or_insert_with(|| Entry::new(key, &self.defaults));
            if e.data.is_some() {
                continue;
            }
            e.data = Some(s.get("data").clone());
            e.data_updated_at = at;
            e.status = Status::Success;
            e.fetched = true;
            if e.observers.is_empty() {
                let gc = now + e.gc_time;
                e.gc_at = Some(gc);
                self.next_gc = self.next_gc.min(gc);
            }
            restored.push(hash);
        }
        for h in restored {
            if let Some(e) = self.entries.get(&h) {
                let ids = e.observers.clone();
                self.mark_dirty(ids);
            }
        }
    }

    /// Data changed: a save is due after the throttle time.
    pub(crate) fn persist_touch(&mut self) {
        let now = self.now;
        let Some(state) = &mut self.persist else { return };
        if state.save_at.is_none() {
            let at = now + state.p.throttle;
            state.save_at = Some(at);
            self.schedule_at(at);
        }
    }

    pub(crate) fn save_if_due(&mut self) {
        if self.persist.as_ref().and_then(|s| s.save_at).is_some_and(|at| at <= self.now) {
            self.save_now();
        }
    }
}
