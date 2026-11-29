//! Keys, fields, schemas and records: what a collection holds.

use rf_core::Value;
use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

/// The key of a record. It is unique in its collection and never changes.
/// REST APIs use numbers or strings (UUIDs) as ids; both fit.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    Int(i64),
    Text(Arc<str>),
}

impl Key {
    /// The smallest key (all other keys are larger).
    pub const MIN: Key = Key::Int(i64::MIN);

    /// The key as a value (`Int` or `String`).
    pub fn to_value(&self) -> Value {
        match self {
            Key::Int(i) => Value::Int(*i),
            Key::Text(s) => Value::String(s.clone()),
        }
    }

    /// A key from a value: an integer, or a string. Other values have no key.
    pub fn from_value(v: &Value) -> Option<Key> {
        match v {
            Value::Int(i) => Some(Key::Int(*i)),
            Value::String(s) => Some(Key::Text(s.clone())),
            _ => None,
        }
    }

    /// The key as text (for data paths and logs): `42` or `abc`.
    pub fn as_text(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Key::Int(i) => i.to_string().into(),
            Key::Text(s) => std::borrow::Cow::Borrowed(s),
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Int(i) => write!(f, "{i}"),
            Key::Text(s) => f.write_str(s),
        }
    }
}

impl From<i64> for Key {
    fn from(v: i64) -> Key {
        Key::Int(v)
    }
}
impl From<i32> for Key {
    fn from(v: i32) -> Key {
        Key::Int(v as i64)
    }
}
impl From<u32> for Key {
    fn from(v: u32) -> Key {
        Key::Int(v as i64)
    }
}
impl From<&str> for Key {
    fn from(v: &str) -> Key {
        Key::Text(v.into())
    }
}
impl From<String> for Key {
    fn from(v: String) -> Key {
        Key::Text(v.into())
    }
}
impl From<&Key> for Key {
    fn from(v: &Key) -> Key {
        v.clone()
    }
}

/// What a field holds. Every field can also be empty (`Value::Null`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldKind {
    Bool,
    Int,
    /// A number. Integers are stored as numbers too.
    Float,
    Text,
    /// Straight alpha 0xAARRGGBB.
    Color,
    /// Any value that can be stored: bool, int, float, text or color.
    Any,
}

impl FieldKind {
    /// The name used in docs, logs and the C API.
    pub fn name(self) -> &'static str {
        match self {
            FieldKind::Bool => "bool",
            FieldKind::Int => "int",
            FieldKind::Float => "float",
            FieldKind::Text => "text",
            FieldKind::Color => "color",
            FieldKind::Any => "any",
        }
    }

    /// The value as this kind, or None when it does not fit. Integers
    /// become floats in a float field. Only empty, bool, int, float,
    /// string and color values are stored (atoms and nodes mean something
    /// only in one process).
    pub fn accept(self, v: Value) -> Option<Value> {
        match (self, v) {
            (_, Value::Null) => Some(Value::Null),
            (FieldKind::Any, v @ (Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::String(_) | Value::Color(_))) => Some(v),
            (FieldKind::Bool, v @ Value::Bool(_)) => Some(v),
            (FieldKind::Int, v @ Value::Int(_)) => Some(v),
            (FieldKind::Int, Value::Float(f)) if f.fract() == 0.0 && f.abs() < 9.0e15 => Some(Value::Int(f as i64)),
            (FieldKind::Float, v @ Value::Float(_)) => Some(v),
            (FieldKind::Float, Value::Int(i)) => Some(Value::Float(i as f64)),
            (FieldKind::Text, v @ Value::String(_)) => Some(v),
            (FieldKind::Color, v @ Value::Color(_)) => Some(v),
            (FieldKind::Color, Value::Int(i)) if (0..=u32::MAX as i64).contains(&i) => Some(Value::Color(i as u32)),
            _ => None,
        }
    }
}

/// The place of a field in its collection's schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FieldId(pub u16);

/// An index over one or more fields (a compound index). Unique: no two
/// records may have the same values in these fields (records with an empty
/// field in the index are not checked, as in SQL).
#[derive(Clone, Debug, PartialEq)]
pub struct IndexDef {
    pub fields: Vec<Arc<str>>,
    pub unique: bool,
}

/// A collection: its name, its fields and its indexes.
///
/// ```
/// use rf_store::{FieldKind, Schema};
/// let todos = Schema::new("todos")
///     .field("title", FieldKind::Text)
///     .field("done", FieldKind::Bool)
///     .field("order", FieldKind::Int)
///     .index(&["done", "order"])
///     .unique(&["title"]);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Schema {
    pub name: Arc<str>,
    pub fields: Vec<(Arc<str>, FieldKind)>,
    pub indexes: Vec<IndexDef>,
}

impl Schema {
    pub fn new(name: &str) -> Schema {
        Schema { name: name.into(), fields: Vec::new(), indexes: Vec::new() }
    }

    /// Add a field.
    pub fn field(mut self, name: &str, kind: FieldKind) -> Schema {
        self.fields.push((name.into(), kind));
        self
    }

    /// Add an index over these fields (in this order).
    pub fn index(mut self, fields: &[&str]) -> Schema {
        self.indexes.push(IndexDef { fields: fields.iter().map(|f| Arc::from(*f)).collect(), unique: false });
        self
    }

