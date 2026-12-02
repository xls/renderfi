//! The `Signals` domain: the bindings of a node, edits of values through
//! the normal write path (with undo), the change log, and the marks on
//! the nodes that read a signal. In the same process (`Agent::call`) and
//! over a real socket.

use renderfi::{Mode, Value};
use rf_inspect::{Agent, Client, Endpoint, Json, METHODS, Server, ServerOptions};
use rf_testkit::TestApp;
use std::time::Duration;
use renderfi::time::Instant;

const MARKUP: &str = r##"<box id="root" style="flex-direction: column; gap: 6; padding: 10">
  <text id="total" class={["sum", big && "big"]}>Total: {cart.total}</text>
  <input id="name" text={bind form.name}/>
  <button id="add" on-click={cart.qty = cart.qty + 1}><text>Add</text></button>
  <repeat each={todos}><text class="todo">{item.title}</text></repeat>
</box>"##;

fn app() -> TestApp {
    let mut ui = TestApp::widgets_ui();
    ui.set_mode(Mode::Debug);
    let mut app = TestApp::with_widgets(ui, MARKUP, (400.0, 300.0));
    app.ui.set_data("cart.price", 5);
    app.ui.set_data("cart.qty", 2);
    app.ui.set_data("big", false);
    app.ui.set_computed("cart.total", "cart.price * cart.qty").unwrap();
    app.ui.set_data("form.name", "Ada");
    app.ui.set_list("todos", vec![renderfi::Row::new("a").with("title", "Milk")]);
    app.frame();
    app
}

fn obj(pairs: &[(&str, Json)]) -> Json {
    Json::obj(pairs.iter().cloned())
}

fn id(app: &TestApp, name: &str) -> Json {
    Json::Int(app.ui.find(name).unwrap().0 as i64)
}

fn text_of(app: &TestApp, name: &str) -> String {
    app.ui.text_content(app.ui.find(name).unwrap()).trim().to_string()
}

#[test]
fn the_methods_are_listed() {
    for m in ["Signals.getBindings", "Signals.getReaders", "Signals.setValue", "Signals.undo", "Signals.enable", "Signals.disable", "Signals.pauseLog", "Signals.clearLog", "Signals.getLog", "Overlay.highlightNodes"] {
        assert!(METHODS.iter().any(|(name, _, _)| *name == m), "{m} is not in METHODS");
    }
}

