//! A sorted list of records that inserts, removes and finds the place of a
//! record in about O(log n + n / CHUNK), with small constants.
//!
//! The records are kept in chunks of at most `CHUNK` (a sorted `Vec` of
//! sorted `Vec`s). A change moves at most one chunk's memory, never the
//! whole list, and `starts` (where each chunk begins) turns a place in a
//! chunk into a place in the list. For 100 000 records that is about 200
//! chunks: an insert moves a few hundred pointers and adds 1 to at most 200
//! numbers.

use crate::query::Sorter;
use crate::model::Record;
use std::cmp::Ordering;
use std::sync::Arc;

const CHUNK: usize = 512;

#[derive(Default, Clone)]
pub(crate) struct Ordered {
    chunks: Vec<Vec<Arc<Record>>>,
    /// The index of the first record of each chunk.
    starts: Vec<usize>,
    len: usize,
}

impl Ordered {
    /// A list from records that are sorted already.
    pub(crate) fn from_sorted(records: Vec<Arc<Record>>) -> Ordered {
        let len = records.len();
        let mut chunks = Vec::with_capacity(len / (CHUNK / 2) + 1);
        let mut it = records.into_iter().peekable();
        while it.peek().is_some() {
            chunks.push(it.by_ref().take(CHUNK / 2 * 3 / 2).collect::<Vec<_>>());
        }
        let mut o = Ordered { chunks, starts: Vec::new(), len };
        o.restart(0);
        o
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Compute `starts` again from chunk `from` on.
    fn restart(&mut self, from: usize) {
        self.starts.truncate(from);
        let mut at = if from == 0 { 0 } else { self.starts[from - 1] + self.chunks[from - 1].len() };
        for c in &self.chunks[from..] {
            self.starts.push(at);
            at += c.len();
        }
    }

    /// The chunk where `r` is or would go.
    fn chunk_of(&self, r: &Record, sorter: &Sorter) -> usize {
        // the first chunk whose last record is not before r
        let i = self.chunks.partition_point(|c| sorter.cmp(c.last().expect("chunks are never empty"), r) == Ordering::Less);
        i.min(self.chunks.len().saturating_sub(1))
    }

    /// Insert a record; returns its index. The record must not be in the list.
    pub(crate) fn insert(&mut self, r: Arc<Record>, sorter: &Sorter) -> usize {
        if self.chunks.is_empty() {
            let mut first = Vec::with_capacity(CHUNK);
            first.push(r);
            self.chunks.push(first);
            self.starts.push(0);
            self.len = 1;
            return 0;
        }
        let c = self.chunk_of(&r, sorter);
        let chunk = &mut self.chunks[c];
        let at = chunk.partition_point(|x| sorter.cmp(x, &r) == Ordering::Less);
        chunk.insert(at, r);
        self.len += 1;
        let index = self.starts[c] + at;
        if chunk.len() > CHUNK {
            let tail = chunk.split_off(CHUNK / 2);
            self.chunks.insert(c + 1, tail);
            self.starts.insert(c + 1, 0);
            self.restart(c + 1);
        } else {
            for s in &mut self.starts[c + 1..] {
                *s += 1;
            }
        }
        index
    }

    /// Find a record that is in the list (by its place in the order).
    pub(crate) fn find(&self, r: &Record, sorter: &Sorter) -> Option<(usize, usize)> {
        if self.chunks.is_empty() {
            return None;
        }
        let c = self.chunk_of(r, sorter);
        let chunk = &self.chunks[c];
        let at = chunk.partition_point(|x| sorter.cmp(x, r) == Ordering::Less);
        (at < chunk.len() && chunk[at].key() == r.key()).then_some((c, at))
    }

    /// The index of a record that is in the list.
    pub(crate) fn index_of(&self, r: &Record, sorter: &Sorter) -> Option<usize> {
        self.find(r, sorter).map(|(c, at)| self.starts[c] + at)
    }

    /// Remove a record (found by its values when it was put in); returns
    /// its index, or None when it is not in the list.
    pub(crate) fn remove(&mut self, r: &Record, sorter: &Sorter) -> Option<usize> {
        let (c, at) = self.find(r, sorter)?;
        let index = self.starts[c] + at;
        self.chunks[c].remove(at);
        self.len -= 1;
        if self.chunks[c].is_empty() {
            self.chunks.remove(c);
            self.starts.remove(c);
            for s in &mut self.starts[c..] {
                *s -= 1;
            }
        } else {
            for s in &mut self.starts[c + 1..] {
                *s -= 1;
            }
            // join small neighbours, so chunks do not get tiny
            if c + 1 < self.chunks.len() && self.chunks[c].len() + self.chunks[c + 1].len() <= CHUNK / 2 {
                let next = self.chunks.remove(c + 1);
                self.chunks[c].extend(next);
                self.starts.remove(c + 1);
            }
        }
        Some(index)
    }

    /// Put `new` where the record found by `old` is (same place in the
    /// order: only fields that do not sort changed). Returns the index.
    pub(crate) fn replace(&mut self, old: &Record, new: Arc<Record>, sorter: &Sorter) -> Option<usize> {
        let (c, at) = self.find(old, sorter)?;
        self.chunks[c][at] = new;
        Some(self.starts[c] + at)
    }

    /// The record at `index`.
    pub(crate) fn get(&self, index: usize) -> Option<&Arc<Record>> {
        if index >= self.len {
            return None;
        }
        let c = self.starts.partition_point(|&s| s <= index) - 1;
        self.chunks[c].get(index - self.starts[c])
    }

    /// The records from `from` on, in order.
    pub(crate) fn iter_from(&self, from: usize) -> impl Iterator<Item = &Arc<Record>> + '_ {
        let (c, at) = if from >= self.len {
            (self.chunks.len(), 0)
        } else {
            let c = self.starts.partition_point(|&s| s <= from) - 1;
            (c, from - self.starts[c])
        };
        self.chunks.iter().skip(c).enumerate().flat_map(move |(i, ch)| ch[if i == 0 { at } else { 0 }..].iter())
    }

