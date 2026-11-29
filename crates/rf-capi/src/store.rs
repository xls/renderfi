//! The local database (rf-store) for C: stores, transactions, live queries
//! and their views in a context.

use crate::generated::*;
use crate::native::write_array;
use crate::{CContext, empty_value, fail, guard, owner_ui, str_arg, value_from_c, value_to_c};
#[cfg(feature = "widgets")]
use renderfi::NodeId;
use renderfi::{Ui, Value};
use rf_store::persist::LogBackend;
use rf_store::view::ListView;
use rf_store::{Backend, Cmp, FieldKind, Filter, Key, LiveQuery, Op, Order, Origin, Query, Record, Schema, Store, StoreError, Subscription, Transaction, Writer};
use std::cell::UnsafeCell;
use std::sync::{Arc, Weak};
use std::thread::ThreadId;

const STORE_MAGIC: u64 = 0x7266_7374_6f72_6531; // "rfstore1"
const QUERY_MAGIC: u64 = 0x7266_7175_6572_7931; // "rfquery1"

struct CStore {
    magic: u64,
    owner: ThreadId,
    /// Other threads only use `writer`.
    writer: Writer,
    store: UnsafeCell<Store>,
    /// The backend, until the first use after the collections are defined.
    backend: UnsafeCell<Option<Box<dyn Backend>>>,
}

struct CQuery {
    magic: u64,
    store: *const CStore,
    live: LiveQuery,
    /// The diffs for rfEnumerateStoreChanges.
    sub: UnsafeCell<Subscription>,
    /// Keeps the last value's string alive.
    last: UnsafeCell<Option<Arc<Record>>>,
    /// Keeps the keys of the last changes alive.
    keys: UnsafeCell<Vec<Key>>,
    /// The views of this query live while this does.
    alive: Arc<()>,
}

/// A query shown in a context (rfBindStoreQuery).
pub(crate) struct CView {
    alive: Weak<()>,
    view: View,
}

enum View {
    List(ListView),
    Record(rf_store::view::RecordView),
    #[cfg(feature = "widgets")]
    Grid(rf_store::view::GridView),
    #[cfg(feature = "widgets")]
    Tree(rf_store::view::TreeView),
}

pub(crate) type Views = Vec<CView>;

fn store_error(e: &StoreError) -> RfResult {
    let code = match e {
        StoreError::Io(_) | StoreError::Corrupt(_) => RF_ERROR_IO,
        StoreError::Unsupported(_) => RF_ERROR_FEATURE_NOT_PRESENT,
        _ => RF_ERROR_INVALID_ARGUMENT,
    };
    fail(code, e.to_string())
}

unsafe fn store_ref<'a>(s: RfStore) -> Option<&'a CStore> {
    let p = s as *const CStore;
    let r = unsafe { p.as_ref() }?;
    (r.magic == STORE_MAGIC).then_some(r)
}

/// The store, on its owner thread.
#[allow(clippy::mut_from_ref)]
unsafe fn owner_store<'a>(s: RfStore) -> Result<(&'a CStore, &'a mut Store), RfResult> {
    let c = unsafe { store_ref(s) }.ok_or(RF_ERROR_INVALID_HANDLE)?;
    if std::thread::current().id() != c.owner {
        return Err(RF_ERROR_WRONG_THREAD);
    }
    Ok((c, unsafe { &mut *c.store.get() }))
}

/// Attach the backend (and load) at the first use after the collections.
fn ready(c: &CStore, store: &mut Store) -> Result<(), RfResult> {
    if let Some(b) = unsafe { &mut *c.backend.get() }.take() {
        store.attach(b).map_err(|e| store_error(&e))?;
    }
    Ok(())
}

