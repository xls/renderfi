//! The store: collections, writes in transactions, live queries.

use crate::live::{LiveInner, LiveQuery};
use crate::model::{FieldId, Key, Record, Schema};
use crate::ordered::Ordered;
use crate::persist::{Backend, Persistence, SaveOp};
use crate::query::{Query, Sorter, Test};
use crate::table::Table;
use crate::StoreError;
use rf_core::Value;
use rf_util::FastMap;
use std::sync::{Arc, Mutex};

/// Who made a write. The store does not care; observers do: an outbox
/// sends only `LOCAL` changes to the server, and the persistence layer
/// does not save again what it just loaded (`LOAD`). Apps may use their
/// own numbers from 100 on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Origin(pub u32);

impl Origin {
    /// A change the user made in this app.
    pub const LOCAL: Origin = Origin(0);
    /// Data from a server (a sync, a refresh).
    pub const REMOTE: Origin = Origin(1);
    /// An undo or redo.
    pub const UNDO: Origin = Origin(2);
    /// Records read back from disk when the store opens.
    pub const LOAD: Origin = Origin(3);
}

/// One write of a transaction. Collections and fields are named.
#[derive(Clone, Debug)]
pub enum Op {
    /// Add a record or replace the one with this key. Fields not named
    /// are empty.
    Put { collection: Arc<str>, key: Key, fields: Vec<(Arc<str>, Value)> },
    /// Change some fields of a record. An error if there is no record
    /// with this key.
    Patch { collection: Arc<str>, key: Key, fields: Vec<(Arc<str>, Value)> },
    /// Remove a record. Nothing happens when there is none.
    Delete { collection: Arc<str>, key: Key },
    /// Make the record exactly this (None: remove it). For undo and for
    /// copies of records read from the store.
    Restore { collection: Arc<str>, key: Key, record: Option<Arc<Record>> },
}

/// Writes that happen together or not at all.
///
/// ```
/// use rf_store::Transaction;
/// let mut tx = Transaction::new();
/// tx.put("todos", 1, [("title", "Buy milk".into()), ("done", false.into())]);
/// tx.patch("todos", 1, [("done", true.into())]);
/// ```
#[derive(Clone, Debug, Default)]
pub struct Transaction {
    pub origin: Origin,
    pub ops: Vec<Op>,
}

impl Default for Origin {
    fn default() -> Origin {
        Origin::LOCAL
    }
}

fn named<'a>(fields: impl IntoIterator<Item = (&'a str, Value)>) -> Vec<(Arc<str>, Value)> {
    fields.into_iter().map(|(n, v)| (Arc::from(n), v)).collect()
}

impl Transaction {
    pub fn new() -> Transaction {
        Transaction::default()
    }

    /// A transaction with another origin.
    pub fn from(origin: Origin) -> Transaction {
        Transaction { origin, ops: Vec::new() }
    }

    /// Add or replace a record (see [`Op::Put`]).
    pub fn put<'a>(&mut self, collection: &str, key: impl Into<Key>, fields: impl IntoIterator<Item = (&'a str, Value)>) -> &mut Self {
        self.ops.push(Op::Put { collection: collection.into(), key: key.into(), fields: named(fields) });
        self
    }

    /// Change fields of a record (see [`Op::Patch`]).
    pub fn patch<'a>(&mut self, collection: &str, key: impl Into<Key>, fields: impl IntoIterator<Item = (&'a str, Value)>) -> &mut Self {
        self.ops.push(Op::Patch { collection: collection.into(), key: key.into(), fields: named(fields) });
        self
    }

    pub fn delete(&mut self, collection: &str, key: impl Into<Key>) -> &mut Self {
        self.ops.push(Op::Delete { collection: collection.into(), key: key.into() });
        self
    }

    /// Make a record exactly `record` (None: remove it).
    pub fn restore(&mut self, collection: &str, key: impl Into<Key>, record: Option<Arc<Record>>) -> &mut Self {
        self.ops.push(Op::Restore { collection: collection.into(), key: key.into(), record });
        self
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}

/// What one write changed: the record before and after (None: it did not
/// exist).
#[derive(Clone, Debug)]
pub struct Change {
    pub collection: Arc<str>,
    pub key: Key,
    pub before: Option<Arc<Record>>,
    pub after: Option<Arc<Record>>,
}

