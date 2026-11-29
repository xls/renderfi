//! The change log, the sources of writes, the bindings of a node and the
//! numbers of computed signals (signal_tools.rs).

use crate::{BindingKind, Mode, SignalOp, Ui, Value, WriteSource};

fn app(markup: &str) -> Ui {
    let mut ui = Ui::new();
    ui.set_mode(Mode::Debug); // (source positions: the lines of bindings)
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

#[test]
fn the_change_log_costs_nothing_while_it_is_off() {
    let mut ui = app(r#"<box><text id="n">{count}</text></box>"#);
    for i in 0..100 {
        ui.set_data("count", i);
        ui.update(400.0, 300.0);
    }
    let stats = ui.signal_stats();
    assert_eq!(stats.logged, 0, "nothing is recorded while the log is off");
    assert!(stats.writes >= 100);
    assert!(!ui.signal_log_state().on);
    assert_eq!(ui.signal_log(0).count(), 0);

    // on: each write that changes a value is recorded, with the old and the new value
    ui.set_signal_log(Some(0));
    ui.set_data("count", 500);
    ui.set_data("count", 500); // (an equal value is no change)
    ui.set_data("count", 501);
    let log: Vec<_> = ui.signal_log(0).cloned().collect();
    assert_eq!(log.len(), 2);
    assert_eq!((log[0].path.as_str(), &log[0].old, &log[0].new), ("count", &Value::Int(99), &Value::Int(500)));
    assert_eq!((&log[1].old, &log[1].new, &log[1].source), (&Value::Int(500), &Value::Int(501), &WriteSource::Code));
    assert_eq!(ui.signal_stats().logged, 2);

    // off again: the writes are forgotten, and new ones cost nothing
    ui.set_signal_log(None);
    ui.set_data("count", 7);
    assert_eq!(ui.signal_stats().logged, 2);
    assert_eq!(ui.signal_log(0).count(), 0);
}

#[test]
fn the_change_log_is_a_ring_that_can_pause() {
    let mut ui = Ui::new();
    ui.set_signal_log(Some(3));
    for i in 0..5 {
        ui.set_data("n", i);
    }
    let state = ui.signal_log_state();
    assert_eq!((state.len, state.dropped, state.next, state.capacity), (3, 2, 5, 3));
    let seqs: Vec<u64> = ui.signal_log(0).map(|w| w.seq).collect();
    assert_eq!(seqs, [2, 3, 4]);
    assert_eq!(ui.signal_log(4).map(|w| w.seq).collect::<Vec<_>>(), [4]);
    // paused: the log keeps what it has and records nothing
    ui.pause_signal_log(true);
    ui.set_data("n", 10);
    assert_eq!(ui.signal_log_state().len, 3);
    ui.pause_signal_log(false);
    ui.set_data("n", 11);
    assert_eq!(ui.signal_log(0).last().map(|w| w.new.clone()), Some(Value::Int(11)));
    ui.clear_signal_log();
    assert_eq!(ui.signal_log(0).count(), 0);
    ui.set_data("n", 12);
    assert_eq!(ui.signal_log(0).map(|w| w.seq).collect::<Vec<_>>(), [6], "the numbers go on after a clear");
}

#[test]
fn the_change_log_names_where_a_write_came_from() {
    let mut ui = app(
        r#"<box>
  <box id="add" on-click={count = count + 1}><text>Add</text></box>
  <input id="name" text={bind form.name}/>
  <repeat each={todos}><text>{item.title}</text></repeat>
</box>"#,
    );
    ui.set_data("count", 1);
    ui.set_signal_log(Some(0));
    // a handler of markup
    let add = ui.find("add").unwrap();
    let action = ui.get(add, "on-click").unwrap().as_str().unwrap().to_string();
    ui.run_handler(add, &action);
    // a two-way binding: the user changed the property
    let name = ui.find("name").unwrap();
    ui.set(name, "text", "Ada").unwrap();
    ui.update(400.0, 300.0);
    // another thread, the C API, a tool
    ui.signal_sender().set("count", 10);
    ui.update(400.0, 300.0);
    ui.write_signals_from(WriteSource::CApi, vec![SignalOp::Set("count".into(), Value::Int(20))]).unwrap();
    ui.write_signals_from(WriteSource::Tool, vec![SignalOp::Set("count".into(), Value::Int(30))]).unwrap();
    // a list
    ui.set_list("todos", vec![crate::Row::new("a").with("title", "Milk"), crate::Row::new("b").with("title", "Tea")]);
    ui.move_list_row("todos", 0, 1);

    let log: Vec<_> = ui.signal_log(0).cloned().collect();
    let sources: Vec<(&str, &str)> = log.iter().map(|w| (w.path.as_str(), w.source.kind())).collect();
    assert_eq!(
        sources,
        [("count", "handler"), ("form.name", "two-way"), ("count", "thread"), ("count", "c-api"), ("count", "tool"), ("todos.a.title", "code"), ("todos.b.title", "code"), ("todos", "code"), ("todos", "code")],
        "{log:#?}"
    );
    assert_eq!(log[0].source, WriteSource::Handler { node: add, expression: "count = count + 1".into() });
    assert_eq!((&log[0].old, &log[0].new), (&Value::Int(1), &Value::Int(2)));
    assert_eq!(log[1].source, WriteSource::TwoWay { node: name, property: "text".into() });
    assert_eq!(log[7].list.as_deref(), Some("2 rows"));
    assert_eq!(log[8].list.as_deref(), Some("row 0 moved to 1"));
    assert!(log.windows(2).all(|w| w[0].time <= w[1].time));
}

#[test]
fn a_node_lists_its_bindings_with_values_reads_and_lines() {
    let mut ui = app(
        r#"<box>
  <text id="t" class={["row", done && "done"]}>Hello {user.name}</text>
  <input id="i" text={bind form.name}/>
  <box id="b" style={"width: " + w + "px"} --level={pct + "%"} on-click={open = !open}/>
  <text id="p" text={user.name}/>
</box>"#,
    );
    ui.set_data("user.name", "Ada");
    ui.set_data("done", true);
    ui.set_data("w", 40);
    ui.set_data("pct", 50);
    ui.set_data("form.name", "Bo");
    ui.update(400.0, 300.0);

    let t = ui.node_bindings(ui.find("t").unwrap());
    let summary: Vec<(&str, BindingKind, &str, Value, u32)> = t.iter().map(|b| (b.property.as_str(), b.kind, b.expression.as_str(), b.value.clone(), b.place.as_ref().map_or(0, |p| p.1))).collect();
    assert_eq!(summary, [("class", BindingKind::Expression, r#"["row", done && "done"]"#, Value::from("row done"), 2), ("text", BindingKind::Text, "Hello {user.name}", Value::from("Hello Ada"), 2)], "{t:#?}");
    assert_eq!(t[0].reads, ["done"]);
    assert_eq!(t[1].reads, ["user.name"]);

    let i = ui.node_bindings(ui.find("i").unwrap());
    assert_eq!((i[0].kind, i[0].expression.as_str(), i[0].writes.as_deref(), &i[0].value), (BindingKind::TwoWay, "bind form.name", Some("form.name"), &Value::from("Bo")));

    let b = ui.node_bindings(ui.find("b").unwrap());
    let kinds: Vec<(&str, BindingKind)> = b.iter().map(|x| (x.property.as_str(), x.kind)).collect();
    assert_eq!(kinds, [("style", BindingKind::Style), ("--level", BindingKind::Variable), ("on-click", BindingKind::Handler)]);
    assert_eq!(b[0].value, Value::from("width: 40px"));
    let handler = &b[2];
    assert_eq!((handler.expression.as_str(), handler.writes.as_deref(), handler.reads.clone(), handler.place.as_ref().map(|p| p.1)), ("open = !open", Some("open"), vec!["open".to_string()], Some(4)));

    let p = ui.node_bindings(ui.find("p").unwrap());
    assert_eq!((p[0].kind, p[0].expression.as_str(), p[0].reads.clone()), (BindingKind::Path, "user.name", vec!["user.name".to_string()]));
}

#[test]
fn a_binding_keeps_the_error_of_its_last_value() {
    let mut ui = app(r#"<box><box id="b" width={size * 2}/></box>"#);
    ui.set_data("size", "big");
    ui.update(400.0, 300.0);
    let _ = ui.take_warnings();
    let b = ui.node_bindings(ui.find("b").unwrap());
    assert!(b[0].error.as_deref().is_some_and(|e| e.contains("type")), "{b:#?}");
    // a good value: the error is gone
    ui.set_data("size", 10);
    ui.update(400.0, 300.0);
    assert_eq!(ui.node_bindings(ui.find("b").unwrap())[0].error, None);
}

#[test]
fn computed_signals_count_their_runs() {
    let mut ui = app(r#"<box><text id="t">{cart.total}</text></box>"#);
    ui.set_data("cart.price", 5);
    ui.set_data("cart.qty", 2);
    ui.set_computed("cart.total", "cart.price * cart.qty").unwrap();
    ui.update(400.0, 300.0);
    ui.set_data("cart.qty", 3);
    ui.update(400.0, 300.0);
    let info = ui.signal_infos().into_iter().find(|i| i.path == "cart.total").unwrap();
    assert_eq!(info.reads, ["cart.price", "cart.qty"]);
    assert_eq!(info.runs, 2);
    assert!(info.computed_at.is_some());
    let plain = ui.signal_infos().into_iter().find(|i| i.path == "cart.qty").unwrap();
    assert_eq!((plain.runs, plain.computed_at, plain.reads.len()), (0, None, 0));
}

#[test]
fn a_tool_marks_many_nodes() {
    let mut ui = app(r#"<box><box id="a" style="width: 20; height: 20"/><box id="b" style="width: 20; height: 20"/></box>"#);
    let (a, b) = (ui.find("a").unwrap(), ui.find("b").unwrap());
    ui.set_highlight_nodes(vec![a, b]);
    assert_eq!(ui.highlight_nodes(), [a, b]);
    ui.update(400.0, 300.0);
    ui.set_highlight_nodes(Vec::new());
    assert!(ui.highlight_nodes().is_empty());
}