unsafe fn query_ref<'a>(q: RfStoreQuery) -> Result<&'a CQuery, RfResult> {
    let p = q as *const CQuery;
    let r = unsafe { p.as_ref() }.filter(|r| r.magic == QUERY_MAGIC).ok_or(RF_ERROR_INVALID_HANDLE)?;
    let s = unsafe { r.store.as_ref() }.filter(|s| s.magic == STORE_MAGIC).ok_or(RF_ERROR_INVALID_HANDLE)?;
    if std::thread::current().id() != s.owner {
        return Err(RF_ERROR_WRONG_THREAD);
    }
    Ok(r)
}

fn text<'a>(p: *const std::ffi::c_char, len: usize, what: &str) -> Result<&'a str, RfResult> {
    unsafe { str_arg(p, len) }.ok_or_else(|| fail(RF_ERROR_INVALID_ARGUMENT, format!("{what} must be UTF-8")))
}

/// Comma separated names, without spaces around them.
fn names(list: &str) -> Vec<&str> {
    list.split(',').map(str::trim).filter(|s| !s.is_empty()).collect()
}

fn slice<'a, T>(p: *const T, n: u32) -> Result<&'a [T], RfResult> {
    if n == 0 {
        return Ok(&[]);
    }
    if p.is_null() {
        return Err(fail(RF_ERROR_INVALID_ARGUMENT, "an array is NULL but its count is not 0"));
    }
    Ok(unsafe { std::slice::from_raw_parts(p, n as usize) })
}

