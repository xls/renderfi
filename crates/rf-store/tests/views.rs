//! Views: a live query in a <repeat> list, a data grid, a tree view and a
//! chart. A change touches only the rows it changed.
#![cfg(feature = "widgets")]

use renderfi::{NodeId, Ui};
use rf_store::view::{GridView, ListView, RecordView, TreeView};
use rf_store::{FieldKind, Filter, Key, Query, Schema, Store};
use rf_testkit::TestApp;
use rf_widgets::datagrid::{self, CellValue, Column};

fn store(n: i64) -> Store {
    let mut s = Store::new();
    s.define(Schema::new("tasks").field("title", FieldKind::Text).field("rank", FieldKind::Int).field("done", FieldKind::Bool).field("parent", FieldKind::Int).field("hours", FieldKind::Float)).unwrap();
    s.write(|tx| {
        for i in 0..n {
            tx.put("tasks", i, [("title", format!("task {i}").into()), ("rank", i.into()), ("done", (i % 4 == 0).into()), ("hours", (i as f64).into())]);
        }
    })
    .unwrap();
    s
}

fn children(ui: &Ui, n: NodeId) -> Vec<NodeId> {
    ui.context().node(n).map(|x| x.children.clone()).unwrap_or_default()
}

fn texts(ui: &Ui, list: NodeId) -> Vec<String> {
    children(ui, list).iter().map(|&c| ui.get(c, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()).collect()
}

#[test]
fn a_repeat_list_changes_only_the_changed_rows() {
    let mut t = TestApp::markup(r#"<box id="list"><repeat each={tasks}><text text={item.title}/></repeat></box>"#, (400.0, 600.0));
    let mut s = store(6);
    let open = s.live(&Query::new("tasks").filter(Filter::eq("done", false)).sort("rank")).unwrap();
    let mut view = ListView::new(&mut t.ui, &open, "tasks");
    t.frame();
    let list = t.ui.find("list").unwrap();
    let repeat = children(&t.ui, list)[0];
    assert_eq!(texts(&t.ui, repeat), ["task 1", "task 2", "task 3", "task 5"]);
    let before = children(&t.ui, repeat);
    // a new title: the same nodes, one text changes
    s.write(|tx| {
        tx.patch("tasks", 2, [("title", "renamed".into())]);
    })
    .unwrap();
    assert!(view.sync(&mut t.ui));
    t.ui.flush_signals();
    assert_eq!(children(&t.ui, repeat), before);
    assert_eq!(texts(&t.ui, repeat), ["task 1", "renamed", "task 3", "task 5"]);
    // an insert in the middle builds one row; the others keep their nodes
    s.write(|tx| {
        tx.put("tasks", 9, [("title", "new".into()), ("rank", 2.into()), ("done", false.into())]);
    })
    .unwrap();
    view.sync(&mut t.ui);
    t.ui.flush_signals();
    let after = children(&t.ui, repeat);
    assert_eq!(texts(&t.ui, repeat), ["task 1", "renamed", "new", "task 3", "task 5"]);
    assert_eq!((after[0], after[1], after[3], after[4]), (before[0], before[1], before[2], before[3]));
    // a move keeps the node; a remove destroys one
    s.write(|tx| {
        tx.patch("tasks", 1, [("rank", 100.into())]);
        tx.patch("tasks", 3, [("done", true.into())]);
    })
    .unwrap();
    view.sync(&mut t.ui);
    t.ui.flush_signals();
    assert_eq!(texts(&t.ui, repeat), ["renamed", "new", "task 5", "task 1"]);
    let last = children(&t.ui, repeat);
    assert_eq!((last[0], last[3]), (before[1], before[0]));
    assert!(t.ui.context().node(before[2]).is_none(), "the removed row's node is destroyed");
    // a new order: a reset fills the list again
    s.requery(&open, &Query::new("tasks").filter(Filter::eq("done", false)).sort_desc("rank")).unwrap();
    view.sync(&mut t.ui);
    t.ui.flush_signals();
    assert_eq!(texts(&t.ui, repeat), ["task 1", "task 5", "renamed", "new"]);
    t.frame();
}

#[test]
fn a_data_grid_reads_the_query_and_paints_only_for_rows_in_view() {
    let mut t = TestApp::markup(r#"<box style="width: 600; height: 400"><data-grid id="grid" style="flex-grow: 1"/></box>"#, (600.0, 400.0));
    let mut s = store(10_000);
    let live = s.live(&Query::new("tasks").sort("rank")).unwrap();
    let grid = t.ui.find("grid").unwrap();
    let mut view = GridView::new(&mut t.ui, grid, &live, s.writer(), vec![("title", Column::text("Title")), ("rank", Column::number("Rank", 0)), ("done", Column::bool("Done"))]).unwrap();
    t.frame();
    assert_eq!(datagrid::shown_rows(&mut t.ui, grid), 10_000);
    // a row far below the view: no paint
    s.write(|tx| {
        tx.patch("tasks", 9000, [("title", "far".into())]);
    })
    .unwrap();
    let before = t.ui.paint_state();
    assert!(!view.sync(&mut t.ui), "a change out of view paints");
    t.frame();
    assert_eq!(t.ui.paint_state(), before, "the picture changed for a row out of view");
    // a row in view: a paint
    s.write(|tx| {
        tx.patch("tasks", 3, [("title", "near".into())]);
    })
    .unwrap();
    let before = t.ui.paint_state();
    assert!(view.sync(&mut t.ui));
    t.ui.flush_signals();
    t.frame();
    assert_ne!(t.ui.paint_state(), before, "a row in view changed, the grid must paint");
    assert_eq!(live.get(3).unwrap().text(s.field("tasks", "title").unwrap()), "near");
    // a new row: the count follows
    s.write(|tx| {
        tx.put("tasks", -1, [("title", "first".into()), ("rank", (-1).into())]);
    })
    .unwrap();
    assert!(view.sync(&mut t.ui));
    t.ui.flush_signals();
    t.frame();
    assert_eq!(datagrid::shown_rows(&mut t.ui, grid), 10_001);
    // an edit in a cell becomes a patch at the next apply
    assert!(datagrid::set_cell(&mut t.ui, grid, 0, 0, CellValue::Text("edited".into())));
    s.apply();
    assert_eq!(s.get("tasks", &Key::Int(-1)).unwrap().text(s.field("tasks", "title").unwrap()), "edited");
    view.sync(&mut t.ui);
    t.ui.flush_signals();
    // a header click sorts the query
    datagrid::set_sort(&mut t.ui, grid, Some((1, datagrid::SortOrder::Descending)));
    s.apply();
    view.sync(&mut t.ui);
    t.ui.flush_signals();
    t.frame();
    assert_eq!(live.get(0).unwrap().key(), &Key::Int(9999));
}

#[test]
fn a_tree_view_follows_parents() {
    let mut t = TestApp::markup(r#"<tree-view id="tree" style="width: 300; height: 300"/>"#, (300.0, 300.0));
    let mut s = store(0);
    s.write(|tx| {
        tx.put("tasks", 1, [("title", "root".into()), ("rank", 1.into())]);
        tx.put("tasks", 2, [("title", "b".into()), ("rank", 2.into()), ("parent", 1.into())]);
        tx.put("tasks", 3, [("title", "a".into()), ("rank", 3.into()), ("parent", 1.into())]);
        tx.put("tasks", 4, [("title", "deep".into()), ("rank", 4.into()), ("parent", 3.into())]);
    })
    .unwrap();
    let live = s.live(&Query::new("tasks").sort("title")).unwrap();
    let tree = t.ui.find("tree").unwrap();
    let mut view = TreeView::new(&mut t.ui, &mut t.app, tree, &live, "title", Some("parent")).unwrap();
    let kids = |w: &rf_widgets::Widgets, v: &TreeView, k: i64| -> Vec<String> {
        let m = w.tree_model(tree).unwrap();
        m.children_of(v.item(&Key::Int(k))).iter().map(|&c| m.item(c).label.clone()).collect()
    };
    assert_eq!(kids(&t.app, &view, 1), ["a", "b"]);
    assert_eq!(kids(&t.app, &view, 3), ["deep"]);
    // a new child in its place by the query's order; a rename moves it
    s.write(|tx| {
        tx.put("tasks", 5, [("title", "ab".into()), ("parent", 1.into())]);
        tx.patch("tasks", 2, [("title", "0b".into())]);
    })
    .unwrap();
    view.sync(&mut t.app);
    assert_eq!(kids(&t.app, &view, 1), ["0b", "a", "ab"]);
    // a new parent; a child before its parent; a removed parent
    s.write(|tx| {
        tx.patch("tasks", 4, [("parent", 2.into())]);
        tx.put("tasks", 7, [("title", "orphan".into()), ("parent", 6.into())]);
    })
    .unwrap();
    view.sync(&mut t.app);
    assert_eq!(kids(&t.app, &view, 2), ["deep"]);
    assert!(t.app.tree_model(tree).unwrap().roots().contains(&view.item(&Key::Int(7)).unwrap()));
    s.write(|tx| {
        tx.put("tasks", 6, [("title", "late parent".into())]);
    })
    .unwrap();
    view.sync(&mut t.app);
    assert_eq!(kids(&t.app, &view, 6), ["orphan"]);
    s.write(|tx| {
        tx.delete("tasks", 1);
    })
    .unwrap();
    view.sync(&mut t.app);
    let m = t.app.tree_model(tree).unwrap();
    let roots: Vec<String> = m.roots().iter().map(|&r| m.item(r).label.clone()).collect();
    assert_eq!(roots, ["0b", "a", "ab", "late parent"]);
    t.frame();
}

#[cfg(feature = "charts")]
#[test]
fn a_chart_series_follows_the_query() {
    let mut ui = TestApp::widgets_ui();
    rf_charts::register(&mut ui).unwrap();
    let mut t = TestApp::with_widgets(ui, r#"<chart id="c" kind="line" style="width: 400; height: 200"/>"#, (400.0, 200.0));
    let mut s = store(100);
    let live = s.live(&Query::new("tasks").sort("rank")).unwrap();
    let chart = t.ui.find("c").unwrap();
    let mut view = rf_store::view::ChartView::new(&mut t.ui, chart, 0, "Hours", &live, Some("rank"), "hours").unwrap();
    let ys = |ui: &mut Ui| rf_charts::with(ui, chart, |c, _| c.data().series[0].y().to_vec()).unwrap();
    assert_eq!(ys(&mut t.ui).len(), 100);
    s.write(|tx| {
        tx.patch("tasks", 50, [("hours", 1000.0.into())]);
        tx.put("tasks", 100, [("rank", 100.into()), ("hours", 7.0.into())]);
    })
    .unwrap();
    assert!(view.sync(&mut t.ui));
    t.ui.flush_signals();
    let y = ys(&mut t.ui);
    assert_eq!((y.len(), y[50], y[100]), (101, 1000.0, 7.0));
    // a point that moves: the series is made again, still in x order
    s.write(|tx| {
        tx.patch("tasks", 0, [("rank", 500.into())]);
    })
    .unwrap();
    view.sync(&mut t.ui);
    t.ui.flush_signals();
    let x = rf_charts::with(&mut t.ui, chart, |c, _| c.data().series[0].x().to_vec()).unwrap();
    assert_eq!((x[0], x[100]), (1.0, 500.0));
    t.frame();
}

/// A list view writes a list signal, and a record view writes a record
/// signal: expressions over them follow with no code, and a change costs
/// its readers.
#[test]
fn a_list_and_a_record_are_signals_that_expressions_read() {
    let mut t = TestApp::markup(
        r#"<box>
             <text id="sum">{count(tasks, "done")} of {len(tasks)} done</text>
             <text id="first">{first.title} ({first.rank})</text>
             <show when={len(tasks) == 0}><text id="none">Nothing to do</text></show>
             <repeat id="list" each={tasks}><text class={item.done ? "done" : "open"}>{item.title}</text></repeat>
           </box>"#,
        (400.0, 600.0),
    );
    let mut s = store(4);
    let all = s.live(&Query::new("tasks").sort("rank")).unwrap();
    let top = s.live(&Query::new("tasks").filter(Filter::eq("done", false)).sort("rank")).unwrap();
    let mut list = ListView::new(&mut t.ui, &all, "tasks");
    let mut first = RecordView::new(&mut t.ui, &top, "first");
    t.frame();
    let text = |t: &TestApp, id: &str| t.ui.get(t.ui.find(id).unwrap(), "text").unwrap().as_str().unwrap_or("").to_string();
    assert_eq!(text(&t, "sum"), "1 of 4 done");
    assert_eq!(text(&t, "first"), "task 1 (1)");
    assert!(t.ui.find("none").is_none());
    // one field of one record: the row's class, the sum and the record follow
    s.write(|tx| {
        tx.patch("tasks", 1, [("done", true.into())]);
    })
    .unwrap();
    let before = t.ui.signal_stats();
    assert!(list.sync(&mut t.ui));
    assert!(first.sync(&mut t.ui));
    t.frame();
    assert_eq!(text(&t, "sum"), "2 of 4 done");
    assert_eq!(text(&t, "first"), "task 2 (2)", "the first open task is another record now");
    let after = t.ui.signal_stats();
    // the class of the row, the sum, the show's condition and the record's text: nothing else ran
    assert_eq!(after.evaluations - before.evaluations, 4);
    // no row: the signals of the record have no value, and the list is empty
    s.write(|tx| {
        for i in 0..4 {
            tx.delete("tasks", i);
        }
    })
    .unwrap();
    list.sync(&mut t.ui);
    first.sync(&mut t.ui);
    t.frame();
    assert_eq!(text(&t, "sum"), "0 of 0 done");
    assert_eq!(t.ui.data("first.title"), None);
    assert!(t.ui.find("none").is_some());
    assert_eq!(t.ui.take_warnings(), Vec::<String>::new());
}
