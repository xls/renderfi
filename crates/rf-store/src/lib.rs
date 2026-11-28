//! rf-store: a local database for renderfi apps.
//!
//! The pattern it is made for: the UI reads a local store; REST calls,
//! sockets and files feed it from other threads; the UI hears exactly what
//! changed, when it is ready.
//!
//! - **Collections** of records with a key and typed fields ([`Schema`]),
//!   with unique and non-unique indexes over one or more fields.
//! - **Queries** ([`Query`]): a filter (compare, in, text match, and, or,
//!   not), sort keys, offset and limit. [`Store::select`] runs one once.
//! - **Live queries** ([`Store::live`]): the store keeps the result up to
//!   date. A write costs what it changed (a filter test and a sorted
//!   insert per changed record), never a new query, and subscribers get
//!   the exact rows inserted, removed, moved and changed ([`Diff`]).
//! - **Transactions** ([`Transaction`]) apply as a whole or not at all.
//!   The UI thread commits directly; other threads send them through a
//!   [`Writer`], and [`Store::apply`] applies them once per frame, so a
//!   frame never shows half a transaction. Each commit gives a
//!   [`ChangeSet`] that can be undone and redone.
//! - **Views** (features `ui`, `widgets`, `charts`): a live query fills a
//!   `<repeat>` list, a data grid, a tree view or a chart series, and
//!   later changes touch only the rows that changed ([`view`]).
//! - **Persistence** ([`Backend`]): an append log with snapshots
//!   ([`LogBackend`], crash safe), SQLite through the system's library
//!   (feature `sqlite`), IndexedDB on the web. Data stays on the device:
//!   there is no network code here.
//!
//! ```
//! use rf_store::{FieldKind, Filter, Query, Schema, Store, Diff};
//! let mut store = Store::new();
//! store.define(Schema::new("todos").field("title", FieldKind::Text).field("done", FieldKind::Bool)).unwrap();
//! let open = store.live(&Query::new("todos").filter(Filter::eq("done", false)).sort("title")).unwrap();
//! let mut changes = open.subscribe();
//! store.write(|tx| {
//!     tx.put("todos", 1, [("title", "Milk".into()), ("done", false.into())]);
//!     tx.put("todos", 2, [("title", "Bread".into()), ("done", true.into())]);
//! }).unwrap();
//! assert_eq!(open.len(), 1);
//! assert!(matches!(changes.take()[..], [Diff::Insert { index: 0, .. }]));
//! ```

mod codec;
mod live;
mod model;
mod ordered;
pub mod persist;
mod query;
mod store;
mod table;
#[cfg(feature = "ui")]
pub mod view;

pub use live::{Diff, LiveQuery, Rows, Subscription};
pub use model::{FieldId, FieldKind, IndexDef, Key, Record, Schema, compare};
pub use persist::{Backend, LogBackend, SaveOp};
pub use query::{Cmp, Filter, Order, Query};
pub use rf_core::Value;
pub use store::{Applied, Change, ChangeSet, Op, Origin, Store, Transaction, Writer};

use std::fmt;
use std::sync::Arc;

/// Why a write, a query or saving failed.
#[derive(Clone, Debug, PartialEq)]
pub enum StoreError {
    /// No collection has this name.
    UnknownCollection(Arc<str>),
    /// The collection has no field of this name: (collection, field).
    UnknownField(Arc<str>, Arc<str>),
    /// A patch of a record that does not exist: (collection, key).
    NotFound(Arc<str>, Key),
    /// A write would give two records the same values in a unique index.
    Unique { collection: Arc<str>, fields: String, key: Key, other: Key },
    /// A value does not fit its field.
    Type { collection: Arc<str>, field: Arc<str>, want: &'static str, got: &'static str },
    /// A schema or an argument that cannot be used.
    Invalid(String),
    /// A file could not be read or written.
    Io(String),
    /// Saved data is damaged (not a cut-off end, which is repaired).
    Corrupt(String),
    /// Not on this system (no libsqlite3, not on this platform).
    Unsupported(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::UnknownCollection(c) => write!(f, "no collection '{c}'"),
            StoreError::UnknownField(c, n) => write!(f, "the collection '{c}' has no field '{n}'"),
            StoreError::NotFound(c, k) => write!(f, "'{c}' has no record '{k}'"),
            StoreError::Unique { collection, fields, key, other } => write!(f, "'{collection}': record '{key}' has the same {fields} as record '{other}' (a unique index)"),
            StoreError::Type { collection, field, want, got } => write!(f, "'{collection}.{field}' holds {want}, not {got}"),
            StoreError::Invalid(s) | StoreError::Io(s) | StoreError::Corrupt(s) | StoreError::Unsupported(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for StoreError {}
