//! Queries: which records (a filter), in which order (sort keys), and which
//! part of the result (offset and limit).

use crate::model::{FieldId, Record, Schema, compare};
use crate::StoreError;
use rf_core::Value;
use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

/// How a field is compared with a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Which records a query keeps.
#[derive(Clone)]
pub enum Filter {
    /// Every record.
    All,
    /// The field compared with a value (in the order of [`crate::compare`]).
    Field(Arc<str>, Cmp, Value),
    /// The field is one of these values.
    In(Arc<str>, Vec<Value>),
    /// The field is empty (Null).
    IsNull(Arc<str>),
    /// Text match: every word of the text is in one of the fields, in any
    /// case ("buy mi" matches "Buy milk"). Empty text matches everything.
    Text(Vec<Arc<str>>, Arc<str>),
    And(Vec<Filter>),
    Or(Vec<Filter>),
    Not(Box<Filter>),
    /// Your own test (Rust only). It must give the same answer for the
    /// same record every time.
    Custom(Arc<dyn Fn(&Record) -> bool + Send + Sync>),
}

impl fmt::Debug for Filter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Filter::All => write!(f, "All"),
            Filter::Field(n, c, v) => write!(f, "{n} {c:?} {v:?}"),
            Filter::In(n, v) => write!(f, "{n} in {v:?}"),
            Filter::IsNull(n) => write!(f, "{n} is null"),
            Filter::Text(n, t) => write!(f, "text({n:?}) ~ {t:?}"),
            Filter::And(l) => f.debug_tuple("And").field(l).finish(),
            Filter::Or(l) => f.debug_tuple("Or").field(l).finish(),
            Filter::Not(x) => f.debug_tuple("Not").field(x).finish(),
            Filter::Custom(_) => write!(f, "Custom"),
        }
    }
}

impl Filter {
    pub fn eq(field: &str, v: impl Into<Value>) -> Filter {
        Filter::Field(field.into(), Cmp::Eq, v.into())
    }
    pub fn ne(field: &str, v: impl Into<Value>) -> Filter {
        Filter::Field(field.into(), Cmp::Ne, v.into())
    }
    pub fn lt(field: &str, v: impl Into<Value>) -> Filter {
        Filter::Field(field.into(), Cmp::Lt, v.into())
    }
    pub fn le(field: &str, v: impl Into<Value>) -> Filter {
        Filter::Field(field.into(), Cmp::Le, v.into())
    }
    pub fn gt(field: &str, v: impl Into<Value>) -> Filter {
        Filter::Field(field.into(), Cmp::Gt, v.into())
    }
    pub fn ge(field: &str, v: impl Into<Value>) -> Filter {
        Filter::Field(field.into(), Cmp::Ge, v.into())
    }
    /// Text match over these fields (see [`Filter::Text`]).
    pub fn text(fields: &[&str], text: &str) -> Filter {
        Filter::Text(fields.iter().map(|f| Arc::from(*f)).collect(), text.into())
    }
    pub fn and(self, other: Filter) -> Filter {
        match self {
            Filter::All => other,
            Filter::And(mut l) => {
                l.push(other);
                Filter::And(l)
            }
            f => Filter::And(vec![f, other]),
        }
    }
    pub fn or(self, other: Filter) -> Filter {
        match self {
            Filter::Or(mut l) => {
                l.push(other);
                Filter::Or(l)
            }
            f => Filter::Or(vec![f, other]),
        }
    }
    #[allow(clippy::should_implement_trait)]
    pub fn not(self) -> Filter {
        Filter::Not(Box::new(self))
    }
    pub fn custom(f: impl Fn(&Record) -> bool + Send + Sync + 'static) -> Filter {
        Filter::Custom(Arc::new(f))
    }
}

/// The order of a sort key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Ascending,
    Descending,
}

/// A query on one collection.
///
/// ```
/// use rf_store::{Filter, Query};
/// let open = Query::new("todos").filter(Filter::eq("done", false)).sort("order").limit(50);
/// ```
#[derive(Clone, Debug)]
pub struct Query {
    pub collection: Arc<str>,
    pub filter: Filter,
    /// Sort keys, most important first. Records that are equal in all of
    /// them are in key order, so the order is always the same.
    pub sort: Vec<(Arc<str>, Order)>,
    pub offset: usize,
    /// None: all records from the offset on.
    pub limit: Option<usize>,
}

impl Query {
    pub fn new(collection: &str) -> Query {
        Query { collection: collection.into(), filter: Filter::All, sort: Vec::new(), offset: 0, limit: None }
    }
    /// Keep only records that pass `filter` (and the filters given before).
    pub fn filter(mut self, filter: Filter) -> Query {
        self.filter = std::mem::replace(&mut self.filter, Filter::All).and(filter);
        self
    }
    /// Sort by a field, smallest first (after the sort keys given before).
    pub fn sort(mut self, field: &str) -> Query {
        self.sort.push((field.into(), Order::Ascending));
        self
    }
    /// Sort by a field, largest first.
    pub fn sort_desc(mut self, field: &str) -> Query {
        self.sort.push((field.into(), Order::Descending));
        self
    }
    pub fn offset(mut self, offset: usize) -> Query {
        self.offset = offset;
        self
    }
    pub fn limit(mut self, limit: usize) -> Query {
        self.limit = Some(limit);
        self
    }
}

