//! Live queries: a query whose result the store keeps up to date. A write
//! changes the result by what the write changed (no query runs again), and
//! each subscriber gets the exact list of rows that were inserted,
//! removed, moved or changed.

use crate::model::{FieldId, Record};
use crate::ordered::Ordered;
use crate::query::{Order, Sorter, Test};
use std::sync::{Arc, Mutex, MutexGuard};

/// One change of a live query's rows. Indexes are rows of the result (the
/// window of offset and limit), and every diff of a list applies to the
/// rows as the diffs before it left them, like edits of a `Vec`:
/// `Insert` is `rows.insert(index, record)`, `Remove` is
/// `rows.remove(index)`, `Move` is `let r = rows.remove(from);
/// rows.insert(to, r)`.
#[derive(Clone, Debug)]
pub enum Diff {
    Insert { index: usize, record: Arc<Record> },
    Remove { index: usize, record: Arc<Record> },
    Move { from: usize, to: usize, record: Arc<Record> },
    /// The record at `index` has other values; its place is the same.
    Update { index: usize, before: Arc<Record>, after: Arc<Record> },
    /// The whole result changed (another sort, filter or window): read
    /// it again. The diffs before a reset need not be applied.
    Reset,
}

pub(crate) struct LiveInner {
    pub(crate) test: Test,
    pub(crate) sorter: Sorter,
    pub(crate) list: Ordered,
    pub(crate) offset: usize,
    pub(crate) limit: usize,
    /// The diffs not taken yet, per subscriber (None: a free slot).
    subs: Vec<Option<Vec<Diff>>>,
    /// Counts changes of the result.
    pub(crate) version: u64,
    /// A new order asked for by a view (a click on a grid header). The
    /// store sorts at its next `apply`.
    pub(crate) resort: Option<Vec<(FieldId, Order)>>,
    pub(crate) collection: usize,
    /// The collection's name and field names (for views).
    pub(crate) name: Arc<str>,
    pub(crate) names: Arc<[Arc<str>]>,
}

impl LiveInner {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(collection: usize, name: Arc<str>, names: Arc<[Arc<str>]>, test: Test, sorter: Sorter, list: Ordered, offset: usize, limit: usize) -> LiveInner {
        LiveInner { test, sorter, list, offset, limit, subs: Vec::new(), version: 0, resort: None, collection, name, names }
    }

    fn emit(&mut self, d: Diff) {
        self.version += 1;
        let n = self.subs.iter().flatten().count();
        let mut left = n;
        for s in self.subs.iter_mut().flatten() {
            left -= 1;
            if left == 0 {
                s.push(d);
                return;
            }
            s.push(d.clone());
        }
    }

    pub(crate) fn reset(&mut self) {
        for s in self.subs.iter_mut().flatten() {
            s.clear();
        }
        self.emit(Diff::Reset);
    }

    fn end(&self) -> usize {
        self.offset.saturating_add(self.limit)
    }

    /// The number of rows of the result (inside the window).
    pub(crate) fn len(&self) -> usize {
        self.list.len().saturating_sub(self.offset).min(self.limit)
    }

    pub(crate) fn row(&self, i: usize) -> Option<&Arc<Record>> {
        if i >= self.len() { None } else { self.list.get(self.offset + i) }
    }

    /// A record was put into the full list at `p`.
    fn inserted(&mut self, p: usize, r: &Arc<Record>) {
        if p >= self.end() || self.subs.is_empty() {
            return self.touch(p);
        }
        if p < self.offset {
            // the record before the window moves into it
            match self.list.get(self.offset).cloned() {
                Some(first) => self.emit(Diff::Insert { index: 0, record: first }),
                None => return,
            }
        } else {
            self.emit(Diff::Insert { index: p - self.offset, record: r.clone() });
        }
        if let Some(out) = self.list.get(self.end()).cloned() {
            self.emit(Diff::Remove { index: self.limit, record: out });
        }
    }

