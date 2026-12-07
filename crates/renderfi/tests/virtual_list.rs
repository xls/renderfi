//! Virtual lists: a `<repeat>` with `item-size`, `virtual` or
//! `estimate-size` builds only the rows near the view (virtual_list.rs).

use renderfi::{Input, Key, Modifiers, NodeId, Row, ScrollAlign, ScrollBehavior, ScrollToIndex, Ui, Value, Virtualizer};

/// A list in a scroll container 300 px high. Rows are `h` px high (a
/// field), so the list has rows of many heights.
const PAGE: &str = r#"<box>
  <box id="scroller" style="flex-direction: column; width: 200; height: 300; overflow: scroll">
    <repeat id="list" each={rows} virtual estimate-size="30" style="flex-direction: column">
      <box class="row" role="listitem" focusable height={item.h}><text text={item.name}/></box>
    </repeat>
  </box>
</box>"#;

/// The height of row `i`: 20 to 79 px.
fn h(i: usize) -> i64 {
    20 + ((i * 37) % 60) as i64
}

fn rows(n: usize) -> Vec<Row> {
    (0..n).map(|i| Row::new(format!("r{i}")).with("name", format!("Row {i}")).with("h", h(i))).collect()
}

fn ui_with(page: &str, n: usize) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(page).unwrap();
    ui.set_root(root).unwrap();
    ui.set_list("rows", rows(n));
    ui.update(400.0, 400.0);
    ui
}

/// The label of a row node.
fn label(ui: &Ui, row: NodeId) -> String {
    let t = ui.context().node(row).unwrap().children[0];
    ui.get(t, "text").unwrap().as_str().unwrap().to_string()
}