impl Change {
    /// The fields whose values differ.
    pub fn changed_fields(&self) -> Vec<FieldId> {
        let empty: &[Value] = &[];
        let a = self.before.as_ref().map_or(empty, |r| r.values());
        let b = self.after.as_ref().map_or(empty, |r| r.values());
        (0..a.len().max(b.len())).filter(|&i| a.get(i) != b.get(i)).map(|i| FieldId(i as u16)).collect()
    }
}

/// Everything a committed transaction changed, in order. It is enough to
/// undo the transaction ([`ChangeSet::undo`]) and to redo it
/// ([`ChangeSet::redo`]), so an undo stack keeps change sets.
#[derive(Clone, Debug, Default)]
pub struct ChangeSet {
    pub origin: Origin,
    pub changes: Vec<Change>,
}

impl ChangeSet {
    /// The transaction that puts every record back as it was before.
    pub fn undo(&self) -> Transaction {
        let mut tx = Transaction::from(Origin::UNDO);
        for c in self.changes.iter().rev() {
            tx.ops.push(Op::Restore { collection: c.collection.clone(), key: c.key.clone(), record: c.before.clone() });
        }
        tx
    }

    /// The transaction that makes the changes again.
    pub fn redo(&self) -> Transaction {
        let mut tx = Transaction::from(Origin::UNDO);
        for c in &self.changes {
            tx.ops.push(Op::Restore { collection: c.collection.clone(), key: c.key.clone(), record: c.after.clone() });
        }
        tx
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

/// The queue that writers of other threads fill.
#[derive(Default)]
pub(crate) struct Shared {
    queue: Mutex<Vec<Transaction>>,
    waker: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

/// Sends transactions to a store from any thread. They are applied in
/// order, each as a whole, at the store's next [`Store::apply`] (once per
/// frame), so the UI never sees half a transaction. Cheap to clone.
#[derive(Clone)]
pub struct Writer {
    shared: Arc<Shared>,
}

impl Writer {
    /// Queue a transaction, and wake the UI thread (see [`Store::set_waker`]).
    pub fn submit(&self, tx: Transaction) {
        if tx.is_empty() {
            return;
        }
        self.shared.queue.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
        let waker = self.shared.waker.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(w) = waker {
            w();
        }
    }

    /// Build and queue a transaction.
    pub fn write(&self, f: impl FnOnce(&mut Transaction)) {
        let mut tx = Transaction::new();
        f(&mut tx);
        self.submit(tx);
    }
}

/// What one [`Store::apply`] did.
#[derive(Debug, Default)]
pub struct Applied {
    /// Transactions committed.
    pub committed: usize,
    /// Records changed.
    pub changes: usize,
    /// Transactions refused, with why (nothing of them was applied).
    pub errors: Vec<StoreError>,
}

type Observer = Box<dyn FnMut(&ChangeSet)>;

/// A local database of collections, kept in memory, optionally saved.
///
/// The store belongs to one thread (the UI thread). That thread reads it
/// and writes it directly; other threads send transactions through a
/// [`Writer`]. Records are immutable and shared, so a reader always sees a
/// whole record, and live queries change only inside [`Store::apply`] and
/// [`Store::commit`].
pub struct Store {
    tables: Vec<Table>,
    names: FastMap<Arc<str>, usize>,
    /// The field names of each table, shared with saved batches.
    field_names: Vec<Arc<[Arc<str>]>>,
    live: Vec<Arc<Mutex<LiveInner>>>,
    shared: Arc<Shared>,
    observers: Vec<(u32, Observer)>,
    next_observer: u32,
    persist: Option<Persistence>,
}

impl Default for Store {
    fn default() -> Store {
        Store::new()
    }
}

impl Store {
    /// An empty store in memory.
    pub fn new() -> Store {
        Store { tables: Vec::new(), names: FastMap::default(), field_names: Vec::new(), live: Vec::new(), shared: Arc::default(), observers: Vec::new(), next_observer: 0, persist: None }
    }

    /// Add a collection. Defining a name again is an error.
    pub fn define(&mut self, schema: Schema) -> Result<(), StoreError> {
        if self.names.contains_key(&schema.name) {
            return Err(StoreError::Invalid(format!("the collection '{}' is defined already", schema.name)));
        }
        let names: Arc<[Arc<str>]> = schema.fields.iter().map(|f| f.0.clone()).collect();
        let name = schema.name.clone();
        let table = Table::new(schema)?;
        self.names.insert(name, self.tables.len());
        self.tables.push(table);
        self.field_names.push(names);
        Ok(())
    }

    /// The schema of a collection.
    pub fn schema(&self, collection: &str) -> Option<&Schema> {
        self.names.get(collection).map(|&i| &self.tables[i].schema)
    }

    /// The id of a field of a collection.
    pub fn field(&self, collection: &str, field: &str) -> Option<FieldId> {
        self.schema(collection)?.field_id(field)
    }

    fn table(&self, collection: &str) -> Result<usize, StoreError> {
        self.names.get(collection).copied().ok_or_else(|| StoreError::UnknownCollection(collection.into()))
    }

    /// A record by key.
    pub fn get(&self, collection: &str, key: &Key) -> Option<&Arc<Record>> {
        self.tables[*self.names.get(collection)?].get(key)
    }

    /// The number of records of a collection.
    pub fn count(&self, collection: &str) -> usize {
        self.names.get(collection).map_or(0, |&i| self.tables[i].records.len())
    }

    /// Run a query once (no updates). Uses an index when the filter asks
    /// for equal values in the first fields of one.
    pub fn select(&self, query: &Query) -> Result<Vec<Arc<Record>>, StoreError> {
        let t = self.table(&query.collection)?;
        let table = &self.tables[t];
        let test = Test::compile(&query.filter, &table.schema)?;
        let sorter = Sorter::compile(&query.sort, &table.schema)?;
        let all = table.select(&test, &sorter);
        let end = query.limit.map_or(all.len(), |l| query.offset.saturating_add(l).min(all.len()));
        Ok(all.get(query.offset.min(all.len())..end).unwrap_or_default().to_vec())
    }

    /// A live query: its rows follow every write (see [`LiveQuery`]).
    /// Building it costs one query; after that a write costs only what it
    /// changed.
    pub fn live(&mut self, query: &Query) -> Result<LiveQuery, StoreError> {
        let t = self.table(&query.collection)?;
        let table = &self.tables[t];
        let test = Test::compile(&query.filter, &table.schema)?;
        let sorter = Sorter::compile(&query.sort, &table.schema)?;
        let list = Ordered::from_sorted(table.select(&test, &sorter));
        let inner = LiveInner::new(t, table.schema.name.clone(), self.field_names[t].clone(), test, sorter, list, query.offset, query.limit.unwrap_or(usize::MAX));
        let inner = Arc::new(Mutex::new(inner));
        self.live.push(inner.clone());
        Ok(LiveQuery { inner })
    }

    /// Give a live query another filter, sort or window. Its subscribers
    /// get a [`crate::Diff::Reset`].
    pub fn requery(&mut self, live: &LiveQuery, query: &Query) -> Result<(), StoreError> {
        let t = self.table(&query.collection)?;
        let table = &self.tables[t];
        let test = Test::compile(&query.filter, &table.schema)?;
        let sorter = Sorter::compile(&query.sort, &table.schema)?;
        let list = Ordered::from_sorted(table.select(&test, &sorter));
        let mut g = live.lock();
        (g.collection, g.test, g.sorter, g.list, g.offset, g.limit) = (t, test, sorter, list, query.offset, query.limit.unwrap_or(usize::MAX));
        (g.name, g.names) = (table.schema.name.clone(), self.field_names[t].clone());
        g.reset();
        Ok(())
    }

    /// Show another part of a live query's result (paging, a virtual list).
    pub fn set_window(&mut self, live: &LiveQuery, offset: usize, limit: Option<usize>) {
        let mut g = live.lock();
        (g.offset, g.limit) = (offset, limit.unwrap_or(usize::MAX));
        g.reset();
    }

    /// A writer for other threads (see [`Writer`]).
    pub fn writer(&self) -> Writer {
        Writer { shared: self.shared.clone() }
    }

    /// Call `wake` when a writer of another thread queues a transaction, so
    /// an idle UI loop wakes up and calls [`Store::apply`] (with rf-app:
    /// the app's wake function).
    pub fn set_waker(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        *self.shared.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(wake));
    }

    /// Call `f` with every committed change set (on this thread, right
    /// after the commit). For undo stacks, outboxes and logs. Returns an
    /// id for [`Store::unobserve`].
    pub fn observe(&mut self, f: impl FnMut(&ChangeSet) + 'static) -> u32 {
        self.next_observer += 1;
        self.observers.push((self.next_observer, Box::new(f)));
        self.next_observer
    }

    pub fn unobserve(&mut self, id: u32) {
        self.observers.retain(|o| o.0 != id);
    }

    /// Apply the transactions other threads queued, in order. Call it once
    /// per frame, before the views read the store. Also sorts live queries
    /// whose views asked for another order.
    pub fn apply(&mut self) -> Applied {
        let queued = std::mem::take(&mut *self.shared.queue.lock().unwrap_or_else(|e| e.into_inner()));
        let mut out = Applied::default();
        for tx in queued {
            match self.commit(tx) {
                Ok(cs) => {
                    out.committed += 1;
                    out.changes += cs.changes.len();
                }
                Err(e) => out.errors.push(e),
            }
        }
        // live queries nobody holds any more, and sorts views asked for
        self.live.retain(|l| Arc::strong_count(l) > 1);
        for l in &self.live {
            let mut g = l.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(keys) = g.resort.take() {
                let table = &self.tables[g.collection];
                g.sorter = Sorter { keys };
                g.list = Ordered::from_sorted(table.select(&g.test, &g.sorter));
                g.reset();
            }
        }
        if let Some(p) = &mut self.persist
            && p.wants_compaction()
        {
            let all = snapshot(&self.tables, &self.field_names);
            p.compact(all);
        }
        out
    }

    /// Build a transaction and commit it now (see [`Store::commit`]).
    pub fn write(&mut self, f: impl FnOnce(&mut Transaction)) -> Result<ChangeSet, StoreError> {
        let mut tx = Transaction::new();
        f(&mut tx);
        self.commit(tx)
    }

    /// Apply a transaction now, as a whole: when one of its writes fails
    /// (a unique index, a value that does not fit its field, a patch of a
    /// missing record), nothing of it stays. Live queries, observers and
    /// the persistence layer then see the change set.
    pub fn commit(&mut self, tx: Transaction) -> Result<ChangeSet, StoreError> {
        let mut changes: Vec<(usize, Change)> = Vec::with_capacity(tx.ops.len());
        // records read back from disk may be of an older schema: what does
        // not fit any more is left out, not an error
        let lenient = tx.origin == Origin::LOAD;
        for op in tx.ops {
            if let Err(e) = self.apply_op(op, lenient, &mut changes) {
                // put everything back, newest first
                for (t, c) in changes.into_iter().rev() {
                    match c.before {
                        Some(b) => {
                            self.tables[t].put(b);
                        }
                        None => {
                            self.tables[t].remove(&c.key);
                        }
                    }
                }
                return Err(e);
            }
        }
        for (t, c) in &changes {
            for l in &self.live {
                let mut g = l.lock().unwrap_or_else(|e| e.into_inner());
                if g.collection == *t {
                    g.apply(c.before.as_ref(), c.after.as_ref());
                }
            }
        }
        if let Some(p) = &mut self.persist
            && tx.origin != Origin::LOAD
            && !changes.is_empty()
        {
            let ops = changes.iter().map(|(t, c)| match &c.after {
                Some(r) => SaveOp::Put { collection: c.collection.clone(), names: self.field_names[*t].clone(), record: r.clone() },
                None => SaveOp::Delete { collection: c.collection.clone(), key: c.key.clone() },
            });
            p.save(ops.collect());
        }
        let cs = ChangeSet { origin: tx.origin, changes: changes.into_iter().map(|(_, c)| c).collect() };
        if !cs.changes.is_empty() {
            for (_, o) in &mut self.observers {
                o(&cs);
            }
        }
        Ok(cs)
    }

    fn values(&self, t: usize, fields: Vec<(Arc<str>, Value)>, lenient: bool, values: &mut [Value]) -> Result<(), StoreError> {
        let schema = &self.tables[t].schema;
        for (name, v) in fields {
            let Some(f) = schema.field_id(&name) else {
                if lenient {
                    continue;
                }
                return Err(StoreError::UnknownField(schema.name.clone(), name.clone()));
            };
            let kind = schema.kind(f);
            let kind_name = v.kind_name();
            match kind.accept(v) {
                Some(v) => values[f.0 as usize] = v,
                None if lenient => {}
                None => return Err(StoreError::Type { collection: schema.name.clone(), field: name.clone(), want: kind.name(), got: kind_name }),
            }
        }
        Ok(())
    }

    fn apply_op(&mut self, op: Op, lenient: bool, changes: &mut Vec<(usize, Change)>) -> Result<(), StoreError> {
        let (collection, key) = match &op {
            Op::Put { collection, key, .. } | Op::Patch { collection, key, .. } | Op::Delete { collection, key } | Op::Restore { collection, key, .. } => (collection.clone(), key.clone()),
        };
        let t = match self.table(&collection) {
            Ok(t) => t,
            Err(_) if lenient => return Ok(()),
            Err(e) => return Err(e),
        };
        let n = self.tables[t].schema.fields.len();
        let new = match op {
            Op::Put { fields, .. } => {
                let mut values = vec![Value::Null; n];
                self.values(t, fields, lenient, &mut values)?;
                Some(Arc::new(Record::new(key.clone(), values)))
            }
            Op::Patch { fields, .. } => {
                let old = self.tables[t].get(&key).ok_or_else(|| StoreError::NotFound(collection.clone(), key.clone()))?;
                let mut values = old.values().to_vec();
                self.values(t, fields, lenient, &mut values)?;
                if values == old.values() {
                    return Ok(()); // nothing changed
                }
                Some(Arc::new(Record::new(key.clone(), values)))
            }
            Op::Delete { .. } => None,
            Op::Restore { record, .. } => match record {
                Some(r) if r.values().len() != n || *r.key() != key => return Err(StoreError::Invalid(format!("a restored record of '{collection}' does not fit its schema"))),
                r => r,
            },
        };
        let table = &mut self.tables[t];
        let before = match new {
            Some(r) => {
                table.check(&r)?;
                let before = table.put(r.clone());
                changes.push((t, Change { collection, key, before, after: Some(r) }));
                return Ok(());
            }
            None => table.remove(&key),
        };
        if before.is_some() {
            changes.push((t, Change { collection, key, before, after: None }));
        }
        Ok(())
    }

    // ---- persistence -------------------------------------------------------

    /// Save the store with `backend` from now on, after loading what it
    /// saved before. Define the collections first: records of collections
    /// that are not defined are skipped, and fields that are not in the
    /// schema any more are dropped. Native backends load before this
    /// returns; IndexedDB (the web) loads later, at an `apply`.
    pub fn attach(&mut self, mut backend: Box<dyn Backend>) -> Result<(), StoreError> {
        let mut tx = Transaction::from(Origin::LOAD);
        backend.load(&mut |op| tx.ops.push(op.into_op()), &self.writer())?;
        if !tx.is_empty() {
            self.commit(tx)?;
        }
        self.persist = Some(Persistence::start(backend));
        Ok(())
    }

    /// Wait until every change committed so far is on disk (fsync). Saving
    /// runs on its own thread; this is the only call that waits for it.
    pub fn flush(&mut self) -> Result<(), StoreError> {
        match &mut self.persist {
            Some(p) => p.flush(),
            None => Ok(()),
        }
    }

    /// Write all records as one snapshot and start a new, empty log. The
    /// store does it by itself when the log is much bigger than the data.
    pub fn compact(&mut self) -> Result<(), StoreError> {
        let all = snapshot(&self.tables, &self.field_names);
        match &mut self.persist {
            Some(p) => {
                p.compact(all);
                p.flush()
            }
            None => Ok(()),
        }
    }

    /// The last error of the persistence layer (a full disk...), if any.
    /// Writes stay in memory when saving fails.
    pub fn persist_error(&self) -> Option<StoreError> {
        self.persist.as_ref().and_then(|p| p.error())
    }

    /// Stop saving: wait for what is queued, then close the backend.
    pub fn detach(&mut self) -> Result<(), StoreError> {
        match self.persist.take() {
            Some(p) => p.stop(),
            None => Ok(()),
        }
    }

    /// Every record of every collection (for snapshots and tests).
    pub fn records(&self, collection: &str) -> Vec<Arc<Record>> {
        let Some(&t) = self.names.get(collection) else { return Vec::new() };
        let mut v: Vec<Arc<Record>> = self.tables[t].records.values().cloned().collect();
        v.sort_by(|a, b| a.key().cmp(b.key()));
        v
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = self.detach();
    }
}

fn snapshot(tables: &[Table], names: &[Arc<[Arc<str>]>]) -> Vec<SaveOp> {
    let mut all = Vec::with_capacity(tables.iter().map(|t| t.records.len()).sum());
    for (t, table) in tables.iter().enumerate() {
        for r in table.records.values() {
            all.push(SaveOp::Put { collection: table.schema.name.clone(), names: names[t].clone(), record: r.clone() });
        }
    }
    all
}