fn key_from_c(v: &RfValue) -> Result<Key, RfResult> {
    value_from_c(v).as_ref().and_then(Key::from_value).ok_or_else(|| fail(RF_ERROR_INVALID_ARGUMENT, "a record key must be an INT or a STRING"))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateStore(pInfo: *const RfStoreInfo, pStore: *mut RfStore) -> RfResult {
    guard(|| {
        let (Some(info), false) = (unsafe { pInfo.as_ref() }, pStore.is_null()) else { return RF_ERROR_INVALID_ARGUMENT };
        if info.sType != RF_STRUCTURE_TYPE_STORE_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateStore: sType must be RF_STRUCTURE_TYPE_STORE_INFO");
        }
        let path = match text(info.path, info.pathLength, "the path") {
            Ok(p) => p,
            Err(r) => return r,
        };
        let backend: Option<Box<dyn Backend>> = match info.backend {
            RF_STORE_BACKEND_MEMORY => None,
            RF_STORE_BACKEND_LOG => Some(Box::new(LogBackend::new(path))),
            RF_STORE_BACKEND_SQLITE => {
                if !rf_store::persist::SqliteBackend::available() {
                    return fail(RF_ERROR_FEATURE_NOT_PRESENT, "rfCreateStore: this system has no libsqlite3");
                }
                Some(Box::new(rf_store::persist::SqliteBackend::new(path)))
            }
            RF_STORE_BACKEND_INDEXED_DB => return fail(RF_ERROR_FEATURE_NOT_PRESENT, "rfCreateStore: IndexedDB is only on the web"),
            _ => return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateStore: unknown backend"),
        };
        if backend.is_some() && path.is_empty() {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateStore: a backend needs a path");
        }
        let store = Store::new();
        let c = Box::new(CStore { magic: STORE_MAGIC, owner: std::thread::current().id(), writer: store.writer(), store: UnsafeCell::new(store), backend: UnsafeCell::new(backend) });
        unsafe { *pStore = Box::into_raw(c) as RfStore };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyStore(store: RfStore) -> RfResult {
    guard(|| {
        let (c, s) = match unsafe { owner_store(store) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let r = s.detach();
        let mut b = unsafe { Box::from_raw(c as *const CStore as *mut CStore) };
        b.magic = 0;
        drop(b);
        match r {
            Ok(()) => RF_SUCCESS,
            Err(e) => store_error(&e),
        }
    })
}

fn schema(info: &RfStoreCollectionInfo) -> Result<Schema, RfResult> {
    let mut schema = Schema::new(text(info.name, info.nameLength, "the name")?);
    for f in slice(info.pFields, info.fieldCount)? {
        let kind = match f.kind {
            RF_STORE_FIELD_KIND_BOOL => FieldKind::Bool,
            RF_STORE_FIELD_KIND_INT => FieldKind::Int,
            RF_STORE_FIELD_KIND_FLOAT => FieldKind::Float,
            RF_STORE_FIELD_KIND_TEXT => FieldKind::Text,
            RF_STORE_FIELD_KIND_COLOR => FieldKind::Color,
            RF_STORE_FIELD_KIND_ANY => FieldKind::Any,
            _ => return Err(fail(RF_ERROR_INVALID_ARGUMENT, "unknown field kind")),
        };
        schema = schema.field(text(f.name, f.nameLength, "a field name")?, kind);
    }
    for ix in slice(info.pIndexes, info.indexCount)? {
        let fields = names(text(ix.fields, ix.fieldsLength, "index fields")?);
        schema = if ix.unique != 0 { schema.unique(&fields) } else { schema.index(&fields) };
    }
    Ok(schema)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDefineStoreCollection(store: RfStore, pInfo: *const RfStoreCollectionInfo) -> RfResult {
    guard(|| {
        let (_, s) = match unsafe { owner_store(store) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return RF_ERROR_INVALID_ARGUMENT };
        if info.sType != RF_STRUCTURE_TYPE_STORE_COLLECTION_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfDefineStoreCollection: sType must be RF_STRUCTURE_TYPE_STORE_COLLECTION_INFO");
        }
        let r = schema(info);
        match r {
            Ok(schema) => s.define(schema).map_or_else(|e| store_error(&e), |_| RF_SUCCESS),
            Err(r) => r,
        }
    })
}

fn transaction(info: &RfStoreWriteInfo) -> Result<Transaction, RfResult> {
    let mut tx = Transaction::with_origin(Origin(info.origin));
    for w in slice(info.pWrites, info.writeCount)? {
        let collection: Arc<str> = text(w.collection, w.collectionLength, "a collection name")?.into();
        let key = key_from_c(&w.key)?;
        let mut fields = Vec::new();
        for f in slice(w.pFields, w.fieldCount)? {
            let name = text(f.name, f.nameLength, "a field name")?;
            let v = value_from_c(&f.value).ok_or_else(|| fail(RF_ERROR_INVALID_ARGUMENT, format!("the value of '{name}' is not a value")))?;
            fields.push((Arc::from(name), v));
        }
        tx.ops.push(match w.kind {
            RF_STORE_WRITE_PUT => Op::Put { collection, key, fields },
            RF_STORE_WRITE_PATCH => Op::Patch { collection, key, fields },
            RF_STORE_WRITE_DELETE => Op::Delete { collection, key },
            _ => return Err(fail(RF_ERROR_INVALID_ARGUMENT, "unknown write kind")),
        });
    }
    Ok(tx)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWriteStore(store: RfStore, pInfo: *const RfStoreWriteInfo) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { store_ref(store) }) else { return RF_ERROR_INVALID_HANDLE };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return RF_ERROR_INVALID_ARGUMENT };
        if info.sType != RF_STRUCTURE_TYPE_STORE_WRITE_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfWriteStore: sType must be RF_STRUCTURE_TYPE_STORE_WRITE_INFO");
        }
        let tx = match transaction(info) {
            Ok(tx) => tx,
            Err(r) => return r,
        };
        if std::thread::current().id() != c.owner {
            c.writer.submit(tx);
            return RF_QUEUED;
        }
        let s = unsafe { &mut *c.store.get() };
        if let Err(r) = ready(c, s) {
            return r;
        }
        match s.commit(tx) {
            Ok(_) => RF_SUCCESS,
            Err(e) => store_error(&e),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfApplyStore(store: RfStore, pResult: *mut RfStoreApplyResult) -> RfResult {
    guard(|| {
        let (c, s) = match unsafe { owner_store(store) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if let Err(r) = ready(c, s) {
            return r;
        }
        let a = s.apply();
        if let Some(e) = a.errors.last() {
            store_error(e);
        }
        if let Some(out) = unsafe { pResult.as_mut() } {
            *out = RfStoreApplyResult { committed: a.committed as u32, changes: a.changes as u32, errors: a.errors.len() as u32 };
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFlushStore(store: RfStore) -> RfResult {
    guard(|| {
        let (c, s) = match unsafe { owner_store(store) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if let Err(r) = ready(c, s) {
            return r;
        }
        s.flush().map_or_else(|e| store_error(&e), |_| RF_SUCCESS)
    })
}

fn query(info: &RfStoreQueryInfo) -> Result<Query, RfResult> {
    let mut q = Query::new(text(info.collection, info.collectionLength, "the collection")?);
    for c in slice(info.pConditions, info.conditionCount)? {
        let field = text(c.field, c.fieldLength, "a field name")?;
        let v = value_from_c(&c.value).ok_or_else(|| fail(RF_ERROR_INVALID_ARGUMENT, "a condition's value is not a value"))?;
        let cmp = match c.compare {
            RF_STORE_COMPARE_EQUAL => Cmp::Eq,
            RF_STORE_COMPARE_NOT_EQUAL => Cmp::Ne,
            RF_STORE_COMPARE_LESS => Cmp::Lt,
            RF_STORE_COMPARE_LESS_OR_EQUAL => Cmp::Le,
            RF_STORE_COMPARE_GREATER => Cmp::Gt,
            RF_STORE_COMPARE_GREATER_OR_EQUAL => Cmp::Ge,
            RF_STORE_COMPARE_IS_NULL => {
                q = q.filter(Filter::IsNull(field.into()));
                continue;
            }
            _ => return Err(fail(RF_ERROR_INVALID_ARGUMENT, "unknown compare")),
        };
        q = q.filter(Filter::Field(field.into(), cmp, v));
    }
    let t = text(info.text, info.textLength, "the text")?;
    if !t.trim().is_empty() {
        let fields = names(text(info.textFields, info.textFieldsLength, "the text fields")?);
        q = q.filter(Filter::text(&fields, t));
    }
    for k in slice(info.pSortKeys, info.sortKeyCount)? {
        let f = text(k.field, k.fieldLength, "a sort field")?;
        q.sort.push((f.into(), if k.descending != 0 { Order::Descending } else { Order::Ascending }));
    }
    q.offset = info.offset as usize;
    q.limit = (info.limit != 0).then_some(info.limit as usize);
    Ok(q)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateStoreQuery(store: RfStore, pInfo: *const RfStoreQueryInfo, pQuery: *mut RfStoreQuery) -> RfResult {
    guard(|| {
        let (c, s) = match unsafe { owner_store(store) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(info), false) = (unsafe { pInfo.as_ref() }, pQuery.is_null()) else { return RF_ERROR_INVALID_ARGUMENT };
        if info.sType != RF_STRUCTURE_TYPE_STORE_QUERY_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateStoreQuery: sType must be RF_STRUCTURE_TYPE_STORE_QUERY_INFO");
        }
        if let Err(r) = ready(c, s) {
            return r;
        }
        let q = match query(info) {
            Ok(q) => q,
            Err(r) => return r,
        };
        let live = match s.live(&q) {
            Ok(l) => l,
            Err(e) => return store_error(&e),
        };
        let sub = UnsafeCell::new(live.subscribe());
        let cq = Box::new(CQuery { magic: QUERY_MAGIC, store: c, live, sub, last: UnsafeCell::new(None), keys: UnsafeCell::new(Vec::new()), alive: Arc::new(()) });
        unsafe { *pQuery = Box::into_raw(cq) as RfStoreQuery };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyStoreQuery(query: RfStoreQuery) -> RfResult {
    guard(|| {
        let q = match unsafe { query_ref(query) } {
            Ok(q) => q,
            Err(r) => return r,
        };
        let mut b = unsafe { Box::from_raw(q as *const CQuery as *mut CQuery) };
        b.magic = 0;
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetStoreQueryState(query: RfStoreQuery, pState: *mut RfStoreQueryState) -> RfResult {
    guard(|| {
        let q = match unsafe { query_ref(query) } {
            Ok(q) => q,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pState.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        let pending = unsafe { &*q.sub.get() }.pending_count();
        let rows = q.live.read();
        *out = RfStoreQueryState { rowCount: rows.len() as u32, total: rows.total() as u32, pendingChanges: pending as u32, version: 0 };
        drop(rows);
        out.version = q.live.version();
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetStoreValue(query: RfStoreQuery, row: u32, field: *const std::ffi::c_char, fieldLength: usize, pValue: *mut RfValue) -> RfResult {
    guard(|| {
        let q = match unsafe { query_ref(query) } {
            Ok(q) => q,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pValue.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        let name = match text(field, fieldLength, "the field") {
            Ok(n) => n,
            Err(r) => return r,
        };
        let Some(r) = q.live.get(row as usize) else { return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfGetStoreValue: no row {row}")) };
        let last = unsafe { &mut *q.last.get() };
        if name.is_empty() {
            *out = match r.key() {
                Key::Int(i) => value_to_c(&Value::Int(*i)),
                Key::Text(_) => empty_value(),
            };
            if let Key::Text(t) = r.key() {
                out.r#type = RF_VALUE_TYPE_STRING;
                out.string = t.as_ptr() as *const std::ffi::c_char;
                out.stringLength = t.len();
            }
            *last = Some(r);
            return RF_SUCCESS;
        }
        let Some(f) = q.live.field(name) else { return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfGetStoreValue: no field '{name}'")) };
        *out = value_to_c(r.get(f));
        *last = Some(r);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfEnumerateStoreChanges(query: RfStoreQuery, pCount: *mut u32, pChanges: *mut RfStoreChange) -> RfResult {
    guard(|| {
        let q = match unsafe { query_ref(query) } {
            Ok(q) => q,
            Err(r) => return r,
        };
        let sub = unsafe { &mut *q.sub.get() };
        let Some(count) = (unsafe { pCount.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        if pChanges.is_null() {
            *count = sub.pending_count() as u32;
            return RF_SUCCESS;
        }
        let diffs = sub.take_up_to(*count as usize);
        let more = sub.pending();
        let keys = unsafe { &mut *q.keys.get() };
        keys.clear();
        let changes: Vec<RfStoreChange> = diffs
            .into_iter()
            .map(|d| {
                use rf_store::Diff;
                let (kind, index, to, key) = match d {
                    Diff::Insert { index, record } => (RF_STORE_CHANGE_INSERT, index, index, Some(record.key().clone())),
                    Diff::Remove { index, record } => (RF_STORE_CHANGE_REMOVE, index, index, Some(record.key().clone())),
                    Diff::Move { from, to, record } => (RF_STORE_CHANGE_MOVE, from, to, Some(record.key().clone())),
                    Diff::Update { index, after, .. } => (RF_STORE_CHANGE_UPDATE, index, index, Some(after.key().clone())),
                    Diff::Reset => (RF_STORE_CHANGE_RESET, 0, 0, None),
                };
                if let Some(k) = key {
                    keys.push(k);
                }
                let key = match (kind != RF_STORE_CHANGE_RESET, keys.last()) {
                    (true, Some(Key::Int(i))) => value_to_c(&Value::Int(*i)),
                    (true, Some(Key::Text(t))) => {
                        let mut v = empty_value();
                        v.r#type = RF_VALUE_TYPE_STRING;
                        v.string = t.as_ptr() as *const std::ffi::c_char;
                        v.stringLength = t.len();
                        v
                    }
                    _ => empty_value(),
                };
                RfStoreChange { kind, index: index as u32, toIndex: to as u32, key }
            })
            .collect();
        let r = unsafe { write_array(changes.into_iter(), pCount, pChanges) };
        if more { RF_INCOMPLETE } else { r }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfBindStoreQuery(context: RfContext, query: RfStoreQuery, pInfo: *const RfStoreViewInfo) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let q = match unsafe { query_ref(query) } {
            Ok(q) => q,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return RF_ERROR_INVALID_ARGUMENT };
        if info.sType != RF_STRUCTURE_TYPE_STORE_VIEW_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfBindStoreQuery: sType must be RF_STRUCTURE_TYPE_STORE_VIEW_INFO");
        }
        let fields = match text(info.fields, info.fieldsLength, "the fields") {
            Ok(f) => names(f),
            Err(r) => return r,
        };
        #[cfg(not(feature = "widgets"))]
        let _ = &fields;
        let view = match info.kind {
            RF_STORE_VIEW_LIST => {
                let path = match text(info.path, info.pathLength, "the path") {
                    Ok(p) if !p.is_empty() => p,
                    Ok(_) => return fail(RF_ERROR_INVALID_ARGUMENT, "rfBindStoreQuery: a list needs a path"),
                    Err(r) => return r,
                };
                View::List(ListView::new(ui, &q.live, path))
            }
            RF_STORE_VIEW_RECORD => {
                let path = match text(info.path, info.pathLength, "the path") {
                    Ok(p) if !p.is_empty() => p,
                    Ok(_) => return fail(RF_ERROR_INVALID_ARGUMENT, "rfBindStoreQuery: a record needs a path"),
                    Err(r) => return r,
                };
                View::Record(rf_store::view::RecordView::new(ui, &q.live, path))
            }
            #[cfg(feature = "widgets")]
            RF_STORE_VIEW_DATA_GRID => {
                let writer = unsafe { &*q.store }.writer.clone();
                let columns = fields.iter().map(|f| (*f, rf_widgets::datagrid::Column::text(f))).collect();
                match rf_store::view::GridView::new(ui, NodeId(info.node), &q.live, writer, columns) {
                    Ok(v) => View::Grid(v),
                    Err(e) => return store_error(&e),
                }
            }
            #[cfg(feature = "widgets")]
            RF_STORE_VIEW_TREE_VIEW => {
                let Some(w) = (unsafe { &mut *c.widgets.get() }) else { return fail(RF_ERROR_INVALID_ARGUMENT, "the context has no widgets: call rfEnableWidgets first") };
                let Some(label) = fields.first() else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfBindStoreQuery: a tree view needs a label field") };
                match rf_store::view::TreeView::new(ui, w, NodeId(info.node), &q.live, label, fields.get(1).copied()) {
                    Ok(v) => View::Tree(v),
                    Err(e) => return store_error(&e),
                }
            }
            #[cfg(not(feature = "widgets"))]
            RF_STORE_VIEW_DATA_GRID | RF_STORE_VIEW_TREE_VIEW => return fail(RF_ERROR_FEATURE_NOT_PRESENT, "rfBindStoreQuery: this library has no widgets"),
            _ => return fail(RF_ERROR_INVALID_ARGUMENT, "rfBindStoreQuery: unknown view kind"),
        };
        unsafe { &mut *c.store_views.get() }.push(CView { alive: Arc::downgrade(&q.alive), view });
        RF_SUCCESS
    })
}

/// Before every update of a context: the views follow their queries.
pub(crate) fn sync_views(c: &CContext, ui: &mut Ui) {
    let views = unsafe { &mut *c.store_views.get() };
    if views.is_empty() {
        return;
    }
    views.retain(|v| v.alive.strong_count() > 0);
    for v in views.iter_mut() {
        match &mut v.view {
            View::List(l) => {
                l.sync(ui);
            }
            View::Record(r) => {
                r.sync(ui);
            }
            #[cfg(feature = "widgets")]
            View::Grid(g) => {
                g.sync(ui);
            }
            #[cfg(feature = "widgets")]
            View::Tree(t) => {
                if let Some(w) = unsafe { &mut *c.widgets.get() } {
                    t.sync(w);
                }
            }
        }
    }
}