    /// Add a unique index over these fields.
    pub fn unique(mut self, fields: &[&str]) -> Schema {
        self.indexes.push(IndexDef { fields: fields.iter().map(|f| Arc::from(*f)).collect(), unique: true });
        self
    }

    /// The id of the field `name`.
    pub fn field_id(&self, name: &str) -> Option<FieldId> {
        self.fields.iter().position(|(n, _)| &**n == name).map(|i| FieldId(i as u16))
    }

    pub fn kind(&self, f: FieldId) -> FieldKind {
        self.fields[f.0 as usize].1
    }
}

/// One record: its key and one value per field of the schema (in schema
/// order). Records are shared (`Arc<Record>`) and never change: a write
/// makes a new record, so a reader keeps a consistent view of the old one.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    key: Key,
    values: Box<[Value]>,
}

impl Record {
    pub fn new(key: Key, values: Vec<Value>) -> Record {
        Record { key, values: values.into_boxed_slice() }
    }

    pub fn key(&self) -> &Key {
        &self.key
    }

    /// The value of a field (Null for a field the record does not have).
    #[inline]
    pub fn get(&self, f: FieldId) -> &Value {
        self.values.get(f.0 as usize).unwrap_or(&Value::Null)
    }

    /// All values, in schema order.
    pub fn values(&self) -> &[Value] {
        &self.values
    }

    /// The text of a field, or "".
    pub fn text(&self, f: FieldId) -> &str {
        self.get(f).as_str().unwrap_or("")
    }

    /// The number of a field (ints too), or 0.
    pub fn number(&self, f: FieldId) -> f64 {
        match self.get(f) {
            Value::Int(i) => *i as f64,
            Value::Float(v) => *v,
            _ => 0.0,
        }
    }

    /// The bool of a field, or false.
    pub fn flag(&self, f: FieldId) -> bool {
        matches!(self.get(f), Value::Bool(true))
    }
}

/// Where a value sorts among others: empty first, then false and true,
/// numbers (ints and floats by value), text (by bytes), colors, and the rest.
fn rank(v: &Value) -> u8 {
    match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Int(_) | Value::Float(_) => 2,
        Value::String(_) => 3,
        Value::Color(_) => 4,
        Value::Length(_) => 5,
        Value::Edges(_) => 6,
        Value::Atom(_) => 7,
        Value::Node(_) => 8,
    }
}

/// The order of values in sorts and indexes (a total order).
#[inline]
pub fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => x.total_cmp(y),
        (Value::Int(x), Value::Float(y)) => (*x as f64).total_cmp(y),
        (Value::Float(x), Value::Int(y)) => x.total_cmp(&(*y as f64)),
        (Value::String(x), Value::String(y)) => x.as_bytes().cmp(y.as_bytes()),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Color(x), Value::Color(y)) => x.cmp(y),
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Length(x), Value::Length(y)) => x.value.total_cmp(&y.value).then((x.unit as u8).cmp(&(y.unit as u8))),
        (Value::Edges(x), Value::Edges(y)) => x.iter().zip(y).map(|(a, b)| a.total_cmp(b)).find(|o| o.is_ne()).unwrap_or(Ordering::Equal),
        (Value::Atom(x), Value::Atom(y)) => x.0.cmp(&y.0),
        (Value::Node(x), Value::Node(y)) => x.0.cmp(&y.0),
        _ => rank(a).cmp(&rank(b)),
    }
}

/// Values as the key of an index entry: ordered by [`compare`].
#[derive(Clone, Debug)]
pub(crate) struct IndexKey(pub Box<[Value]>, pub Key);

impl PartialEq for IndexKey {
    fn eq(&self, o: &IndexKey) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for IndexKey {}
impl PartialOrd for IndexKey {
    fn partial_cmp(&self, o: &IndexKey) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for IndexKey {
    fn cmp(&self, o: &IndexKey) -> Ordering {
        compare_values(&self.0, &o.0).then_with(|| self.1.cmp(&o.1))
    }
}

/// Lists of values, in order, like words in a dictionary (a shorter list
/// that is the start of a longer one comes first).
pub(crate) fn compare_values(a: &[Value], b: &[Value]) -> Ordering {
    for (x, y) in a.iter().zip(b) {
        let o = compare(x, y);
        if o.is_ne() {
            return o;
        }
    }
    a.len().cmp(&b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_of_values() {
        let vals = [Value::Null, Value::Bool(false), Value::Bool(true), Value::Int(-1), Value::Float(0.5), Value::Int(1), Value::from("A"), Value::from("a"), Value::Color(1)];
        for (i, a) in vals.iter().enumerate() {
            for (j, b) in vals.iter().enumerate() {
                assert_eq!(compare(a, b), i.cmp(&j), "{a:?} {b:?}");
            }
        }
        assert_eq!(compare(&Value::Int(2), &Value::Float(2.0)), Ordering::Equal);
    }

    #[test]
    fn kinds_accept() {
        assert_eq!(FieldKind::Float.accept(Value::Int(2)), Some(Value::Float(2.0)));
        assert_eq!(FieldKind::Int.accept(Value::from("x")), None);
        assert_eq!(FieldKind::Text.accept(Value::Null), Some(Value::Null));
        assert_eq!(FieldKind::Any.accept(Value::Atom(rf_core::Atom(3))), None);
    }
}
