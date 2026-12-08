//! Query keys and filters: React Query's `queryKey`, `hashKey` and the
//! filters of `invalidateQueries`, `cancelQueries` and the others.

use rf_util::Json;
use std::fmt;
use std::rc::Rc;

/// The key of a query: a list of JSON values, as React Query's
/// `queryKey: ["todos", id, { page }]`. Two keys with the same values are
/// the same query; the order of the keys of an object does not count.
///
/// Make one with [`query_key!`](crate::query_key), `QueryKey::from("todos")` or
/// [`QueryKey::new`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueryKey(pub Vec<Json>);

impl QueryKey {
    pub fn new<T: Into<Json>>(parts: impl IntoIterator<Item = T>) -> QueryKey {
        QueryKey(parts.into_iter().map(Into::into).collect())
    }

    /// The key with one more part at the end: `["todos"]` and `5` give
    /// `["todos", 5]`.
    pub fn with(mut self, part: impl Into<Json>) -> QueryKey {
        self.0.push(part.into());
        self
    }

    pub fn parts(&self) -> &[Json] {
        &self.0
    }

    /// The text that names the query in the cache (React Query's
    /// `queryHash`): the key as JSON with the keys of objects sorted.
    pub fn hash(&self) -> String {
        let mut out = String::new();
        canonical(&Json::Arr(self.0.clone()), &mut out);
        out
    }

    /// True when `prefix` matches the start of this key, as React Query's
    /// filters match: each part of the prefix equals the part here, and an
    /// object of the prefix matches an object here that has at least its
    /// fields. `["todos"]` matches `["todos", 5]` and
    /// `["todos", {"done": true, "page": 2}]`.
    pub fn starts_with(&self, prefix: &QueryKey) -> bool {
        prefix.0.len() <= self.0.len() && prefix.0.iter().zip(&self.0).all(|(p, k)| partial_match(k, p))
    }

    /// The key as one JSON array.
    pub fn to_json(&self) -> Json {
        Json::Arr(self.0.clone())
    }

    /// A key from a JSON array (other values give a key of one part).
    pub fn from_json(json: &Json) -> QueryKey {
        match json {
            Json::Arr(parts) => QueryKey(parts.clone()),
            other => QueryKey(vec![other.clone()]),
        }
    }
}

impl fmt::Display for QueryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hash())
    }
}

impl From<&str> for QueryKey {
    fn from(s: &str) -> QueryKey {
        QueryKey(vec![Json::from(s)])
    }
}

impl From<String> for QueryKey {
    fn from(s: String) -> QueryKey {
        QueryKey(vec![Json::from(s)])
    }
}

impl From<Vec<Json>> for QueryKey {
    fn from(parts: Vec<Json>) -> QueryKey {
        QueryKey(parts)
    }
}

impl From<&QueryKey> for QueryKey {
    fn from(k: &QueryKey) -> QueryKey {
        k.clone()
    }
}

/// A [`QueryKey`] from its parts, as the array of React Query:
/// `query_key!["todos", id, Json::obj([("page", Json::from(2))])]`.
#[macro_export]
macro_rules! query_key {
    ($($part:expr),* $(,)?) => {
        $crate::QueryKey(vec![$($crate::Json::from($part)),*])
    };
}

/// JSON with the keys of objects sorted, so equal keys give equal text.
fn canonical(v: &Json, out: &mut String) {
    match v {
        Json::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        Json::Obj(pairs) => {
            let mut sorted: Vec<&(String, Json)> = pairs.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            out.push('{');
            for (i, (k, val)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Json::Str(k.clone()).to_string());
                out.push(':');
                canonical(val, out);
            }
            out.push('}');
        }
        // a whole float is the same key as the integer, as in JavaScript
        Json::Num(n) if n.fract() == 0.0 && n.abs() < 9.0e15 => out.push_str(&(*n as i64).to_string()),
        other => out.push_str(&other.to_string()),
    }
}

/// React Query's `partialMatchKey(a, b)`: `b` matches `a` when every
/// field of `b` (also every item of an array) matches the same field of `a`.
fn partial_match(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Obj(_), Json::Obj(fields)) => fields.iter().all(|(k, v)| partial_match(a.get(k), v)),
        (Json::Arr(xs), Json::Arr(ys)) => ys.len() <= xs.len() && ys.iter().zip(xs).all(|(y, x)| partial_match(x, y)),
        (Json::Int(_) | Json::Num(_), Json::Int(_) | Json::Num(_)) => a.as_f64() == b.as_f64(),
        _ => a == b,
    }
}

/// A test of a query key (`predicate`, `shouldDehydrateQuery`).
pub type KeyTest = Rc<dyn Fn(&QueryKey) -> bool>;

/// Which queries a filter takes by their observers (React Query's `type`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Every query (`type: 'all'`).
    #[default]
    All,
    /// Queries that a mounted, enabled query uses (`type: 'active'`).
    Active,
    /// Queries that nothing uses now (`type: 'inactive'`).
    Inactive,
}

