# The data store (`rf-store`)

Web apps often work like this: the UI reads a local database, REST calls feed that database in the background, and the UI hears when new data is ready. `rf-store` is that database for renderfi apps. It is an optional crate: the core does not depend on it.

- **Collections** of records. A record has a key (an integer or a string) and typed fields (bool, int, float, text, color).
- **Indexes** over one field or several (compound), unique or not.
- **Queries**: a filter (compare, in, empty, text match, and, or, not), sort keys, offset and limit.
- **Live queries**: the store keeps the result up to date. A write costs what it changed, never a new query, and each subscriber gets the exact rows that were inserted, removed, moved or changed.
- **Transactions** apply as a whole or not at all, from the UI thread at once or from any other thread once per frame. Each commit gives a change set that can be undone.
- **Views**: a live query fills a `<repeat>` list, a data grid, a tree view or a chart series, and later changes touch only the rows that changed.
- **Persistence**: an append log with snapshots (crash safe), SQLite through the system's library, IndexedDB on the web. Data stays on the device: `rf-store` has no network code.

```toml
[dependencies]
rf-store = { path = "path/to/renderfi/crates/rf-store" }
```

The default features are `widgets` (views for `<repeat>`, the data grid and the tree view), `charts` (chart series) and `sqlite`. A program that needs only the database (a tool, a test) turns the defaults off; then `rf-store` needs only `rf-core`.

The code on this page is `crates/rf-store/examples/guide_store.rs`. The complete app with a fake server is `examples/store_sync` (`cargo run --release -p store-sync`).

## Collections and saving

A schema names the fields and the indexes. Define every collection before you attach a backend: the backend loads the saved records into them.

```rust
// from: crates/rf-store/examples/guide_store.rs#define
fn open_store(dir: &std::path::Path) -> Store {
    let mut store = Store::new();
    store
        .define(
            Schema::new("todos")
                .field("title", FieldKind::Text)
                .field("done", FieldKind::Bool)
                .field("order", FieldKind::Int)
                .index(&["done", "order"]) // a compound index
                .unique(&["title"]),
        )
        .expect("a valid schema");
    // load what was saved, and save from now on (crash safe)
    store.attach(Box::new(LogBackend::new(dir))).expect("the folder can be used");
    store
}
```

A schema can change between versions of your app. Saved fields that are not in the schema any more are dropped when the store loads, and new fields start empty.

## Writing

A transaction is a list of writes: `put` (add or replace a record), `patch` (change some fields), `delete` and `restore` (make a record exactly as given, for undo). If one write fails (a unique index, a value that does not fit its field, a patch of a missing record), nothing of the transaction stays.

```rust
// from: crates/rf-store/examples/guide_store.rs#write
fn add_some(store: &mut Store) {
    // a transaction: all of it or nothing
    store
        .write(|tx| {
            tx.put("todos", 1, [("title", "Buy milk".into()), ("done", false.into()), ("order", 1.into())]);
            tx.put("todos", 2, [("title", "Call Ann".into()), ("done", true.into()), ("order", 2.into())]);
            tx.put("todos", 3, [("title", "Fix the bike".into()), ("done", false.into()), ("order", 3.into())]);
        })
        .expect("no unique title twice");
    // a write that breaks the unique index changes nothing
    let err = store.write(|tx| {
        tx.patch("todos", 3, [("order", 0.into())]);
        tx.put("todos", 4, [("title", "Buy milk".into())]);
    });
    assert!(err.is_err());
}
```

Records never change in place. A write makes a new record (`Arc<Record>`), so whoever holds the old one keeps a whole, consistent record.

## Live queries

`Store::live` runs a query once and then keeps its result. A subscription gets the changes as a list of diffs. Apply them in order, like edits of an array: `Insert` is `rows.insert(index, record)`, `Remove` is `rows.remove(index)`, `Move` is a remove and an insert, `Update` is a record with other values in the same place, and `Reset` means "read it all again" (after another sort or window).

```rust
// from: crates/rf-store/examples/guide_store.rs#live
fn follow(store: &mut Store) {
    let open = store.live(&Query::new("todos").filter(Filter::eq("done", false)).sort("order")).unwrap();
    let mut changes = open.subscribe();
    store
        .write(|tx| {
            tx.patch("todos", 1, [("done", true.into())]); // leaves the result
            tx.patch("todos", 3, [("title", "Fix the bike today".into())]); // changes in place
        })
        .unwrap();
    for d in changes.take() {
        match d {
            Diff::Insert { index, record } => println!("insert {index}: {:?}", record.key()),
            Diff::Remove { index, .. } => println!("remove {index}"),
            Diff::Move { from, to, .. } => println!("move {from} -> {to}"),
            Diff::Update { index, .. } => println!("update {index}"),
            Diff::Reset => println!("read it all again"),
        }
    }
    assert_eq!(open.len(), 1);
}
```

