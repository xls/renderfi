//! The code of docs/guide/data-store.md, as one program that runs
//! headless: `cargo run --release -p rf-store --example guide_store`.

use renderfi::Ui;
use rf_store::view::{GridView, ListView};
use rf_store::{ChangeSet, Diff, FieldKind, Filter, LogBackend, Origin, Query, Schema, Store, Transaction};
use rf_widgets::Widgets;
use rf_widgets::datagrid::Column;

// region: define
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
// endregion

// region: write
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
// endregion

// region: live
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
// endregion

// region: threads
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
// endregion

// region: undo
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
// endregion

// region: views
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
// endregion

fn main() {
    let dir = std::env::var_os("RF_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join(format!("rf-store-guide-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut store = open_store(&dir);
    add_some(&mut store);
    follow(&mut store);
    from_a_thread(&mut store);
    undo_redo(&mut store);
    let mut ui = Ui::new();
    rf_widgets::register(&mut ui).unwrap();
    let root = ui.load_markup(r#"<box style="flex-direction: column"><repeat each={todos}><text text={item.title}/></repeat><data-grid id="grid" style="height: 300"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let _widgets = Widgets::new(&mut ui).unwrap();
    let (mut list, mut grid) = show(&mut store, &mut ui);
    frame(&mut store, &mut ui, &mut list, &mut grid);
    store.flush().unwrap();
    drop(store);
    // a new start reads everything back
    let store = open_store(&dir);
    println!("{} todos after a restart", store.count("todos"));
    let _ = std::fs::remove_dir_all(&dir);
}