/// A filter with field ids instead of names.
#[derive(Clone)]
pub(crate) enum Test {
    All,
    Field(FieldId, Cmp, Value),
    In(FieldId, Vec<Value>),
    IsNull(FieldId),
    /// Fields, and the words in lower case.
    Text(Vec<FieldId>, Vec<String>),
    And(Vec<Test>),
    Or(Vec<Test>),
    Not(Box<Test>),
    Custom(Arc<dyn Fn(&Record) -> bool + Send + Sync>),
}

fn field(schema: &Schema, name: &str) -> Result<FieldId, StoreError> {
    schema.field_id(name).ok_or_else(|| StoreError::UnknownField(schema.name.clone(), name.into()))
}

impl Test {
    pub(crate) fn compile(f: &Filter, schema: &Schema) -> Result<Test, StoreError> {
        Ok(match f {
            Filter::All => Test::All,
            Filter::Field(n, c, v) => Test::Field(field(schema, n)?, *c, v.clone()),
            Filter::In(n, v) => Test::In(field(schema, n)?, v.clone()),
            Filter::IsNull(n) => Test::IsNull(field(schema, n)?),
            Filter::Text(fields, text) => {
                let ids = fields.iter().map(|n| field(schema, n)).collect::<Result<Vec<_>, _>>()?;
                Test::Text(ids, text.split_whitespace().map(str::to_lowercase).collect())
            }
            Filter::And(l) => Test::And(l.iter().map(|x| Test::compile(x, schema)).collect::<Result<_, _>>()?),
            Filter::Or(l) => Test::Or(l.iter().map(|x| Test::compile(x, schema)).collect::<Result<_, _>>()?),
            Filter::Not(x) => Test::Not(Box::new(Test::compile(x, schema)?)),
            Filter::Custom(c) => Test::Custom(c.clone()),
        })
    }

    pub(crate) fn matches(&self, r: &Record) -> bool {
        match self {
            Test::All => true,
            Test::Field(f, c, v) => {
                let o = compare(r.get(*f), v);
                match c {
                    Cmp::Eq => o.is_eq(),
                    Cmp::Ne => o.is_ne(),
                    Cmp::Lt => o.is_lt(),
                    Cmp::Le => o.is_le(),
                    Cmp::Gt => o.is_gt(),
                    Cmp::Ge => o.is_ge(),
                }
            }
            Test::In(f, vs) => {
                let x = r.get(*f);
                vs.iter().any(|v| compare(x, v).is_eq())
            }
            Test::IsNull(f) => matches!(r.get(*f), Value::Null),
            Test::Text(fields, words) => words.iter().all(|w| fields.iter().any(|f| r.get(*f).as_str().is_some_and(|s| contains_any_case(s, w)))),
            Test::And(l) => l.iter().all(|t| t.matches(r)),
            Test::Or(l) => l.iter().any(|t| t.matches(r)),
            Test::Not(t) => !t.matches(r),
            Test::Custom(c) => c(r),
        }
    }

    /// The fields that must equal a value for a record to pass (the
    /// `Field(.., Eq, ..)` parts of a top level And), for picking an index.
    pub(crate) fn equalities(&self) -> Vec<(FieldId, &Value)> {
        match self {
            Test::Field(f, Cmp::Eq, v) => vec![(*f, v)],
            Test::And(l) => l.iter().flat_map(|t| t.equalities()).collect(),
            _ => Vec::new(),
        }
    }
}

/// True if `hay` contains `needle` (already in lower case), in any case.
pub(crate) fn contains_any_case(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if hay.is_ascii() && needle.is_ascii() {
        let (h, n) = (hay.as_bytes(), needle.as_bytes());
        return h.len() >= n.len() && h.windows(n.len()).any(|w| w.iter().zip(n).all(|(a, b)| a.to_ascii_lowercase() == *b));
    }
    hay.to_lowercase().contains(needle)
}

/// The order of a query's records: its sort keys, then the record key.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sorter {
    pub keys: Vec<(FieldId, Order)>,
}

impl Sorter {
    pub(crate) fn compile(sort: &[(Arc<str>, Order)], schema: &Schema) -> Result<Sorter, StoreError> {
        Ok(Sorter { keys: sort.iter().map(|(n, o)| Ok((field(schema, n)?, *o))).collect::<Result<_, StoreError>>()? })
    }

    /// The order of two records by the sort keys only.
    #[inline]
    pub(crate) fn by_fields(&self, a: &Record, b: &Record) -> Ordering {
        for &(f, o) in &self.keys {
            let c = compare(a.get(f), b.get(f));
            if c.is_ne() {
                return if o == Order::Descending { c.reverse() } else { c };
            }
        }
        Ordering::Equal
    }

    /// The full order: the sort keys, then the key (no two records are equal).
    #[inline]
    pub(crate) fn cmp(&self, a: &Record, b: &Record) -> Ordering {
        self.by_fields(a, b).then_with(|| a.key().cmp(b.key()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_in_any_case() {
        assert!(contains_any_case("Buy Milk", "milk"));
        assert!(contains_any_case("Ärger", "ärg"));
        assert!(!contains_any_case("Buy", "buyer"));
    }
}