#[test]
fn a_node_shows_its_bindings_and_handlers() {
    let mut app = app();
    let mut agent = Agent::new("signals-test");
    let params = obj(&[("nodeId", id(&app, "total"))]);
    let total = agent.call(&mut app.ui, "Signals.getBindings", &params).unwrap();
    let list = total.get("bindings").items();
    assert_eq!(list.len(), 2, "{total}");
    let class = &list[0];
    assert_eq!((class.get("property").as_str(), class.get("kind").as_str(), class.get("expression").as_str(), class.get("value").as_str()), (Some("class"), Some("expression"), Some(r#"["sum", big && "big"]"#), Some("sum")));
    assert_eq!(class.get("line").as_u64(), Some(2));
    let text = &list[1];
    assert_eq!((text.get("kind").as_str(), text.get("expression").as_str(), text.get("value").as_str()), (Some("text"), Some("Total: {cart.total}"), Some("Total: 10")));
    assert_eq!(text.get("reads").items(), [Json::from("cart.total")]);

    let params = obj(&[("nodeId", id(&app, "name"))]);
    let name = agent.call(&mut app.ui, "Signals.getBindings", &params).unwrap();
    let bind = &name.get("bindings").items()[0];
    assert_eq!((bind.get("kind").as_str(), bind.get("writes").as_str(), bind.get("value").as_str()), (Some("two-way"), Some("form.name"), Some("Ada")));

    let params = obj(&[("nodeId", id(&app, "add"))]);
    let add = agent.call(&mut app.ui, "Signals.getBindings", &params).unwrap();
    let h = &add.get("handlers").items()[0];
    assert_eq!((h.get("property").as_str(), h.get("expression").as_str(), h.get("writes").as_str(), h.get("line").as_u64()), (Some("on-click"), Some("cart.qty = cart.qty + 1"), Some("cart.qty"), Some(4)));
    assert!(h.get("value").is_null(), "a handler has no value");
}

#[test]
fn an_edit_goes_through_the_write_path_and_can_be_undone() {
    let mut app = app();
    let mut agent = Agent::new("signals-test");
    agent.call(&mut app.ui, "Signals.enable", &Json::Null).unwrap();
    // a number: the computed signal and the text that reads it follow
    let done = agent.call(&mut app.ui, "Signals.setValue", &obj(&[("path", "cart.qty".into()), ("value", 4i64.into())])).unwrap();
    assert_eq!(done.get("undo").as_u64(), Some(1));
    assert_eq!(app.ui.data("cart.qty"), Some(&Value::Int(4)));
    app.frame();
    assert_eq!(text_of(&app, "total"), "Total: 20");
    // a record as JSON: every field, as one step
    agent.call(&mut app.ui, "Signals.setValue", &obj(&[("path", "cart".into()), ("json", r#"{"price": 1.5, "qty": 2}"#.into())])).unwrap();
    app.frame();
    assert_eq!(text_of(&app, "total"), "Total: 3");
    // a list: the repeat follows
    agent.call(&mut app.ui, "Signals.setValue", &obj(&[("path", "todos".into()), ("json", r#"[{"key": "a", "title": "Milk"}, {"key": "b", "title": "Bread"}]"#.into())])).unwrap();
    app.frame();
    let todos: Vec<String> = app.ui.find_by_class("todo").into_iter().map(|n| app.ui.text_content(n)).collect();
    assert_eq!(todos, ["Milk", "Bread"]);
    let list = agent.call(&mut app.ui, "Renderfi.getSignals", &obj(&[("path", "todos".into())])).unwrap();
    assert_eq!(list.get("signals").items()[0].get("items").to_string(), r#"[{"key":"a","title":"Milk"},{"key":"b","title":"Bread"}]"#);
    // a computed signal cannot be written: nothing changes
    assert!(agent.call(&mut app.ui, "Signals.setValue", &obj(&[("path", "cart.total".into()), ("value", 1i64.into())])).unwrap_err().message.contains("computed"));

    // undo, step by step
    agent.call(&mut app.ui, "Signals.undo", &Json::Null).unwrap();
    app.frame();
    assert_eq!(app.ui.find_by_class("todo").len(), 1);
    agent.call(&mut app.ui, "Signals.undo", &Json::Null).unwrap();
    app.frame();
    assert_eq!(text_of(&app, "total"), "Total: 20");
    let last = agent.call(&mut app.ui, "Signals.undo", &Json::Null).unwrap();
    assert_eq!(last.get("undo").as_u64(), Some(0));
    app.frame();
    assert_eq!(text_of(&app, "total"), "Total: 10");
    assert_eq!(agent.call(&mut app.ui, "Signals.undo", &Json::Null).unwrap().get("done").as_bool(), Some(false));

    // the writes are in the change log, named as a tool's
    let log = agent.call(&mut app.ui, "Signals.getLog", &obj(&[("path", "cart.qty".into())])).unwrap();
    let entries = log.get("entries").items();
    assert!(entries.len() >= 2, "{log}");
    assert_eq!((entries[0].get("old").as_u64(), entries[0].get("new").as_u64(), entries[0].get("source").get("kind").as_str()), (Some(2), Some(4), Some("tool")));
}

#[test]
fn the_change_log_over_the_protocol() {
    let mut app = app();
    let mut agent = Agent::new("signals-test");
    // off: nothing is recorded
    app.ui.set_data("cart.qty", 3);
    let off = agent.call(&mut app.ui, "Signals.getLog", &Json::Null).unwrap();
    assert_eq!((off.get("enabled").as_bool(), off.get("entries").items().len()), (Some(false), 0));
    assert_eq!(app.ui.signal_stats().logged, 0);

    let on = agent.call(&mut app.ui, "Signals.enable", &obj(&[("capacity", 50i64.into())])).unwrap();
    assert_eq!((on.get("enabled").as_bool(), on.get("capacity").as_u64()), (Some(true), Some(50)));
    // a click on the button runs the handler of markup
    app.click(rf_testkit::id("add"));
    app.frame();
    let log = agent.call(&mut app.ui, "Signals.getLog", &Json::Null).unwrap();
    let w = log.get("entries").items().iter().find(|e| e.get("path").as_str() == Some("cart.qty")).cloned().unwrap_or_else(|| panic!("{log}"));
    assert_eq!((w.get("old").as_u64(), w.get("new").as_u64()), (Some(3), Some(4)));
    let source = w.get("source");
    assert_eq!((source.get("kind").as_str(), source.get("property").as_str(), source.get("expression").as_str(), source.get("line").as_u64()), (Some("handler"), Some("on-click"), Some("cart.qty = cart.qty + 1"), Some(4)), "{source}");
    // paused: nothing more; cleared: empty; the numbers go on
    agent.call(&mut app.ui, "Signals.pauseLog", &Json::Null).unwrap();
    app.ui.set_data("cart.qty", 9);
    let paused = agent.call(&mut app.ui, "Signals.getLog", &Json::Null).unwrap();
    assert_eq!((paused.get("paused").as_bool(), paused.get("count").as_u64()), (Some(true), Some(1)));
    agent.call(&mut app.ui, "Signals.pauseLog", &obj(&[("paused", false.into())])).unwrap();
    agent.call(&mut app.ui, "Signals.clearLog", &Json::Null).unwrap();
    app.ui.set_data("cart.qty", 10);
    let after = agent.call(&mut app.ui, "Signals.getLog", &Json::Null).unwrap();
    assert_eq!(after.get("entries").items().len(), 1);
    assert_eq!(after.get("entries").items()[0].get("seq").as_u64(), Some(1));
    // off again: forgotten
    agent.call(&mut app.ui, "Signals.disable", &Json::Null).unwrap();
    let logged = app.ui.signal_stats().logged;
    app.ui.set_data("cart.qty", 11);
    assert_eq!(app.ui.signal_stats().logged, logged);
}

#[test]
fn signals_with_search_computed_details_and_readers() {
    let mut app = app();
    let mut agent = Agent::new("signals-test");
    let found = agent.call(&mut app.ui, "Renderfi.getSignals", &obj(&[("search", "CART".into())])).unwrap();
    let paths: Vec<&str> = found.get("signals").items().iter().filter_map(|s| s.get("path").as_str()).collect();
    assert_eq!(paths, ["cart.price", "cart.qty", "cart.total"]);
    let total = &found.get("signals").items()[2];
    assert_eq!(total.get("reads").items(), [Json::from("cart.price"), Json::from("cart.qty")]);
    assert!(total.get("runs").as_u64().unwrap() >= 1);
    assert!(total.get("computedAt").as_f64().is_some());
    // a search also finds the fields of rows
    let rows = agent.call(&mut app.ui, "Renderfi.getSignals", &obj(&[("search", "title".into())])).unwrap();
    assert_eq!(rows.get("signals").items()[0].get("path").as_str(), Some("todos.a.title"));

    let readers = agent.call(&mut app.ui, "Signals.getReaders", &obj(&[("path", "cart.total".into())])).unwrap();
    let nodes = readers.get("nodes").items();
    assert_eq!((nodes.len(), nodes[0].get("nodeId") == &id(&app, "total"), nodes[0].get("property").as_str()), (1, true, Some("text")));
    let price = agent.call(&mut app.ui, "Signals.getReaders", &obj(&[("path", "cart.price".into())])).unwrap();
    assert_eq!(price.get("others").items()[0].get("path").as_str(), Some("cart.total"));
    assert!(agent.call(&mut app.ui, "Signals.getReaders", &obj(&[("path", "nope".into())])).is_err());

    // the readers marked in the app
    let params = obj(&[("nodeIds", Json::Arr(vec![id(&app, "total"), id(&app, "name")]))]);
    agent.call(&mut app.ui, "Overlay.highlightNodes", &params).unwrap();
    assert_eq!(app.ui.highlight_nodes(), [app.ui.find("total").unwrap(), app.ui.find("name").unwrap()]);
    agent.call(&mut app.ui, "Overlay.highlightNodes", &obj(&[("nodeIds", Json::Arr(Vec::new()))])).unwrap();
    assert!(app.ui.highlight_nodes().is_empty());
}

/// The same calls from another process: over the socket.
#[test]
fn the_domain_over_a_socket() {
    let mut app = app();
    let dir = std::env::temp_dir().join(format!("rf-inspect-signals-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let options = ServerOptions { app: "signals-test".into(), mode: "debug".into(), dir: Some(dir.clone()), tcp: false, ..Default::default() };
    let mut agent = Agent::new(&options.app);
    let mut server = Server::start(options).expect("the server starts");
    let endpoint: Endpoint = server.endpoint().clone();
    let total = id(&app, "total");
    std::thread::scope(|s| {
        let client = s.spawn(move || {
            let (mut c, _) = Client::connect(&endpoint).expect("connect");
            c.call("Signals.enable", Json::Null).unwrap();
            c.call("Signals.setValue", obj(&[("path", "cart.price".into()), ("value", 7i64.into())])).unwrap();
            let b = c.call("Signals.getBindings", obj(&[("nodeId", total)])).unwrap();
            let log = c.call("Signals.getLog", Json::Null).unwrap();
            let versions = c.call("Inspector.getVersions", Json::Null).unwrap();
            (b, log, versions)
        });
        let started = Instant::now();
        while !client.is_finished() {
            assert!(started.elapsed() < Duration::from_secs(60), "the client script hangs");
            server.serve(&mut agent, &mut app.ui);
            app.frame();
            std::thread::sleep(Duration::from_millis(1));
        }
        let (b, log, versions) = client.join().unwrap();
        assert_eq!(b.get("bindings").items()[1].get("value").as_str(), Some("Total: 14"), "{b}");
        assert_eq!(log.get("entries").items()[0].get("path").as_str(), Some("cart.price"));
        assert!(versions.get("signals").as_u64().unwrap() > 0);
    });
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