What a write costs a live query: one filter test of the changed record and, if it is in the result, one sorted insert or remove. The result is kept in chunks of at most 512 records, so an insert moves a few hundred pointers, not the whole list. With an offset and a limit (a page), the diffs are of the page: a record that comes in before the page pushes one row in at the top and one out at the bottom.

A query without subscribers records no diffs. A live query lives while you hold a clone of it; the store drops it at the next `apply` after the last clone is gone.

`Store::select` runs a query once. When the filter asks for equal values in the first fields of an index, the index finds the records; otherwise every record is tested.

Text match (`Filter::text(&["title", "notes"], "buy mi")`) finds records where every word is in one of the fields, in any case.

## Threads

The store belongs to one thread, the UI thread. Other threads send transactions through a `Writer`. `Store::apply`, called once per frame, applies them in order, each as a whole: a frame never shows half a transaction.

```rust
// from: crates/rf-store/examples/guide_store.rs#threads
fn from_a_thread(store: &mut Store) {
    // wake the UI loop when a transaction comes (with rf-app: platform.waker())
    store.set_waker(|| {});
    let writer = store.writer(); // Clone + Send
    std::thread::spawn(move || {
        // the "network thread": parse a server answer, send one transaction
        let mut tx = Transaction::with_origin(Origin::REMOTE);
        tx.put("todos", 10, [("title", "From the server".into()), ("done", false.into()), ("order", 10.into())]);
        writer.submit(tx);
    })
    .join()
    .unwrap();
    // once per frame, on the UI thread: the queued transactions, in order
    let applied = store.apply();
    assert_eq!(applied.committed, 1);
}
```

A transaction has an `Origin`: `LOCAL` (the user), `REMOTE` (a server), `UNDO`, `LOAD` (read from disk), or your own numbers from 100 on. The store does not use it; observers do. `Store::observe` calls a function with every committed change set: an outbox sends only `LOCAL` changes to the server, an undo stack keeps them.

## Undo

A commit returns a `ChangeSet`: every record before and after. `undo()` and `redo()` make the transactions that go back and forth.

```rust
// from: crates/rf-store/examples/guide_store.rs#undo
fn undo_redo(store: &mut Store) {
    let mut undo: Vec<ChangeSet> = Vec::new();
    let cs = store.write(|tx| {
        tx.delete("todos", 2);
    });
    undo.push(cs.unwrap());
    // undo: put every record back as it was
    let last = undo.pop().unwrap();
    store.commit(last.undo()).unwrap();
    assert!(store.get("todos", &2.into()).is_some());
}
```

## Views

A view subscribes to a live query and follows it. Call its `sync` once per frame, after `Store::apply`.