/// The built rows on screen: (index, top on screen, height), by top.
fn shown(ui: &Ui) -> Vec<(usize, f32, f32)> {
    let mut out: Vec<(usize, f32, f32)> = ui
        .find_by_class("row")
        .iter()
        .filter_map(|&r| {
            let i: usize = label(ui, r).strip_prefix("Row ")?.parse().ok()?;
            let s = ui.screen_rect(r)?;
            Some((i, s.y, s.height))
        })
        .collect();
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

/// The row whose box holds the screen point y (in the scroller at x = 50).
fn row_at(ui: &Ui, y: f32) -> usize {
    shown(ui).into_iter().find(|&(_, top, hh)| y >= top && y < top + hh).map(|r| r.0).unwrap_or(usize::MAX)
}

fn settle(ui: &mut Ui) {
    for _ in 0..4 {
        ui.update(400.0, 400.0);
    }
}

/// The first frame of a list of `n` rows: (nodes, nodes styled, nodes
/// laid out).
fn first_frame(n: usize) -> (Ui, usize, usize, usize) {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.set_list("rows", rows(n));
    let first = ui.update(400.0, 400.0);
    let nodes = ui.context().tree().len();
    (ui, nodes, first.styled, first.laid_out)
}

/// The work of the first frame is counted, not timed (the time is in
/// `examples/virtual_bench.rs`): 100 000 rows make as many nodes, and as
/// much styling and layout, as 1 000 rows.
#[test]
fn rows_are_built_only_near_the_view() {
    let (_, nodes, styled, laid_out) = first_frame(1_000);
    let (mut ui, big_nodes, big_styled, big_laid_out) = first_frame(100_000);
    assert_eq!((big_nodes, big_styled, big_laid_out), (nodes, styled, laid_out), "(nodes, styled, laid out) of the first frame for 100 000 rows and for 1 000");
    let list = ui.find("list").unwrap();
    let built = ui.find_by_class("row").len();
    // 300 px of rows of 20..79 px, and 4 more on each side
    assert!((4..=30).contains(&built), "built {built} rows of 100 000");
    let range = ui.virtual_range(list).unwrap();
    assert_eq!(range.count, 100_000);
    assert_eq!(range.first, 0);
    // the rows in view sit one after the other, as high as their field says
    let rows = shown(&ui);
    for w in rows.windows(2) {
        assert_eq!(w[0].0 + 1, w[1].0, "{rows:?}");
        assert!((w[0].1 + w[0].2 - w[1].1).abs() < 0.01, "row {} ends where row {} starts: {rows:?}", w[0].0, w[1].0);
        assert_eq!(w[0].2, h(w[0].0) as f32);
    }
    // the list is as long as all rows: measured ones and estimated ones
    let total = ui.layout(list).unwrap().rect.height;
    assert!((total - range.total_size).abs() < 0.5);
    assert!(total > 100_000.0 * 20.0 && total < 100_000.0 * 80.0, "{total}");
    // far down: the rows there are built, and only them
    let scroller = ui.find("scroller").unwrap();
    ui.set_scroll_offset(scroller, 0.0, 1_000_000.0);
    settle(&mut ui);
    let r = ui.virtual_range(list).unwrap();
    assert!(r.first > 10_000, "{r:?}");
    assert!(ui.find_by_class("row").len() <= 30 + 16, "{} rows", ui.find_by_class("row").len());
    let rows = shown(&ui);
    assert!(rows.iter().any(|&(i, _, _)| i == r.first), "the first row in view is built: {r:?} {rows:?}");
}

#[test]
fn a_fixed_size_list_measures_nothing() {
    let page = PAGE.replace("virtual estimate-size=\"30\"", "item-size=\"25\"");
    let mut ui = ui_with(&page, 10_000);
    let list = ui.find("list").unwrap();
    assert_eq!(ui.layout(list).unwrap().rect.height, 250_000.0);
    let rows = shown(&ui);
    assert!(rows.iter().all(|r| r.2 == 25.0), "item-size wins over the row's own height: {rows:?}");
    let scroller = ui.find("scroller").unwrap();
    ui.set_scroll_offset(scroller, 0.0, 25.0 * 5000.0);
    settle(&mut ui);
    assert_eq!(row_at(&ui, 1.0), 5000);
}

#[test]
fn rows_that_leave_the_view_are_kept_with_their_state() {
    let mut ui = ui_with(PAGE, 1000);
    let scroller = ui.find("scroller").unwrap();
    let row0 = ui.find_by_class("row")[0];
    assert_eq!(label(&ui, row0), "Row 0");
    // state that lives only in the node (set by code, not in a signal)
    ui.set(row0, "label", "marked").unwrap();
    // away and back: the same node with its state, nothing built again
    ui.set_scroll_offset(scroller, 0.0, 2000.0);
    settle(&mut ui);
    assert!(!ui.find_by_class("row").contains(&row0), "row 0 left the tree");
    assert!(ui.context().node(row0).is_some(), "but its node is kept");
    ui.set_scroll_offset(scroller, 0.0, 0.0);
    settle(&mut ui);
    assert!(ui.find_by_class("row").contains(&row0));
    assert_eq!(ui.get(row0, "label").unwrap(), Value::from("marked"));
    // with keep-rows="0" rows are destroyed and built again
    let list = ui.find("list").unwrap();
    ui.set(list, "keep-rows", 0).unwrap();
    ui.set_scroll_offset(scroller, 0.0, 2000.0);
    settle(&mut ui);
    assert!(ui.context().node(row0).is_none());
    ui.set_scroll_offset(scroller, 0.0, 0.0);
    settle(&mut ui);
    let again = ui.find_by_class("row")[0];
    assert_eq!(label(&ui, again), "Row 0");
    assert_ne!(again, row0);
    // a removed row loses its nodes, also a kept one
    ui.set(list, "keep-rows", -1).unwrap();
    ui.set_scroll_offset(scroller, 0.0, 2000.0);
    settle(&mut ui);
    ui.splice_list("rows", 0, 1, Vec::new());
    settle(&mut ui);
    assert!(ui.context().node(again).is_none(), "the kept row of a removed key is destroyed");
}

/// What is on screen stays in place when rows above it change their
/// height or are added and removed (scroll anchoring).
#[test]
fn the_view_keeps_its_row_when_rows_above_change() {
    let mut ui = ui_with(PAGE, 5000);
    let scroller = ui.find("scroller").unwrap();
    ui.set_scroll_offset(scroller, 0.0, 30_000.0);
    settle(&mut ui);
    let before = shown(&ui);
    let (top_row, top_y) = before.iter().find(|r| r.1 >= 0.0).map(|r| (r.0, r.1)).unwrap();
    // rows above the view grow
    for i in [top_row - 2, top_row - 3, top_row - 30] {
        ui.patch_row("rows", &format!("r{i}"), vec![("h".into(), Value::Int(200))]);
    }
    settle(&mut ui);
    let y = shown(&ui).iter().find(|r| r.0 == top_row).map(|r| r.1);
    assert_eq!(y, Some(top_y), "row {top_row} stays at {top_y} when rows above it grow");
    // rows put in above it, and taken out
    ui.splice_list("rows", 10, 0, (0..50).map(|i| Row::new(format!("new{i}")).with("name", "new").with("h", 33)).collect());
    settle(&mut ui);
    ui.splice_list("rows", 100, 20, Vec::new());
    settle(&mut ui);
    let y = shown(&ui).iter().find(|r| r.0 == top_row).map(|r| r.1);
    assert_eq!(y, Some(top_y), "row {top_row} stays at {top_y} when rows are put in and taken out above it");
    // with overflow-anchor: none the offset stays and the content moves
    ui.set(scroller, "overflow-anchor", "none").unwrap();
    settle(&mut ui);
    let off = ui.scroll_offset(scroller).1;
    ui.splice_list("rows", 0, 0, (0..10).map(|i| Row::new(format!("top{i}")).with("name", "top").with("h", 50)).collect());
    settle(&mut ui);
    assert_eq!(ui.scroll_offset(scroller).1, off);
}

#[test]
fn scroll_to_index_reaches_rows_that_are_not_built() {
    let mut ui = ui_with(PAGE, 100_000);
    let list = ui.find("list").unwrap();
    let opts = |align| ScrollToIndex { align, behavior: ScrollBehavior::Instant, focus: false };
    for (index, align) in [(70_000, ScrollAlign::Start), (50_000, ScrollAlign::Center), (90_000, ScrollAlign::End), (12_345, ScrollAlign::Nearest)] {
        assert!(ui.scroll_to_index(list, index, opts(align)));
        settle(&mut ui);
        let rows = shown(&ui);
        let (_, top, hh) = *rows.iter().find(|r| r.0 == index).unwrap_or_else(|| panic!("row {index} is built: {rows:?}"));
        // the scroller's view is y 0..300 on screen
        match align {
            ScrollAlign::Start => assert!(top.abs() < 0.5, "{index} at the top: {top}"),
            ScrollAlign::End => assert!((top + hh - 300.0).abs() < 0.5, "{index} at the bottom: {top} + {hh}"),
            ScrollAlign::Center => assert!((top + hh / 2.0 - 150.0).abs() < 0.5, "{index} in the middle: {top} + {hh}"),
            ScrollAlign::Nearest => assert!(top >= -0.5 && top + hh <= 300.5, "{index} in view: {top}"),
        }
    }
    assert!(!ui.scroll_to_index(list, 100_000, opts(ScrollAlign::Start)), "past the last row");
    // a smooth one glides there and ends exactly on the row
    ui.set_time(0.0);
    assert!(ui.scroll_to_index(list, 30_000, ScrollToIndex { align: ScrollAlign::Start, behavior: ScrollBehavior::Smooth, focus: false }));
    ui.update(400.0, 400.0);
    for step in 1..60 {
        ui.set_time(step as f64 * 0.016);
        ui.update(400.0, 400.0);
    }
    settle(&mut ui);
    let top = shown(&ui).iter().find(|r| r.0 == 30_000).map(|r| r.1);
    assert_eq!(top.map(|t| t.abs() < 0.5), Some(true), "{top:?}");
}

/// The focus goes to rows that have no nodes yet, and Tab walks the
/// rows past the built ones: the view follows the focus.
#[test]
fn the_focus_moves_into_rows_not_built_yet() {
    let mut ui = ui_with(PAGE, 100_000);
    let list = ui.find("list").unwrap();
    assert!(ui.scroll_to_index(list, 90_000, ScrollToIndex { align: ScrollAlign::Center, behavior: ScrollBehavior::Instant, focus: true }));
    settle(&mut ui);
    let f = ui.focused().expect("a row has the focus");
    assert_eq!(label(&ui, f), "Row 90000");
    // Tab 40 times: each time the next row, in view
    for k in 1..=40 {
        let _ = ui.input(Input::Key { key: Key::Tab, pressed: true, mods: Modifiers::default() });
        let _ = ui.input(Input::Key { key: Key::Tab, pressed: false, mods: Modifiers::default() });
        settle(&mut ui);
        let f = ui.focused().unwrap();
        assert_eq!(label(&ui, f), format!("Row {}", 90_000 + k));
        let s = ui.screen_rect(f).unwrap();
        assert!(s.y >= -0.5 && s.y + s.height <= 300.5, "row {} is in view: {s:?}", 90_000 + k);
    }
    // the focused row stays built while the view goes away
    let f = ui.focused().unwrap();
    let scroller = ui.find("scroller").unwrap();
    ui.set_scroll_offset(scroller, 0.0, 0.0);
    settle(&mut ui);
    assert!(ui.find_by_class("row").contains(&f), "the row with the focus keeps its nodes");
    // Shift+Tab from there brings the view back to it
    let shift = Modifiers { shift: true, ..Default::default() };
    let _ = ui.input(Input::Key { key: Key::Tab, pressed: true, mods: shift });
    settle(&mut ui);
    let g = ui.focused().unwrap();
    assert_eq!(label(&ui, g), "Row 90039");
    let s = ui.screen_rect(g).unwrap();
    assert!(s.y >= -0.5 && s.y + s.height <= 300.5, "{s:?}");
}

#[test]
fn a_chat_sticks_to_its_end() {
    let page = PAGE.replace("virtual estimate-size=\"30\"", "virtual stick-to-end on-start-reached=\"older\"");
    let mut ui = ui_with(&page, 200);
    settle(&mut ui);
    let scroller = ui.find("scroller").unwrap();
    let (_, max) = (0, ui.layout(scroller).unwrap().content_size.1 - 300.0);
    assert!((ui.scroll_offset(scroller).1 - max).abs() < 0.5, "it starts at the end: {} of {max}", ui.scroll_offset(scroller).1);
    assert_eq!(row_at(&ui, 299.0), 199);
    // new messages: the view stays at the end
    for n in 0..5 {
        ui.splice_list("rows", 200 + n, 0, vec![Row::new(format!("m{n}")).with("name", format!("Row {}", 200 + n)).with("h", 70)]);
        settle(&mut ui);
        assert_eq!(row_at(&ui, 299.0), 200 + n, "the newest message shows");
    }
    // read older messages: the view stays there when new ones come
    ui.set_scroll_offset(scroller, 0.0, 1000.0);
    settle(&mut ui);
    let at = row_at(&ui, 10.0);
    ui.splice_list("rows", 205, 0, vec![Row::new("m5").with("name", "Row 205").with("h", 70)]);
    settle(&mut ui);
    assert_eq!(row_at(&ui, 10.0), at);
    // older messages come in at the start: the view stays on what it showed
    ui.set_scroll_offset(scroller, 0.0, 0.0);
    settle(&mut ui);
    let actions = ui.take_actions();
    assert!(actions.iter().any(|a| a.event == "start-reached" && &*a.name == "older"), "{actions:?}");
    let y = shown(&ui).iter().find(|r| r.0 == 0).map(|r| r.1).unwrap();
    ui.splice_list("rows", 0, 0, (0..30).map(|i| Row::new(format!("old{i}")).with("name", "old").with("h", 40)).collect());
    settle(&mut ui);
    assert_eq!(shown(&ui).iter().find(|r| r.0 == 0).map(|r| r.1), Some(y), "row 0 (now at 30) stays in place");
}

#[test]
fn the_end_is_reported_once_per_length() {
    let page = PAGE.replace("virtual estimate-size=\"30\"", "virtual estimate-size=\"30\" on-end-reached=\"more\" on-range=\"seen\" threshold=\"10\"");
    let mut ui = ui_with(&page, 100);
    let scroller = ui.find("scroller").unwrap();
    let ends = |ui: &mut Ui| ui.take_actions().into_iter().filter(|a| a.event == "end-reached").map(|a| a.payload).collect::<Vec<_>>();
    assert!(ends(&mut ui).is_empty(), "the start is far from the end");
    ui.set_scroll_offset(scroller, 0.0, 100_000.0);
    settle(&mut ui);
    assert_eq!(ends(&mut ui), vec![Value::Int(100)]);
    // more scrolling at the end: no new event until the list grows
    ui.set_scroll_offset(scroller, 0.0, 100_000.0 - 50.0);
    settle(&mut ui);
    assert!(ends(&mut ui).is_empty());
    let more: Vec<Row> = (100..150).map(|i| Row::new(format!("r{i}")).with("name", format!("Row {i}")).with("h", h(i))).collect();
    ui.splice_list("rows", 100, 0, more);
    settle(&mut ui);
    ui.set_scroll_offset(scroller, 0.0, 1e9);
    settle(&mut ui);
    assert_eq!(ends(&mut ui), vec![Value::Int(150)]);
    // the range event says the rows in view
    ui.set_scroll_offset(scroller, 0.0, 0.0);
    settle(&mut ui);
    let range = ui.take_actions().into_iter().rfind(|a| a.event == "range").map(|a| a.payload);
    let r = ui.virtual_range(ui.find("list").unwrap()).unwrap();
    assert_eq!(range, Some(Value::from(format!("0 {}", r.last - 1))));
}

#[test]
fn screen_readers_hear_the_place_in_the_whole_list() {
    let mut ui = ui_with(PAGE, 100_000);
    let list = ui.find("list").unwrap();
    ui.scroll_to_index(list, 5000, ScrollToIndex { align: ScrollAlign::Start, behavior: ScrollBehavior::Instant, focus: false });
    settle(&mut ui);
    let tree = ui.accessibility_tree().unwrap();
    let mut items = Vec::new();
    let mut stack = vec![&tree];
    while let Some(n) = stack.pop() {
        if n.role == "listitem" {
            items.push((n.pos_in_set, n.set_size, n.name.clone()));
        }
        stack.extend(n.children.iter());
    }
    assert!(!items.is_empty());
    for (pos, size, name) in &items {
        assert_eq!(*size, 100_000);
        assert_eq!(name, &format!("Row {}", pos - 1));
    }
    assert!(items.iter().any(|i| i.0 == 5001), "{items:?}");
}

#[test]
fn a_horizontal_list() {
    let page = r#"<box>
      <box id="scroller" style="width: 300; height: 80; overflow: scroll">
        <repeat id="list" each={rows} virtual axis="x" estimate-size="50">
          <box class="row" width={item.h}><text text={item.name}/></box>
        </repeat>
      </box>
    </box>"#;
    let mut ui = ui_with(page, 10_000);
    let built = ui.find_by_class("row").len();
    assert!(built < 30, "{built}");
    let list = ui.find("list").unwrap();
    let r = ui.virtual_range(list).unwrap();
    assert!((ui.layout(list).unwrap().rect.width - r.total_size).abs() < 0.5);
    let scroller = ui.find("scroller").unwrap();
    ui.scroll_to_index(list, 7000, ScrollToIndex { align: ScrollAlign::Start, behavior: ScrollBehavior::Instant, focus: false });
    settle(&mut ui);
    let row = ui.find_by_class("row").into_iter().find(|&n| label(&ui, n) == "Row 7000").unwrap();
    let s = ui.screen_rect(row).unwrap();
    assert!(s.x.abs() < 0.5 && s.width == h(7000) as f32 && s.height == 80.0, "{s:?}");
    assert!(ui.scroll_offset(scroller).0 > 100_000.0);
}

#[test]
fn a_grid_of_lanes() {
    let page = r#"<box>
      <box id="scroller" style="flex-direction: column; width: 400; height: 300; overflow: scroll">
        <repeat id="list" each={rows} item-size="100" lane-size="90" style="gap: 10">
          <box class="row"><text text={item.name}/></box>
        </repeat>
      </box>
    </box>"#;
    let mut ui = ui_with(page, 1000);
    settle(&mut ui);
    // (400 + 10) / (90 + 10) = 4 lanes of 92.5 px; lines 110 px apart
    let row = |ui: &Ui, i: usize| ui.find_by_class("row").into_iter().find(|&n| label(ui, n) == format!("Row {i}")).and_then(|n| ui.screen_rect(n));
    let r5 = row(&ui, 5).unwrap();
    assert_eq!((r5.x, r5.y, r5.width, r5.height), (102.5, 110.0, 92.5, 100.0));
    let list = ui.find("list").unwrap();
    assert_eq!(ui.layout(list).unwrap().rect.height, 250.0 * 110.0 - 10.0);
    assert!(ui.find_by_class("row").len() <= 4 * (3 + 8), "{}", ui.find_by_class("row").len());
    ui.scroll_to_index(list, 801, ScrollToIndex { align: ScrollAlign::Start, behavior: ScrollBehavior::Instant, focus: false });
    settle(&mut ui);
    let r = row(&ui, 801).unwrap();
    assert_eq!((r.x, r.y), (102.5, 0.0));
}

#[test]
fn group_headers_stick_to_the_top() {
    let page = r#"<box>
      <box id="scroller" style="flex-direction: column; width: 200; height: 300; overflow: scroll">
        <repeat id="list" each={rows} item-size="20" sticky-field="head">
          <box class="row"><text text={item.name}/></box>
        </repeat>
      </box>
    </box>"#;
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(page).unwrap();
    ui.set_root(root).unwrap();
    // a header every 50 rows
    ui.set_list("rows", (0..5000).map(|i| Row::new(format!("r{i}")).with("name", format!("Row {i}")).with("head", i % 50 == 0)).collect());
    ui.update(400.0, 400.0);
    let scroller = ui.find("scroller").unwrap();
    // in group 2 (rows 100..150): its header (row 100) is stuck at the top
    ui.set_scroll_offset(scroller, 0.0, 20.0 * 120.0 + 5.0);
    settle(&mut ui);
    let at = |ui: &Ui, i: usize| shown(ui).into_iter().find(|r| r.0 == i).map(|r| r.1);
    assert_eq!(at(&ui, 100), Some(0.0), "the header of the group at the top sticks");
    assert_eq!(ui.hit_test(50.0, 5.0).and_then(|n| ui.context().node(n).unwrap().parent).map(|p| label(&ui, p)), Some("Row 100".to_string()), "and is drawn and hit on top");
    // the next header pushes it out
    ui.set_scroll_offset(scroller, 0.0, 20.0 * 150.0 - 8.0);
    settle(&mut ui);
    assert_eq!(at(&ui, 100), Some(-12.0));
    assert_eq!(at(&ui, 150), Some(8.0));
    // headers come with rows that are put in
    ui.splice_list("rows", 120, 0, vec![Row::new("x").with("name", "Row 9999").with("head", true)]);
    settle(&mut ui);
    ui.set_scroll_offset(scroller, 0.0, 20.0 * 125.0);
    settle(&mut ui);
    assert_eq!(at(&ui, 9999), Some(0.0), "the new header sticks");
}

/// The tree of Fenwick sums agrees with plain sums, through random
/// splices and sizes.
#[test]
fn the_virtualizer_agrees_with_plain_sums() {
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n.max(1)
    };
    let mut v = Virtualizer::new(500, 30.0, 4.0);
    // a length of its own, or None: the estimate
    let mut plain: Vec<Option<f32>> = vec![None; 500];
    for step in 0..2000 {
        match next(4) {
            0 => {
                let i = next(plain.len() as u64) as usize;
                let s = next(100) as f32;
                v.set_size(i, Some(s));
                if i < plain.len() {
                    plain[i] = Some(s);
                }
            }
            1 => {
                let i = next(plain.len() as u64 + 1) as usize;
                let rm = next(5) as usize;
                let add = next(5) as usize;
                let new = (0..add).map(|k| if k.is_multiple_of(2) { Some(10.0 + k as f32) } else { None });
                v.splice(i, rm, new.clone());
                let end = (i + rm).min(plain.len());
                plain.splice(i..end, new);
            }
            2 => v.set_estimate(5.0 + next(50) as f32),
            _ => {}
        }
        assert_eq!(v.len(), plain.len(), "step {step}");
        let mut start = 0.0f64;
        for (i, p) in plain.iter().enumerate() {
            let p = p.unwrap_or(v.estimate());
            assert_eq!(v.size(i), p, "step {step} row {i}");
            assert!((v.start(i) - start).abs() < 1e-6, "step {step} row {i}: {} != {start}", v.start(i));
            if p > 0.0 {
                assert_eq!(v.index_at(start + p as f64 / 2.0), i, "step {step}");
            }
            start += p as f64 + 4.0;
        }
        let total = if plain.is_empty() { 0.0 } else { start - 4.0 };
        assert!((v.total() - total).abs() < 1e-6);
    }
}

