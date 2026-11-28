//! The local database from C: a collection, writes from two threads, a
//! live query with its changes, a view in a context, and saving.
#![allow(non_snake_case)]
#![cfg(feature = "store")]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

fn s(t: &str) -> (*const c_char, usize) {
    (t.as_ptr() as *const c_char, t.len())
}

fn value_int(i: i64) -> RfValue {
    let mut v: RfValue = unsafe { std::mem::zeroed() };
    v.r#type = RF_VALUE_TYPE_INT;
    v.integer = i;
    v
}

fn value_str(t: &'static str) -> RfValue {
    let mut v: RfValue = unsafe { std::mem::zeroed() };
    v.r#type = RF_VALUE_TYPE_STRING;
    (v.string, v.stringLength) = s(t);
    v
}

fn field(name: &'static str, value: RfValue) -> RfField {
    let (n, l) = s(name);
    RfField { name: n, nameLength: l, value }
}

unsafe fn write(store: RfStore, writes: &[RfStoreWrite]) -> RfResult {
    let info = RfStoreWriteInfo { sType: RF_STRUCTURE_TYPE_STORE_WRITE_INFO, pNext: std::ptr::null(), pWrites: writes.as_ptr(), writeCount: writes.len() as u32, origin: 0 };
    unsafe { rfWriteStore(store, &info) }
}

fn put(id: i64, fields: &[RfField]) -> RfStoreWrite {
    let (c, cl) = s("tasks");
    RfStoreWrite { kind: RF_STORE_WRITE_PUT, collection: c, collectionLength: cl, key: value_int(id), pFields: fields.as_ptr(), fieldCount: fields.len() as u32 }
}

unsafe fn define(store: RfStore) {
    let fields = [
        RfStoreField { name: s("title").0, nameLength: 5, kind: RF_STORE_FIELD_KIND_TEXT },
        RfStoreField { name: s("rank").0, nameLength: 4, kind: RF_STORE_FIELD_KIND_INT },
    ];
    let indexes = [RfStoreIndex { fields: s("title").0, fieldsLength: 5, unique: 1 }];
    let (n, l) = s("tasks");
    let info = RfStoreCollectionInfo { sType: RF_STRUCTURE_TYPE_STORE_COLLECTION_INFO, pNext: std::ptr::null(), name: n, nameLength: l, pFields: fields.as_ptr(), fieldCount: 2, pIndexes: indexes.as_ptr(), indexCount: 1 };
    assert_eq!(unsafe { rfDefineStoreCollection(store, &info) }, RF_SUCCESS);
}

unsafe fn text_of(q: RfStoreQuery, row: u32, name: &str) -> String {
    let mut v: RfValue = unsafe { std::mem::zeroed() };
    let (p, l) = s(name);
    assert_eq!(unsafe { rfGetStoreValue(q, row, p, l, &mut v) }, RF_SUCCESS);
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(v.string as *const u8, v.stringLength) }).into_owned()
}

