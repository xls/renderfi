//! Query results into an rf-store collection, for an app whose screens
//! read a local store (live queries, the data grid, sorting and filters
//! in the store) and whose server data comes through rf-query.

use renderfi::{Ui, Value};
use rf_query::{Query, QueryClient, QueryResult, query_key};
use rf_store::{FieldKind, Key, Schema, Store};
use rf_util::Json;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

// region: to-store
/// A `show` function for a query: each new result puts its items into a
/// collection of the store, with the fields the collection has, and takes
/// out the records that are not in the result any more. `items` names the
/// array in the data ("" for data that is the array; for an infinite query
/// the field of each page). The writes go through the store's `Writer`, so
/// they apply at the next `store.apply()`, as one transaction.
fn to_store(writer: rf_store::Writer, collection: &str, fields: &[&str], items: &str) -> impl Fn(&mut Ui, &str, &QueryResult) + 'static {
    let (collection, items) = (collection.to_string(), items.to_string());
    let fields: Vec<String> = fields.iter().map(|f| f.to_string()).collect();
    let written: RefCell<HashSet<Key>> = RefCell::default();
    move |_ui, _path, result| {
        let Some(data) = &result.data else { return };
        let pages: Vec<&Json> = if data.get("pages").is_null() { vec![data] } else { data.get("pages").items().iter().collect() };
        let rows: Vec<&Json> = pages.iter().flat_map(|p| if items.is_empty() { p.items() } else { p.get(&items).items() }).collect();
        let mut now = HashSet::new();
        writer.write(|tx| {
            for row in &rows {
                let key = match row.get("id") {
                    Json::Int(i) => Key::Int(*i),
                    Json::Str(s) => Key::from(s.as_str()),
                    _ => continue,
                };
                let values: Vec<(&str, Value)> = fields.iter().map(|f| (f.as_str(), rf_query::bind::value_of(row.get(f)))).collect();
                tx.put(&collection, key.clone(), values);
                now.insert(key);
            }
            for gone in written.borrow().difference(&now) {
                tx.delete(&collection, gone.clone());
            }
        });
        *written.borrow_mut() = now;
    }
}

#[test]
fn a_query_fills_a_store_collection() {
    let mut store = Store::new();
    store.define(Schema::new("todos").field("title", FieldKind::Text).field("done", FieldKind::Bool)).unwrap();
    let open = store.live(&rf_store::Query::new("todos").filter(rf_store::Filter::eq("done", false)).sort("title")).unwrap();
    let server = Rc::new(RefCell::new(Json::parse(r#"[{"id": 1, "title": "Milk", "done": false}, {"id": 2, "title": "Bread", "done": true}, {"id": 3, "title": "Eggs", "done": false}]"#).unwrap()));
    let s = server.clone();
    let todos = Query::new(query_key!["todos"], move |_| {
        let answer = s.borrow().clone();
        async move { Ok(answer) }
    })
    .show(to_store(store.writer(), "todos", &["title", "done"], ""));
    let mut ui = Ui::new();
    ui.set_time(0.0);
    let mut client = QueryClient::new();
    client.use_query("todos", todos);
    // the app's loop: the client's poll, then the store's apply
    client.settle(&mut ui);
    store.apply();
    assert_eq!(open.len(), 2);
    // the status signals are written as always; the data is in the store
    assert_eq!(ui.data("todos.isSuccess"), Some(&Value::Bool(true)));
    assert_eq!(ui.data("todos.data"), None);
    // the server changes: a refetch puts, patches and takes out records
    *server.borrow_mut() = Json::parse(r#"[{"id": 1, "title": "Milk", "done": true}, {"id": 4, "title": "Tea", "done": false}]"#).unwrap();
    client.invalidate_queries(query_key!["todos"]);
    client.settle(&mut ui);
    store.apply();
    assert_eq!(store.count("todos"), 2);
    let title = store.field("todos", "title").unwrap();
    assert_eq!(open.read().iter().map(|r| r.text(title).to_string()).collect::<Vec<_>>(), ["Tea"]);
    assert!(store.get("todos", &Key::Int(3)).is_none());
}
// endregion