    /// Check the inner rules (tests).
    #[cfg(test)]
    pub(crate) fn check(&self, sorter: &Sorter) {
        let mut n = 0;
        for (i, c) in self.chunks.iter().enumerate() {
            assert!(!c.is_empty());
            assert_eq!(self.starts[i], n);
            n += c.len();
        }
        assert_eq!(n, self.len);
        let all: Vec<_> = self.iter_from(0).collect();
        assert!(all.windows(2).all(|w| sorter.cmp(w[0], w[1]) == Ordering::Less));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FieldId, Key};
    use crate::query::Order;
    use rf_core::Value;

    #[test]
    fn random_changes_keep_order() {
        let sorter = Sorter { keys: vec![(FieldId(0), Order::Ascending)] };
        let mut list = Ordered::default();
        let mut naive: Vec<Arc<Record>> = Vec::new();
        let mut rng = rf_util::Rng::new(7);
        let mut next = 0i64;
        for step in 0..20000 {
            if naive.is_empty() || rng.below(3) > 0 {
                let r = Arc::new(Record::new(Key::Int(next), vec![Value::Int(rng.below(500) as i64)]));
                next += 1;
                let i = list.insert(r.clone(), &sorter);
                let j = naive.partition_point(|x| sorter.cmp(x, &r) == Ordering::Less);
                naive.insert(j, r);
                assert_eq!(i, j);
            } else {
                let j = rng.below(naive.len());
                let r = naive.remove(j);
                assert_eq!(list.remove(&r, &sorter), Some(j));
            }
            if step % 997 == 0 {
                list.check(&sorter);
                let k = rng.below(naive.len().max(1));
                if let Some(r) = naive.get(k) {
                    assert_eq!(list.get(k).map(|x| x.key()), Some(r.key()));
                    assert_eq!(list.index_of(r, &sorter), Some(k));
                    assert_eq!(list.iter_from(k).count(), naive.len() - k);
                }
            }
        }
        let big = Ordered::from_sorted(naive.clone());
        big.check(&sorter);
        assert_eq!(big.len(), naive.len());
    }
}