    /// A record was taken out of the full list at `p`.
    fn removed(&mut self, p: usize, r: &Arc<Record>) {
        if p >= self.end() || self.subs.is_empty() {
            return self.touch(p);
        }
        if p < self.offset {
            // the first record of the window moves out before it
            match self.list.get(self.offset - 1).cloned() {
                Some(first) => self.emit(Diff::Remove { index: 0, record: first }),
                None => return,
            }
        } else {
            self.emit(Diff::Remove { index: p - self.offset, record: r.clone() });
        }
        if let Some(last) = self.list.get(self.end() - 1).cloned() {
            self.emit(Diff::Insert { index: self.limit - 1, record: last });
        }
    }

    /// No subscriber sees the change, but the result may be another.
    fn touch(&mut self, p: usize) {
        if p < self.end() {
            self.version += 1;
        }
    }

    fn in_window(&self, p: usize) -> bool {
        p >= self.offset && p < self.end()
    }

    /// Follow one write: `before` and `after` are the record before and
    /// after it (None: it did not exist).
    pub(crate) fn apply(&mut self, before: Option<&Arc<Record>>, after: Option<&Arc<Record>>) {
        let was = before.filter(|b| self.test.matches(b));
        let now = after.filter(|a| self.test.matches(a));
        match (was, now) {
            (None, None) => {}
            (None, Some(a)) => {
                let p = self.list.insert(a.clone(), &self.sorter);
                self.inserted(p, a);
            }
            (Some(b), None) => {
                if let Some(p) = self.list.remove(b, &self.sorter) {
                    self.removed(p, b);
                }
            }
            (Some(b), Some(a)) => {
                if self.sorter.by_fields(b, a).is_eq() {
                    if let Some(p) = self.list.replace(b, a.clone(), &self.sorter) {
                        if self.in_window(p) && !self.subs.is_empty() {
                            self.emit(Diff::Update { index: p - self.offset, before: b.clone(), after: a.clone() });
                        } else {
                            self.touch(p);
                        }
                    }
                    return;
                }
                let Some(from) = self.list.remove(b, &self.sorter) else { return };
                let to = self.list.insert(a.clone(), &self.sorter);
                if from == to {
                    if self.in_window(to) && !self.subs.is_empty() {
                        self.emit(Diff::Update { index: to - self.offset, before: b.clone(), after: a.clone() });
                    } else {
                        self.touch(to);
                    }
                } else if self.subs.is_empty() {
                    self.touch(from.min(to));
                } else if self.in_window(from) && self.in_window(to) {
                    let (f, t) = (from - self.offset, to - self.offset);
                    self.emit(Diff::Move { from: f, to: t, record: a.clone() });
                    self.emit(Diff::Update { index: t, before: b.clone(), after: a.clone() });
                } else {
                    // as a remove and an insert; the list has the record at
                    // `to` now, so take it out for the first step
                    let a2 = self.list.get(to).cloned().expect("just inserted");
                    self.list.remove(&a2, &self.sorter);
                    self.removed(from, b);
                    let to = self.list.insert(a2.clone(), &self.sorter);
                    self.inserted(to, &a2);
                }
            }
        }
    }
}

/// A live query. Cheap to clone; every clone is the same query. The
/// store keeps it up to date until the last clone is dropped.
///
/// It can be read from any thread (a data grid's source reads it while it
/// paints); writes come only from the store, on the store's thread, so
/// between two `Store::apply` calls it does not change.
#[derive(Clone)]
pub struct LiveQuery {
    pub(crate) inner: Arc<Mutex<LiveInner>>,
}

/// Read access to a live query's rows (see [`LiveQuery::read`]).
pub struct Rows<'a> {
    guard: MutexGuard<'a, LiveInner>,
}

impl Rows<'_> {
    /// The number of rows.
    pub fn len(&self) -> usize {
        self.guard.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// The record of row `i`.
    pub fn get(&self, i: usize) -> Option<&Arc<Record>> {
        self.guard.row(i)
    }
    /// The rows from `from` on.
    pub fn iter_from(&self, from: usize) -> impl Iterator<Item = &Arc<Record>> + '_ {
        let n = self.len().saturating_sub(from);
        self.guard.list.iter_from(self.guard.offset + from).take(n)
    }
    pub fn iter(&self) -> impl Iterator<Item = &Arc<Record>> + '_ {
        self.iter_from(0)
    }
    /// The row of a record that is in the result.
    pub fn index_of(&self, r: &Record) -> Option<usize> {
        let p = self.guard.list.index_of(r, &self.guard.sorter)?;
        self.guard.in_window(p).then(|| p - self.guard.offset)
    }
    /// The number of records that pass the filter, before offset and limit.
    pub fn total(&self) -> usize {
        self.guard.list.len()
    }
}