/// Which queries [`QueryClient::invalidate_queries`](crate::QueryClient::invalidate_queries)
/// fetches again (React Query's `refetchType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RefetchType {
    /// The ones in use (the default).
    #[default]
    Active,
    /// The ones not in use.
    Inactive,
    /// All of them.
    All,
    /// None: they are only marked stale (`refetchType: 'none'`).
    None,
}

/// The queries a call works on: React Query's `QueryFilters`
/// (`{ queryKey, exact, type, stale, fetchStatus, predicate }`).
///
/// A [`QueryKey`] is a filter by itself: `client.invalidate_queries(query_key!["todos"])`
/// takes every query whose key starts with `["todos"]`.
#[derive(Clone, Default)]
pub struct Filter {
    pub(crate) key: Option<QueryKey>,
    pub(crate) exact: bool,
    pub(crate) kind: Kind,
    pub(crate) stale: Option<bool>,
    pub(crate) fetching: Option<bool>,
    pub(crate) predicate: Option<KeyTest>,
    pub(crate) refetch_type: RefetchType,
}

impl Filter {
    /// Every query.
    pub fn all() -> Filter {
        Filter::default()
    }

    /// The queries whose key starts with `key`.
    pub fn key(key: impl Into<QueryKey>) -> Filter {
        Filter { key: Some(key.into()), ..Filter::default() }
    }

    /// Only the query whose key is `key` (`exact: true`).
    pub fn exact(mut self) -> Filter {
        self.exact = true;
        self
    }

    /// Only the queries in use (`type: 'active'`).
    pub fn active(mut self) -> Filter {
        self.kind = Kind::Active;
        self
    }

    /// Only the queries not in use (`type: 'inactive'`).
    pub fn inactive(mut self) -> Filter {
        self.kind = Kind::Inactive;
        self
    }

    /// Only stale queries (`stale: true`) or only fresh ones (`false`).
    pub fn stale(mut self, stale: bool) -> Filter {
        self.stale = Some(stale);
        self
    }

    /// Only queries that fetch now (`fetchStatus: 'fetching'`), or only
    /// ones that do not (`false`).
    pub fn fetching(mut self, fetching: bool) -> Filter {
        self.fetching = Some(fetching);
        self
    }

    /// Only queries whose key passes the test (`predicate: q => ...`, with
    /// `q.queryKey` as the argument).
    pub fn predicate(mut self, f: impl Fn(&QueryKey) -> bool + 'static) -> Filter {
        self.predicate = Some(Rc::new(f));
        self
    }

    /// For `invalidate_queries`: which of the queries are fetched again
    /// (`refetchType`).
    pub fn refetch_type(mut self, t: RefetchType) -> Filter {
        self.refetch_type = t;
        self
    }

    /// The part of the filter that only looks at the key.
    pub(crate) fn matches_key(&self, key: &QueryKey) -> bool {
        let by_key = match &self.key {
            None => true,
            Some(k) if self.exact => k.hash() == key.hash(),
            Some(k) => key.starts_with(k),
        };
        by_key && self.predicate.as_ref().is_none_or(|p| p(key))
    }
}

impl From<QueryKey> for Filter {
    fn from(key: QueryKey) -> Filter {
        Filter::key(key)
    }
}

impl From<&QueryKey> for Filter {
    fn from(key: &QueryKey) -> Filter {
        Filter::key(key.clone())
    }
}

impl From<&str> for Filter {
    fn from(key: &str) -> Filter {
        Filter::key(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn equal_keys_have_one_hash_whatever_the_order_of_fields() {
        let a = query_key!["todos", Json::obj([("page", Json::from(2)), ("done", Json::from(true))])];
        let b = query_key!["todos", Json::obj([("done", Json::from(true)), ("page", Json::from(2.0))])];
        assert_eq!(a.hash(), b.hash());
        assert_eq!(a.hash(), r#"["todos",{"done":true,"page":2}]"#);
        assert_ne!(query_key!["todos", 1].hash(), query_key!["todos", "1"].hash());
    }

    #[test]
    fn a_prefix_matches_as_in_react_query() {
        let key = query_key!["todos", Json::obj([("done", Json::from(true)), ("page", Json::from(2))]), 7];
        assert!(key.starts_with(&query_key!["todos"]));
        assert!(key.starts_with(&query_key!["todos", Json::obj([("page", Json::from(2))])]));
        assert!(!key.starts_with(&query_key!["todos", Json::obj([("page", Json::from(3))])]));
        assert!(!key.starts_with(&query_key!["todo"]));
        assert!(!query_key!["todos"].starts_with(&key));
        assert!(key.starts_with(&QueryKey::default()));
        let f = Filter::key(query_key!["todos"]).exact();
        assert!(!f.matches_key(&key));
        assert!(f.matches_key(&query_key!["todos"]));
        let p = Filter::all().predicate(|k| k.parts().get(2) == Some(&Json::from(7)));
        assert!(p.matches_key(&key));
    }
}