#[test]
fn a_store_from_c() {
    unsafe {
        let dir = std::env::var_os("RF_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join(format!("rf-capi-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.to_string_lossy().into_owned();
        let info = RfStoreInfo { sType: RF_STRUCTURE_TYPE_STORE_INFO, pNext: std::ptr::null(), backend: RF_STORE_BACKEND_LOG, path: path.as_ptr() as *const c_char, pathLength: path.len() };
        let mut store: RfStore = std::ptr::null_mut();
        assert_eq!(rfCreateStore(&info, &mut store), RF_SUCCESS);
        define(store);

        // a live query, sorted by rank
        let sort = [RfStoreSortKey { field: s("rank").0, fieldLength: 4, descending: 0 }];
        let qi = RfStoreQueryInfo {
            sType: RF_STRUCTURE_TYPE_STORE_QUERY_INFO,
            pNext: std::ptr::null(),
            collection: s("tasks").0,
            collectionLength: 5,
            pConditions: std::ptr::null(),
            conditionCount: 0,
            text: std::ptr::null(),
            textLength: 0,
            textFields: std::ptr::null(),
            textFieldsLength: 0,
            pSortKeys: sort.as_ptr(),
            sortKeyCount: 1,
            offset: 0,
            limit: 0,
        };
        let mut q: RfStoreQuery = std::ptr::null_mut();
        assert_eq!(rfCreateStoreQuery(store, &qi, &mut q), RF_SUCCESS);

        // a write on the owner thread is applied at once
        let a = [field("title", value_str("b")), field("rank", value_int(2))];
        let b = [field("title", value_str("a")), field("rank", value_int(1))];
        assert_eq!(write(store, &[put(1, &a), put(2, &b)]), RF_SUCCESS);
        assert_eq!(text_of(q, 0, "title"), "a");
        // a unique title twice: nothing of the transaction stays
        let dup = [field("title", value_str("a"))];
        assert_eq!(write(store, &[put(3, &dup)]), RF_ERROR_INVALID_ARGUMENT);

        // from another thread: queued until rfApplyStore
        let store_addr = store as usize;
        std::thread::spawn(move || {
            let c = [field("title", value_str("first")), field("rank", value_int(0))];
            assert_eq!(write(store_addr as RfStore, &[put(9, &c)]), RF_QUEUED);
        })
        .join()
        .unwrap();
        let mut state: RfStoreQueryState = std::mem::zeroed();
        assert_eq!(rfGetStoreQueryState(q, &mut state), RF_SUCCESS);
        assert_eq!(state.rowCount, 2);
        let mut applied: RfStoreApplyResult = std::mem::zeroed();
        assert_eq!(rfApplyStore(store, &mut applied), RF_SUCCESS);
        assert_eq!(applied.committed, 1);
        assert_eq!(text_of(q, 0, "title"), "first");

        // the changes: two inserts, then one more at the top
        let mut count = 0u32;
        assert_eq!(rfEnumerateStoreChanges(q, &mut count, std::ptr::null_mut()), RF_SUCCESS);
        assert_eq!(count, 3);
        let mut changes: Vec<RfStoreChange> = vec![std::mem::zeroed(); 3];
        assert_eq!(rfEnumerateStoreChanges(q, &mut count, changes.as_mut_ptr()), RF_SUCCESS);
        assert_eq!(changes.iter().map(|c| (c.kind, c.index, c.key.integer)).collect::<Vec<_>>(), [(RF_STORE_CHANGE_INSERT, 0, 1), (RF_STORE_CHANGE_INSERT, 0, 2), (RF_STORE_CHANGE_INSERT, 0, 9)]);

        // a view in a context: the list follows at rfUpdate
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 0 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        let markup = r#"<box id="list"><repeat each={tasks}><text text={item.title}/></repeat></box>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        let vi = RfStoreViewInfo { sType: RF_STRUCTURE_TYPE_STORE_VIEW_INFO, pNext: std::ptr::null(), kind: RF_STORE_VIEW_LIST, node: 0, path: s("tasks").0, pathLength: 5, fields: std::ptr::null(), fieldsLength: 0 };
        assert_eq!(rfBindStoreQuery(ctx, q, &vi), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 300.0, 200.0), RF_SUCCESS);
        let content = |ctx: RfContext| {
            let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
            assert_eq!(rfGetTextContent(ctx, root, &mut p, &mut n), RF_SUCCESS);
            String::from_utf8_lossy(std::slice::from_raw_parts(p as *const u8, n)).into_owned()
        };
        assert_eq!(content(ctx), "first a b");
        let c = [field("title", value_str("renamed"))];
        let (col, cl) = s("tasks");
        let patch = RfStoreWrite { kind: RF_STORE_WRITE_PATCH, collection: col, collectionLength: cl, key: value_int(9), pFields: c.as_ptr(), fieldCount: 1 };
        assert_eq!(write(store, &[patch]), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 300.0, 200.0), RF_SUCCESS);
        assert_eq!(content(ctx), "renamed a b");

        assert_eq!(rfDestroyStoreQuery(q), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 300.0, 200.0), RF_SUCCESS);
        assert_eq!(rfFlushStore(store), RF_SUCCESS);
        assert_eq!(rfDestroyStore(store), RF_SUCCESS);

        // saved: a new store reads it back
        let mut again: RfStore = std::ptr::null_mut();
        assert_eq!(rfCreateStore(&info, &mut again), RF_SUCCESS);
        define(again);
        let mut q2: RfStoreQuery = std::ptr::null_mut();
        assert_eq!(rfCreateStoreQuery(again, &qi, &mut q2), RF_SUCCESS);
        assert_eq!(text_of(q2, 0, "title"), "renamed");
        assert_eq!(rfGetStoreQueryState(q2, &mut state), RF_SUCCESS);
        assert_eq!(state.rowCount, 3);
        assert_eq!(rfDestroyStoreQuery(q2), RF_SUCCESS);
        assert_eq!(rfDestroyStore(again), RF_SUCCESS);
        rfDestroyContext(ctx);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