impl LiveQuery {
    pub(crate) fn lock(&self) -> MutexGuard<'_, LiveInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Read the rows. Hold the result only briefly: the store waits for
    /// it before it changes the query.
    pub fn read(&self) -> Rows<'_> {
        Rows { guard: self.lock() }
    }

    /// The number of rows.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The record of row `i`.
    pub fn get(&self, i: usize) -> Option<Arc<Record>> {
        self.lock().row(i).cloned()
    }

    /// All rows (a copy of the list; for small results and tests).
    pub fn rows(&self) -> Vec<Arc<Record>> {
        self.read().iter().cloned().collect()
    }

    /// Changes every time the result changes.
    pub fn version(&self) -> u64 {
        self.lock().version
    }

    /// Start getting diffs: [`Subscription::take`] gives the diffs since
    /// the last take. A query without subscribers records no diffs.
    pub fn subscribe(&self) -> Subscription {
        let mut g = self.lock();
        let slot = match g.subs.iter().position(Option::is_none) {
            Some(i) => {
                g.subs[i] = Some(Vec::new());
                i
            }
            None => {
                g.subs.push(Some(Vec::new()));
                g.subs.len() - 1
            }
        };
        Subscription { query: self.clone(), slot }
    }

    /// Ask for another sort order; the store sorts at its next `apply`
    /// and subscribers get a [`Diff::Reset`]. Used by views whose user
    /// clicks a header. Field ids are of the query's collection.
    pub fn request_sort(&self, sort: Vec<(FieldId, Order)>) {
        self.lock().resort = Some(sort);
    }

    /// The sort keys now in use.
    pub fn sort_keys(&self) -> Vec<(FieldId, Order)> {
        self.lock().sorter.keys.clone()
    }

    /// The name of the query's collection.
    pub fn collection(&self) -> Arc<str> {
        self.lock().name.clone()
    }

    /// The field names of the query's collection, in schema order (a
    /// record's values are in this order).
    pub fn field_names(&self) -> Arc<[Arc<str>]> {
        self.lock().names.clone()
    }

    /// The id of a field of the query's collection.
    pub fn field(&self, name: &str) -> Option<FieldId> {
        self.lock().names.iter().position(|n| &**n == name).map(|i| FieldId(i as u16))
    }

    /// The order of two records in this query's result (its sort keys,
    /// then the key).
    pub fn compare(&self, a: &Record, b: &Record) -> std::cmp::Ordering {
        self.lock().sorter.cmp(a, b)
    }

    /// True if the record passes the query's filter.
    pub fn matches(&self, r: &Record) -> bool {
        self.lock().test.matches(r)
    }

    /// True if both are the same query.
    pub fn same(&self, other: &LiveQuery) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

/// Diffs of one live query for one reader. Dropping it stops them.
pub struct Subscription {
    query: LiveQuery,
    slot: usize,
}

impl Subscription {
    /// The diffs since the last call, in order.
    pub fn take(&mut self) -> Vec<Diff> {
        let mut g = self.query.lock();
        g.subs[self.slot].as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// The diffs from the oldest on, at most `n` (the rest stay).
    pub fn take_up_to(&mut self, n: usize) -> Vec<Diff> {
        let mut g = self.query.lock();
        let Some(v) = g.subs[self.slot].as_mut() else { return Vec::new() };
        if n >= v.len() {
            return std::mem::take(v);
        }
        v.drain(..n).collect()
    }

    /// The number of diffs to take.
    pub fn pending_count(&self) -> usize {
        self.query.lock().subs[self.slot].as_ref().map_or(0, Vec::len)
    }

    /// True if there are diffs to take.
    pub fn pending(&self) -> bool {
        self.query.lock().subs[self.slot].as_ref().is_some_and(|v| !v.is_empty())
    }

    /// The query.
    pub fn query(&self) -> &LiveQuery {
        &self.query
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let mut g = self.query.lock();
        g.subs[self.slot] = None;
        while g.subs.last().is_some_and(Option::is_none) {
            g.subs.pop();
        }
    }
}
