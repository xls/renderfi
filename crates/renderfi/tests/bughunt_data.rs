//! Bug hunt: lists (`<repeat>`), virtual lists and data bindings.

use renderfi::{Row, Ui};

const PAGE: &str = r#"<box>
  <box id="scroller" style="flex-direction: column; width: 200; height: 200; overflow: scroll">
    <repeat each={big} row-height="20" style="flex-direction: column">
      <box class="row"><text text={item.name}/><text text={item.size}/></box>
    </repeat>
  </box>
</box>"#;

fn bindings_bytes(ui: &Ui) -> u64 {
    ui.memory_usage().entries.iter().find(|e| e.category == "data/bindings").map_or(0, |e| e.bytes)
}

/// BUG (leak): every row of a `<repeat>` that is built adds entries to the
/// binding table (`data.bindings`: one per `{item.field}`), keyed by
/// `list.key.field`. When the row goes away (scrolled out of a virtual
/// list, or removed from the list) its nodes are destroyed and its values
/// are forgotten, but the binding entries stay: a key string and a vector
/// for every row that was ever shown. A log or chat view whose rows have
/// new keys all the time grows without bound.
#[test]
#[ignore = "bug: data bindings of removed repeat rows are never dropped (leak)"]
fn bindings_of_removed_rows_are_dropped() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 400.0);
    let empty = bindings_bytes(&ui);
    let scroller = ui.find("scroller").unwrap();
    // a stream of rows with new keys: 50 lists of 200 rows, each scrolled through
    for round in 0..50 {
        let rows: Vec<Row> = (0..200).map(|i| Row::new(format!("k{round}x{i}")).with("name", format!("Row {i}")).with("size", i as i64)).collect();
        ui.set_list("big", rows);
        for step in 0..20 {
            ui.set_scroll_offset(scroller, 0.0, step as f32 * 200.0);
            ui.update(400.0, 400.0);
        }
    }
    ui.set_list("big", Vec::new());
    ui.set_scroll_offset(scroller, 0.0, 0.0);
    ui.update(400.0, 400.0);
    ui.update(400.0, 400.0);
    assert_eq!(ui.find_by_class("row").len(), 0);
    assert_eq!(ui.binding_count(), 0, "no live binding is left");
    let after = bindings_bytes(&ui);
    assert!(after < empty + 16 * 1024, "the list is empty again, but the data store holds {after} bytes (it held {empty} when empty)");
}

/// Probe: lists with odd contents.
#[test]
fn lists_with_odd_rows() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    let scroller = ui.find("scroller").unwrap();
    // the same key twice, an empty key, keys with dots, a list that shrinks while scrolled far
    ui.set_list("big", vec![Row::new("a").with("name", "1"), Row::new("a").with("name", "2"), Row::new("").with("name", "3"), Row::new("x.y").with("name", "4")]);
    ui.update(400.0, 400.0);
    let rows: Vec<Row> = (0..5000).map(|i| Row::new(format!("r{i}")).with("name", format!("Row {i}"))).collect();
    ui.set_list("big", rows);
    ui.update(400.0, 400.0);
    ui.set_scroll_offset(scroller, 0.0, 99_000.0);
    ui.update(400.0, 400.0);
    ui.set_list("big", vec![Row::new("r1").with("name", "one")]);
    ui.update(400.0, 400.0);
    ui.set_scroll_offset(scroller, 0.0, f32::NAN);
    ui.update(400.0, 400.0);
    ui.set_scroll_offset(scroller, 0.0, -1e30);
    ui.update(400.0, 400.0);
    // a row height that changes, zero and negative
    let repeat = ui.context().node(scroller).unwrap().children[0];
    for h in [0.0, -5.0, 1e-6, 1e9, 20.0] {
        let _ = ui.set(repeat, "row-height", h);
        let rows: Vec<Row> = (0..300).map(|i| Row::new(format!("r{i}")).with("name", format!("Row {i}"))).collect();
        ui.set_list("big", rows);
        ui.update(400.0, 400.0);
        ui.set_scroll_offset(scroller, 0.0, 3000.0);
        ui.update(400.0, 400.0);
        assert!(ui.find_by_class("row").len() <= 300);
    }
}

/// BUG: a virtual list that shrinks while it is scrolled far down shows
/// no row at all: the window of built rows is cut to the new count
/// (first == last == count), and it is found again from the scroll
/// position only when the window changes, which it does not while the
/// scroll container still has the old offset.
#[test]
#[ignore = "bug: a virtual list that shrinks while scrolled far down shows no rows"]
fn virtual_list_shrinks_while_scrolled() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    let scroller = ui.find("scroller").unwrap();
    let rows: Vec<Row> = (0..5000).map(|i| Row::new(format!("r{i}")).with("name", format!("Row {i}"))).collect();
    ui.set_list("big", rows);
    ui.update(400.0, 400.0);
    ui.set_scroll_offset(scroller, 0.0, 99_000.0);
    ui.update(400.0, 400.0);
    assert!(!ui.find_by_class("row").is_empty());
    ui.set_list("big", vec![Row::new("r1").with("name", "one")]);
    let mut seen = Vec::new();
    for _ in 0..10 {
        ui.update(400.0, 400.0);
        seen.push((ui.find_by_class("row").len(), ui.scroll_offset(scroller).1));
    }
    assert_eq!(ui.find_by_class("row").len(), 1, "the list has one row; (rows built, scroll offset) per frame: {seen:?}");
}
