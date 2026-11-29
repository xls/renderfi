//! A collection's records and indexes.

use crate::StoreError;
use crate::model::{FieldId, IndexKey, Key, Record, Schema};
use crate::query::{Sorter, Test};
use rf_core::Value;
use rf_util::FastMap;
use std::collections::BTreeSet;
use std::ops::Bound;
use std::sync::Arc;

pub(crate) struct Index {
    pub fields: Vec<FieldId>,
    pub unique: bool,
    entries: BTreeSet<IndexKey>,
}

impl Index {
    fn key_of(&self, r: &Record) -> IndexKey {
        IndexKey(self.fields.iter().map(|f| r.get(*f).clone()).collect(), r.key().clone())
    }

    /// The entries whose first values are `prefix`.
    fn prefix<'a>(&'a self, prefix: &'a [Value]) -> impl Iterator<Item = &'a IndexKey> + 'a {
        let start = IndexKey(prefix.into(), Key::MIN);
        self.entries
            .range((Bound::Included(start), Bound::Unbounded))
            .take_while(move |e| e.0.len() >= prefix.len() && crate::model::compare_values(&e.0[..prefix.len()], prefix).is_eq())
    }

    /// Another record with the same values (for a unique index).
    fn conflict(&self, r: &Record) -> Option<Key> {
        let k = self.key_of(r);
        if k.0.iter().any(|v| matches!(v, Value::Null)) {
            return None;
        }
        self.prefix(&k.0).find(|e| e.1 != *r.key()).map(|e| e.1.clone())
    }
}

pub(crate) struct Table {
    pub schema: Schema,
    pub records: FastMap<Key, Arc<Record>>,
    pub indexes: Vec<Index>,
}

impl Table {
    pub(crate) fn new(schema: Schema) -> Result<Table, StoreError> {
        let mut indexes = Vec::new();
        for def in &schema.indexes {
            let fields = def.fields.iter().map(|n| schema.field_id(n).ok_or_else(|| StoreError::UnknownField(schema.name.clone(), n.clone()))).collect::<Result<Vec<_>, _>>()?;
            if fields.is_empty() {
                return Err(StoreError::Invalid(format!("an index of '{}' has no fields", schema.name)));
            }
            indexes.push(Index { fields, unique: def.unique, entries: BTreeSet::new() });
        }
        Ok(Table { schema, records: FastMap::default(), indexes })
    }

    pub(crate) fn get(&self, key: &Key) -> Option<&Arc<Record>> {
        self.records.get(key)
    }

    /// Check that `r` may replace what has its key now (unique indexes).
    pub(crate) fn check(&self, r: &Record) -> Result<(), StoreError> {
        for ix in self.indexes.iter().filter(|i| i.unique) {
            if let Some(other) = ix.conflict(r) {
                let names: Vec<&str> = ix.fields.iter().map(|f| &*self.schema.fields[f.0 as usize].0).collect();
                return Err(StoreError::Unique { collection: self.schema.name.clone(), fields: names.join(","), key: r.key().clone(), other });
            }
        }
        Ok(())
    }

    /// Put a record (new, or in place of the one with its key). Returns
    /// the old one. Call `check` first.
    pub(crate) fn put(&mut self, r: Arc<Record>) -> Option<Arc<Record>> {
        let old = self.records.insert(r.key().clone(), r.clone());
        for ix in &mut self.indexes {
            if let Some(o) = &old {
                let ok = ix.key_of(o);
                let nk = ix.key_of(&r);
                if ok == nk {
                    continue;
                }
                ix.entries.remove(&ok);
                ix.entries.insert(nk);
            } else {
                ix.entries.insert(ix.key_of(&r));
            }
        }
        old
    }

    pub(crate) fn remove(&mut self, key: &Key) -> Option<Arc<Record>> {
        let old = self.records.remove(key)?;
        for ix in &mut self.indexes {
            ix.entries.remove(&ix.key_of(&old));
        }
        Some(old)
    }

    /// The records that pass `test`, sorted. An index is used when the
    /// test asks for equal values in the first fields of one; when the
    /// index then also gives the sort order, nothing is sorted.
    pub(crate) fn select(&self, test: &Test, sorter: &Sorter) -> Vec<Arc<Record>> {
        let eqs = test.equalities();
        // the index with the most leading fields fixed by the test
        let mut best: Option<(&Index, Vec<Value>)> = None;
        for ix in &self.indexes {
            let mut prefix = Vec::new();
            for f in &ix.fields {
                match eqs.iter().find(|(g, _)| g == f) {
                    Some((_, v)) => prefix.push((*v).clone()),
                    None => break,
                }
            }
            if !prefix.is_empty() && best.as_ref().is_none_or(|b| b.1.len() < prefix.len()) {
                best = Some((ix, prefix));
            }
        }
        let mut out: Vec<Arc<Record>> = match &best {
            Some((ix, prefix)) => ix.prefix(prefix).filter_map(|e| self.records.get(&e.1)).filter(|r| test.matches(r)).cloned().collect(),
            None => self.records.values().filter(|r| test.matches(r)).cloned().collect(),
        };
        out.sort_unstable_by(|a, b| sorter.cmp(a, b));
        out
    }
}