- `ListView` fills a data list for `<repeat each={path}>`. A row's key is the record key, its fields are the record's fields (`{item.title}`). An insert builds one row, a remove destroys one, a move moves its nodes, and a changed field sets only the properties bound to it. The other rows are not touched (renderfi's `Ui::splice_list` and `Ui::move_list_row`).
- `GridView` makes the live query the source of a data grid. Nothing is copied: the grid asks for the cells it paints. A change of rows out of view costs no paint (`datagrid::refresh_rows`). An edit in a cell becomes a patch of the record; a click on a header sorts the query.
- `RecordView` keeps the first row of a query in a record signal: the field `title` is the signal `<path>.title`, so a detail panel shows it with `{selected.title}`. A change writes only the fields that differ. (C: `RF_STORE_VIEW_RECORD`.)
- A list view writes a list signal and a record view writes a record signal, so [expressions](state.md#expressions) over them need no code: `{count(todos, "done")} of {len(todos)} done`, `<show when={len(todos) == 0}>`.
- `TreeView` fills a tree view: a parent field gives the tree, siblings are in the query's order.
- `ChartView` fills one series of a chart from an x and a y field. A changed y costs O(log n) (`Series::set_y`), new points at the end are appended.

```rust
// from: crates/rf-store/examples/guide_store.rs#views
fn show(store: &mut Store, ui: &mut Ui) -> (ListView, GridView) {
    // <repeat each={todos}><text text={item.title}/></repeat>
    let open = store.live(&Query::new("todos").filter(Filter::eq("done", false)).sort("order")).unwrap();
    let list = ListView::new(ui, &open, "todos");
    // a data grid that reads the query itself: edits become patches,
    // a header click sorts the query
    let all = store.live(&Query::new("todos").sort("order")).unwrap();
    let grid_node = ui.find("grid").unwrap();
    let grid = GridView::new(ui, grid_node, &all, store.writer(), vec![("title", Column::text("Title").width(200.0)), ("done", Column::bool("Done")), ("order", Column::number("Order", 0))]).unwrap();
    (list, grid)
}

fn frame(store: &mut Store, ui: &mut Ui, list: &mut ListView, grid: &mut GridView) {
    store.apply(); // other threads' writes
    list.sync(ui); // only the rows that changed
    grid.sync(ui); // a paint only when a changed row is in view
    ui.update(800.0, 600.0);
}
```

## Persistence

`Store::attach` takes a `Backend`. Saving runs on its own thread, so a commit never waits for a disk. The thread makes the writes durable (fsync) whenever it has nothing else to do, so a burst of commits costs one fsync. `Store::flush` waits until everything committed is on disk.

| Backend | Where | Notes |
|---|---|---|
| `LogBackend::new(dir)` | `dir/store.log` and `dir/store.snap` | the default for native apps; crash safe; compacts by itself |
| `persist::SqliteBackend::new(file)` | an SQLite file | the system's libsqlite3, opened at run time (feature `sqlite`); `SqliteBackend::available()` says if it is there |
| `persist::IndexedDbBackend::new(name)` | the page's IndexedDB | the web; records arrive at a later `apply` |

How the log is crash safe:

- One committed transaction is one frame at the end of the log: its length, a CRC-32 and the bytes. A crash can leave the last frame cut or half written. Opening reads frames up to the first one whose length or CRC is wrong and cuts the log there. So the store always comes back as it was after some transaction, never in the middle of one.
- Compaction writes all records to `store.snap.tmp`, syncs it, renames it over `store.snap` (a rename is atomic), then starts an empty log the same way. Both files carry a generation number, and a log of an older generation than the snapshot is skipped: a crash between the two steps loses nothing and applies nothing twice.
- The store compacts by itself when the log is bigger than 4 MB and twice the snapshot (`Store::compact` does it now).

The tests cut a log at random bytes and open it again: the store must equal its state after some whole transaction, and a longer log must never give an older state.

A backend is a small trait (`load`, `save`, `sync`, `compact`), so you can write your own.

## The sync pattern

`examples/store_sync` is an issue list with a fake server in the same process (slow answers, a rule that refuses titles with `!`, an offline switch, a teammate who changes issues). The UI only reads the store. The sync engine (`examples/store_sync/src/sync.rs`):

1. **Optimistic writes.** A change goes into the store at once, marked `pending`, together with an entry in an `outbox` collection, in one transaction. The list shows it in the same frame.
2. **The outbox** is sent in order, one request at a time. It is part of the store, so changes made offline are still there after a restart.
3. **Rollback.** When the server refuses a change, the record goes back to the copy the outbox entry kept, and the app shows why.
4. **Offline.** When the network fails, the entry stays, and the engine tries again later, waiting longer each time.
5. **Refresh.** Every few seconds the engine asks the server what changed since the last version it saw and merges it, skipping records that have local changes on the way.

## From C and other languages

The C API has the same parts (feature `store`, `RF_FEATURE_STORE_BIT`): `rfCreateStore` with an `RfStoreInfo` (the backend and its path), `rfDefineStoreCollection`, `rfWriteStore` (any thread; queued off the owner thread), `rfApplyStore` once per frame, `rfCreateStoreQuery` with an `RfStoreQueryInfo` (conditions, a text match, sort keys, offset, limit), `rfGetStoreValue`, `rfEnumerateStoreChanges` (the diffs), and `rfBindStoreQuery`, which shows a query in a list, a data grid or a tree view of a context; `rfUpdate` then follows the query. C++, Python, Swift and AngelScript get the same functions from the generator.

## Performance

`cargo run --release -p rf-store --example store_bench`: 100 000 records, a live query (a filter and a sort) shown in a data grid, and frames that change 0.1 %, 1 % and 10 % of the records from another thread. The numbers are in `docs/perf-log.md`. The cost of a frame grows with the number of changed records, not with the size of the store.