/// Changes one by one (splices, moves, patches) give the same rows and
/// places as the same list set as a whole.
#[test]
fn incremental_changes_give_what_a_whole_list_gives() {
    let page = PAGE.replace("<box id=\"scroller\" style=\"", "<box id=\"scroller\" style=\"overflow-anchor: none; ");
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n.max(1)
    };
    let mut list: Vec<(String, i64)> = (0..400).map(|i| (format!("r{i}"), h(i))).collect();
    let as_rows = |l: &[(String, i64)]| l.iter().map(|(k, hh)| Row::new(k.clone()).with("name", format!("Row {}", &k[1..])).with("h", *hh)).collect::<Vec<_>>();
    let mut a = Ui::with_threads(1);
    let mut b = Ui::with_threads(1);
    for ui in [&mut a, &mut b] {
        let root = ui.load_markup(&page).unwrap();
        ui.set_root(root).unwrap();
        ui.set_list("rows", as_rows(&list));
        settle(ui);
    }
    let mut fresh = 1000;
    for step in 0..150 {
        let what = next(4);
        match what {
            0 => {
                let i = next(list.len() as u64 + 1) as usize;
                let rm = (next(4) as usize).min(list.len() - i);
                let add: Vec<(String, i64)> = (0..next(4)).map(|_| {
                    fresh += 1;
                    (format!("r{fresh}"), 20 + next(60) as i64)
                }).collect();
                list.splice(i..i + rm, add.iter().cloned());
                a.splice_list("rows", i, rm, as_rows(&add));
            }
            1 if list.len() > 1 => {
                let from = next(list.len() as u64) as usize;
                let to = next(list.len() as u64 - 1) as usize;
                let x = list.remove(from);
                list.insert(to, x);
                a.move_list_row("rows", from, to);
            }
            2 => {
                let i = next(list.len() as u64) as usize;
                list[i].1 = 20 + next(60) as i64;
                a.patch_row("rows", &list[i].0, vec![("h".into(), Value::Int(list[i].1))]);
            }
            _ => {
                let y = next(20_000) as f32;
                a.set_scroll_offset(a.find("scroller").unwrap(), 0.0, y);
            }
        }
        b.set_list("rows", as_rows(&list));
        let y = a.scroll_offset(a.find("scroller").unwrap()).1;
        settle(&mut a);
        let y2 = a.scroll_offset(a.find("scroller").unwrap()).1;
        let sb = b.find("scroller").unwrap();
        b.set_scroll_offset(sb, 0.0, y2);
        settle(&mut b);
        // the same scroll offset, the same rows at the same places
        let (sa, sbb) = (shown(&a), shown(&b));
        let in_view = |s: &[(usize, f32, f32)]| s.iter().filter(|r| r.1 + r.2 > 0.0 && r.1 < 300.0).map(|r| (r.0, r.1, r.2)).collect::<Vec<_>>();
        assert_eq!(in_view(&sa), in_view(&sbb), "step {step} (change {what}, offset {y} -> {y2})");
        // every built row shows its own key
        for &n in &a.find_by_class("row") {
            let name = label(&a, n);
            assert!(list.iter().any(|(k, _)| format!("Row {}", &k[1..]) == name), "step {step}: {name} is not in the list");
        }
    }
}

/// Observers work in the rows of a virtual list: a row that is built and
/// in view writes its own field.
#[test]
fn observers_see_the_rows_of_a_virtual_list() {
    let page = PAGE.replace("focusable height={item.h}>", "focusable height={item.h} in-view={bind item.seen}>");
    let mut ui = ui_with(&page, 10_000);
    settle(&mut ui);
    assert_eq!(ui.data("rows.r0.seen"), Some(&Value::Bool(true)));
    let list = ui.find("list").unwrap();
    ui.scroll_to_index(list, 5000, ScrollToIndex { align: ScrollAlign::Start, behavior: ScrollBehavior::Instant, focus: false });
    settle(&mut ui);
    assert_eq!(ui.data("rows.r5000.seen"), Some(&Value::Bool(true)));
}
